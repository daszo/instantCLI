//! Read the website of the focused browser window from its title.
//!
//! Browsers do not expose the current URL to the compositor, so a browser
//! add-on that appends the URL to the window title is required, e.g.
//! `NA Literatuur - www.nahelp.nl/ — Mozilla Firefox`.

use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use super::entry_fields::{CleanUrl, clean_url};

#[derive(Debug, Deserialize)]
struct HyprWindow {
    #[serde(default)]
    title: String,
}

/// Title of the focused window, via `hyprctl activewindow -j`.
pub(super) fn active_window_title() -> Result<String> {
    let output = Command::new("hyprctl")
        .args(["activewindow", "-j"])
        .output()
        .context("Failed to run `hyprctl activewindow -j` (is Hyprland running?)")?;
    if !output.status.success() {
        bail!(
            "`hyprctl activewindow -j` failed with status {}",
            output.status
        );
    }
    let window: HyprWindow = serde_json::from_slice(&output.stdout)
        .context("Could not parse `hyprctl activewindow -j` output")?;
    Ok(window.title)
}

/// Find the website in a window title.
///
/// Titles are split on the separators browsers and URL-in-title add-ons use
/// (` — `, ` - `, ` | `, ` · `). Segments are checked from the end, because
/// add-ons append the URL after the page title. A segment counts as a URL if
/// it is a single token that has an `http(s)://` scheme, or starts with
/// `www.`, or contains a `/` after a dotted host. Plain words such as
/// `Version 1.2` or `Mozilla Firefox` are rejected.
pub(super) fn url_from_title(title: &str) -> Option<CleanUrl> {
    let mut segments: Vec<&str> = vec![title];
    for separator in [" — ", " – ", " - ", " | ", " · "] {
        segments = segments
            .into_iter()
            .flat_map(|segment| segment.split(separator))
            .collect();
    }

    segments
        .into_iter()
        .rev()
        .map(str::trim)
        .find_map(url_from_token)
        .or_else(|| {
            // Fallback: a full URL anywhere in the title.
            title
                .split_whitespace()
                .filter(|token| token.starts_with("http://") || token.starts_with("https://"))
                .find_map(url_from_token)
        })
}

fn url_from_token(token: &str) -> Option<CleanUrl> {
    let token = token.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '<' | '>'));
    if token.is_empty() || token.contains(char::is_whitespace) {
        return None;
    }

    let lower = token.to_ascii_lowercase();
    let has_scheme = lower.starts_with("http://") || lower.starts_with("https://");
    let host_part = lower
        .split_once("://")
        .map_or(lower.as_str(), |(_, rest)| rest);
    let looks_like_url =
        has_scheme || host_part.starts_with("www.") || host_part.split_once('/').is_some();
    if !looks_like_url {
        return None;
    }

    let url = clean_url(token)?;
    // Require a real top-level domain (letters), so `1.2/3` is not a site.
    let tld = url.host.rsplit('.').next().unwrap_or_default();
    let tld_ok =
        url.host == "localhost" || (tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()));
    tld_ok.then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(title: &str) -> Option<String> {
        url_from_title(title).map(|url| url.host)
    }

    #[test]
    fn reads_firefox_title_with_url_add_on() {
        let url = url_from_title("NA Literatuur - www.nahelp.nl/ — Mozilla Firefox").unwrap();
        assert_eq!(url.host, "nahelp.nl");
        assert_eq!(url.origin, "https://nahelp.nl");
    }

    #[test]
    fn reads_full_urls_and_paths() {
        assert_eq!(
            host("Sign in to GitHub · GitHub - https://github.com/login — Mozilla Firefox"),
            Some("github.com".into())
        );
        assert_eq!(
            host("Inbox - mail.proton.me/u/0/inbox — Mozilla Firefox"),
            Some("mail.proton.me".into())
        );
        assert_eq!(
            url_from_title("Local - http://localhost:8080/ — Mozilla Firefox")
                .map(|url| url.origin),
            Some("http://localhost:8080".into())
        );
    }

    #[test]
    fn ignores_titles_without_a_url() {
        assert_eq!(host("NA Literatuur — Mozilla Firefox"), None);
        assert_eq!(host("tmux attach"), None);
        assert_eq!(host("Release notes - Version 1.2 — Mozilla Firefox"), None);
        assert_eq!(host("Firefox 1.2/3 changes"), None);
        assert_eq!(host(""), None);
    }
}
