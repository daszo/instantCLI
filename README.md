# InstantCLI

[![License: GPL v2](https://img.shields.io/badge/License-GPL%20v2-blue.svg)](https://www.gnu.org/licenses/old-licenses/gpl-2.0.en.html)

**A Swiss Army knife of [instantOS](https://instantos.io) utilities.**

A single utility to manage all your Linux needs (and some more).

It includes an Arch Linux installer, dotfile management, a cross-distro and
cross-WM settings TUI, a clipboard manager, a password manager based on
[pass](https://www.passwordstore.org/) and much more, all in a single small and
fast executable.


[Documentation](https://instantos.io/docs/ins.html) ·
[Releases](https://github.com/instantOS/instantCLI/releases)

## Installation

### Recommended: install script

Download and install a prebuilt binary for your system:

```sh
curl -fsSL https://raw.githubusercontent.com/instantOS/instantCLI/main/scripts/install.sh | sh
ins --help
```
[Inspect the script](scripts/install.sh) before running it.

On Arch/instantOS install live media, the script also launches the OS installer. To
install only the CLI there, pass `--cli-only` to `sh`:

```sh
curl -fsSL https://raw.githubusercontent.com/instantOS/instantCLI/main/scripts/install.sh | sh -s -- --cli-only
```

### Other installation options

**Arch Linux (AUR):**

```sh
yay -S ins
```

**Cargo:** requires a Rust toolchain and native build dependencies (see
[Development](#development)).

```sh
cargo install --git https://github.com/instantOS/instantCLI --locked ins
```

**npm:** Linux x64 or ARM64 with Node.js 18 or newer. This installs the binary;
external tools and desktop integration files must be installed separately.

```sh
npm install -g @instantos/cli
```

See the [npm README](npm/README.md) for details.

**Manual download:** prebuilt binaries and Debian/Alpine packages are available
from [GitHub releases](https://github.com/instantOS/instantCLI/releases).

## Password manager setup (`ins pass`, this fork)

This fork extends `ins pass` with three things: website and login fields, a configurable password generator with clipboard auto-clear, and Hyprland hotkeys. Every change is listed in [PASS_CHANGELOG.md](PASS_CHANGELOG.md). The steps below take a fresh Arch + Hyprland system to the full setup.

### 1. Packages

```sh
sudo pacman -S --needed pass gnupg pinentry wl-clipboard fzf git libnotify kitty wofi wtype
# optional: OTP codes
sudo pacman -S --needed pass-otp
```

`wl-clipboard` must be 2.3 or newer for `wl-copy --sensitive`, so that clipboard history managers skip passwords.

### 2. Build `ins` and put it on your PATH

```sh
git clone -b feat/pass-url-login-generator https://github.com/daszo/instantCLI.git
cd instantCLI
cargo build --bin ins
ln -s "$PWD/target/debug/ins" ~/.local/bin/ins   # every rebuild updates it
```

### 3. GPG key (the passphrase is what unlocks your passwords)

```sh
gpg --quick-generate-key "Your Name <you@example.com>" default default never
gpg --list-secret-keys --keyid-format long        # copy the 40-character fingerprint
gpg --export-secret-keys --armor <fingerprint> > gpg-backup.asc   # store offline, then delete
```

A passphrase window (pinentry) opens during key creation. Don't start `pinentry-qt` yourself; gpg opens it when needed. If the window shows "Save in password manager", leave it unticked, or the passphrase is stored in your keyring and no longer expires.

Optional, `~/.gnupg/gpg-agent.conf`, to control how long the unlocked key stays cached:

```
default-cache-ttl 600       # forget after 10 min idle
max-cache-ttl 3600          # always forget after 1 h
no-allow-external-cache     # hide the "Save in password manager" checkbox
```

Apply it with `gpgconf --reload gpg-agent`.

### 4. Password store and private git remote

```sh
pass init <fingerprint>
pass git init
gh repo create password-store --private          # or any private git host
pass git remote add origin git@github.com:<you>/password-store.git
pass git push -u origin master
```

File contents are encrypted, but entry names (such as `github.com/you@mail.com`) are visible to whoever can read the repo, so keep it private.

To test without touching the real store, prefix commands with `PASSWORD_STORE_DIR=/tmp/pass-test` and run `pass init <fingerprint>` once in that shell.

### 4b. Automatic sync (push on every change, pull at login and every 10 minutes)

```sh
R="$PWD/resources/pass-sync"
ln -s "$R/pass-sync" ~/.local/bin/pass-sync
ln -s "$R/post-commit" ~/.password-store/.git/hooks/post-commit
cp "$R/pass-sync.service" "$R/pass-sync.timer" ~/.config/systemd/user/
systemctl --user daemon-reload && systemctl --user enable --now pass-sync.timer
```

- Every `pass`/`ins pass` change commits, and the hook then pulls and pushes in the background.
- The timer syncs 30 s after login and every 10 minutes after that, picking up changes from your phone and retrying pushes that failed while offline.
- Syncing never asks for your GPG passphrase, because it only moves encrypted files. Use an **https** remote with `gh auth login`: its token is stored in `~/.config/gh/hosts.yml` and works right after login. An SSH remote with a passphrase-protected key would need that key unlocked first.
- Offline failures are silent. If the same entry changed on two devices, the sync stops and sends a notification. Resolve it with `pass git pull --rebase`.
- Logs: `journalctl --user -u pass-sync`.

### 5. Settings: `~/.config/instant/pass.toml`

This file is created with commented defaults on first use:

```toml
default_login = "you@example.com"   # pre-fills the login prompt
copy_after_generate = true          # copy a new generated password
clipboard_clear_seconds = 45        # restore the previous clipboard after N s; 0 = off
dmenu_command = "wofi --dmenu -i -p Password"   # launcher for `ins pass --dmenu`

[generator]
length = 24
lowercase = true
uppercase = true
digits = true
symbols = true
symbol_set = "!@#$%^&*-_=+?"
exclude_ambiguous = true            # no 0 O 1 l I |
```

For two-step logins (email and password on separate pages), add an `autotype:` line to the entry with `pass edit <name>`, for example `autotype: login :enter :wait password`. Tokens: `login`, `password`, `:tab`, `:enter`, `:space`, `:wait` (1 s).

### 6. Keep passwords out of the fcitx5 clipboard history (Ctrl+;)

```sh
mkdir -p ~/.config/fcitx5/conf
printf 'IgnorePasswordFromPasswordManager=True\n' > ~/.config/fcitx5/conf/clipboard.conf
fcitx5-remote -r
```

### 7. Firefox: URL in the window title

Install an add-on that appends the URL to the window title, for example "Add URL To Window Title (Advanced)". Check that it works:

```sh
hyprctl activewindow -j | grep title   # should contain www.example.com/...
```

### 8. Hyprland hotkeys and floating window (`~/.config/hypr/hyprland.lua`)

```lua
-- Add a password for the website in the focused browser window
hl.bind(mainMod .. " + CTRL + P", hl.dsp.exec_cmd("~/.local/bin/ins pass add --from-window --gui"), { description = "Add password for current website" })
-- Search passwords in wofi (dmenu_command in pass.toml) and copy one
hl.bind(mainMod .. " + ALT + P", hl.dsp.exec_cmd("~/.local/bin/ins pass --dmenu"), { description = "Password selector (wofi, copy password)" })
-- Click the login field first: types login, Tab, password (needs wtype)
hl.bind(mainMod .. " + ALT + O", hl.dsp.exec_cmd("~/.local/bin/ins pass --dmenu --autotype"), { description = "Autotype login + Tab + password (wofi)" })

-- ins pass windows float centered
hl.window_rule({
    name = "float-ins-pass",
    match = { class = "^ins-pass$" },
    float = true,
    size = "1100 700",
    center = true,
})
```

Reload with `hyprctl reload`. While testing against a scratch store, put `PASSWORD_STORE_DIR=/tmp/pass-test ` in front of each command.

### 9. GrapheneOS / Android

1. Install **Password Store (Passkey Edition)** from F-Droid (`app.passwordstore.pando85`).
2. Import `gpg-backup.asc` in the app's PGP key manager, then delete the file from the phone.
3. Clone the private repo over SSH. The app generates an SSH key; add it as a deploy key on the repo (with write access if you want to add passwords from the phone).
4. Turn on autofill in Android settings. Entries with `login:` and `url:` lines fill automatically.

### Daily use

| Action | How |
|---|---|
| Log in on a website | click the login field, SUPER+ALT+O, pick the entry, press Enter |
| Copy a password | SUPER+ALT+P (wofi), type to search, Enter |
| Add a password for the current site | SUPER+CTRL+P in Firefox |
| Browse, edit, copy login, regenerate | `ins pass menu` |
| Sync | `pass git pull` / `pass git push` |


## Development

Use a Rust toolchain supporting edition 2024, Git, a C toolchain, pkg-config,
and OpenSSL/SQLite development libraries.

On Debian or Ubuntu:

```sh
sudo apt update
sudo apt install build-essential git pkg-config libssl-dev libsqlite3-dev
```

On Alpine/postmarketOS, also install the static SQLite library:

```sh
sudo apk add build-base git pkgconf openssl-dev sqlite-dev sqlite-static
```

Clone, build, and test:

```sh
git clone https://github.com/instantOS/instantCLI.git
cd instantCLI
cargo build --bin ins
cargo run -- --help
```

With `just` installed, `just install` installs the debug binary and desktop
integration for the current user. `just rootinstall` installs the debug binary
to `/usr/local/bin` using sudo.

Check changes and run tests:

```sh
cargo fmt --check
cargo check
cargo test
just test
```

See [AGENTS.md](AGENTS.md) for repository conventions,
[installer sources](scripts/install-src/README.md) for work on the install script,
[release maintenance](RELEASING.md),
and [npm publishing](npm/PUBLISHING.md).

## License

[GPL-2.0-only](LICENSE).
