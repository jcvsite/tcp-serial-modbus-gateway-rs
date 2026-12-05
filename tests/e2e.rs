//! End-to-end: real TCP clients -> gateway runtime -> simulated serial devices.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use tcp_serial_modbus_gateway::config::{PortConfig, Protocol};
use tcp_serial_modbus_gateway::health::HealthServer;
use tcp_serial_modbus_gateway::runtime::PortRuntime;
use tcp_serial_modbus_gateway::sim::{SimHandle, SimKind, SimOpener};
use tcp_serial_modbus_gateway::status::{Counter, Shared};

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn wait_until(what: &str, timeout: Duration, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

struct Gw {
    rt: PortRuntime,
    shared: Arc<Shared>,
    port: u16,
    dev: SimHandle,
}

impl Drop for Gw {
    fn drop(&mut self) {
        self.rt.stop(Duration::from_secs(3));
    }
}

fn start(
    protocol: Protocol,
    kind: SimKind,
    tweak: impl FnOnce(&mut PortConfig),
    before: impl FnOnce(&SimHandle),
) -> Gw {
    let port = free_port();
    let mut cfg = PortConfig::new("serial_port_1", "test", protocol, port, "SIM1");
    cfg.modbus_timeout_sec = 0.5;
    cfg.serial_read_timeout_sec = 0.5;
    cfg.inter_request_delay_ms = 0;
    cfg.serial_reconnect_sec = 1.0;
    cfg.serial_reconnect_max_sec = 1.0;
    tweak(&mut cfg);
    let opener = SimOpener::new();
    let dev = opener.add("SIM1", kind, Duration::from_millis(30));
    before(&dev);
    let shared = Shared::new();
    let mut rt = PortRuntime::new("127.0.0.1", cfg, shared.clone(), opener);
    rt.start().unwrap();
    wait_until("listener", Duration::from_secs(3), || {
        shared
            .snapshot()
            .get(&port)
            .map(|p| p.tcp_listening)
            .unwrap_or(false)
    });
    Gw {
        rt,
        shared,
        port,
        dev,
    }
}

fn connect(port: u16) -> TcpStream {
    let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s
}

fn read_holding(txn: u16, unit: u8, addr: u16, count: u16) -> Vec<u8> {
    let mut f = Vec::new();
    f.extend_from_slice(&txn.to_be_bytes());
    f.extend_from_slice(&[0, 0, 0, 6, unit, 0x03]);
    f.extend_from_slice(&addr.to_be_bytes());
    f.extend_from_slice(&count.to_be_bytes());
    f
}

fn read_mbap(s: &mut TcpStream) -> Vec<u8> {
    let mut head = [0u8; 6];
    s.read_exact(&mut head).unwrap();
    let len = u16::from_be_bytes([head[4], head[5]]) as usize;
    let mut body = vec![0u8; len];
    s.read_exact(&mut body).unwrap();
    [head.to_vec(), body].concat()
}

#[test]
fn modbus_read_roundtrip() {
    let gw = start(
        Protocol::Modbus,
        SimKind::Modbus { unit_id: 1 },
        |_| {},
        |_| {},
    );
    let mut s = connect(gw.port);
    s.write_all(&read_holding(0x1234, 1, 100, 3)).unwrap();
    let r = read_mbap(&mut s);
    assert_eq!(
        r,
        vec![0x12, 0x34, 0, 0, 0, 9, 1, 3, 6, 0, 100, 0, 101, 0, 102]
    );
    // Many requests on one connection, split across TCP writes.
    for txn in 1..=20u16 {
        let req = read_holding(txn, 1, txn * 10, 2);
        s.write_all(&req[..4]).unwrap();
        s.flush().unwrap();
        thread::sleep(Duration::from_millis(2));
        s.write_all(&req[4..]).unwrap();
        let r = read_mbap(&mut s);
        assert_eq!(u16::from_be_bytes([r[0], r[1]]), txn);
        assert_eq!(u16::from_be_bytes([r[9], r[10]]), txn * 10);
    }
    let snap = gw.shared.snapshot();
    assert_eq!(snap[&gw.port].counter(Counter::Timeouts), 0);
    assert!(
        snap[&gw.port].status.contains("Modbus Serial Active"),
        "{}",
        snap[&gw.port].status
    );
}

#[test]
fn modbus_concurrent_clients_get_their_own_replies() {
    let gw = start(
        Protocol::Modbus,
        SimKind::Modbus { unit_id: 1 },
        |_| {},
        |_| {},
    );
    let port = gw.port;
    let handles: Vec<_> = (0..4u16)
        .map(|c| {
            thread::spawn(move || {
                let mut s = connect(port);
                for i in 0..10u16 {
                    let txn = c * 100 + i;
                    let addr = c * 1000 + i;
                    s.write_all(&read_holding(txn, 1, addr, 1)).unwrap();
                    let r = read_mbap(&mut s);
                    assert_eq!(u16::from_be_bytes([r[0], r[1]]), txn);
                    assert_eq!(u16::from_be_bytes([r[9], r[10]]), addr);
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(gw.dev.lock().unwrap().requests.len(), 40);
}

#[test]
fn modbus_no_reply_gives_exception_0x0b() {
    let gw = start(
        Protocol::Modbus,
        SimKind::Modbus { unit_id: 1 },
        |_| {},
        |_| {},
    );
    let mut s = connect(gw.port);
    s.write_all(&read_holding(7, 9, 0, 1)).unwrap(); // unit 9 does not answer
    assert_eq!(read_mbap(&mut s), vec![0, 7, 0, 0, 0, 3, 9, 0x83, 0x0B]);
    assert_eq!(gw.shared.snapshot()[&gw.port].counter(Counter::Timeouts), 1);
    // The next good request still works.
    s.write_all(&read_holding(8, 1, 5, 1)).unwrap();
    assert_eq!(read_mbap(&mut s), vec![0, 8, 0, 0, 0, 5, 1, 3, 2, 0, 5]);
}

#[test]
fn modbus_crc_error_gives_exception_and_counts() {
    let gw = start(
        Protocol::Modbus,
        SimKind::Modbus { unit_id: 1 },
        |_| {},
        |d| d.lock().unwrap().corrupt_crc = true,
    );
    let mut s = connect(gw.port);
    s.write_all(&read_holding(1, 1, 0, 2)).unwrap();
    assert_eq!(read_mbap(&mut s), vec![0, 1, 0, 0, 0, 3, 1, 0x83, 0x0B]);
    let snap = gw.shared.snapshot();
    assert_eq!(snap[&gw.port].counter(Counter::CrcErrors), 1);
}

#[test]
fn modbus_force_unit_id_rewrites_wire_and_restores_reply() {
    let gw = start(
        Protocol::Modbus,
        SimKind::Modbus { unit_id: 5 },
        |c| c.force_unit_id = Some(5),
        |_| {},
    );
    let mut s = connect(gw.port);
    s.write_all(&read_holding(3, 1, 42, 1)).unwrap();
    assert_eq!(read_mbap(&mut s), vec![0, 3, 0, 0, 0, 5, 1, 3, 2, 0, 42]);
    assert_eq!(gw.dev.lock().unwrap().requests[0][0], 5);
}

#[test]
fn generic_text_roundtrip_seplos_style() {
    let gw = start(Protocol::Generic, SimKind::Text, |_| {}, |_| {});
    let mut s = connect(gw.port);
    s.write_all(b"~2000460042E00200FD37\r").unwrap();
    let mut buf = vec![0u8; 64];
    let n = s.read(&mut buf).unwrap();
    let mut got = buf[..n].to_vec();
    while !got.ends_with(b"\r") {
        let n = s.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
    }
    assert_eq!(got, b"~ACK2000460042E00200FD37\r");
    // Two requests in one TCP write are answered in order.
    s.write_all(b"~A\r~B\r").unwrap();
    let mut got = Vec::new();
    while got.iter().filter(|b| **b == b'\r').count() < 2 {
        let n = s.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
    }
    assert_eq!(got, b"~ACKA\r~ACKB\r");
}

#[test]
fn generic_no_reply_keeps_connection_open() {
    let gw = start(
        Protocol::Generic,
        SimKind::Text,
        |_| {},
        |d| d.lock().unwrap().silent = true,
    );
    let mut s = connect(gw.port);
    s.write_all(b"~X\r").unwrap();
    thread::sleep(Duration::from_millis(900));
    gw.dev.lock().unwrap().silent = false;
    s.write_all(b"~Y\r").unwrap();
    let mut buf = vec![0u8; 64];
    let mut got = Vec::new();
    while !got.ends_with(b"\r") {
        let n = s.read(&mut buf).unwrap();
        assert!(n > 0, "connection closed");
        got.extend_from_slice(&buf[..n]);
    }
    assert_eq!(got, b"~ACKY\r");
    assert!(gw.shared.snapshot()[&gw.port].counter(Counter::Timeouts) >= 1);
}

#[test]
fn unplug_answers_0x0a_then_recovers_after_replug() {
    let gw = start(
        Protocol::Modbus,
        SimKind::Modbus { unit_id: 1 },
        |_| {},
        |_| {},
    );
    let mut s = connect(gw.port);
    s.write_all(&read_holding(1, 1, 1, 1)).unwrap();
    assert_eq!(read_mbap(&mut s)[7], 3);

    gw.dev.lock().unwrap().unplugged = true;
    s.write_all(&read_holding(2, 1, 1, 1)).unwrap();
    assert_eq!(read_mbap(&mut s), vec![0, 2, 0, 0, 0, 3, 1, 0x83, 0x0A]);
    let status = gw.shared.snapshot()[&gw.port].display_status();
    assert!(status.contains("Serial Down"), "{status}");

    gw.dev.lock().unwrap().unplugged = false;
    wait_until("reconnect", Duration::from_secs(5), || {
        gw.shared.is_serial_connected(gw.port)
    });
    s.write_all(&read_holding(3, 1, 9, 1)).unwrap();
    assert_eq!(read_mbap(&mut s), vec![0, 3, 0, 0, 0, 5, 1, 3, 2, 0, 9]);
    let snap = gw.shared.snapshot();
    assert!(snap[&gw.port].counter(Counter::Reconnects) >= 1);
    assert_eq!(gw.dev.lock().unwrap().opens, 2);
}

#[test]
fn port_that_fails_to_open_keeps_listening_and_retries() {
    let gw = start(
        Protocol::Modbus,
        SimKind::Modbus { unit_id: 1 },
        |_| {},
        |d| d.lock().unwrap().open_failures_left = 1,
    );
    let mut s = connect(gw.port);
    s.write_all(&read_holding(1, 1, 1, 1)).unwrap();
    assert_eq!(read_mbap(&mut s)[7], 0x83);
    wait_until("open retry", Duration::from_secs(5), || {
        gw.shared.is_serial_connected(gw.port)
    });
    s.write_all(&read_holding(2, 1, 1, 1)).unwrap();
    assert_eq!(read_mbap(&mut s)[7], 3);
}

#[test]
fn max_clients_and_allowed_hosts() {
    let gw = start(
        Protocol::Modbus,
        SimKind::Modbus { unit_id: 1 },
        |c| c.max_clients = 1,
        |_| {},
    );
    let _first = connect(gw.port);
    wait_until("first client", Duration::from_secs(2), || {
        gw.shared.client_count(gw.port) == 1
    });
    let mut second = connect(gw.port);
    let mut buf = [0u8; 1];
    // The gateway closes the extra connection.
    assert!(matches!(second.read(&mut buf), Ok(0) | Err(_)));
    assert_eq!(
        gw.shared.snapshot()[&gw.port].counter(Counter::ClientsRejected),
        1
    );

    let gw2 = start(
        Protocol::Modbus,
        SimKind::Modbus { unit_id: 1 },
        |c| {
            c.allowed_hosts.insert("10.9.9.9".into());
        },
        |_| {},
    );
    let mut s = connect(gw2.port);
    assert!(matches!(s.read(&mut buf), Ok(0) | Err(_)));
}

#[test]
fn health_http_reports_ports() {
    let gw = start(
        Protocol::Modbus,
        SimKind::Modbus { unit_id: 1 },
        |_| {},
        |_| {},
    );
    let hp = free_port();
    let mut health = HealthServer::start("127.0.0.1", hp, HashSet::new(), gw.shared.clone());
    let get = |path: &str, accept: &str| -> String {
        let mut s = connect(hp);
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: x\r\nAccept: {accept}\r\n\r\n"
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    };
    wait_until("health", Duration::from_secs(2), || {
        TcpStream::connect(("127.0.0.1", hp)).is_ok()
    });
    let h = get("/health", "*/*");
    assert!(h.starts_with("HTTP/1.1 200"), "{h}");
    assert!(h.contains("\"listening\":true"));
    let st = get("/status", "application/json");
    assert!(st.contains(&format!("\"{}\"", gw.port)));
    let m = get("/metrics", "text/plain");
    assert!(m.contains("gateway_serial_up"));
    health.stop();
}

/// health_allowed_hosts: a client not on the list gets 403 and no status data.
#[test]
fn health_http_allowed_hosts() {
    let shared = Shared::new();
    shared.init_port(502, "Solis", "modbus_rtu_gateway", "COM3");
    let get_status = |hp: u16| -> String {
        wait_until("health", Duration::from_secs(2), || {
            TcpStream::connect(("127.0.0.1", hp)).is_ok()
        });
        let mut s = connect(hp);
        write!(s, "GET /status HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    };

    let hp = free_port();
    let others: HashSet<String> = ["10.9.9.9".to_string()].into();
    let mut health = HealthServer::start("127.0.0.1", hp, others, shared.clone());
    let r = get_status(hp);
    assert!(r.starts_with("HTTP/1.1 403"), "{r}");
    assert!(!r.contains("Solis"), "{r}");
    health.stop();

    let hp = free_port();
    let local: HashSet<String> = ["10.9.9.9".to_string(), "127.0.0.1".to_string()].into();
    let mut health = HealthServer::start("127.0.0.1", hp, local, shared.clone());
    let r = get_status(hp);
    assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    assert!(r.contains("Solis"), "{r}");
    health.stop();
}

#[test]
fn stop_is_prompt_with_connected_client() {
    let mut gw = start(
        Protocol::Modbus,
        SimKind::Modbus { unit_id: 1 },
        |_| {},
        |_| {},
    );
    let _c = connect(gw.port);
    wait_until("client", Duration::from_secs(2), || {
        gw.shared.client_count(gw.port) == 1
    });
    let t = Instant::now();
    gw.rt.stop(Duration::from_secs(3));
    assert!(
        t.elapsed() < Duration::from_secs(3),
        "stop took {:?}",
        t.elapsed()
    );
    assert!(TcpStream::connect(("127.0.0.1", gw.port)).is_err());
}
