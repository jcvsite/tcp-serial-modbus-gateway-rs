# Changelog

All notable changes to **TCP Serial Modbus Gateway (Rust)** are documented here.
Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). Version numbers continue
from the [Python version](https://github.com/jcvsite/tcp-serial-modbus-gateway) (last: 2.0.0).

## [Unreleased]

### Changed
- **Own repository (2026-12-05):** the Rust build moved from the `rust/` folder of
  `jcvsite/tcp-serial-modbus-gateway` to `jcvsite/tcp-serial-modbus-gateway-rs`.
  Downloads are now on this repository's Releases page. `config.ini.example`,
  `LICENSE` and `scripts/Register-GatewayTask.ps1` now live here, and release
  zips include the startup script and this changelog.
- `scripts/Register-GatewayTask.ps1` registers only the Rust `.exe`. Without `-Exe` it
  looks for `tcp-serial-modbus-gateway.exe` next to the script or one folder up.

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

[Unreleased]: https://github.com/jcvsite/tcp-serial-modbus-gateway-rs/commits/main
