<p align="center">
  <img src="assets/logo.svg" alt="TCP Serial Modbus Gateway logo" width="128"/>
</p>

<h1 align="center">TCP Serial Modbus Gateway</h1>

<p align="center">
  Multi-port <strong>TCP ↔ serial Modbus gateway</strong> with full <strong>Modbus TCP ↔ RTU</strong> conversion
  and a terminator-framed opaque bridge (e.g. Seplos BMS).<br/>
  <strong>One program file per platform. No Python or other runtime needed.</strong>
</p>

<p align="center">
  <a href="https://opensource.org/licenses/MIT"><img src="https://img.shields.io/badge/License-MIT-yellow.svg" alt="License: MIT"></a>
  <a href="https://www.rust-lang.org/tools/install"><img src="https://img.shields.io/badge/rust-1.75+-orange.svg" alt="Rust Version"></a>
  <a href="https://github.com/jcvsite/tcp-serial-modbus-gateway-rs/actions/workflows/rust.yml"><img src="https://github.com/jcvsite/tcp-serial-modbus-gateway-rs/actions/workflows/rust.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/jcvsite/tcp-serial-modbus-gateway-rs/releases"><img src="https://img.shields.io/github/v/release/jcvsite/tcp-serial-modbus-gateway-rs?include_prereleases" alt="Release"></a>
</p>

<p align="center">
  <img src="screenshots/screenshot.png" alt="TCP Serial Modbus Gateway console status UI" width="900"/>
</p>

<p align="center"><em>Live status console — Modbus RTU and generic serial bridges with client/byte counters.</em></p>

This is the Rust version of the
[Python TCP Serial Modbus Gateway](https://github.com/jcvsite/tcp-serial-modbus-gateway).
It reads the same `config.ini` and listens on the same TCP ports, so clients such
as solar-monitoring need no change: replace the Python install with one file.

## Features

- **Modbus TCP ↔ RTU gateway** — MBAP strip/restore, CRC16, gateway exceptions `0x0A` / `0x0B`
- **Generic framed bridge** — opaque bytes with configurable terminators (default `\r`)
- **Multi-port** — one `[serial_port_N]` section per COM/tty + TCP listen port
- **Serialized RS-485 access** — many TCP clients share one half-duplex bus safely
- **24/7 resilience** — serial reconnect with backoff; USB unplug does not kill the process
- **Request-ID correlation** — late replies cannot poison the next transaction
- **Stable serial reads** — port timeouts are set once at open, never per byte (works with every USB-RS485 driver version)
- **TCP hardening** — `max_clients`, idle timeout, optional `allowed_hosts` / `health_allowed_hosts`
- **Ops** — live status screen, rotating logs, HTTP `/health` `/status` `/metrics`, config hot-reload
- **Single file** — Windows (x64, ARM64), Linux (any distribution), Raspberry Pi (32/64-bit), macOS
- **`--list-ports`** — shows the COM / tty name of every serial adapter
- **Windows** — headless mode + Scheduled Task installer script that also opens the firewall

## Download

Get the file for your system from the
[Releases](https://github.com/jcvsite/tcp-serial-modbus-gateway-rs/releases) page:

| System | File |
| --- | --- |
| Windows 10/11 (64-bit) | `...-x86_64-pc-windows-msvc.zip` |
| Windows on ARM | `...-aarch64-pc-windows-msvc.zip` |
| Linux PC (any distribution) | `...-x86_64-unknown-linux-musl.tar.gz` |
| Raspberry Pi, 64-bit OS | `...-aarch64-unknown-linux-musl.tar.gz` |
| Raspberry Pi, 32-bit OS | `...-armv7-unknown-linux-musleabihf.tar.gz` |
| Mac (Apple silicon) | `...-aarch64-apple-darwin.tar.gz` |
| Mac (Intel) | `...-x86_64-apple-darwin.tar.gz` |

Windows may show a SmartScreen warning because the file is not code-signed:
choose **More info → Run anyway**.

## Quick Start

1. Unzip into a folder, for example `C:\Gateway` or `~/gateway`.
2. Find your adapter's port name:

   ```text
   tcp-serial-modbus-gateway --list-ports
   ```

   Windows shows `COM3`, `COM4`, …; Linux `/dev/ttyUSB0`, `/dev/ttyACM0`, …
   The number often changes when the adapter is plugged into another USB socket
   or another PC.
3. Copy `config.ini.example` to `config.ini` (if there is no `config.ini`, the
   first start writes a default one next to the program) and edit it:
   1. Set `serial_port_path` (`COM3`, `/dev/ttyUSB0`, …)
   2. Match baud / parity / stop bits to the device
   3. Choose `protocol = modbus_rtu_gateway` or `generic_request_response`
   4. Set `tcp_port` (Modbus default is `502`)
4. Run it:

   ```text
   tcp-serial-modbus-gateway
   # Headless / service:
   tcp-serial-modbus-gateway --no-ui
   ```

   On Windows you can also double-click `tcp-serial-modbus-gateway.exe`.

On Linux, give your user access to serial ports once:
`sudo usermod -aG dialout $USER`, then log out and in.

Point a Modbus TCP master at `<gateway_ip>:<tcp_port>` with the correct Unit ID.

| UI key | Action |
| ------ | ------ |
| `q` | Quit |
| `r` | Reload `config.ini` |

Health (when `health_http_port = 8080`):

```text
http://127.0.0.1:8080/health
http://127.0.0.1:8080/status
http://127.0.0.1:8080/metrics      (Prometheus text with Accept: text/plain)
```

`gateway.log` (5 MB × 5 backups) is written next to `config.ini`.

## Options

```text
-c, --config <PATH>     Config file (default: GATEWAY_CONFIG, else config.ini in the
                        current folder, else next to the program)
    --no-ui             No status screen (service / headless mode)
    --health-port <N>   Override health HTTP port (0 disables it)
    --list-ports        List the serial ports on this computer and exit
-V, --version           Print the version
-h, --help              Print help
```

## Configuration

See [`config.ini.example`](config.ini.example) for all keys. Highlights:

| Key | Purpose |
| --- | --- |
| `protocol` | `modbus_rtu_gateway` or `generic_request_response` |
| `listen_host` | `0.0.0.0` = reachable from the network; `127.0.0.1` = this PC only |
| `force_unit_id` | Optional rewrite of Unit ID on the RTU wire |
| `modbus_timeout_sec` | Wait for RTU slave reply |
| `rtu_silence_ms` | Override RTU inter-byte silence |
| `serial_reconnect_sec` / `serial_reconnect_max_sec` | Reconnect backoff |
| `max_clients` / `allowed_hosts` / `client_idle_timeout_sec` | TCP limits |
| `request_terminator` / `response_terminator` | Generic framing (`\r`, `\n`, `0x0d`) |
| `health_http_port` | `0` disables HTTP; else bind health/metrics |
| `health_allowed_hosts` | Client IPs allowed on the health port (empty = all; others get `403`) |
| `config_reload_sec` | Auto-reload poll interval (`0` = off; UI `r` still works) |

## Network access

With `listen_host = 0.0.0.0` (the default), every `tcp_port` and the health port
are reachable from other devices on the network. Use `listen_host = 127.0.0.1`
for this PC only. To limit which clients may connect, list their IPs in
`allowed_hosts` (per port) and `health_allowed_hosts` (health port; others get
`403`). There is no password: keep the ports off the internet.

**Windows Firewall.** The gateway does not open the firewall itself. Run
interactively, Windows asks "Allow access?" the first time. Run as the startup
task (SYSTEM), it is never asked, so other PCs are silently blocked.
`Register-GatewayTask.ps1` therefore adds an inbound rule for the `.exe`, TCP
only, on the ports in `config.ini`, for all network types. After changing ports,
run it again with `-FirewallOnly`.

## Run at Startup

**Windows** (elevated PowerShell, from the unzipped folder; the script is in `scripts`):

```powershell
.\scripts\Register-GatewayTask.ps1 -Exe C:\Gateway\tcp-serial-modbus-gateway.exe
Start-ScheduledTask -TaskName TcpSerialModbusGateway
```

This also opens the gateway's ports in Windows Firewall (see
[Network access](#network-access)); add `-NoFirewall` to skip that.
`-FirewallOnly` updates only the firewall rule; `-Unregister` removes the task
and the rule. Linux usually has no inbound firewall on a Raspberry Pi; with
`ufw`, run `sudo ufw allow <port>/tcp` for each port.

**Linux (systemd)**, `/etc/systemd/system/tcp-serial-modbus-gateway.service`:

```ini
[Unit]
Description=TCP Serial Modbus Gateway
After=network-online.target

[Service]
WorkingDirectory=/opt/gateway
ExecStart=/opt/gateway/tcp-serial-modbus-gateway --no-ui -c /opt/gateway/config.ini
Restart=always
RestartSec=5
SupplementaryGroups=dialout

[Install]
WantedBy=multi-user.target
```

Then `sudo systemctl enable --now tcp-serial-modbus-gateway`.

## Differences from the Python Version

- Serial reads never change the port timeouts (see [CHANGELOG](CHANGELOG.md)). This
  fixes lost replies with some USB-RS485 driver versions.
- `stopbits = 1.5` and parity `M` / `S` are not supported; such a section is
  skipped with an error in the log.
- `dsrdtr = True` (DSR/DTR flow control) is not supported; DTR is held on and a
  warning is logged.
- `/status` has no `serial_reconnect_at` (it was an internal clock value);
  `serial_reconnect_remaining` is still there.
- New: `--list-ports`, `health_allowed_hosts`, firewall rule in the startup
  script; a failed accept on a TCP port no longer stops that port.

## Build from Source

Install Rust from <https://rustup.rs>, then in the repository folder:

```text
cargo build --release      # target/release/tcp-serial-modbus-gateway(.exe)
cargo run --example simulate -- 15020 15022 60   # gateway with simulated devices
```

### Release zip on Windows

```text
scripts\build-release.bat               # fmt + clippy + tests, then build and package
scripts\build-release.bat --skip-tests  # build and package only
```

This writes `dist\tcp-serial-modbus-gateway-<version>-<target>.zip`, the same
contents as a CI release download, plus a `.sha256` file. It builds every
Windows target installed with rustup: x64 always, and ARM64 after
`rustup target add aarch64-pc-windows-msvc`. Linux and macOS downloads are built
by CI when a `v*` tag is pushed.

## Tests

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test                 # unit + end-to-end tests with simulated devices
```

## Project Layout

```text
src/main.rs                               # Entry point, options, config reload
src/config.rs  src/ini.rs                 # config.ini parsing and validation
src/modbus.rs                             # CRC / MBAP / RTU / terminator framing
src/runtime.rs                            # Per-port TCP listener, clients, request IDs
src/serial_io.rs                          # Serial open / reconnect / reads
src/bridge.rs                             # Modbus + generic request handling
src/health.rs                             # HTTP /health /status /metrics
src/ui.rs  src/status.rs                  # Status screen and counters
src/logging.rs                            # gateway.log rotation + stderr
src/sim.rs  examples/simulate.rs          # Simulated devices for tests and trials
tests/e2e.rs                              # End-to-end tests
config.ini.example                        # Template (copy to config.ini)
scripts/Register-GatewayTask.ps1          # Windows Scheduled Task + firewall helper
scripts/build-release.bat                 # Windows release zip into dist\
build.rs                                  # Windows .exe icon and file properties
assets/                                   # Logo (SVG) and icon.ico
```

## Community & Support

- **Issues**: [GitHub Issues](https://github.com/jcvsite/tcp-serial-modbus-gateway-rs/issues)
- **Contributing**: see [CONTRIBUTING.md](CONTRIBUTING.md)
- **Security**: see [SECURITY.md](SECURITY.md)
- **Changelog**: see [CHANGELOG.md](CHANGELOG.md)

This project was created and is maintained by **JCV Softwares** ([@jcvsite](https://github.com/jcvsite)).
It is a personal project provided “as is”; timely support for every issue is not guaranteed.
If you use it, a star and a link back are appreciated.

If you find it useful:

- [PayPal](https://paypal.me/jcvsite)

## License

MIT — see [LICENSE](LICENSE).

---

**GitHub**: [https://github.com/jcvsite/tcp-serial-modbus-gateway-rs](https://github.com/jcvsite/tcp-serial-modbus-gateway-rs)
