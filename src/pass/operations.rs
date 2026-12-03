use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, bail};

use crate::menu_utils::{
    ConfirmResult, DialogOutcome, FilePickerBuilder, FilePickerScope, FzfWrapper,
};

use super::clipboard::{copy_secret_to_clipboard, copy_text_to_clipboard};
use super::config::PassConfig;
use super::content::{
    find_otp_uri_line, first_secret_line, should_export_output, write_export_file,
};
use super::dependencies::{ensure_clipboard_dependencies, ensure_otp_dependency, maybe_notify};
use super::entry_fields::{
    CleanUrl, build_password_entry, clean_url, find_login, replace_password_line, set_login_line,
    suggested_entry_name,
};
use super::generator::generate as generate_password;
use super::names::{
    normalize_file_entry_name, normalize_otp_name, sanitize_entry_name, suggested_file_entry_name,
    suggested_otp_entry_name,
};
use super::pass_cli::{run_status, run_status_with_input, run_stdout};
use super::prompts::{
    PasswordSource, confirm_export_instead, maybe_confirm_overwrite, prompt_export_destination,
    prompt_otp_uri, prompt_password_source, prompt_password_with_confirmation, prompt_text_value,
    resolve_entry_name, resolve_entry_name_with_suggestion,
};
use super::store::{ensure_password_store_dir, load_entries, record_frecency};
use super::types::{EntryKind, PassEntry};

/// Optional values that pre-fill the add-password prompts.
#[derive(Debug, Clone, Default)]
pub(super) struct NewPasswordInput {
    pub name: Option<String>,
    pub url: Option<String>,
    pub login: Option<String>,
}

pub(super) fn insert_password_entry(input: NewPasswordInput) -> Result<()> {
    insert_password_entry_with_prefix(input, None)
}

pub(super) fn insert_password_entry_with_prefix(
    input: NewPasswordInput,
    prefix: Option<&str>,
) -> Result<()> {
    let url = prompt_url(input.url.as_deref())?;
    let default_login = input.login.or_else(|| PassConfig::load().default_login());
    let login = prompt_optional_field(
        "Login",
        "Username or email for this account (leave empty to skip)",
        "you@example.com",
        default_login.as_deref(),
    )?;

    let suggestion = url
        .as_ref()
        .map(|url| suggested_entry_name(&url.host, login.as_deref()));
    let entry_name = resolve_entry_name_with_suggestion(
        input.name,
        prefix,
        "New pass entry",
        suggestion.as_deref(),
    )?;

    let config = PassConfig::load();
    let generated = matches!(
        prompt_password_source(&config.generator.describe())?,
        PasswordSource::Generate
    );
    let password = if generated {
        generate_password(&config.generator)?
    } else {
        prompt_password_with_confirmation("New password")?
    };
    let body = build_password_entry(
        &password,
        login.as_deref(),
        url.as_ref().map(|url| url.origin.as_str()),
    );
    insert_password(&entry_name, &body)?;

    if generated && config.copy_after_generate {
        copy_generated_password(&password)?;
        maybe_notify(
            "Pass",
            &format!("Stored {entry_name}; generated password copied to clipboard"),
        );
    } else {
        maybe_notify("Pass", &format!("Stored password for {entry_name}"));
    }
    Ok(())
}

fn copy_generated_password(password: &str) -> Result<()> {
    ensure_clipboard_dependencies()?;
    copy_secret_to_clipboard(password.as_bytes())
}

/// Ask for the website, re-prompting until it is empty or a valid web URL.
fn prompt_url(initial: Option<&str>) -> Result<Option<CleanUrl>> {
    let mut initial = initial.map(str::to_string);
    loop {
        let Some(value) = prompt_optional_field(
            "Website",
            "URL of the site (leave empty to skip)",
            "https://example.com",
            initial.as_deref(),
        )?
        else {
            return Ok(None);
        };
        if let Some(url) = clean_url(&value) {
            return Ok(Some(url));
        }
        FzfWrapper::message(&format!("'{value}' is not a valid website URL."))?;
        initial = Some(value);
    }
}

/// Prompt for a value that may be left empty. Cancelling aborts the flow;
/// an empty answer returns `None`.
fn prompt_optional_field(
    prompt: &str,
    header: &str,
    ghost: &str,
    initial: Option<&str>,
) -> Result<Option<String>> {
    let value = prompt_text_value(prompt, Some(header), true, Some(ghost), initial)?
        .ok_or_else(|| anyhow!("Entry creation cancelled"))?;
    Ok(Some(value).filter(|value| !value.is_empty()))
}

pub(super) fn copy_login_entry(entry: &PassEntry) -> Result<()> {
    let output = run_stdout(["show", entry.primary_key()])?;
    let login = find_login(&output)
        .ok_or_else(|| anyhow!("Entry '{}' has no login field", entry.display_name))?;

    ensure_clipboard_dependencies()?;
    copy_text_to_clipboard(login.as_bytes())?;
    maybe_notify("Pass", &format!("Copied login for {}", entry.display_name));
    Ok(())
}

/// Change the login of an entry; an empty answer removes it. When the entry
/// is named `.../<old login>`, offer to rename it to `.../<new login>`.
/// Returns the new entry name if it was renamed.
pub(super) fn edit_login_entry(entry: &PassEntry) -> Result<Option<String>> {
    let key = entry.primary_key();
    let current = String::from_utf8(run_stdout(["show", key])?)
        .context("Entry is not valid UTF-8; refusing to modify it")?;
    let old_login = find_login(current.as_bytes());

    let Some(new_login) = prompt_text_value(
        "Login",
        Some("New username or email (leave empty to remove the login)"),
        true,
        Some("you@example.com"),
        old_login.as_deref(),
    )?
    else {
        return Ok(None);
    };
    if old_login.as_deref().unwrap_or_default() == new_login {
        return Ok(None);
    }

    write_entry_bytes(key, set_login_line(&current, &new_login).as_bytes(), true)?;
    maybe_notify("Pass", &format!("Updated login for {}", entry.display_name));

    let Some(new_name) = renamed_for_login(&entry.display_name, old_login.as_deref(), &new_login)
    else {
        return Ok(None);
    };
    let confirm = FzfWrapper::builder()
        .confirm(format!(
            "Also rename the entry?\n\n{}\n→ {new_name}",
            entry.display_name
        ))
        .confirm_dialog()?;
    if !matches!(confirm, ConfirmResult::Yes) {
        return Ok(None);
    }
    rename_entry(entry, &new_name)
}

/// `site.com/old@mail.com` → `site.com/new@mail.com` when the last name part is
/// the old login. Without a new login the entry becomes just `site.com`.
fn renamed_for_login(name: &str, old_login: Option<&str>, new_login: &str) -> Option<String> {
    let old_part = old_login?.replace('/', "-");
    let (parent, last) = name.rsplit_once('/')?;
    if last != old_part {
        return None;
    }
    Some(if new_login.is_empty() {
        parent.to_string()
    } else {
        format!("{parent}/{}", new_login.replace('/', "-"))
    })
}

pub(super) fn generate_password_entry(name: Option<String>, length: Option<usize>) -> Result<()> {
    generate_password_entry_with_prefix(name, None, length)
}

/// Generate a password into an entry using the `[generator]` settings.
/// `length` overrides the configured length. For an existing entry only the
/// password line is replaced, so login, url and notes are kept.
pub(super) fn generate_password_entry_with_prefix(
    name: Option<String>,
    prefix: Option<&str>,
    length: Option<usize>,
) -> Result<()> {
    if length == Some(0) {
        bail!("Password length must be greater than zero");
    }

    let config = PassConfig::load();
    let mut rules = config.generator.clone();
    if let Some(length) = length {
        rules.length = length;
    }

    let entry_name = resolve_entry_name(name, prefix, "Generated pass entry")?;
    let exists = entry_exists(&entry_name)?;
    if exists {
        confirm_replace_password(&entry_name)?;
    }

    let password = generate_password(&rules)?;
    let body = if exists {
        let current = String::from_utf8(run_stdout(["show", &entry_name])?)
            .context("Existing entry is not valid UTF-8; refusing to modify it")?;
        replace_password_line(&current, &password)
    } else {
        password.clone()
    };
    write_entry_bytes(&entry_name, body.as_bytes(), true)?;

    if config.copy_after_generate {
        copy_generated_password(&password)?;
    }
    maybe_notify(
        "Pass",
        &format!(
            "Generated {}-character password for {entry_name}",
            rules.length
        ),
    );
    Ok(())
}

pub(super) fn entry_exists(key: &str) -> Result<bool> {
    Ok(ensure_password_store_dir()?
        .join(format!("{key}.gpg"))
        .exists())
}

fn confirm_replace_password(key: &str) -> Result<()> {
    let confirm = FzfWrapper::builder()
        .confirm(format!(
            "Replace the password of '{key}'?\n\nLogin, URL and other lines are kept."
        ))
        .default_no()
        .confirm_dialog()?;
    if matches!(confirm, ConfirmResult::Yes) {
        Ok(())
    } else {
        bail!("Password generation cancelled for '{key}'")
    }
}

pub(super) fn insert_otp_entry(name: Option<String>) -> Result<()> {
    insert_otp_entry_with_prefix(name, None)
}

pub(super) fn insert_otp_entry_with_prefix(
    name: Option<String>,
    prefix: Option<&str>,
) -> Result<()> {
    let raw_name = resolve_entry_name(name, prefix, "New OTP entry")?;
    let entry_name = normalize_otp_name(&raw_name);
    maybe_confirm_overwrite(&entry_name)?;

    let otp_uri =
        prompt_otp_uri("New OTP URI")?.ok_or_else(|| anyhow!("OTP creation cancelled"))?;

    store_otp_entry(&raw_name, &entry_name, &otp_uri)
}

pub(super) fn insert_otp_entry_from_clipboard_with_prefix(
    prefix: Option<&str>,
    otp_uri: &str,
) -> Result<()> {
    let suggestion = suggested_otp_entry_name(otp_uri);
    let raw_name = resolve_entry_name_with_suggestion(
        None,
        prefix,
        "New OTP entry from clipboard",
        suggestion.as_deref(),
    )?;
    let entry_name = normalize_otp_name(&raw_name);
    maybe_confirm_overwrite(&entry_name)?;

    store_otp_entry(&raw_name, &entry_name, otp_uri)
}

fn store_otp_entry(raw_name: &str, entry_name: &str, otp_uri: &str) -> Result<()> {
    super::totp::validate_otp_uri(otp_uri)?;
    // `pass otp insert` reads the URI from stdin; it does not accept it as an
    // argument (extra positional arguments are ignored, leaving the URI empty).
    run_status_with_input(["otp", "insert", "-f", entry_name], otp_uri)?;

    maybe_notify("Pass", &format!("Stored OTP entry for {raw_name}"));
    Ok(())
}

pub(super) fn insert_file_entry_with_prefix(prefix: Option<&str>) -> Result<()> {
    let path = match FilePickerBuilder::new()
        .scope(FilePickerScope::Files)
        .hint("Select a file to store in the password store")
        .pick_one()?
    {
        DialogOutcome::Submitted(path) => path,
        DialogOutcome::Cancelled => return Ok(()),
    };

    let suggestion = suggested_file_entry_name(&path);
    let entry_name =
        resolve_entry_name_with_suggestion(None, prefix, "New file entry", Some(&suggestion))?;
    let entry_name = normalize_file_entry_name(&entry_name);

    let data = fs::read(&path).with_context(|| format!("Failed to read {}", path.display()))?;
    insert_file(&entry_name, &data)?;
    maybe_notify(
        "Pass",
        &format!("Stored file {} as {}", path.display(), entry_name),
    );
    Ok(())
}

pub(super) fn run_primary_action(entry: &PassEntry) -> Result<()> {
    match entry.kind {
        EntryKind::File => export_entry(entry, None),
        EntryKind::Password => copy_password_entry(entry),
        EntryKind::Otp => copy_otp_entry(entry),
    }
}

pub(super) fn copy_password_entry(entry: &PassEntry) -> Result<()> {
    if !entry.has_secret() {
        bail!("Entry '{}' has no password data", entry.display_name);
    }
    let key = entry.primary_key();
    let output = run_stdout(["show", key])?;

    if should_export_output(entry, &output) && confirm_export_instead(&entry.display_name)? {
        let destination = prompt_export_destination(&entry.display_name, None)?;
        write_export_file(&destination, &output)?;
        maybe_notify(
            "Pass",
            &format!(
                "Exported '{}' to {}",
                entry.display_name,
                destination.display()
            ),
        );
        return Ok(());
    }

    ensure_clipboard_dependencies()?;
    let secret = first_secret_line(&output).ok_or_else(|| {
        anyhow!(
            "Entry '{}' does not contain a password line",
            entry.display_name
        )
    })?;

    copy_secret_to_clipboard(secret.as_bytes())?;
    maybe_notify(
        "Pass",
        &format!("Copied password for {}", entry.display_name),
    );
    Ok(())
}

pub(super) fn copy_otp_entry(entry: &PassEntry) -> Result<()> {
    let otp_key = entry.otp_key()?;
    let code = generate_otp_code(entry, otp_key)?;

    if code.is_empty() {
        bail!("OTP output for '{}' was empty", entry.display_name);
    }

    ensure_clipboard_dependencies()?;
    copy_secret_to_clipboard(code.as_bytes())?;
    maybe_notify(
        "Pass",
        &format!("Copied OTP code for {}", entry.display_name),
    );
    Ok(())
}

/// Generate an OTP code for the entry.
///
/// TOTP entries are generated locally so URIs that `pass otp` cannot parse
/// (for example labels containing unescaped spaces) still work. HOTP entries
/// and entries without an `otpauth://` line are delegated to `pass otp`.
/// Current OTP code for an OTP entry (used by autotype).
pub(super) fn current_otp_code(entry: &PassEntry) -> Result<String> {
    generate_otp_code(entry, entry.otp_key()?)
}

fn generate_otp_code(entry: &PassEntry, otp_key: &str) -> Result<String> {
    let raw = run_stdout(["show", otp_key])?;

    if let Some(uri) = find_otp_uri_line(&raw)
        && uri.starts_with("otpauth://totp/")
    {
        let auth = super::totp::OtpAuth::parse(uri).with_context(|| {
            format!(
                "OTP entry '{}' contains an invalid TOTP URI",
                entry.display_name
            )
        })?;
        return auth
            .generate()
            .with_context(|| format!("Failed to generate OTP code for '{}'", entry.display_name));
    }

    ensure_otp_dependency()?;
    let output = run_stdout(otp_command_args(otp_key))?;
    Ok(String::from_utf8(output)
        .context("OTP output is not valid UTF-8")?
        .trim()
        .to_string())
}

pub(super) fn otp_command_args(key: &str) -> [&str; 2] {
    ["otp", key]
}

pub(super) fn copy_otp_flow(name: Option<String>) -> Result<()> {
    let store_dir = ensure_password_store_dir()?;
    let entries = load_entries(&store_dir)?;
    let entry = select_entry(name, &entries, true)?.ok_or_else(|| anyhow!("OTP copy cancelled"))?;
    copy_otp_entry(&entry)?;
    record_frecency(&entry.display_name)?;
    Ok(())
}

pub(super) fn export_entry_flow(name: Option<String>, path: Option<String>) -> Result<()> {
    let store_dir = ensure_password_store_dir()?;
    let entries = load_entries(&store_dir)?;
    let entry = select_entry(name, &entries, false)?.ok_or_else(|| anyhow!("Export cancelled"))?;

    export_entry(&entry, path)?;
    record_frecency(&entry.display_name)?;
    Ok(())
}

pub(super) fn export_entry(entry: &PassEntry, path: Option<String>) -> Result<()> {
    let key = entry.primary_key();
    let output = run_stdout(["show", key])?;
    let destination = prompt_export_destination(&entry.display_name, path)?;
    write_export_file(&destination, &output)?;

    maybe_notify(
        "Pass",
        &format!(
            "Exported '{}' to {}",
            entry.display_name,
            destination.display()
        ),
    );
    Ok(())
}

pub(super) fn delete_entry_flow(name: Option<String>) -> Result<()> {
    let store_dir = ensure_password_store_dir()?;
    let entries = load_entries(&store_dir)?;
    let entry = select_entry(name, &entries, false)?.ok_or_else(|| anyhow!("Delete cancelled"))?;
    delete_entry(&entry)
}

pub(super) fn delete_entry(entry: &PassEntry) -> Result<()> {
    let confirm_message = match entry.kind {
        EntryKind::Password => format!("Delete password entry '{}'?", entry.display_name),
        EntryKind::Otp => format!("Delete OTP entry '{}'?", entry.display_name),
        EntryKind::File => format!("Delete file entry '{}'?", entry.display_name),
    };

    if !matches!(
        FzfWrapper::builder()
            .confirm(&confirm_message)
            .default_no()
            .confirm_dialog()?,
        ConfirmResult::Yes
    ) {
        return Ok(());
    }

    remove_pass_entry(entry.primary_key())?;

    maybe_notify("Pass", &format!("Deleted '{}'", entry.display_name));
    Ok(())
}

pub(super) fn remove_pass_entry(key: &str) -> Result<()> {
    run_status(["rm", "-f", key])
}

pub(super) fn select_entry(
    name: Option<String>,
    entries: &[PassEntry],
    otp_required: bool,
) -> Result<Option<PassEntry>> {
    if let Some(name) = name {
        return resolve_entry_by_name(entries, &name, otp_required).map(Some);
    }

    let candidates: Vec<PassEntry> = if otp_required {
        entries
            .iter()
            .filter(|entry| entry.has_otp())
            .cloned()
            .collect()
    } else {
        entries.to_vec()
    };

    if candidates.is_empty() {
        return Ok(None);
    }

    match FzfWrapper::builder()
        .prompt(if otp_required {
            "OTP entry"
        } else {
            "Pass entry"
        })
        .header(if otp_required {
            "Select an entry with OTP support"
        } else {
            "Select a pass entry"
        })
        .items(candidates)
        .select_one()?
    {
        crate::menu_utils::DialogOutcome::Submitted(entry) => Ok(Some(entry)),
        crate::menu_utils::DialogOutcome::Cancelled => Ok(None),
    }
}

pub(super) fn resolve_entry_by_name(
    entries: &[PassEntry],
    name: &str,
    otp_required: bool,
) -> Result<PassEntry> {
    let exact = name.trim();

    entries
        .iter()
        .find(|entry| entry.display_name == exact && (!otp_required || entry.has_otp()))
        .cloned()
        .ok_or_else(|| anyhow!("No pass entry matched '{}'", exact))
}

pub(super) fn rename_entry_interactive(entry: &PassEntry) -> Result<()> {
    let new_name = prompt_text_value(
        "New entry name",
        Some("Rename pass entry"),
        false,
        Some(&entry.display_name),
        Some(&entry.display_name),
    )?
    .ok_or_else(|| anyhow!("Rename cancelled"))?;

    if let Some(target) = rename_entry(entry, &new_name)? {
        maybe_notify(
            "Pass",
            &format!("Renamed '{}' to '{}'", entry.display_name, target),
        );
    }
    Ok(())
}

pub(super) fn rename_target(entry: &PassEntry, new_name: &str) -> Result<String> {
    let new_name = sanitize_entry_name(new_name)?;
    Ok(match entry.kind {
        EntryKind::Password => new_name,
        EntryKind::Otp => normalize_otp_name(&new_name),
        EntryKind::File => normalize_file_entry_name(&new_name),
    })
}

pub(super) fn rename_entry(entry: &PassEntry, new_name: &str) -> Result<Option<String>> {
    let target = rename_target(entry, new_name)?;
    if target == entry.display_name {
        return Ok(None);
    }

    maybe_confirm_overwrite(&target)?;
    move_pass_entry(&entry.display_name, &target)?;
    Ok(Some(target))
}

pub(super) fn upsert_otp_entry_interactive(entry: &PassEntry) -> Result<()> {
    let otp_uri = prompt_otp_uri(if entry.has_otp() {
        "Edit OTP URI"
    } else {
        "Create OTP URI"
    })?
    .ok_or_else(|| anyhow!("OTP edit cancelled"))?;

    let key = if entry.has_otp() {
        entry.display_name.clone()
    } else {
        normalize_otp_name(&entry.display_name)
    };

    run_status_with_input(["otp", "insert", "-f", &key], &otp_uri)?;

    maybe_notify("Pass", &format!("Updated OTP for {}", entry.display_name));
    Ok(())
}

pub(super) fn move_pass_entry(from: &str, to: &str) -> Result<()> {
    run_status(["mv", "-f", from, to])
}

pub(super) fn open_store_lazygit(store_dir: &Path) -> Result<()> {
    if !store_dir.join(".git").exists() {
        FzfWrapper::message(
            "Run `ins pass setup` to create a Git repository for your password store and use LazyGit.",
        )?;
        return Ok(());
    }

    Command::new("lazygit")
        .current_dir(store_dir)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .with_context(|| {
            format!(
                "Failed to launch LazyGit in {} (is lazygit installed?)",
                store_dir.display()
            )
        })?;

    Ok(())
}

pub(super) fn pass_edit_editor() -> &'static str {
    "nvim --clean -n"
}

const PASS_EDIT_UNCHANGED: &str = "Password unchanged.\n";

pub(super) fn pass_edit_was_unchanged(status: std::process::ExitStatus, stderr: &str) -> bool {
    // pass also exits with 1 for decryption and other failures.
    status.code() == Some(1) && stderr.trim() == PASS_EDIT_UNCHANGED.trim_end()
}

pub(super) fn read_pass_edit_stderr(
    mut stderr: impl Read,
    mut terminal: impl Write,
) -> io::Result<Vec<u8>> {
    let mut output = Vec::new();
    let mut forwarded = 0;
    let mut buffer = [0; 4096];

    loop {
        let count = match stderr.read(&mut buffer) {
            Ok(0) => return Ok(output),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        output.extend_from_slice(&buffer[..count]);

        // Keep pass's interactive retry prompt visible even without a newline.
        if !PASS_EDIT_UNCHANGED.as_bytes().starts_with(&output) {
            let _ = terminal.write_all(&output[forwarded..]);
            forwarded = output.len();
        }
    }
}

pub(super) fn edit_password_entry(entry: &PassEntry) -> Result<()> {
    if !entry.has_secret() {
        bail!("Entry '{}' has no password data", entry.display_name);
    }
    let key = entry.primary_key();

    let mut child = Command::new("pass")
        .args(["edit", key])
        .env("EDITOR", pass_edit_editor())
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Failed to launch `pass edit` for '{key}'"))?;
    let stderr = child
        .stderr
        .take()
        .context("Failed to capture `pass edit` stderr")?;
    let output = read_pass_edit_stderr(stderr, io::stderr());
    let status = child.wait().context("Failed to wait for `pass edit`")?;
    let output = output.context("Failed to read `pass edit` diagnostics")?;
    let stderr = String::from_utf8_lossy(&output);
    let diagnostic = stderr.trim();

    if status.success() {
        maybe_notify(
            "Pass",
            &format!("Updated password for {}", entry.display_name),
        );
        return Ok(());
    }

    if pass_edit_was_unchanged(status, diagnostic) {
        return Ok(());
    }

    if diagnostic.is_empty() {
        bail!("`pass edit` failed for '{key}' with status {status}");
    }
    bail!("`pass edit` failed for '{key}': {diagnostic}");
}

pub(super) fn insert_password(key: &str, password: &str) -> Result<()> {
    insert_entry_bytes(key, password.as_bytes(), true)
}

pub(super) fn insert_file(key: &str, data: &[u8]) -> Result<()> {
    insert_entry_bytes(key, data, false)
}

fn insert_entry_bytes(key: &str, data: &[u8], append_newline: bool) -> Result<()> {
    maybe_confirm_overwrite(key)?;
    write_entry_bytes(key, data, append_newline)
}

/// Write an entry with `pass insert -m -f`, without asking about overwrites.
fn write_entry_bytes(key: &str, data: &[u8], append_newline: bool) -> Result<()> {
    write_entry_bytes_with(key, data, append_newline, false)
}

/// Insert a new entry without running the store's git hooks (such as the
/// auto-sync post-commit hook), for bulk imports that sync once at the end.
pub(super) fn insert_entry_without_hooks(key: &str, data: &[u8]) -> Result<()> {
    write_entry_bytes_with(key, data, true, true)
}

fn write_entry_bytes_with(
    key: &str,
    data: &[u8],
    append_newline: bool,
    skip_git_hooks: bool,
) -> Result<()> {
    let mut command = Command::new("pass");
    command
        .args(["insert", "-m", "-f", key])
        .stdin(Stdio::piped());
    if skip_git_hooks {
        // Git >= 2.31 reads config from the environment; an empty hooks
        // directory disables post-commit for the git commands pass runs.
        command
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "core.hooksPath")
            .env("GIT_CONFIG_VALUE_0", "/dev/null")
            // Bulk import: hide pass's per-entry "Enter contents" and git
            // output; errors still come through stderr.
            .stdout(Stdio::null());
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("Failed to start `pass insert` for '{key}'"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(data)
            .context("Failed to write entry data to `pass insert`")?;
        if append_newline {
            stdin.write_all(b"\n").ok();
        }
    }

    let status = child
        .wait()
        .with_context(|| format!("Failed to wait for `pass insert` for '{key}'"))?;

    if !status.success() {
        bail!("`pass insert` failed for '{key}'");
    }

    Ok(())
}

#[cfg(test)]
mod login_rename_tests {
    use super::renamed_for_login;

    #[test]
    fn rename_follows_the_login_only_when_the_name_ends_in_it() {
        assert_eq!(
            renamed_for_login(
                "github.com/old@mail.com",
                Some("old@mail.com"),
                "new@mail.com"
            ),
            Some("github.com/new@mail.com".into())
        );
        assert_eq!(
            renamed_for_login("github.com/old", Some("old"), ""),
            Some("github.com".into())
        );
        assert_eq!(
            renamed_for_login("github.com/work", Some("old"), "new"),
            None
        );
        assert_eq!(renamed_for_login("github.com", None, "new"), None);
        assert_eq!(renamed_for_login("nas", Some("nas"), "x"), None);
    }
}
