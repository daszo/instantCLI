//! Structured fields stored after the password line of a pass entry.
//!
//! Uses the `login:` / `url:` convention that Android Password Store and
//! browserpass read, so entries autofill on other clients too.

/// A website reduced to its origin, e.g. `https://www.github.com/login?x=1`
/// becomes origin `https://github.com` and host `github.com`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CleanUrl {
    pub origin: String,
    pub host: String,
}

/// Normalize user input or a browser URL to scheme + host (+ port).
///
/// Adds `https://` when no scheme is given, drops credentials, path, query,
/// fragment and a leading `www.`, and lowercases the host. Returns `None` for
/// non-web schemes or input that does not look like a host name.
pub(super) fn clean_url(raw: &str) -> Option<CleanUrl> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }

    let (scheme, rest) = match raw.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => ("https".to_string(), raw),
    };
    if scheme != "http" && scheme != "https" {
        return None;
    }

    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?.to_ascii_lowercase();
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
            (host, Some(port))
        }
        Some(_) => return None,
        None => (authority.as_str(), None),
    };
    let host = host.strip_prefix("www.").unwrap_or(host);

    let valid_chars = host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    let looks_like_host = host.contains('.') || host == "localhost";
    if host.is_empty() || !valid_chars || !looks_like_host || host.starts_with('.') {
        return None;
    }

    let origin = match port {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    };
    Some(CleanUrl {
        origin,
        host: host.to_string(),
    })
}

/// Entry name suggestion: `host/login`, or just `host` without a login.
pub(super) fn suggested_entry_name(host: &str, login: Option<&str>) -> String {
    match login.map(str::trim).filter(|login| !login.is_empty()) {
        Some(login) => format!("{host}/{}", login.replace('/', "-")),
        None => host.to_string(),
    }
}

/// Build the multi-line entry body: password first, then optional fields.
pub(super) fn build_password_entry(
    password: &str,
    login: Option<&str>,
    url: Option<&str>,
) -> String {
    let mut body = password.to_string();
    for (key, value) in [("login", login), ("url", url)] {
        if let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) {
            body.push('\n');
            body.push_str(key);
            body.push_str(": ");
            body.push_str(value);
        }
    }
    body
}

/// Swap the password (line 1) of an existing entry, keeping every other line
/// (login, url, notes, OTP URIs).
pub(super) fn replace_password_line(existing: &str, password: &str) -> String {
    match existing.split_once('\n') {
        Some((_, rest)) if !rest.trim().is_empty() => {
            format!("{password}\n{}", rest.trim_end_matches('\n'))
        }
        _ => password.to_string(),
    }
}

/// Find the login in a decrypted entry. Accepts the field names other pass
/// clients use (`login`, `username`, `user`, `email`), case-insensitively.
pub(super) fn find_login(output: &[u8]) -> Option<String> {
    const KEYS: [&str; 4] = ["login", "username", "user", "email"];

    std::str::from_utf8(output)
        .ok()?
        .lines()
        .skip(1)
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim();
            (KEYS.contains(&key.as_str()) && !value.is_empty()).then(|| value.to_string())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(raw: &str) -> Option<(String, String)> {
        clean_url(raw).map(|url| (url.origin, url.host))
    }

    #[test]
    fn clean_url_strips_www_path_and_query() {
        assert_eq!(
            clean("https://www.GitHub.com/login?x=1#top"),
            Some(("https://github.com".into(), "github.com".into()))
        );
    }

    #[test]
    fn clean_url_adds_https_when_scheme_is_missing() {
        assert_eq!(
            clean("example.org/path"),
            Some(("https://example.org".into(), "example.org".into()))
        );
    }

    #[test]
    fn clean_url_keeps_port_and_drops_credentials() {
        assert_eq!(
            clean("http://user:pw@localhost:8080/admin"),
            Some(("http://localhost:8080".into(), "localhost".into()))
        );
    }

    #[test]
    fn clean_url_rejects_non_web_input() {
        assert_eq!(clean(""), None);
        assert_eq!(clean("ftp://example.org"), None);
        assert_eq!(clean("just some words"), None);
        assert_eq!(clean("about:blank"), None);
    }

    #[test]
    fn suggested_name_uses_host_and_login() {
        assert_eq!(
            suggested_entry_name("github.com", Some("you@mail.com")),
            "github.com/you@mail.com"
        );
        assert_eq!(suggested_entry_name("github.com", Some("  ")), "github.com");
        assert_eq!(
            suggested_entry_name("github.com", Some("a/b")),
            "github.com/a-b"
        );
    }

    #[test]
    fn entry_body_puts_password_first_and_skips_empty_fields() {
        assert_eq!(
            build_password_entry("s3cret", Some("you@mail.com"), Some("https://github.com")),
            "s3cret\nlogin: you@mail.com\nurl: https://github.com"
        );
        assert_eq!(build_password_entry("s3cret", Some(""), None), "s3cret");
    }

    #[test]
    fn replace_password_line_keeps_the_other_fields() {
        assert_eq!(
            replace_password_line("old\nlogin: me\nurl: https://x.org\n", "new"),
            "new\nlogin: me\nurl: https://x.org"
        );
        assert_eq!(replace_password_line("old\n", "new"), "new");
        assert_eq!(replace_password_line("", "new"), "new");
    }

    #[test]
    fn find_login_reads_common_field_names_after_the_password() {
        assert_eq!(
            find_login(b"pw\nurl: https://x.org\nUsername: alice\n"),
            Some("alice".into())
        );
        assert_eq!(find_login(b"login: not-a-field-on-line-1"), None);
        assert_eq!(find_login(b"pw\nnotes: hi"), None);
    }
}
