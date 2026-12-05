//! Run the gateway against simulated devices, for trying clients without hardware.
//!
//!   cargo run --example simulate -- [modbus_port] [text_port] [seconds]
//!
//! modbus_port (default 15020): Modbus RTU slave, unit 1, register N reads as N.
//! text_port   (default 15022): text device, replies "~ACK" + request, ending with \r.

use std::thread;
use std::time::Duration;

use tcp_serial_modbus_gateway::config::{PortConfig, Protocol};
use tcp_serial_modbus_gateway::logging;
use tcp_serial_modbus_gateway::runtime::PortRuntime;
use tcp_serial_modbus_gateway::sim::{SimKind, SimOpener};
use tcp_serial_modbus_gateway::status::Shared;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let modbus_port: u16 = args.first().and_then(|a| a.parse().ok()).unwrap_or(15020);
    let text_port: u16 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(15022);
    let seconds: u64 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(60);

    logging::setup(log::LevelFilter::Info, None, false);
    let opener = SimOpener::new();
    opener.add(
        "SIM_MODBUS",
        SimKind::Modbus { unit_id: 1 },
        Duration::from_millis(40),
    );
    opener.add("SIM_TEXT", SimKind::Text, Duration::from_millis(40));
    let shared = Shared::new();

    let mut runtimes = Vec::new();
    for (port, proto, path) in [
        (modbus_port, Protocol::Modbus, "SIM_MODBUS"),
        (text_port, Protocol::Generic, "SIM_TEXT"),
    ] {
        let mut cfg = PortConfig::new("serial_port_sim", path, proto, port, path);
        cfg.inter_request_delay_ms = 0;
        let mut rt = PortRuntime::new("127.0.0.1", cfg, shared.clone(), opener.clone());
        rt.start().expect("start");
        runtimes.push(rt);
    }
    println!("READY modbus=127.0.0.1:{modbus_port} text=127.0.0.1:{text_port}");
    thread::sleep(Duration::from_secs(seconds));
    for mut rt in runtimes {
        rt.stop(Duration::from_secs(2));
    }
}
