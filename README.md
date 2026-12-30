# TorTray

TorTray is a Windows system tray app for Little-t tor (the `tor.exe` daemon). It runs tor, shows its status in the tray, and writes the `torrc` for you. You can set ports, bridges, pluggable transports and exit options in one window, without editing files by hand.

TorTray is not Tor Browser. It runs the [Tor Expert Bundle](https://www.torproject.org/download/tor/).

TorTray is developed by Gabriel J. Dungan (DunganSoft Technologies) <gjdunga@gmail.com>.

## Features

- Tray icon and tooltip show tor state: grey stopped, amber starting, green connected, red failed.
- Starts and stops `tor.exe`, and reads the bootstrap progress and tor version from the control port.
- Writes the `torrc`: SOCKS port, control port, data directory, log level, `ExitNodes`, `StrictNodes`.
- Bridges: paste bridge lines with live validation, or fetch bridges from the Tor Project bridge service (Moat).
- Starts with Windows. `--minimized` starts hidden in the tray and starts tor at login.
- One instance only. A second launch shows the window of the running instance.

## Requirements

- Windows 10 or 11, x64.
- Rust stable (1.85 or later) to build from source.
- The Tor Expert Bundle. TorTray does not ship it. The script `scripts/fetch-tor.ps1` downloads a pinned bundle from `dist.torproject.org` and checks its SHA-256.

## Build from source

```powershell
cd TorTray
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/fetch-tor.ps1
cargo build --release --locked
```

`fetch-tor.ps1` puts the bundle in `vendor\`. Both `vendor\` and `target\` are ignored by git.

## Install

Run `TorTray-Setup-<version>-x64.exe` from the release page. The installer needs admin rights and installs to `C:\Program Files\TorTray`. It includes the Tor Expert Bundle, a Start Menu shortcut, and an uninstaller. Uninstall keeps your settings in `%APPDATA%\TorTray`.

You can also build the installer from source after `cargo build --release --locked`:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-installer.ps1
```

## Run

Start `target\release\TorTray.exe`. For a release build, TorTray looks for `vendor\` next to the executable. Copy `TorTray.exe` and `vendor\` into the same folder to move the app.

Add `--minimized` to start hidden in the tray and start tor at login.

Settings, `torrc`, tor data and logs live in `%APPDATA%\TorTray`:

- `config.toml`: TorTray settings
- `torrc`: generated tor config
- `data\`: tor `DataDirectory`
- `logs\tor.log`: tor log

## Tray menu

The right-click menu has: status, Start/Stop Tor, Use Bridges, Settings…, Start with Windows, Exit. Double-click the tray icon to open the window. The window's close button hides the window; tor keeps running.

## Tests and checks

```powershell
cargo fmt --all --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
```

## Contributing

Open an issue for bugs and ideas, or send a pull request. Run the checks above before you send a change.

## Security

Report vulnerabilities as described in [SECURITY.md](SECURITY.md). Do not open a public issue for a security problem.

## Release signatures

Release files (`TorTray.exe`, the installer, and `SHA256SUMS`) have detached OpenPGP signatures (`.asc`). They are signed with the TorTray signing key:

- `DunganSoft Technologies TorTray Signing <gjdunga@gmail.com>`
- Fingerprint: `DECEDFEB 5A983C98 301EE3F8 0AF29760 4006CCA7`

The key expires on 2031-12-29. It is certified by the personal key of Gabriel J. Dungan <gjdunga@gmail.com> (fingerprint `EAC0A2AE 65CC6C97 62DD6AF0 68778437 61D5C6E6`). Both public keys are in [`keys/`](keys/).

Verify a download:

```powershell
gpg --import keys\gabriel-dungan-6877843761D5C6E6.asc keys\tortray-signing-key.asc
gpg --verify TorTray.exe.asc TorTray.exe
gpg --verify TorTray-Setup-0.1.0-x64.exe.asc TorTray-Setup-0.1.0-x64.exe
```

Windows does not check OpenPGP signatures for you. SmartScreen may show "unknown publisher", because these are not Authenticode signatures.

## License

TorTray is licensed under the GNU General Public License v3.0. See [LICENSE](LICENSE).
