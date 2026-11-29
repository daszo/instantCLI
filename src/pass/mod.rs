use anyhow::Result;
use clap::Subcommand;

mod active_window;
mod autotype;
pub mod browser;
mod clipboard;
mod config;
mod content;
mod dependencies;
mod entry_fields;
mod generator;
mod import;
pub mod menu;
mod names;
pub mod operations;
mod pass_cli;
mod prompts;
mod setup;
mod sort;
mod store;
pub mod totp;
pub mod types;

#[cfg(test)]
mod tests;

#[derive(Subcommand, Debug, Clone)]
pub enum PassCommands {
    /// Set up the password store and optionally initialize Git
    Setup,
    /// Interactive pass menu (browse, copy, edit passwords)
    Menu {
        /// Open the menu in a GUI terminal window
        #[arg(long = "gui")]
        gui: bool,
    },
    /// Insert a password or OTP entry
    Add {
        /// Entry name (optional, prompts if omitted)
        #[arg(add = clap_complete::engine::ArgValueCompleter::new(
            crate::completions::pass_entry_completion
        ))]
        name: Option<String>,
        /// Store an OTP URI instead of a password
        #[arg(long)]
        otp: bool,
        /// Website URL to store with the password (pre-fills the prompt)
        #[arg(long, conflicts_with = "otp")]
        url: Option<String>,
        /// Login or email to store with the password (pre-fills the prompt)
        #[arg(long, conflicts_with = "otp")]
        login: Option<String>,
        /// Pre-fill the website from the focused browser window's title
        /// (needs a URL-in-title browser add-on; Hyprland only)
        #[arg(long, conflicts_with = "otp")]
        from_window: bool,
        /// Open the add flow in a new terminal window (for hotkeys)
        #[arg(long)]
        gui: bool,
    },
    /// Generate a random password and store it in pass
    Generate {
        /// Entry name (optional, prompts if omitted)
        #[arg(add = clap_complete::engine::ArgValueCompleter::new(
            crate::completions::pass_entry_completion
        ))]
        name: Option<String>,
        /// Generated password length (defaults to `length` in pass.toml)
        #[arg(long)]
        length: Option<usize>,
    },
    /// Delete a pass entry
    Delete {
        /// Entry name (optional, prompts if omitted)
        #[arg(add = clap_complete::engine::ArgValueCompleter::new(
            crate::completions::pass_entry_completion
        ))]
        name: Option<String>,
    },
    /// Copy the OTP code for an entry
    Otp {
        /// Entry name (optional, prompts if omitted)
        #[arg(add = clap_complete::engine::ArgValueCompleter::new(
            crate::completions::pass_entry_completion
        ))]
        name: Option<String>,
    },
    /// Export a decrypted entry to a file instead of copying it
    Export {
        /// Entry name (optional, prompts if omitted)
        #[arg(add = clap_complete::engine::ArgValueCompleter::new(
            crate::completions::pass_entry_completion
        ))]
        name: Option<String>,
        /// Output path (optional, prompts if omitted)
        path: Option<String>,
    },
    /// Import logins exported from Firefox (about:logins → ⋯ → Export
    /// passwords). Never overwrites entries; prints names only.
    ImportFirefox {
        /// Path to the exported CSV file (keep it in /dev/shm and shred it after)
        file: std::path::PathBuf,
        /// Show what would be imported without writing anything
        #[arg(long)]
        dry_run: bool,
    },
    /// Internal: clear the clipboard after a delay if it still holds the
    /// secret whose SHA-256 is given on stdin
    #[command(hide = true)]
    ClearClipboard {
        /// Seconds to wait before clearing
        #[arg(long)]
        after: u64,
    },
}
use dependencies::{ensure_core_dependencies, ensure_otp_dependency};
use menu::{
    DmenuMode, interactive_pass_menu, interactive_pass_menu_dmenu,
    interactive_pass_menu_instantmenu, interactive_pass_menu_server, interactive_pass_tree_menu,
};
use operations::{
    NewPasswordInput, copy_otp_flow, delete_entry_flow, export_entry_flow, generate_password_entry,
    insert_otp_entry, insert_password_entry,
};
use store::{ensure_password_store_dir, load_entries, password_store_dir};

pub fn pass_entry_names() -> Vec<String> {
    let Ok(store_dir) = password_store_dir() else {
        return Vec::new();
    };
    let Ok(entries) = load_entries(&store_dir) else {
        return Vec::new();
    };
    entries
        .into_iter()
        .map(|entry| entry.display_name)
        .collect()
}

/// Website of the focused window, or `None` with a notification explaining
/// why the field will be empty.
fn url_from_focused_window() -> Option<String> {
    let reason = match active_window::active_window_title() {
        Ok(title) => match active_window::url_from_title(&title) {
            Some(url) => return Some(url.origin),
            None => {
                "No URL found in the window title. Is the URL-in-title add-on enabled?".to_string()
            }
        },
        Err(error) => format!("Could not read the focused window: {error:#}"),
    };
    dependencies::maybe_notify("Pass", &reason);
    None
}

/// Arguments that re-run `ins pass add` with the same options in a terminal.
fn add_command_args(
    name: Option<String>,
    otp: bool,
    url: Option<String>,
    login: Option<String>,
) -> Vec<String> {
    let mut args = vec!["add".to_string()];
    if otp {
        args.push("--otp".to_string());
    }
    if let Some(url) = url {
        args.extend(["--url".to_string(), url]);
    }
    if let Some(login) = login {
        args.extend(["--login".to_string(), login]);
    }
    if let Some(name) = name {
        // `--` keeps a name starting with `-` from being read as a flag.
        args.extend(["--".to_string(), name]);
    }
    args
}

fn auto_setup_applies(command: Option<&PassCommands>, list_only: bool, terminal: bool) -> bool {
    match command {
        None => !list_only,
        Some(PassCommands::Menu { gui }) => !gui,
        Some(PassCommands::Add { .. } | PassCommands::Generate { .. }) => terminal,
        _ => false,
    }
}

pub fn handle_pass_command(
    gui: bool,
    instantmenu: bool,
    dmenu: bool,
    autotype: bool,
    debug: bool,
    list_only: bool,
    command: Option<PassCommands>,
) -> Result<i32> {
    if auto_setup_applies(command.as_ref(), list_only, setup::interactive_terminal())
        && !setup::onboard_if_new(debug)?
    {
        return Ok(1);
    }

    match command {
        Some(PassCommands::Setup) => Ok(if setup::run_setup()? { 0 } else { 1 }),
        Some(PassCommands::Menu { gui: menu_gui }) => {
            if menu_gui {
                crate::common::terminal::launch_menu_in_terminal("pass", "Pass", &[], debug)?;
                return Ok(0);
            }
            interactive_pass_tree_menu()
        }
        Some(PassCommands::Add {
            name,
            otp,
            mut url,
            login,
            from_window,
            gui,
        }) => {
            // Read the window title first: once a terminal opens, it would be
            // the focused window instead of the browser.
            if from_window && url.is_none() {
                url = url_from_focused_window();
            }
            if gui {
                let args = add_command_args(name, otp, url, login);
                crate::common::terminal::launch_subcommand_in_terminal(
                    "pass",
                    "Add Password",
                    &args,
                    debug,
                )?;
                return Ok(0);
            }
            ensure_core_dependencies()?;
            if otp {
                ensure_otp_dependency()?;
                insert_otp_entry(name)?;
            } else {
                insert_password_entry(NewPasswordInput { name, url, login })?;
            }
            Ok(0)
        }
        Some(PassCommands::Generate { name, length }) => {
            ensure_core_dependencies()?;
            generate_password_entry(name, length)?;
            Ok(0)
        }
        Some(PassCommands::Delete { name }) => {
            ensure_core_dependencies()?;
            delete_entry_flow(name)?;
            Ok(0)
        }
        Some(PassCommands::Otp { name }) => {
            ensure_core_dependencies()?;
            copy_otp_flow(name)?;
            Ok(0)
        }
        Some(PassCommands::ImportFirefox { file, dry_run }) => {
            ensure_core_dependencies()?;
            ensure_password_store_dir()?;
            import::import_firefox(&file, dry_run)?;
            Ok(0)
        }
        Some(PassCommands::ClearClipboard { after }) => {
            clipboard::run_clear_clipboard_helper(after)?;
            Ok(0)
        }
        Some(PassCommands::Export { name, path }) => {
            ensure_core_dependencies()?;
            export_entry_flow(name, path)?;
            Ok(0)
        }
        None if dmenu => interactive_pass_menu_dmenu(if autotype {
            DmenuMode::Autotype
        } else {
            DmenuMode::Copy
        }),
        None if instantmenu => {
            let result = interactive_pass_menu_instantmenu(debug);
            if let Err(error) = &result
                && let Err(dialog_error) = crate::menu::instantmenu::InstantmenuBackend::message(
                    Some("INS Pass"),
                    &format!("{error:#}"),
                )
            {
                eprintln!("Could not display error: {dialog_error:#}");
            }
            result
        }
        None if list_only => {
            ensure_core_dependencies()?;
            let store_dir = ensure_password_store_dir()?;
            for entry in load_entries(&store_dir)? {
                println!("{}", entry.display_name);
            }
            Ok(0)
        }
        None if gui => interactive_pass_menu_server(),
        None => interactive_pass_menu(),
    }
}
