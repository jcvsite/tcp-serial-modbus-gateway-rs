# Plan: TCP Serial Modbus Gateway in Rust

Status: in progress (started 2026-11-18; own repository since 2026-12-05). Owner: JCV Softwares.

## Goal

Ship the gateway as one self-contained executable per platform. Users download
it and run it. No Python, pip, venv, curses package or compiler is needed, so a
new Python release or library update can no longer break an install.

## Why

- Fresh Windows installs failed to talk to the Solis inverter and Seplos BMS,
  while an older PC with the same code kept working. Two causes in the Python
  version: `windows-curses` had no wheel for the newest Python, so `pip install`
  failed as a whole; and the serial reader changed the port timeout per byte,
  which reprograms the port on Windows and is sensitive to the USB-RS485 driver
  version (fixed in Python in the same change as this plan).
- The gateway is small (~2,400 lines) and only depends on pyserial, so a port is
  cheap compared with the main solar-monitoring app.

## Decisions

| Decision | Choice | Why |
| --- | --- | --- |
| Repository | Own repository `jcvsite/tcp-serial-modbus-gateway-rs` (changed 2026-12-05; was a `rust/` folder in the Python repo) | Clean history and CI for the Rust build; the Python repo stays as-is for existing installs. Versions continue at 3.x so users see it as the next release. |
| Config | Same `config.ini` keys, sections and defaults | Existing installs switch by replacing the executable only. |
| Wire behaviour | Same TCP ports, framing, Modbus exception codes 0x0A/0x0B, request-ID correlation | solar-monitoring and other clients need no change. |
| Concurrency | OS threads + bounded channels (`crossbeam-channel`), not async | Blocking serial I/O maps directly to threads; client counts are small; simpler to reason about. |
| Serial | `serialport` 4.x, `default-features = false` | No libudev link on Linux (sysfs scan instead), so the Linux binary has no extra system dependency. |
| Serial reads | Timeouts set once at open; reads poll `bytes_to_read()` and read only what has arrived | Same fix as the Python version. Never reconfigure the port per byte. |
| DTR/RTS | Asserted after open (RTS left to hardware when `rtscts`) | Matches pyserial's defaults that the Python version used on working installs. |
| Console | `crossterm` table (q = quit, r = reload) | Pure Rust, works in Windows Terminal, conhost, Linux and macOS without curses. |
| Health HTTP | Small built-in HTTP/1.1 server, same paths `/health` `/status` `/metrics` | No web framework needed for three read-only endpoints. |
| Logging | `log` facade + own rotating file (5 MB x 5, `gateway.log`) and stderr | Same files and rotation as the Python version. |
| New | `--list-ports` | Users can see which COM / tty name each adapter has, the most common setup mistake. |

## Not ported (differences)

- `/status` does not include `serial_reconnect_at` (a Python monotonic clock
  value, meaningless outside the process). `serial_reconnect_remaining` stays.
- `stopbits = 1.5` is not supported by the `serialport` crate; it is rejected
  with a clear config error for that section.
- `dsrdtr = True` (DSR/DTR flow control) is not supported by the crate; a
  warning is logged and DTR is held on.

## Build and release

- Windows x64 locally (`cargo build --release`).
- CI (GitHub Actions) builds and tests: Windows x64, Linux x64 (musl, static),
  Linux arm64 and armv7 (Raspberry Pi), macOS arm64 and x64.
- Release assets: `tcp-serial-modbus-gateway-<version>-<target>.zip|tar.gz`
  with `config.ini.example` and README.

## Tests

- Unit: CRC, MBAP/RTU conversion, framing, config parsing (ported from pytest).
- Serial reads against a fake port: split replies, slow first byte, exception
  frames, no reply, generic terminator framing; the fake fails if the port is
  reconfigured during a read.
- End-to-end: real TCP client -> gateway runtime -> fake Modbus RTU slave and
  fake Seplos device, including timeouts, CRC errors and serial unplug.
- Hardware (manual, needs a device): Solis over Modbus RTU and Seplos v2 over
  the generic bridge, with solar-monitoring connected through the gateway.

## Steps

1. [x] Fix the Python serial reads (see CHANGELOG).
2. [x] Rust crate: config, Modbus/framing, serial manager, runtime, health, UI, logging.
3. [x] Port tests + end-to-end tests with simulated devices; Python Solis plugin checked through the gateway.
4. [ ] CI matrix and release packaging (written; first CI run pending in the new repository).
5. [ ] Hardware check on the new Windows PC (needs a device).
6. [ ] Release v3.0.0 from this repository after hardware checks pass on Windows
       and Linux. (The Python repository is maintained separately and does not
       package the Rust build; its README points here, see step 8.)
7. [x] Own repository (2026-12-05): `config.ini.example`, `LICENSE`, startup script and CI moved in; test path fixed.
8. [x] Python repo stays Python only (JC, 2026-12-05): its Rust README section, CI, plan and `-Exe` script option were removed.
   Its README opens with a notice that the gateway is moving to this Rust version and links here;
   the Python version gets fixes only until v3.0.0.
9. [ ] Make this repository public, so the link in the Python README works for everyone.
