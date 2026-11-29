use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

use crate::assist::utils::{
    clear_clipboard, copy_sensitive_to_clipboard, copy_to_clipboard, get_clipboard_content,
};
use crate::common::display_server::DisplayServer;

use super::config::PassConfig;

/// Look for a complete, valid TOTP URI on the clipboard.
pub(super) fn clipboard_otp_uri() -> Option<String> {
    let display_server = DisplayServer::detect();
    if !display_server.is_desktop_session() {
        return None;
    }

    let content = get_clipboard_content(&display_server).ok()?;
    let uri = content
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("otpauth://") && super::totp::OtpAuth::parse(line).is_ok())?;
    Some(uri.to_string())
}

/// Copy a password or OTP code: mark it sensitive and, after
/// `clipboard_clear_seconds` from `pass.toml` (default 45, 0 disables), put
/// back whatever was on the clipboard before (or clear it if that is unknown).
pub(super) fn copy_secret_to_clipboard(data: &[u8]) -> Result<()> {
    let display_server = DisplayServer::detect();
    let seconds = PassConfig::load().clipboard_clear_seconds;
    let previous = if seconds > 0 {
        restorable_clipboard(&display_server, data)
    } else {
        None
    };

    copy_sensitive_to_clipboard(data, &display_server)?;

    if seconds > 0
        && let Err(error) = schedule_clipboard_clear(data, previous.as_deref(), seconds)
    {
        eprintln!("Warning: could not schedule clipboard clearing: {error:#}");
    }
    Ok(())
}

/// Copy non-secret text (such as a login) without a clear timer.
pub(super) fn copy_text_to_clipboard(data: &[u8]) -> Result<()> {
    copy_to_clipboard(data, &DisplayServer::detect())
}

/// The current clipboard text, if it is safe to restore later.
///
/// Only Wayland is supported: there the clipboard's MIME types tell whether
/// the current content is itself a password (`x-kde-passwordManagerHint`).
/// Restoring such content would put an older password back on the clipboard,
/// so it is never remembered. Non-text content (images) is not restored.
fn restorable_clipboard(display_server: &DisplayServer, secret: &[u8]) -> Option<String> {
    if !display_server.is_wayland() {
        return None;
    }
    let types = Command::new("wl-paste").arg("--list-types").output().ok()?;
    let types = String::from_utf8_lossy(&types.stdout);
    let is_text = types
        .lines()
        .any(|t| t.starts_with("text/plain") || t == "UTF8_STRING" || t == "STRING");
    if !is_text || types.contains(PASSWORD_HINT_MIME) {
        return None;
    }

    let content = get_clipboard_content(display_server).ok()?;
    let content = strip_paste_newline(&content).to_string();
    (content.as_bytes() != secret).then_some(content)
}

const PASSWORD_HINT_MIME: &str = "x-kde-passwordManagerHint";

/// wl-paste appends a newline that was not part of the copied content.
fn strip_paste_newline(content: &str) -> &str {
    content.strip_suffix('\n').unwrap_or(content)
}

fn digest_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Message sent to the helper over stdin: the secret's SHA-256 on the first
/// line, then the previous clipboard text (possibly empty).
fn helper_message(secret: &[u8], previous: Option<&str>) -> Vec<u8> {
    let mut message = digest_hex(secret).into_bytes();
    message.push(b'\n');
    if let Some(previous) = previous {
        message.extend_from_slice(previous.as_bytes());
    }
    message
}

fn parse_helper_message(message: &str) -> (&str, Option<&str>) {
    let (digest, previous) = message.split_once('\n').unwrap_or((message, ""));
    (digest.trim(), Some(previous).filter(|p| !p.is_empty()))
}

/// Start a detached `ins pass clear-clipboard` helper. The secret itself is
/// never sent: only its SHA-256 (to recognise it later) and the previous
/// clipboard text, both over stdin rather than argv.
fn schedule_clipboard_clear(data: &[u8], previous: Option<&str>, seconds: u64) -> Result<()> {
    use std::os::unix::process::CommandExt;

    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["pass", "clear-clipboard", "--after", &seconds.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Own session, so closing the terminal that copied the secret does not
    // kill the timer. setsid is async-signal-safe after fork.
    unsafe {
        command.pre_exec(|| {
            nix::unistd::setsid()
                .map(|_| ())
                .map_err(std::io::Error::from)
        });
    }

    let mut child = command
        .spawn()
        .context("Failed to start clipboard clear helper")?;
    let mut stdin = child
        .stdin
        .take()
        .context("Clipboard clear helper has no stdin")?;
    stdin
        .write_all(&helper_message(data, previous))
        .context("Failed to send data to clipboard clear helper")?;
    Ok(())
}

/// Body of the hidden `ins pass clear-clipboard` command: wait, then, only if
/// the clipboard still holds the secret, restore the previous text or clear it.
pub(super) fn run_clear_clipboard_helper(seconds: u64) -> Result<()> {
    let mut message = String::new();
    std::io::stdin()
        .read_to_string(&mut message)
        .context("Failed to read clipboard helper data from stdin")?;
    let (expected, previous) = parse_helper_message(&message);

    thread::sleep(Duration::from_secs(seconds));

    let display_server = DisplayServer::detect();
    let Ok(current) = get_clipboard_content(&display_server) else {
        return Ok(());
    };
    if digest_hex(strip_paste_newline(&current).as_bytes()) != expected {
        return Ok(());
    }
    match previous {
        Some(previous) => copy_to_clipboard(previous.as_bytes(), &display_server),
        None => clear_clipboard(&display_server),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_is_stable_lowercase_hex() {
        assert_eq!(
            digest_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn helper_message_round_trips_digest_and_previous_text() {
        let message = helper_message(b"s3cret", Some("line one\nline two"));
        let message = String::from_utf8(message).unwrap();
        let (digest, previous) = parse_helper_message(&message);
        assert_eq!(digest, digest_hex(b"s3cret"));
        assert_eq!(previous, Some("line one\nline two"));
        assert!(!message.contains("s3cret"));
    }

    #[test]
    fn helper_message_without_previous_text() {
        let message = String::from_utf8(helper_message(b"s3cret", None)).unwrap();
        assert_eq!(parse_helper_message(&message).1, None);
    }
}
