//! Password generator driven by the `[generator]` section of `pass.toml`.

use anyhow::{Result, bail};
use rand::RngExt;
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};

const LOWERCASE: &str = "abcdefghijklmnopqrstuvwxyz";
const UPPERCASE: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &str = "0123456789";
const AMBIGUOUS: &str = "0O1lI|";

/// Rules for generated passwords.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct GeneratorConfig {
    pub length: usize,
    pub lowercase: bool,
    pub uppercase: bool,
    pub digits: bool,
    pub symbols: bool,
    pub symbol_set: String,
    pub exclude_ambiguous: bool,
}

impl Default for GeneratorConfig {
    fn default() -> Self {
        Self {
            length: 24,
            lowercase: true,
            uppercase: true,
            digits: true,
            symbols: true,
            symbol_set: "!@#$%^&*-_=+?".to_string(),
            exclude_ambiguous: true,
        }
    }
}

impl GeneratorConfig {
    /// Character classes that are enabled, after removing ambiguous characters.
    fn classes(&self) -> Vec<Vec<char>> {
        let enabled = [
            (self.lowercase, LOWERCASE),
            (self.uppercase, UPPERCASE),
            (self.digits, DIGITS),
            (self.symbols, self.symbol_set.as_str()),
        ];

        enabled
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, chars)| {
                let mut class: Vec<char> = chars
                    .chars()
                    .filter(|c| !c.is_whitespace() && !c.is_control())
                    .filter(|c| !self.exclude_ambiguous || !AMBIGUOUS.contains(*c))
                    .collect();
                class.sort_unstable();
                class.dedup();
                class
            })
            .filter(|class| !class.is_empty())
            .collect()
    }

    /// Human-readable summary, e.g. `24 chars: a-z A-Z 0-9 symbols`.
    pub(super) fn describe(&self) -> String {
        let mut parts = Vec::new();
        if self.lowercase {
            parts.push("a-z");
        }
        if self.uppercase {
            parts.push("A-Z");
        }
        if self.digits {
            parts.push("0-9");
        }
        if self.symbols && !self.symbol_set.trim().is_empty() {
            parts.push("symbols");
        }
        let mut text = format!("{} chars: {}", self.length, parts.join(" "));
        if self.exclude_ambiguous {
            text.push_str(" (no ambiguous characters)");
        }
        text
    }
}

/// Generate a password with at least one character from every enabled class.
///
/// Uses `rand::rng()`, a cryptographically secure generator seeded from the OS.
pub(super) fn generate(config: &GeneratorConfig) -> Result<String> {
    let classes = config.classes();
    if classes.is_empty() {
        bail!(
            "Password generator has no character classes enabled (check [generator] in pass.toml)"
        );
    }
    if config.length < classes.len() {
        bail!(
            "Password length {} is shorter than the {} enabled character classes",
            config.length,
            classes.len()
        );
    }

    let mut rng = rand::rng();
    let all: Vec<char> = classes.iter().flatten().copied().collect();

    let mut password: Vec<char> = classes
        .iter()
        .map(|class| class[rng.random_range(0..class.len())])
        .collect();
    while password.len() < config.length {
        password.push(all[rng.random_range(0..all.len())]);
    }
    password.shuffle(&mut rng);

    Ok(password.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> GeneratorConfig {
        GeneratorConfig::default()
    }

    #[test]
    fn default_password_has_configured_length_and_every_class() {
        for _ in 0..50 {
            let password = generate(&config()).unwrap();
            assert_eq!(password.chars().count(), 24);
            assert!(password.chars().any(|c| c.is_ascii_lowercase()));
            assert!(password.chars().any(|c| c.is_ascii_uppercase()));
            assert!(password.chars().any(|c| c.is_ascii_digit()));
            assert!(password.chars().any(|c| config().symbol_set.contains(c)));
        }
    }

    #[test]
    fn disabled_classes_never_appear() {
        let config = GeneratorConfig {
            length: 64,
            symbols: false,
            uppercase: false,
            ..config()
        };
        for _ in 0..50 {
            let password = generate(&config).unwrap();
            assert!(
                password
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            );
        }
    }

    #[test]
    fn ambiguous_characters_are_excluded() {
        let config = GeneratorConfig {
            length: 200,
            symbol_set: "|!".to_string(),
            ..config()
        };
        for _ in 0..20 {
            let password = generate(&config).unwrap();
            assert!(!password.chars().any(|c| AMBIGUOUS.contains(c)));
        }
    }

    #[test]
    fn errors_when_nothing_is_enabled_or_length_is_too_short() {
        let none = GeneratorConfig {
            lowercase: false,
            uppercase: false,
            digits: false,
            symbols: false,
            ..config()
        };
        assert!(generate(&none).is_err());

        let short = GeneratorConfig {
            length: 3,
            ..config()
        };
        assert!(generate(&short).is_err());
    }

    #[test]
    fn describe_lists_enabled_classes() {
        let config = GeneratorConfig {
            length: 12,
            symbols: false,
            exclude_ambiguous: false,
            ..config()
        };
        assert_eq!(config.describe(), "12 chars: a-z A-Z 0-9");
    }
}
