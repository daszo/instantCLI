# `ins pass` changelog (fork: feat/pass-url-login-generator)

Every addition made to the password manager on this branch, newest last.
Settings live in `~/.config/instant/pass.toml`.

## Feature 1: URL and login stored with the password

**What it does**
- `ins pass add` (and "Add Password" in the menu) now asks for:
  1. Website (optional), cleaned to its origin: `https://www.github.com/login?x=1` becomes `https://github.com`.
  2. Login or email (optional), pre-filled from `default_login`.
  3. Entry name, suggested as `host/login` (for example `github.com/you@mail.com`).
  4. Password.
- Entries are stored in the format that Android Password Store and browserpass read:
  ```
  <password>
  login: you@mail.com
  url: https://github.com
  ```
- New flags `ins pass add --url <URL> --login <LOGIN>` pre-fill the prompts.
- New "Copy Login" action in an entry's menu. It reads `login:`, `username:`, `user:` or `email:`.
- New settings file with `default_login = ""` (empty means no pre-fill).

**Files**
- New: `src/pass/entry_fields.rs` (`clean_url`, `suggested_entry_name`, `build_password_entry`, `find_login` plus unit tests).
- New: `src/pass/config.rs` (`PassConfig`, loaded from `pass.toml`; a broken file falls back to defaults).
- Changed: `src/pass/operations.rs` (new add flow, `NewPasswordInput`, `copy_login_entry`), `src/pass/mod.rs` (flags), `src/pass/menu/add.rs`, `src/pass/menu/entry_actions.rs`, `src/pass/types.rs` (`EditAction::CopyLogin`).

**Security review:** no findings in the change. The existing pass code was also reviewed; nothing exploitable on this system.

## Feature 2: generated passwords, generator settings, clipboard auto-clear

**What it does**
- When adding a password, you now choose **Generate password** (the default) or **Type it myself**. The preview shows the active rules, for example `24 chars: a-z A-Z 0-9 symbols (no ambiguous characters)`.
- New settings in `pass.toml`:
  ```toml
  copy_after_generate = true      # copy a newly generated password after saving
  clipboard_clear_seconds = 45    # clear copied passwords/OTP codes; 0 disables

  [generator]
  length = 24
  lowercase = true
  uppercase = true
  digits = true
  symbols = true
  symbol_set = "!@#$%^&*-_=+?"
  exclude_ambiguous = true        # leave out 0 O 1 l I |
  ```
- The generator includes at least one character of every enabled class and uses `rand::rng()`, a cryptographically secure generator seeded by the OS. It shows an error if no class is enabled or the length is too short.
- `ins pass generate`, "Generate Password" in the add menu, and "Generate Password" on an existing entry all use these rules instead of `pass generate`. `--length` overrides the configured length; the old fixed default of 20 is gone.
- **Fix:** regenerating the password of an existing entry now replaces only line 1, so `login:`, `url:`, notes and OTP lines are kept. `pass generate -f` used to replace the whole entry. You're asked to confirm first.
- **Clipboard:** after 45 seconds (configurable), a copied password or OTP code is replaced by **whatever was on the clipboard before**. The clipboard is only emptied when there was nothing to restore.
  - A detached helper (`ins pass clear-clipboard`, hidden) waits, then acts only if the clipboard still holds that secret. If you've copied something else in the meantime, it's left alone.
  - The helper receives a SHA-256 hash of the secret plus the previous clipboard text, over stdin, never on the command line. The secret itself is never sent to it.
  - Previous content is only restored on Wayland, and only if it's text and isn't itself a password (marked with `x-kde-passwordManagerHint`). This prevents an older password from being put back. Images and X11 fall back to clearing.
- **Clipboard:** on Wayland, secrets are copied with `wl-copy --sensitive`, so clipboard history managers such as cliphist don't store them. This needs wl-clipboard 2.3 or newer; older versions fall back to a normal copy. X11 (xclip) has no equivalent.
- Copy Login now copies without the clear timer, because a login isn't a secret.
- **System config (outside the repo):** created `~/.config/fcitx5/conf/clipboard.conf` with `IgnorePasswordFromPasswordManager=True`, so the fcitx5 clipboard history (Ctrl+;) never stores passwords marked sensitive. Your other history entries are untouched. To undo, delete the file and run `fcitx5-remote -r`.

**Files**
- New: `src/pass/generator.rs` (`GeneratorConfig`, `generate`, `describe` plus unit tests).
- Changed: `src/pass/config.rs` (new settings), `src/pass/clipboard.rs` (sensitive copy, clear timer, helper), `src/assist/utils.rs` (`copy_sensitive_to_clipboard`, `clear_clipboard`), `src/pass/prompts.rs` (`prompt_password_source`), `src/pass/operations.rs` (add flow, generator-based generate, `write_entry_bytes`), `src/pass/entry_fields.rs` (`replace_password_line`), `src/pass/mod.rs` (`--length` optional, hidden `clear-clipboard`), `src/pass/menu/add.rs`, `src/pass/menu/entry_actions.rs`, `src/pass/types.rs` (removed `DEFAULT_PASSWORD_LENGTH`), `src/pass/tests.rs`.

## Feature 3: hotkey that opens "add password" for the current website

**What it does**
- `ins pass add --from-window` reads the focused window's title with `hyprctl activewindow -j` and pre-fills the website field.
  - Needs a Firefox add-on that appends the URL to the title, e.g. `NA Literatuur - www.nahelp.nl/ — Mozilla Firefox` becomes `https://nahelp.nl`, and the suggested entry name is `nahelp.nl/<default_login>`.
  - URLs without a scheme (`www.…`, `host/path`) are supported.
  - Plain title text such as `Version 1.2` is not mistaken for a website.
  - If no URL is found, the add window still opens with an empty website field, and a notification explains why.
- `ins pass add --gui` opens the add flow in a new terminal window (app id `ins-pass`), so it works from a hotkey. The window title is read **before** that terminal opens. Any name, URL, login and `--otp` are forwarded, with `--` in front of the name.
- Hyprland bind (in `~/.config/hypr/hyprland.lua`; `SUPER+SHIFT+P` was taken by the display-mirror toggle):
  ```lua
  hl.bind(mainMod .. " + CTRL + P", hl.dsp.exec_cmd("~/.local/bin/ins pass add --from-window --gui"), { description = "Add password for current website" })
  ```

**Files**
- New: `src/pass/active_window.rs` (`active_window_title`, `url_from_title` plus unit tests).
- Changed: `src/pass/mod.rs` (`--from-window`, `--gui`, `url_from_focused_window`, `add_command_args`), `src/common/terminal.rs` (new `launch_subcommand_in_terminal`; `launch_menu_in_terminal` now uses it, behaviour unchanged), `src/pass/tests.rs`.
- **System setup (outside the repo):**
  - Symlinked `~/.local/bin/ins` to `target/debug/ins`.
  - Added the SUPER+CTRL+P bind to `~/.config/hypr/hyprland.lua`, temporarily with `PASSWORD_STORE_DIR=/tmp/pass-test`. The backup is at `~/.config/hypr/hyprland.lua.before-pass-hotkey`.
  - Added the window rule `float-ins-pass` to `hyprland.lua`. Windows with class `ins-pass` (the add-password hotkey and `ins pass menu --gui`) open floating, centered, at 1100x700. The backup is at `~/.config/hypr/hyprland.lua.before-pass-float`.
  - Added the SUPER+ALT+P bind to `hyprland.lua`. It opens the searchable password list (`ins pass`) in a floating kitty window (class `ins-pass`); Enter copies the password and closes the window. For now it also uses the test store. The backup is at `~/.config/hypr/hyprland.lua.before-pass-selector`.

## Docs: system setup guide

- Added the "Password manager setup (`ins pass`, this fork)" section to `README.md`. It lists everything a system needs: packages, building `ins`, the GPG key, the store and private git remote, `pass.toml`, the fcitx5 setting, the Firefox add-on, Hyprland hotkeys and window rule, and the GrapheneOS app.

## Feature 4: password selector in your app launcher (wofi)

**What it does**
- `ins pass --dmenu` lists all entries (most used first) in an external dmenu-style launcher, and copies the chosen entry's password, or the current code for OTP entries. No terminal is needed.
  - Copying uses the same sensitive marking and 45-second restore as Feature 2.
  - File entries show a notification pointing to `ins pass menu`. Errors also appear as notifications.
- New `pass.toml` setting: `dmenu_command = "wofi --dmenu -i -p Password"`. Any launcher that reads lines on stdin and prints the choice works, e.g. `rofi -dmenu -i`, `fuzzel --dmenu`, `tofi`, `bemenu`.
  - It runs via `sh -c`. Entry names travel only over stdin and stdout, never through the command line.
- **System config:** SUPER+ALT+P in `hyprland.lua` now runs `ins pass --dmenu` instead of the kitty/fzf window, still against the test store for now. The backup is at `~/.config/hypr/hyprland.lua.before-pass-dmenu`.

**Files**
- New: `src/pass/menu/dmenu.rs` (picker, launcher runner plus tests).
- Changed: `src/main.rs` (`--dmenu` flag, exclusive with `--gui`, `--list` and `--instantmenu`, plus a test), `src/pass/mod.rs`, `src/pass/menu/mod.rs`, `src/pass/config.rs` (`dmenu_command`).

## Switch to the real store

- Removed the test entry `example.com/you@example.com` from `~/.password-store` and deleted the test store `/tmp/pass-test`.
- Both hotkeys (SUPER+CTRL+P, SUPER+ALT+P) now use the real store: `PASSWORD_STORE_DIR=/tmp/pass-test` was removed from `hyprland.lua`. The backup is at `~/.config/hypr/hyprland.lua.before-real-store`.
- Private remote `daszo/password-store`: created and pushed by hand, because a local hook requires a human to push the store's default branch.

## Automatic sync

- New `resources/pass-sync/`:
  - `pass-sync` (pull with rebase, then push; silent when offline; on a conflict it aborts and sends a notification; one run at a time via `flock`)
  - `post-commit` (store git hook that runs `pass-sync` in the background after every change)
  - `pass-sync.service` and `pass-sync.timer` (systemd user units: 30 s after login, then every 10 minutes)
- **System setup:** linked `~/.local/bin/pass-sync` and `~/.password-store/.git/hooks/post-commit` to these files, copied the units to `~/.config/systemd/user/`, and enabled `pass-sync.timer`. Until the GitHub remote exists, every run exits without doing anything.
- Tested against local bare repos: changes merge in both directions; a same-entry conflict aborts the rebase and notifies; offline and missing-remote cases exit quietly.
- Documented in `README.md` (step 4b), including why an https remote with `gh` needs no login after a fresh session.

## Phone setup

- Created a private GitHub repo `daszo/password-store` (by hand) and pushed the store over https.
- Added the phone's SSH key (generated in the Password Store app, ed25519, `aps@Pixel_8_Pro`, fingerprint `SHA256:xzLgUZqJ8V3sJV0FA9uCkPA//y4JPlZcEzEb0lBoiuA`) as a **read-write deploy key** titled "GrapheneOS Pixel 8 Pro (Password Store app)". It only grants access to this repo; revoke it at https://github.com/daszo/password-store/settings/keys if the phone is lost.

## Feature 5: import passwords from Firefox

**What it does**
- `ins pass import-firefox <file.csv> [--dry-run]` imports the export from Firefox (`about:logins` → ⋯ → Export passwords).
  - Entries get the same name and format as `ins pass add`: `host/login` containing the password plus `login:` and `url:` lines.
- **Duplicates and conflicts** (nothing is ever overwritten):
  - same site + login + password (for example the http and https versions): stored once;
  - same site + login with different passwords: the most recently changed one (`timePasswordChanged`) gets the plain name, the others get `~2`, `~3`, …, and they're listed at the end for review;
  - already in the store with the same password: skipped, so running the import again is safe;
  - already in the store with a different password: stored under the next free `~N` name and listed.
- Skipped and listed: non-website URLs (`chrome://`, Android app logins), empty passwords, passwords containing line breaks, and logins that can't be used in an entry name.
- Prints entry names only, never passwords. Errors give row numbers, not row content.
- The per-entry auto-sync hook is disabled during the import (via `core.hooksPath` in git's environment config), and `pass-sync` runs once at the end. `pass insert` output is hidden during the import.
- The CSV parser is built in (quoted fields, `""` escapes, commas and line breaks inside quotes, CRLF, BOM), so there's no new dependency.

**Files**
- New: `src/pass/import.rs` (parser, duplicate grouping, name assignment, import plus 8 tests).
- Changed: `src/pass/operations.rs` (`insert_entry_without_hooks`, `entry_exists` made `pub(super)`), `src/pass/mod.rs` (`import-firefox` subcommand).
- Tested end-to-end with a fake export in a scratch store: correct names, duplicate skipped, `~2` for the older password, 0 hook runs, no password in the output.
- **Update: summary at the bottom.** The import now ends with an "Import summary" block with counts: created, already in the store, exact duplicates, **same website + login with a different password**, and skipped (per reason). It's followed by every conflict group (the newest plain name plus its `~N` entries) and the commands to check and remove them. When there are no conflicts it says so explicitly.
- **Update:** logins are compared case-insensitively (`Me@X.org` = `me@x.org` on the same site). The newest login's spelling becomes the entry name.
- **Update: non-website logins are imported too.** Logins without a normal web address (the Firefox account `chrome://FirefoxAccounts`, Android app logins, local devices like `http://nas:5000`) are no longer skipped. They're named after their address (`FirefoxAccounts/…`, `com.example.app/…`, `nas/…`), and the original address is kept as the `url:` line. The summary now lists the names of skipped entries per reason (only empty passwords or passwords with line breaks are skipped).
- **Update:** the summary lists exact duplicates by name, with the number of copies in the export (for example `github.com/me@x.org  (3 copies in export)`).

## Feature 6: autotype login + password

**Why:** logging in always needs both the login and the password. A "paste login, then paste password" clipboard trick (`wl-copy --paste-once`) doesn't work here: tested, the fcitx5 clipboard history reads the clipboard immediately, which uses up the single paste, even when the copy is marked sensitive.

**What it does**
- `ins pass --dmenu --autotype`: pick an entry in wofi, then it's **typed** into the focused window with `wtype`: login, Tab, password (only the password if there's no login; the current code for OTP entries). The clipboard isn't used.
- Text is sent to `wtype` over stdin, never as an argument, so it can't be seen in `/proc/*/cmdline`. Error messages never include the typed text.
- Per-entry override for two-step logins: an `autotype:` line, e.g. `autotype: login :enter :wait password`. Tokens: `login`/`user`/`username`, `password`/`pass`, `:tab`, `:enter`, `:space`, `:wait`/`:delay` (1 s). Unknown tokens are reported.
- `--autotype` requires `--dmenu`.
- **System config:** installed `wtype` (by the user) and added SUPER+ALT+O to `hyprland.lua` (backup at `~/.config/hypr/hyprland.lua.before-pass-autotype`). SUPER+ALT+P still copies the password.

**Files**
- New: `src/pass/autotype.rs` (`steps_for_entry`, `parse_sequence`, `type_steps` plus tests).
- Changed: `src/pass/menu/dmenu.rs` (`DmenuMode::{Copy, Autotype}`), `src/pass/operations.rs` (`current_otp_code`), `src/pass/mod.rs`, `src/pass/menu/mod.rs`, `src/main.rs` (`--autotype` flag plus a test), `README.md`.

## Docs: phone and Firefox setup

- README section 9 (GrapheneOS) now records the steps that actually worked:
  - the Network permission (without it Clone silently does nothing) and reinstalling when Settings is missing;
  - SSH key generation under Settings → Repository and the deploy key with write access (`gh repo deploy-key add`);
  - clone with "Public key" authentication, and syncing from the app;
  - GPG key export and import and its cleanup;
  - the Android autofill service, and turning off Firefox Android's password saving and autofill.
- New README section 10: turning off the desktop Firefox password manager without deleting saved logins.

## Setting: stop learning usage

- New `pass.toml` setting `remember_usage` (default `true`). With `false`:
  - the search lists (wofi copy SUPER+ALT+P, autotype SUPER+ALT+O, the terminal quick-access list, the GUI menu, instantmenu) are always sorted A to Z instead of "most used first";
  - usage is no longer recorded at all (`record_frecency` does nothing).
  The tree view was already alphabetical. The sort can still be changed by hand inside the terminal list.
- **System config:** set `remember_usage = false` in `~/.config/instant/pass.toml`, and deleted the existing usage history `~/.cache/ins/pass_frecency_store.json` (3 entry names, no secrets).
- Files: `src/pass/config.rs`, `src/pass/sort.rs` (`quick_access_for` plus a test), `src/pass/store.rs`, `README.md`.

## Edit Login in the entry editor

- New action **Edit Login** in `ins pass menu` → entry (password entries only):
  - prompts with the current login pre-filled;
  - an empty answer removes the login;
  - Esc changes nothing.
- Only the login line changes, and it keeps its field name (`login:`, `username:`, `user:` or `email:`). Without a login line, `login: …` is added right after the password. The password, URL, notes and OTP lines are untouched.
- If the entry name ends in the old login (`github.com/old@mail.com`), it asks whether to rename the entry to `github.com/new@mail.com`. Removing the login offers to rename it to `github.com`. The editor stays on the renamed entry.
- Fix: after a rename, the tree view crashed with "Invalid pass tree path" when the folder it was showing no longer existed. The change itself was already saved. The tree view now moves up to the nearest folder that still exists, and the editor hands the new name back so the tree selects the renamed entry. This also covers deleting or moving the last entry of a folder.
- Fix: the test `menus_have_context_specific_defaults` read the real `pass.toml`, so it failed with `remember_usage = false`. It now uses `quick_access_for(true)`.
- Files: `src/pass/entry_fields.rs` (`set_login_line` plus a test; shared `LOGIN_KEYS`), `src/pass/operations.rs` (`edit_login_entry`, `renamed_for_login` plus a test), `src/pass/types.rs`, `src/pass/menu/entry_actions.rs`, `src/pass/sort.rs`, `src/pass/browser.rs` (`trim_to_existing_folder`), `src/pass/menu/tree_view.rs`, `src/pass/tests.rs` (test), `README.md`.

## Fix: wofi's own pick history

- Even with `remember_usage = false`, the wofi selector still put often-used passwords on top. wofi keeps its own history in `~/.cache/wofi-dmenu`, separate from `ins`.
- `ins pass --dmenu` (SUPER+ALT+P, SUPER+ALT+O) now starts wofi with `-k /dev/null`, wofi's cacheless mode, so nothing is recorded or re-ordered. `ins` already sorts the list itself. This also applies to a custom `dmenu_command` that starts with `wofi`, unless it sets its own `-k`/`--cache-file`.
- **System change:** deleted `~/.cache/wofi-dmenu` (10 lines: 9 password entry names, 1 old name, no secrets). `~/.cache/wofi-drun` (the app launcher) was not touched.
- Files: `src/pass/menu/dmenu.rs` (`without_launcher_history` plus a test), `README.md`.
