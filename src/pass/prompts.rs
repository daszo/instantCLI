use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};

use super::names::{
    apply_prefix_to_entry_name, entry_name_prefill, sanitize_entry_name, suggested_export_filename,
};
use super::store::ensure_password_store_dir;
use crate::menu::protocol::{FzfPreview, InputOptions};
use crate::menu_utils::{ConfirmResult, DialogOutcome, FzfSelectable, FzfWrapper};
use crate::ui::catppuccin::{colors, format_icon_colored};
use crate::ui::nerd_font::NerdFont;
use crate::ui::preview::PreviewBuilder;

pub(super) fn prompt_password_with_confirmation(prompt: &str) -> Result<String> {
    let password = match FzfWrapper::builder()
        .prompt(prompt)
        .password()
        .with_confirmation()
        .password_dialog()?
    {
        crate::menu_utils::DialogOutcome::Submitted(value) => value,
        _ => bail!("Password entry cancelled"),
    };

    if password.is_empty() {
        bail!("Password cannot be empty");
    }

    Ok(password)
}

pub(super) fn prompt_otp_uri(prompt: &str) -> Result<Option<String>> {
    let options = InputOptions::password(prompt).with_placeholder("Paste an otpauth:// URI");
    let DialogOutcome::Submitted(value) = FzfWrapper::password_builder(&options)
        .without_length_limit()
        .password_dialog()?
    else {
        return Ok(None);
    };
    let uri = value.trim();
    if uri.is_empty() {
        return Ok(None);
    }
    if !uri.starts_with("otpauth://") {
        bail!("OTP entries must start with `otpauth://`");
    }
    super::totp::validate_otp_uri(uri)?;
    Ok(Some(uri.to_owned()))
}

pub(super) fn prompt_text_value(
    prompt: &str,
    header: Option<&str>,
    allow_empty: bool,
    ghost: Option<&str>,
    initial: Option<&str>,
) -> Result<Option<String>> {
    let mut base = FzfWrapper::builder().prompt(prompt);

    if let Some(header) = header {
        base = base.header(header);
    }
    if let Some(initial) = initial {
        base = base.query(initial);
    }

    let mut builder = base.input();

    if let Some(ghost) = ghost {
        builder = builder.ghost(ghost);
    }

    match builder.input_dialog()? {
        crate::menu_utils::DialogOutcome::Submitted(value) => {
            let trimmed = value.trim().to_string();
            if trimmed.is_empty() && !allow_empty {
                Ok(None)
            } else {
                Ok(Some(trimmed))
            }
        }
        crate::menu_utils::DialogOutcome::Cancelled => Ok(None),
    }
}

pub(super) fn resolve_entry_name(
    name: Option<String>,
    prefix: Option<&str>,
    header: &str,
) -> Result<String> {
    resolve_entry_name_with_suggestion(name, prefix, header, None)
}

pub(super) fn resolve_entry_name_with_suggestion(
    name: Option<String>,
    prefix: Option<&str>,
    header: &str,
    suggestion: Option<&str>,
) -> Result<String> {
    let prefix = prefix.filter(|value| !value.is_empty());

    match name {
        Some(name) => apply_prefix_to_entry_name(&sanitize_entry_name(&name)?, prefix),
        None => {
            let initial = entry_name_prefill(prefix, suggestion);
            let ghost = prefix.unwrap_or("examples/github or email/work");
            prompt_text_value(
                "Entry name",
                Some(header),
                false,
                Some(ghost),
                initial.as_deref(),
            )?
            .ok_or_else(|| anyhow!("Entry creation cancelled"))
            .and_then(|value| sanitize_entry_name(&value))
            .and_then(|value| apply_prefix_to_entry_name(&value, prefix))
        }
    }
}

pub(super) fn confirm_export_instead(display_name: &str) -> Result<bool> {
    Ok(matches!(
        FzfWrapper::builder()
            .confirm(format!(
                "'{}' looks like a large or file-like entry.\n\nExport it to a file instead of copying it to the clipboard?",
                display_name
            ))
            .yes_text("Export")
            .no_text("Clipboard")
            .confirm_dialog()?,
        ConfirmResult::Yes
    ))
}

pub(super) fn prompt_export_destination(
    display_name: &str,
    path: Option<String>,
) -> Result<PathBuf> {
    let suggested = suggested_export_filename(display_name);

    if let Some(path) = path {
        return Ok(PathBuf::from(path));
    }

    let value = prompt_text_value(
        "Export path",
        Some("Enter the destination file path"),
        false,
        Some(&suggested),
        None,
    )?
    .ok_or_else(|| anyhow!("Export cancelled"))?;

    Ok(PathBuf::from(value))
}

pub(super) fn maybe_confirm_overwrite(key: &str) -> Result<()> {
    let store_dir = ensure_password_store_dir()?;
    let path = store_dir.join(format!("{key}.gpg"));
    if !path.exists() {
        return Ok(());
    }

    let confirm = FzfWrapper::builder()
        .confirm(format!("Entry '{key}' already exists.\n\nOverwrite it?"))
        .default_no()
        .confirm_dialog()?;
    if matches!(confirm, ConfirmResult::Yes) {
        Ok(())
    } else {
        bail!("Overwrite cancelled for '{key}'")
    }
}

/// How the password for a new entry is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PasswordSource {
    Generate,
    Type,
}

#[derive(Debug, Clone)]
struct PasswordSourceItem {
    source: PasswordSource,
    display: String,
    preview: FzfPreview,
}

impl FzfSelectable for PasswordSourceItem {
    fn fzf_display_text(&self) -> String {
        self.display.clone()
    }

    fn fzf_key(&self) -> String {
        match self.source {
            PasswordSource::Generate => "generate".to_string(),
            PasswordSource::Type => "type".to_string(),
        }
    }

    fn fzf_preview(&self) -> FzfPreview {
        self.preview.clone()
    }
}

/// Ask whether to generate the password or type it. Generate is listed first
/// so it is the default; `rules` describes the generator settings.
pub(super) fn prompt_password_source(rules: &str) -> Result<PasswordSource> {
    let items = vec![
        PasswordSourceItem {
            source: PasswordSource::Generate,
            display: format!(
                "{} Generate password",
                format_icon_colored(NerdFont::Refresh, colors::TEAL)
            ),
            preview: PreviewBuilder::new()
                .header(NerdFont::Refresh, "Generate Password")
                .text("Create a random password from your generator settings.")
                .blank()
                .field("Rules", rules)
                .bullet("Change the rules under [generator] in ~/.config/instant/pass.toml")
                .build(),
        },
        PasswordSourceItem {
            source: PasswordSource::Type,
            display: format!(
                "{} Type it myself",
                format_icon_colored(NerdFont::Key, colors::PEACH)
            ),
            preview: PreviewBuilder::new()
                .header(NerdFont::Key, "Type Password")
                .text("Enter an existing password, with confirmation.")
                .build(),
        },
    ];

    match FzfWrapper::builder()
        .header("How should the password be set?")
        .prompt("Password")
        .items(items)
        .select_one()?
    {
        DialogOutcome::Submitted(item) => Ok(item.source),
        DialogOutcome::Cancelled => bail!("Entry creation cancelled"),
    }
}
