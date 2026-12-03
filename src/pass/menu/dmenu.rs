//! `ins pass --dmenu`: pick an entry with an external dmenu-style launcher
//! (wofi, rofi, fuzzel, tofi, bemenu, ...) configured as `dmenu_command`.
//!
//! The launcher only shows a list, so this picker copies the password or OTP
//! code of the chosen entry; file entries and editing stay in `ins pass menu`.

use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use super::super::autotype::{Step, steps_for_entry, type_steps};
use super::super::config::PassConfig;
use super::super::dependencies::{ensure_core_dependencies, maybe_notify};
use super::super::operations::{current_otp_code, resolve_entry_by_name, run_primary_action};
use super::super::pass_cli::run_stdout;
use super::super::sort::{PassSort, sort_entries};
use super::super::store::{ensure_password_store_dir, load_entries, record_frecency};
use super::super::types::EntryKind;
use super::super::types::PassEntry;

/// What to do with the chosen entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DmenuMode {
    /// Copy the password (or OTP code) to the clipboard.
    Copy,
    /// Type login, Tab, password into the focused window.
    Autotype,
}

pub(crate) fn run(mode: DmenuMode) -> Result<i32> {
    // No terminal is attached, so report every failure as a notification.
    match pick_and_act(mode) {
        Ok(code) => Ok(code),
        Err(error) => {
            maybe_notify("Pass", &format!("{error:#}"));
            Err(error)
        }
    }
}

fn pick_and_act(mode: DmenuMode) -> Result<i32> {
    ensure_core_dependencies()?;
    let command = without_launcher_history(&PassConfig::load().dmenu_command);
    if command.trim().is_empty() {
        bail!("dmenu_command in ~/.config/instant/pass.toml is empty");
    }

    let store_dir = ensure_password_store_dir()?;
    let mut entries = load_entries(&store_dir)?;
    sort_entries(&mut entries, PassSort::quick_access_default())?;
    if entries.is_empty() {
        bail!("The password store has no entries yet");
    }

    let Some(choice) = run_launcher(&command, &menu_input(&entries))? else {
        return Ok(1);
    };
    let entry = resolve_entry_by_name(&entries, &choice, false)?;

    if entry.should_offer_export() {
        bail!(
            "'{}' is a file entry; export it from `ins pass menu`",
            entry.display_name
        );
    }
    match mode {
        DmenuMode::Copy => run_primary_action(&entry)?,
        DmenuMode::Autotype => autotype_entry(&entry)?,
    }
    record_frecency(&entry.display_name)?;
    Ok(0)
}

/// wofi keeps its own pick history (`~/.cache/wofi-dmenu`) and moves often
/// picked lines to the top, which leaks which passwords are used. `ins` sorts
/// the list itself, so wofi gets `-k /dev/null` (its cacheless mode) unless the
/// command already sets a cache file.
fn without_launcher_history(command: &str) -> String {
    let mut words = command.split_whitespace();
    let is_wofi = words
        .next()
        .is_some_and(|program| program.rsplit('/').next() == Some("wofi"));
    let sets_cache = command
        .split_whitespace()
        .any(|word| word == "-k" || word.starts_with("--cache-file"));
    if is_wofi && !sets_cache {
        format!("{} -k /dev/null", command.trim_end())
    } else {
        command.to_string()
    }
}

fn autotype_entry(entry: &PassEntry) -> Result<()> {
    let steps = match entry.kind {
        EntryKind::Otp => vec![Step::Text(current_otp_code(entry)?)],
        _ => steps_for_entry(&run_stdout(["show", entry.primary_key()])?)?,
    };
    type_steps(&steps)
}

/// One entry name per line, most used first.
fn menu_input(entries: &[PassEntry]) -> String {
    let mut input = String::new();
    for entry in entries {
        input.push_str(&entry.display_name);
        input.push('\n');
    }
    input
}

/// Run the launcher through `sh -c`, feeding entry names on stdin. Returns the
/// chosen line, or `None` when the launcher was dismissed.
///
/// `dmenu_command` comes from the user's own config file, so running it with
/// a shell (to allow quoting and flags) adds no new trust boundary. Entry
/// names only travel over stdin/stdout, never through the shell command line.
fn run_launcher(command: &str, input: &str) -> Result<Option<String>> {
    let mut child = Command::new("sh")
        .args(["-c", command])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("Failed to start `{command}`"))?;

    if let Some(mut stdin) = child.stdin.take() {
        // The launcher may exit before reading everything; that is a cancel,
        // not an error worth reporting.
        let _ = stdin.write_all(input.as_bytes());
    }

    let output = child
        .wait_with_output()
        .with_context(|| format!("Failed to wait for `{command}`"))?;
    if !output.status.success() {
        return Ok(None);
    }

    let choice = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok(Some(choice).filter(|choice| !choice.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pass::types::EntryKind;

    #[test]
    fn wofi_runs_without_its_pick_history() {
        assert_eq!(
            without_launcher_history("wofi --dmenu -i -p Password"),
            "wofi --dmenu -i -p Password -k /dev/null"
        );
        assert_eq!(
            without_launcher_history("/usr/bin/wofi --dmenu"),
            "/usr/bin/wofi --dmenu -k /dev/null"
        );
        assert_eq!(
            without_launcher_history("wofi --dmenu --cache-file=/tmp/x"),
            "wofi --dmenu --cache-file=/tmp/x"
        );
        assert_eq!(without_launcher_history("rofi -dmenu -i"), "rofi -dmenu -i");
    }

    #[test]
    fn menu_input_lists_one_entry_per_line() {
        let entries = [
            PassEntry::test_entry("github.com/me@x.org", EntryKind::Password),
            PassEntry::test_entry("bank.otp", EntryKind::Otp),
        ];
        assert_eq!(menu_input(&entries), "github.com/me@x.org\nbank.otp\n");
    }

    #[test]
    fn launcher_returns_the_selected_line() {
        let choice = run_launcher("head -n 2 | tail -n 1", "a\nb\nc\n").unwrap();
        assert_eq!(choice.as_deref(), Some("b"));
    }

    #[test]
    fn launcher_exit_failure_or_empty_output_is_a_cancel() {
        assert_eq!(run_launcher("cat >/dev/null; exit 1", "a\n").unwrap(), None);
        assert_eq!(run_launcher("cat >/dev/null", "a\n").unwrap(), None);
    }
}
