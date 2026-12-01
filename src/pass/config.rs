use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::generator::GeneratorConfig;
use crate::common::config::DocumentedConfig;
use crate::common::paths;
use crate::documented_config;

/// Default number of seconds before a copied secret is cleared.
pub(super) const DEFAULT_CLIPBOARD_CLEAR_SECONDS: u64 = 45;

/// Launcher used by `ins pass --dmenu`; reads entries on stdin, prints the choice.
pub(super) const DEFAULT_DMENU_COMMAND: &str = "wofi --dmenu -i -p Password";

/// User settings for `ins pass`, stored in `~/.config/instant/pass.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct PassConfig {
    pub default_login: String,
    pub copy_after_generate: bool,
    pub clipboard_clear_seconds: u64,
    pub dmenu_command: String,
    pub remember_usage: bool,
    pub generator: GeneratorConfig,
}

impl Default for PassConfig {
    fn default() -> Self {
        Self {
            default_login: String::new(),
            copy_after_generate: true,
            clipboard_clear_seconds: DEFAULT_CLIPBOARD_CLEAR_SECONDS,
            dmenu_command: DEFAULT_DMENU_COMMAND.to_string(),
            remember_usage: true,
            generator: GeneratorConfig::default(),
        }
    }
}

documented_config!(
    PassConfig,
    default_login,
    "Login (usually your email) pre-filled when adding a password; empty means none",
    copy_after_generate,
    "Copy a newly generated password to the clipboard after saving it",
    clipboard_clear_seconds,
    "Clear a copied password or OTP code from the clipboard after this many seconds; 0 disables",
    dmenu_command,
    "Launcher for `ins pass --dmenu` (reads entries on stdin), e.g. wofi, rofi -dmenu, fuzzel --dmenu",
    remember_usage,
    "Learn which entries you use and list them first in the search lists; false = always A to Z and record nothing",
    generator,
    "Rules for generated passwords",
    example,
    r#"
[generator]
length = 24
lowercase = true
uppercase = true
digits = true
symbols = true
symbol_set = "!@#$%^&*-_=+?"
exclude_ambiguous = true  # leave out 0 O 1 l I |
"#,
);

impl PassConfig {
    /// Load the config, creating a commented default file on first use.
    /// A broken config must not block access to passwords, so errors fall
    /// back to defaults with a warning.
    pub(super) fn load() -> Self {
        match Self::try_load() {
            Ok(config) => config,
            Err(error) => {
                eprintln!("Warning: using default pass settings: {error:#}");
                Self::default()
            }
        }
    }

    fn try_load() -> Result<Self> {
        <Self as DocumentedConfig>::load_from_path_documented(Self::config_path()?)
            .context("loading pass config")
    }

    pub(super) fn default_login(&self) -> Option<String> {
        Some(self.default_login.trim().to_string()).filter(|login| !login.is_empty())
    }

    pub(super) fn config_path() -> Result<PathBuf> {
        Ok(paths::instant_config_dir()?.join("pass.toml"))
    }
}
