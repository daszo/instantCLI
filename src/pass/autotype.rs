//! Type an entry's login and password into the focused window with `wtype`.
//!
//! Default sequence: `login`, Tab, `password` (just the password when the
//! entry has no login). An entry can override it with an `autotype:` line,
//! e.g. for two-step logins:
//!
//! ```text
//! autotype: login :enter :wait password
//! ```
//!
//! Tokens: `login` (also `user`, `username`), `password` (also `pass`),
//! `:tab`, `:enter`, `:space`, `:wait` (one second). Text is sent to `wtype`
//! over stdin so it never appears in a process's arguments.

use std::io::Write;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use super::entry_fields::find_login;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Step {
    Text(String),
    Key(&'static str),
    Wait,
}

/// Build the typing steps for a decrypted password entry.
pub(super) fn steps_for_entry(output: &[u8]) -> Result<Vec<Step>> {
    let text = std::str::from_utf8(output).context("Entry is not valid UTF-8")?;
    let password = text.lines().next().unwrap_or_default().trim_end();
    if password.is_empty() {
        bail!("Entry has no password line");
    }
    let login = find_login(output);
    let spec = text.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case("autotype")
            .then(|| value.trim().to_string())
    });

    match spec {
        Some(spec) => parse_sequence(&spec, login.as_deref(), password),
        None => Ok(match login {
            Some(login) => vec![
                Step::Text(login),
                Step::Key("Tab"),
                Step::Text(password.to_string()),
            ],
            None => vec![Step::Text(password.to_string())],
        }),
    }
}

fn parse_sequence(spec: &str, login: Option<&str>, password: &str) -> Result<Vec<Step>> {
    let mut steps = Vec::new();
    for token in spec.split_whitespace() {
        let step = match token.to_ascii_lowercase().as_str() {
            "login" | "user" | "username" => match login {
                Some(login) => Step::Text(login.to_string()),
                None => bail!("autotype uses `login`, but the entry has no login field"),
            },
            "password" | "pass" => Step::Text(password.to_string()),
            ":tab" => Step::Key("Tab"),
            ":enter" => Step::Key("Return"),
            ":space" => Step::Key("space"),
            ":wait" | ":delay" => Step::Wait,
            // The token comes from the entry's autotype line, never a secret.
            other => bail!("Unknown autotype token `{other}`"),
        };
        steps.push(step);
    }
    if steps.is_empty() {
        bail!("The entry's autotype line is empty");
    }
    Ok(steps)
}

/// Type the steps into the focused window.
pub(super) fn type_steps(steps: &[Step]) -> Result<()> {
    // Let the launcher window close so focus returns to the login form.
    thread::sleep(Duration::from_millis(400));
    for step in steps {
        match step {
            Step::Text(text) => type_text(text)?,
            Step::Key(key) => run_wtype(&["-k", key])?,
            Step::Wait => thread::sleep(Duration::from_secs(1)),
        }
        thread::sleep(Duration::from_millis(60));
    }
    Ok(())
}

fn type_text(text: &str) -> Result<()> {
    let mut child = Command::new("wtype")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Failed to start wtype (install it with `sudo pacman -S wtype`)")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .context("Failed to send text to wtype")?;
    }
    let status = child.wait().context("Failed to wait for wtype")?;
    if !status.success() {
        // Never include the text: it may be a password.
        bail!("wtype failed with status {status}");
    }
    Ok(())
}

fn run_wtype(args: &[&str]) -> Result<()> {
    let status = Command::new("wtype")
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("Failed to start wtype (install it with `sudo pacman -S wtype`)")?;
    if !status.success() {
        bail!("wtype failed with status {status}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Step {
        Step::Text(value.to_string())
    }

    #[test]
    fn default_types_login_tab_password() {
        let steps = steps_for_entry(b"s3cret\nlogin: me@x.org\nurl: https://x.org\n").unwrap();
        assert_eq!(steps, [text("me@x.org"), Step::Key("Tab"), text("s3cret")]);
    }

    #[test]
    fn without_login_only_the_password_is_typed() {
        assert_eq!(steps_for_entry(b"s3cret\n").unwrap(), [text("s3cret")]);
    }

    #[test]
    fn autotype_line_overrides_the_sequence_for_two_step_logins() {
        let entry = b"s3cret\nlogin: me\nautotype: login :enter :wait password :enter\n";
        assert_eq!(
            steps_for_entry(entry).unwrap(),
            [
                text("me"),
                Step::Key("Return"),
                Step::Wait,
                text("s3cret"),
                Step::Key("Return"),
            ]
        );
    }

    #[test]
    fn invalid_autotype_lines_are_rejected_without_leaking_the_password() {
        let unknown = steps_for_entry(b"s3cret\nautotype: login :bogus\nlogin: me\n")
            .unwrap_err()
            .to_string();
        assert!(unknown.contains(":bogus") && !unknown.contains("s3cret"));
        assert!(steps_for_entry(b"s3cret\nautotype: login\n").is_err());
        assert!(steps_for_entry(b"\nlogin: me\n").is_err());
    }
}
