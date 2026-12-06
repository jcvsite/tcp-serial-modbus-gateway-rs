//! TCP Serial Modbus Gateway.
//!
//! Multi-port TCP <-> serial bridge with Modbus TCP <-> RTU conversion and a
//! terminator-framed opaque bridge (for example the Seplos BMS text protocol).
//!
//! Copyright (c) 2026 JCV Softwares. MIT License.

pub mod bridge;
pub mod config;
pub mod health;
pub mod ini;
pub mod logging;
pub mod modbus;
pub mod runtime;
pub mod serial_io;
pub mod sim;
pub mod status;
pub mod ui;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
