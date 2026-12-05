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
- [x] Own repository `jcvsite/tcp-serial-modbus-gateway-rs`; crate builds and tests stand-alone (2026-12-05).

## Open

- [ ] `Register-GatewayTask.ps1` firewall rule checked in an elevated PowerShell: rule created with the config ports, another PC connects, `-Unregister` removes it.
- [ ] CI: move `actions/checkout`, `upload-artifact`, `download-artifact` to versions that run on Node.js 24 (Node 20 deprecation warning).
- [ ] Status screen checked by eye in Windows Terminal, classic console, and a Linux terminal.
- [~] Solis inverter over Modbus RTU (needs the device).
- [~] Seplos v2 BMS over the generic bridge (needs the device).
- [~] Raspberry Pi (arm64 and armv7) with a USB-RS485 adapter.
- [ ] Windows `.exe` file properties: publisher "JCV Softwares", version, icon.
- [ ] Code signing for the Windows `.exe` (avoids the SmartScreen warning).
- [ ] After hardware checks: release v3.0.0 from this repository.
- [x] Python repo is Python only: Rust parts removed from its working tree (2026-12-05; JC commits there).
- [ ] Update solar-monitoring docs to link this repository's download.
