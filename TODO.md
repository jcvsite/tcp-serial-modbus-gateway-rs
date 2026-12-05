# TODO

`[x]` done and checked, `[~]` needs a device, `[ ]` open. Plan: `docs/plans/rust-port.md`.

## Done

- [x] Config, Modbus/framing, serial manager, runtime, health HTTP, status screen, logging.
- [x] Unit tests (ported from pytest) and end-to-end tests with simulated devices.
- [x] Python solar-monitoring Solis plugin and pymodbus 3.6.2 work through the gateway (simulated inverter).
- [x] Release `.exe` runs headless, keeps listening when the COM port is missing, answers Modbus 0x0A.
- [x] Own repository `jcvsite/tcp-serial-modbus-gateway-rs`; crate builds and tests stand-alone (2026-12-05).

## Open

- [ ] First CI run of `.github/workflows/rust.yml` in this repository (cross builds for Linux ARM, macOS).
- [ ] Status screen checked by eye in Windows Terminal, classic console, and a Linux terminal.
- [~] Solis inverter over Modbus RTU (needs the device).
- [~] Seplos v2 BMS over the generic bridge (needs the device).
- [~] Raspberry Pi (arm64 and armv7) with a USB-RS485 adapter.
- [ ] Windows `.exe` file properties: publisher "JCV Softwares", version, icon.
- [ ] Code signing for the Windows `.exe` (avoids the SmartScreen warning).
- [ ] After hardware checks: release v3.0.0 from this repository.
- [x] Python repo is Python only: Rust parts removed from its working tree (2026-12-05; JC commits there).
- [ ] Update solar-monitoring docs to link this repository's download.
