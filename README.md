# TCP Serial Modbus Gateway (Rust build)

One program file, no Python or other runtime needed. Shares serial
(RS-232 / RS-485) devices over TCP:

- **Modbus TCP <-> Modbus RTU** (`protocol = modbus_rtu_gateway`), for example a Solis inverter.
- **Terminator-framed bridge** (`protocol = generic_request_response`), for example a Seplos BMS.

It reads the same `config.ini` as the [Python version](https://github.com/jcvsite/tcp-serial-modbus-gateway) and listens on the same
TCP ports, so clients such as solar-monitoring need no change.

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
choose **More info -> Run anyway**.

## Setup

1. Unzip into a folder, for example `C:\Gateway` or `~/gateway`.
2. Find your adapter's port name:

   ```text
   tcp-serial-modbus-gateway --list-ports
   ```

   Windows shows `COM3`, `COM4`, ...; Linux `/dev/ttyUSB0`, `/dev/ttyACM0`, ...
   The number often changes when the adapter is plugged into another USB socket
   or another PC.
3. Copy `config.ini.example` to `config.ini` and set `serial_port_path`, baud
   rate, parity and stop bits for each device. (If there is no `config.ini`,
   the first start writes a default one next to the program.)
4. Run it:

   ```text
   tcp-serial-modbus-gateway
   ```

   The status screen shows each port. Keys: `q` quit, `r` reload `config.ini`.

On Linux, give your user access to serial ports once:
`sudo usermod -aG dialout $USER`, then log out and in.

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

`gateway.log` (5 MB x 5 backups) is written next to `config.ini`.

Health and metrics, when `health_http_port = 8080`:
`http://127.0.0.1:8080/health`, `/status`, `/metrics`
(Prometheus text with `Accept: text/plain`).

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

## Run at startup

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

## Differences from the Python version

- Serial reads never change the port timeouts (see CHANGELOG). This fixes lost
  replies with some USB-RS485 driver versions.
- `stopbits = 1.5` and parity `M` / `S` are not supported; such a section is
  skipped with an error in the log.
- `dsrdtr = True` (DSR/DTR flow control) is not supported; DTR is held on and a
  warning is logged.
- `/status` has no `serial_reconnect_at` (it was an internal clock value);
  `serial_reconnect_remaining` is still there.
- New: `--list-ports`; a failed accept on a TCP port no longer stops that port.

## Build from source

Install Rust from <https://rustup.rs>, then in the repository folder:

```text
cargo build --release      # target/release/tcp-serial-modbus-gateway(.exe)
cargo test                 # unit + end-to-end tests with simulated devices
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

## License

MIT. Copyright (c) 2026 JC Villalon.
