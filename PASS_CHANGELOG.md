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
