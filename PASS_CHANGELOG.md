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
