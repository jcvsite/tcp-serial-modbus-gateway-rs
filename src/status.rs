//! Thread-safe per-port status, diagnostic counters and process-wide stop flags.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use serde_json::{json, Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counter {
    Reconnects = 0,
    Timeouts = 1,
    CrcErrors = 2,
    QueueFull = 3,
    OrphanedReplies = 4,
    ClientsRejected = 5,
}

impl Counter {
    pub const ALL: [Counter; 6] = [
        Counter::Reconnects,
        Counter::Timeouts,
        Counter::CrcErrors,
        Counter::QueueFull,
        Counter::OrphanedReplies,
        Counter::ClientsRejected,
    ];

    /// Key used in /status JSON and /metrics (same as the Python version).
    pub fn key(self) -> &'static str {
        match self {
            Counter::Reconnects => "reconnects",
            Counter::Timeouts => "timeouts",
            Counter::CrcErrors => "crc_errors",
            Counter::QueueFull => "queue_full",
            Counter::OrphanedReplies => "orphaned_replies",
            Counter::ClientsRejected => "clients_rejected",
        }
    }

    /// Short label for the status line.
    pub fn label(self) -> &'static str {
        match self {
            Counter::Timeouts => "t/o",
            Counter::CrcErrors => "crc",
            Counter::Reconnects => "rc",
            Counter::QueueFull => "qf",
            Counter::OrphanedReplies => "orp",
            Counter::ClientsRejected => "rej",
        }
    }
}

/// Status-line order of the counters (matches the Python version).
const SUFFIX_ORDER: [Counter; 6] = [
    Counter::Timeouts,
    Counter::CrcErrors,
    Counter::Reconnects,
    Counter::QueueFull,
    Counter::OrphanedReplies,
    Counter::ClientsRejected,
];

#[derive(Debug, Clone, Default)]
pub struct ClientDetail {
    pub rx: u64,
    pub tx: u64,
}

#[derive(Debug, Clone, Default)]
pub struct PortStatus {
    pub name: String,
    pub protocol: String,
    pub rtu_port: String,
    pub connected_clients: u32,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub status: String,
    pub serial_connection: bool,
    pub tcp_listening: bool,
    pub counters: [u64; 6],
    pub serial_reconnect_remaining: Option<u64>,
    pub serial_reconnect_at: Option<Instant>,
    pub serial_disconnect_reason: Option<String>,
    pub client_details: BTreeMap<String, ClientDetail>,
}

impl PortStatus {
    pub fn counter(&self, c: Counter) -> u64 {
        self.counters[c as usize]
    }

    pub fn counter_suffix(&self) -> String {
        let parts: Vec<String> = SUFFIX_ORDER
            .iter()
            .filter(|c| self.counter(**c) > 0)
            .map(|c| format!("{}={}", c.label(), self.counter(*c)))
            .collect();
        if parts.is_empty() {
            String::new()
        } else {
            format!(" | {}", parts.join(","))
        }
    }

    /// Status text with a live reconnect countdown while the serial port is down.
    pub fn display_status(&self) -> String {
        match self.serial_reconnect_at {
            Some(at) if !self.serial_connection => {
                let remaining = at
                    .saturating_duration_since(Instant::now())
                    .as_secs_f64()
                    .ceil() as u64;
                let prefix = if self.tcp_listening { "Listen | " } else { "" };
                let body = if remaining > 0 {
                    format!("Serial Down, reconnect in {remaining}s")
                } else {
                    "Serial Down, reconnecting...".to_string()
                };
                format!("{prefix}{body}{}", self.counter_suffix())
            }
            _ => self.status.clone(),
        }
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("name".into(), json!(self.name));
        m.insert("protocol".into(), json!(self.protocol));
        m.insert("rtu_port".into(), json!(self.rtu_port));
        m.insert("connected_clients".into(), json!(self.connected_clients));
        m.insert("bytes_sent".into(), json!(self.bytes_sent));
        m.insert("bytes_received".into(), json!(self.bytes_received));
        m.insert("status".into(), json!(self.display_status()));
        m.insert("serial_connection".into(), json!(self.serial_connection));
        m.insert("tcp_listening".into(), json!(self.tcp_listening));
        for c in Counter::ALL {
            m.insert(c.key().into(), json!(self.counter(c)));
        }
        let remaining = self
            .serial_reconnect_at
            .filter(|_| !self.serial_connection)
            .map(|at| {
                at.saturating_duration_since(Instant::now())
                    .as_secs_f64()
                    .ceil() as u64
            })
            .or(self.serial_reconnect_remaining);
        m.insert("serial_reconnect_remaining".into(), json!(remaining));
        m.insert(
            "serial_disconnect_reason".into(),
            json!(self.serial_disconnect_reason),
        );
        let details: Map<String, Value> = self
            .client_details
            .iter()
            .map(|(k, d)| {
                (
                    k.clone(),
                    json!({"status": "active", "rx": d.rx, "tx": d.tx}),
                )
            })
            .collect();
        m.insert("client_details".into(), Value::Object(details));
        Value::Object(m)
    }
}

/// State shared by all threads of one gateway process.
#[derive(Debug, Default)]
pub struct Shared {
    ports: Mutex<BTreeMap<u16, PortStatus>>,
    pub main_stop: AtomicBool,
    pub console_stop: AtomicBool,
    pub reload_requested: AtomicBool,
}

impl Shared {
    pub fn new() -> Arc<Shared> {
        Arc::new(Shared::default())
    }

    /// Lock the status table. A panic in another thread never makes it unusable.
    pub fn lock(&self) -> MutexGuard<'_, BTreeMap<u16, PortStatus>> {
        self.ports.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn stopping(&self) -> bool {
        self.main_stop.load(Ordering::SeqCst)
    }

    pub fn request_stop(&self) {
        self.console_stop.store(true, Ordering::SeqCst);
        self.main_stop.store(true, Ordering::SeqCst);
    }

    pub fn init_port(&self, tcp_port: u16, name: &str, protocol: &str, rtu_port: &str) {
        let mut ports = self.lock();
        let st = ports.entry(tcp_port).or_default();
        let counters = st.counters;
        *st = PortStatus {
            name: name.to_string(),
            protocol: protocol.to_string(),
            rtu_port: rtu_port.to_string(),
            status: "Initializing".to_string(),
            counters,
            ..PortStatus::default()
        };
    }

    pub fn clear_all(&self) {
        self.lock().clear();
    }

    pub fn bump(&self, tcp_port: u16, counter: Counter) {
        let mut ports = self.lock();
        ports.entry(tcp_port).or_default().counters[counter as usize] += 1;
    }

    pub fn add_client_bytes(&self, tcp_port: u16, client_id: &str, rx: u64, tx: u64) {
        let mut ports = self.lock();
        if let Some(st) = ports.get_mut(&tcp_port) {
            st.bytes_received += rx;
            st.bytes_sent += tx;
            if let Some(d) = st.client_details.get_mut(client_id) {
                d.rx += rx;
                d.tx += tx;
            }
        }
    }

    pub fn register_client(&self, tcp_port: u16, client_id: &str) {
        let mut ports = self.lock();
        if let Some(st) = ports.get_mut(&tcp_port) {
            st.connected_clients += 1;
            st.client_details
                .insert(client_id.to_string(), ClientDetail::default());
        }
    }

    pub fn unregister_client(&self, tcp_port: u16, client_id: &str) {
        let mut ports = self.lock();
        if let Some(st) = ports.get_mut(&tcp_port) {
            st.connected_clients = st.connected_clients.saturating_sub(1);
            st.client_details.remove(client_id);
        }
    }

    pub fn client_count(&self, tcp_port: u16) -> u32 {
        self.lock()
            .get(&tcp_port)
            .map(|s| s.connected_clients)
            .unwrap_or(0)
    }

    pub fn set_status(&self, tcp_port: u16, status: &str) {
        self.lock().entry(tcp_port).or_default().status = status.to_string();
    }

    pub fn set_listening(&self, tcp_port: u16, listening: bool, status: Option<&str>) {
        let mut ports = self.lock();
        let st = ports.entry(tcp_port).or_default();
        st.tcp_listening = listening;
        if let Some(s) = status {
            st.status = s.to_string();
        }
    }

    pub fn is_serial_connected(&self, tcp_port: u16) -> bool {
        self.lock()
            .get(&tcp_port)
            .map(|s| s.serial_connection)
            .unwrap_or(false)
    }

    pub fn publish_serial_status(
        &self,
        tcp_port: u16,
        serial_part: &str,
        connected: bool,
        remaining: Option<u64>,
        reconnect_at: Option<Instant>,
        disconnect_reason: Option<&str>,
    ) {
        let mut ports = self.lock();
        let st = ports.entry(tcp_port).or_default();
        st.serial_connection = connected;
        st.serial_reconnect_remaining = remaining;
        st.serial_reconnect_at = reconnect_at;
        st.serial_disconnect_reason = disconnect_reason.map(|s| s.to_string());
        let suffix = st.counter_suffix();
        st.status = if st.tcp_listening {
            format!("Listen | {serial_part}{suffix}")
        } else {
            format!("{serial_part}{suffix}")
        };
    }

    pub fn snapshot(&self) -> BTreeMap<u16, PortStatus> {
        self.lock().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_and_suffix() {
        let shared = Shared::new();
        shared.init_port(502, "Solis", "modbus_rtu_gateway", "COM3");
        shared.bump(502, Counter::Timeouts);
        shared.bump(502, Counter::Timeouts);
        shared.bump(502, Counter::Reconnects);
        shared.set_listening(502, true, None);
        shared.publish_serial_status(502, "Modbus Serial Active", true, None, None, None);
        let snap = shared.snapshot();
        assert_eq!(
            snap[&502].status,
            "Listen | Modbus Serial Active | t/o=2,rc=1"
        );
        assert_eq!(snap[&502].to_json()["timeouts"], 2);
    }

    #[test]
    fn clients_and_bytes() {
        let shared = Shared::new();
        shared.init_port(5022, "Seplos", "generic_request_response", "COM4");
        shared.register_client(5022, "1.2.3.4:5");
        shared.add_client_bytes(5022, "1.2.3.4:5", 10, 20);
        assert_eq!(shared.client_count(5022), 1);
        let snap = shared.snapshot();
        assert_eq!(snap[&5022].bytes_received, 10);
        assert_eq!(snap[&5022].client_details["1.2.3.4:5"].tx, 20);
        shared.unregister_client(5022, "1.2.3.4:5");
        shared.unregister_client(5022, "1.2.3.4:5");
        assert_eq!(shared.client_count(5022), 0);
    }
}
