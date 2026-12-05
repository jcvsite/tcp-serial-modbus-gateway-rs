# Security Policy

## Supported Versions

| Version | Supported |
| ------- | --------- |
| 3.x (Rust) | Yes |
| 2.x ([Python](https://github.com/jcvsite/tcp-serial-modbus-gateway)) | Fixes until 3.0.0 |

## Reporting a Vulnerability

Please **do not** open a public issue for security-sensitive reports against **TCP Serial Modbus Gateway**.

- Prefer GitHub [Security Advisories](https://github.com/jcvsite/tcp-serial-modbus-gateway-rs/security/advisories/new) if available
- Or contact the maintainer via their GitHub profile: [@jcvsite](https://github.com/jcvsite)

Include steps to reproduce, affected version, and impact.

## Hardening Notes

This TCP serial Modbus gateway often binds Modbus TCP (port 502) on a LAN. There is
no password on any port. Recommendations:

- Prefer `listen_host` on a LAN interface (not the public internet), or `127.0.0.1`
  when only this PC needs access
- Use `allowed_hosts` (per port) and `health_allowed_hosts` (health port) when
  clients are known
- Open only the gateway's ports in the firewall (`scripts/Register-GatewayTask.ps1`
  does this on Windows)
- Run headless (`--no-ui`) as a least-privilege service account when possible
