# Contributing to TCP Serial Modbus Gateway (Rust)

Thank you for your interest in contributing to **TCP Serial Modbus Gateway**.

## How to Contribute

### Reporting Issues
- Use [GitHub Issues](https://github.com/jcvsite/tcp-serial-modbus-gateway-rs/issues)
- Include: OS, gateway version (`tcp-serial-modbus-gateway --version`), relevant `config.ini` (**no secrets**), and `gateway.log` snippets (`log_level = DEBUG` when possible)

### Pull Requests
1. Fork the repository
2. Create a feature branch (`git checkout -b feature/your-change`)
3. Make focused commits
4. Run the checks: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`
5. Open a Pull Request against `main`

## Development Setup

Install Rust from <https://rustup.rs>, then:

```bash
git clone https://github.com/jcvsite/tcp-serial-modbus-gateway-rs.git
cd tcp-serial-modbus-gateway-rs
cp config.ini.example config.ini      # Windows: copy config.ini.example config.ini
# Edit COM/tty paths in config.ini (cargo run -- --list-ports shows them)
cargo run -- --no-ui
cargo run --example simulate -- 15020 15022 60   # gateway with simulated devices
```

## Guidelines

- Keep changes focused; run `cargo fmt` on the files you change
- Prefer crash isolation: never let one port/client tear down the process
- Add or update tests for protocol/framing changes (`src/*` unit tests, `tests/e2e.rs`)
- Keep `config.ini` keys and wire behaviour compatible with the Python version
- Do not commit `config.ini`, `*.log`, `target/`, `dist/` or local IDE files

## License

By contributing, you agree that your contributions will be licensed under the [MIT License](LICENSE).
