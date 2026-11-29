use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::common::config::DocumentedConfig;
use crate::common::paths;
use crate::documented_config;

/// User settings for `ins pass`, stored in `~/.config/instant/pass.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct PassConfig {
    pub default_login: String,
}

documented_config!(
    PassConfig,
    default_login,
    "Login (usually your email) pre-filled when adding a password; empty means none",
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
