# TODO

`[x]` done and checked, `[~]` needs a device, `[ ]` open. Plan: `docs/plans/rust-port.md`.

## Done

- [x] Config, Modbus/framing, serial manager, runtime, health HTTP, status screen, logging.
- [x] Unit tests (ported from pytest) and end-to-end tests with simulated devices.
- [x] Python solar-monitoring Solis plugin and pymodbus 3.6.2 work through the gateway (simulated inverter).
- [x] Release `.exe` runs headless, keeps listening when the COM port is missing, answers Modbus 0x0A.
- [x] `scripts\build-release.bat` builds and packages the Windows x64 zip into `dist\` (2026-12-05).
- [x] First CI run in this repository passed: tests on Windows/Linux/macOS, all 7 platform builds (2026-12-05).
- [x] `health_allowed_hosts` for the health port, with tests (2026-12-05).
- [x] `Register-GatewayTask.ps1` firewall rule checked on Windows by JC: rule created for the config ports, another PC connects (2026-12-05).
- [x] Own repository `jcvsite/tcp-serial-modbus-gateway-rs`; crate builds and tests stand-alone (2026-12-05).

## Open

- [ ] CI: move `actions/checkout`, `upload-artifact`, `download-artifact` to versions that run on Node.js 24 (Node 20 deprecation warning).
- [ ] Status screen checked by eye in Windows Terminal, classic console, and a Linux terminal.
- [ ] Replace `screenshots/screenshot.png` (taken from the Python version, same layout) with a screenshot of the Rust build on real devices.
- [x] Solis inverter over Modbus RTU: Windows x64 release build (2026-12-05) ran overnight without errors, checked by JC (2026-12-06).
- [x] Seplos v2 BMS over the generic bridge: same overnight run, no errors, checked by JC (2026-12-06).
- [~] Raspberry Pi (arm64 and armv7) with a USB-RS485 adapter.
- [x] Windows `.exe` file properties: publisher "JCV Softwares", version, icon; checked on the release `.exe` (2026-12-06).
- [ ] Code signing for the Windows `.exe` (avoids the SmartScreen warning).
- [x] Version 3.0.0-alpha.2 prepared: changelog section, pre-release flag in release CI, JCV Softwares copyright (2026-12-06).
- [x] Pushed and tagged `v3.0.0-alpha.2`; CI passed, pre-release published on GitHub (2026-12-06).
- [ ] Add `.sha256` files to the CI release downloads (the local `build-release.bat` already makes them).
- [ ] After hardware checks: release v3.0.0 from this repository.
- [x] Python repo is Python only, committed and pushed; its README opens with "moving to the Rust version" and links here (2026-12-05).
- [x] Repository public; repo, v3.0.0-alpha.2 release, downloads and README badges checked without login (2026-12-06).
- [ ] Update solar-monitoring docs to link this repository's download.
