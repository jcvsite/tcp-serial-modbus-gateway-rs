# Changelog

All notable changes to **TCP Serial Modbus Gateway (Rust)** are documented here.
Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). Version numbers continue
from the [Python version](https://github.com/jcvsite/tcp-serial-modbus-gateway) (last: 2.0.0).

## [Unreleased]

### Added
- Logo (2026-12-06): `assets/logo.svg`, with a simpler `assets/logo-small.svg` for 16-48 px.
  Shown at the top of the README.
- Windows `.exe` icon and file properties (2026-12-06): Explorer and the taskbar show the
  logo, and Properties > Details shows company "JCV Softwares", product name, version and
  copyright. Embedded by `build.rs` (`winresource`) for Windows builds only.

## [3.0.0-alpha.2] - 2026-12-06

First release from this repository. Not yet checked on the Solis / Seplos hardware;
3.0.0 follows those checks.

### Added
- `scripts\build-release.bat` (2026-12-05) builds the Windows release zips into `dist\`
  locally: same contents as the CI downloads plus a SHA-256 file. Runs fmt, clippy and
  tests first unless `--skip-tests` is given.
- `[gateway] health_allowed_hosts` (2026-12-05): client IPs allowed on the health port
  (`/health`, `/status`, `/metrics`); others get `403`. Empty = all, as before. Before,
  anyone on the network could read the status. Tests: `health_http_allowed_hosts`,
  `health_allowed_hosts_parsed`.
- README in the same layout as the Python version (2026-12-05): screenshot, badges, features,
  configuration table, project layout and support links. Added `CONTRIBUTING.md`, `SECURITY.md`
  and `.github/FUNDING.yml` for this repository.

### Changed
- **Own repository (2026-12-05):** the Rust build moved from the `rust/` folder of
  `jcvsite/tcp-serial-modbus-gateway` to `jcvsite/tcp-serial-modbus-gateway-rs`.
  Downloads are now on this repository's Releases page. `config.ini.example`,
  `LICENSE` and `scripts/Register-GatewayTask.ps1` now live here, and release
  zips include the startup script and this changelog.
- `scripts/Register-GatewayTask.ps1` registers only the Rust `.exe`. Without `-Exe` it
  looks for `tcp-serial-modbus-gateway.exe` next to the script or one folder up.
- `scripts/Register-GatewayTask.ps1` also adds an inbound Windows Firewall rule (2026-12-05)
  for the `.exe`, TCP only, on the `tcp_port` and `health_http_port` values in
  `config.ini`, for all network types. As a SYSTEM startup task the gateway never got
  Windows' "Allow access?" prompt, so other PCs were silently blocked. New switches:
  `-NoFirewall`, `-FirewallOnly`; `-Unregister` removes the rule too.
- Copyright, crate author and README credit are now **JCV Softwares** (2026-12-06).
- Release CI marks versions with a suffix (`-alpha.N`, `-rc.N`) as pre-releases on
  GitHub (2026-12-06). It still creates a draft, to be published by hand.
- A config reload now restarts the health server when `listen_host` or
  `health_allowed_hosts` changes, not only when `health_http_port` changes.

### Fixed
- The `example_config_loads` test no longer reads `config.ini.example` from outside the crate.
  After the move it failed to compile.

## [3.0.0-alpha.1] - 2026-11-18

### Added
- First Rust build: one program file per platform (Windows x64/ARM64, Linux x64,
  Raspberry Pi 32/64-bit, macOS). No Python, pip or curses package needed. Same
  `config.ini`, TCP ports and wire behaviour as the Python version 2.0.0.
- `--list-ports` shows each adapter's COM / tty name.
- CI builds and tests on Windows, Linux and macOS and attaches downloads to a draft
  release for `v*` tags (`.github/workflows/rust.yml`).

### Fixed
- Serial reads never change the port timeouts. On Windows each change reprogrammed
  the port, and some USB-RS485 driver versions then dropped or delayed reply bytes.

[Unreleased]: https://github.com/jcvsite/tcp-serial-modbus-gateway-rs/compare/v3.0.0-alpha.2...main
[3.0.0-alpha.2]: https://github.com/jcvsite/tcp-serial-modbus-gateway-rs/releases/tag/v3.0.0-alpha.2
[3.0.0-alpha.1]: https://github.com/jcvsite/tcp-serial-modbus-gateway-rs/blob/main/CHANGELOG.md#300-alpha1---2026-11-18
