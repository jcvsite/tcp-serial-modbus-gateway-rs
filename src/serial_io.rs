//! Serial port access: a small trait (so tests can use a fake device), the real
//! port opener, and a connection manager with never-give-up reconnect.

use std::io::{self, Read, Write};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serialport::{ClearBuffer, DataBits, FlowControl, Parity, SerialPort};

use crate::config::{PortConfig, StopBits};
use crate::status::{Counter, Shared};

/// Sleep between polls of the receive buffer while waiting for a reply.
pub const SERIAL_POLL: Duration = Duration::from_millis(1);

/// What the gateway needs from a serial port.
pub trait SerialIo: Send {
    /// Bytes already received and waiting in the driver buffer.
    fn bytes_to_read(&mut self) -> io::Result<usize>;
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize>;
    fn write_all(&mut self, data: &[u8]) -> io::Result<()>;
    /// Wait until written bytes have left the port.
    fn flush(&mut self) -> io::Result<()>;
    /// Drop stale received bytes.
    fn clear_input(&mut self) -> io::Result<()>;
}

/// Return the bytes already received, without waiting.
///
/// The port timeouts are set once when the port opens and never changed while
/// reading. On Windows, changing them reprograms the port; with some USB-RS485
/// driver versions that drops or delays reply bytes. This was the cause of
/// "works on the old PC, fails on the new one" in the Python version.
pub fn read_waiting_bytes(ser: &mut dyn SerialIo) -> io::Result<Vec<u8>> {
    let waiting = ser.bytes_to_read()?;
    if waiting == 0 {
        return Ok(Vec::new());
    }
    let mut buf = vec![0u8; waiting.min(4096)];
    match ser.read(&mut buf) {
        Ok(n) => {
            buf.truncate(n);
            Ok(buf)
        }
        Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

struct RealPort(Box<dyn SerialPort>);

impl SerialIo for RealPort {
    fn bytes_to_read(&mut self) -> io::Result<usize> {
        Ok(self.0.bytes_to_read()? as usize)
    }
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        Read::read(&mut self.0, buf)
    }
    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        Write::write_all(&mut self.0, data)
    }
    fn flush(&mut self) -> io::Result<()> {
        Write::flush(&mut self.0)
    }
    fn clear_input(&mut self) -> io::Result<()> {
        Ok(self.0.clear(ClearBuffer::Input)?)
    }
}

/// Opens serial ports. Tests replace it with fake devices.
pub trait SerialOpener: Send + Sync {
    fn open(&self, cfg: &PortConfig) -> Result<Box<dyn SerialIo>, String>;
}

pub struct SystemSerialOpener;

impl SerialOpener for SystemSerialOpener {
    fn open(&self, cfg: &PortConfig) -> Result<Box<dyn SerialIo>, String> {
        let data_bits = match cfg.bytesize {
            5 => DataBits::Five,
            6 => DataBits::Six,
            7 => DataBits::Seven,
            _ => DataBits::Eight,
        };
        let parity = match cfg.parity {
            'E' => Parity::Even,
            'O' => Parity::Odd,
            _ => Parity::None,
        };
        let stop_bits = match cfg.stopbits {
            StopBits::One => serialport::StopBits::One,
            StopBits::Two => serialport::StopBits::Two,
        };
        let flow = if cfg.rtscts {
            FlowControl::Hardware
        } else if cfg.xonxoff {
            FlowControl::Software
        } else {
            FlowControl::None
        };
        // One timeout for the port. Reads only ask for bytes that already arrived,
        // so it only limits how long a write may block.
        let timeout = Duration::from_secs_f64(cfg.serial_write_timeout_sec.max(0.05));
        let mut port = serialport::new(&cfg.serial_port_path, cfg.baudrate)
            .data_bits(data_bits)
            .parity(parity)
            .stop_bits(stop_bits)
            .flow_control(flow)
            .timeout(timeout)
            .dtr_on_open(true)
            .open()
            .map_err(|e| describe_open_error(&cfg.serial_port_path, &e))?;
        // pyserial (the Python version) asserted RTS and DTR on open. Keep that,
        // because some adapters use those lines for power or direction.
        if !cfg.rtscts {
            let _ = port.write_request_to_send(true);
        }
        Ok(Box::new(RealPort(port)))
    }
}

fn describe_open_error(path: &str, e: &serialport::Error) -> String {
    let text = e.to_string();
    let lower = text.to_lowercase();
    let hint =
        if lower.contains("access is denied") || lower.contains("busy") || lower.contains("in use")
        {
            " (another program has the port open: close it, or stop the other gateway)"
        } else if lower.contains("cannot find")
            || lower.contains("not found")
            || lower.contains("no such file")
            || lower.contains("the system cannot find")
        {
            " (port does not exist: run with --list-ports to see the ports on this PC)"
        } else if lower.contains("permission denied") {
            " (no permission: on Linux add your user to the 'dialout' group)"
        } else {
            ""
        };
    format!("could not open port '{path}': {text}{hint}")
}

/// Owns one serial connection with exponential reconnect backoff and live status.
pub struct SerialConnectionManager {
    cfg: PortConfig,
    opener: Arc<dyn SerialOpener>,
    shared: Arc<Shared>,
    active_status: &'static str,
    reconnect_min: Duration,
    reconnect_max: Duration,
    backoff: Duration,
    next_attempt_at: Instant,
    last_countdown_shown: Option<u64>,
    pub disconnect_reason: String,
    pub conn: Option<Box<dyn SerialIo>>,
    pub consecutive_failures: u32,
}

impl SerialConnectionManager {
    pub fn new(
        cfg: PortConfig,
        opener: Arc<dyn SerialOpener>,
        shared: Arc<Shared>,
        active_status: &'static str,
    ) -> Self {
        let reconnect_min = Duration::from_secs_f64(cfg.serial_reconnect_sec.max(1.0));
        let reconnect_max =
            Duration::from_secs_f64(cfg.serial_reconnect_max_sec.max(0.0)).max(reconnect_min);
        SerialConnectionManager {
            cfg,
            opener,
            shared,
            active_status,
            reconnect_min,
            reconnect_max,
            backoff: reconnect_min,
            next_attempt_at: Instant::now(),
            last_countdown_shown: None,
            disconnect_reason: "not connected".to_string(),
            conn: None,
            consecutive_failures: 0,
        }
    }

    fn tcp_port(&self) -> u16 {
        self.cfg.tcp_port
    }

    pub fn is_open(&self) -> bool {
        self.conn.is_some()
    }

    pub fn close(&mut self) {
        self.conn = None;
    }

    fn publish(&self, part: &str, connected: bool, remaining: Option<u64>) {
        self.shared.publish_serial_status(
            self.tcp_port(),
            part,
            connected,
            remaining,
            if connected {
                None
            } else {
                Some(self.next_attempt_at)
            },
            if connected {
                None
            } else {
                Some(self.disconnect_reason.as_str())
            },
        );
    }

    fn update_countdown(&mut self, force: bool) {
        if self.is_open() {
            return;
        }
        let remaining = self
            .next_attempt_at
            .saturating_duration_since(Instant::now())
            .as_secs_f64()
            .ceil() as u64;
        if !force && self.last_countdown_shown == Some(remaining) {
            return;
        }
        self.last_countdown_shown = Some(remaining);
        let part = if remaining > 0 {
            format!("Serial Down, reconnect in {remaining}s")
        } else {
            "Serial Down, reconnecting...".to_string()
        };
        self.publish(&part, false, Some(remaining));
    }

    pub fn mark_disconnected(&mut self, reason: &str) {
        let was_open = self.is_open();
        self.close();
        self.disconnect_reason = reason.to_string();
        let now = Instant::now();
        if was_open || self.next_attempt_at <= now {
            self.consecutive_failures += 1;
            if was_open {
                self.shared.bump(self.tcp_port(), Counter::Reconnects);
            }
            self.next_attempt_at = now + self.backoff;
            log::warn!(
                "SERIAL_MGR [{}]: {} {}. Reconnect in {:.0}s.",
                self.tcp_port(),
                self.cfg.serial_port_path,
                reason,
                self.backoff.as_secs_f64()
            );
            self.backoff = (self.backoff * 2).min(self.reconnect_max);
        }
        self.last_countdown_shown = None;
        self.update_countdown(true);
    }

    fn try_open_once(&mut self) -> bool {
        self.close();
        log::info!(
            "SERIAL_MGR [{}]: Opening {} @ {} (backoff={:.0}s)...",
            self.tcp_port(),
            self.cfg.serial_port_path,
            self.cfg.baudrate,
            self.backoff.as_secs_f64()
        );
        match self.opener.open(&self.cfg) {
            Ok(mut conn) => {
                let _ = conn.clear_input();
                self.conn = Some(conn);
                self.backoff = self.reconnect_min;
                self.next_attempt_at = Instant::now();
                self.last_countdown_shown = None;
                self.disconnect_reason.clear();
                self.consecutive_failures = 0;
                self.publish(self.active_status, true, None);
                log::info!(
                    "SERIAL_MGR [{}]: {} opened successfully.",
                    self.tcp_port(),
                    self.cfg.serial_port_path
                );
                true
            }
            Err(e) => {
                log::error!("SERIAL_MGR [{}]: Open failed: {}", self.tcp_port(), e);
                self.disconnect_reason = "open failed".to_string();
                self.conn = None;
                self.consecutive_failures += 1;
                self.next_attempt_at = Instant::now() + self.backoff;
                self.last_countdown_shown = None;
                self.update_countdown(true);
                self.backoff = (self.backoff * 2).clamp(self.reconnect_min, self.reconnect_max);
                false
            }
        }
    }

    /// True when the port is open and still answers; reopens when the backoff allows.
    pub fn ensure_open(&mut self) -> bool {
        if self.is_open() {
            if self.probe_alive() {
                return true;
            }
            self.mark_disconnected("probe failed / unplugged");
            return false;
        }
        if Instant::now() < self.next_attempt_at {
            self.update_countdown(false);
            return false;
        }
        self.try_open_once()
    }

    pub fn probe_alive(&mut self) -> bool {
        let Some(conn) = self.conn.as_mut() else {
            return false;
        };
        match conn.bytes_to_read() {
            Ok(_) => true,
            Err(e) => {
                log::warn!(
                    "SERIAL_MGR [{}]: Probe failed on {}: {}",
                    self.cfg.tcp_port,
                    self.cfg.serial_port_path,
                    e
                );
                false
            }
        }
    }

    /// Called while no requests are waiting: detects unplug and retries opening.
    pub fn idle_maintain(&mut self, slice: Duration) {
        if self.is_open() {
            if !self.probe_alive() {
                self.mark_disconnected("lost while idle");
            }
            return;
        }
        self.update_countdown(false);
        let now = Instant::now();
        if now >= self.next_attempt_at {
            self.try_open_once();
        } else {
            let remaining = self.next_attempt_at - now;
            thread::sleep(slice.min(remaining.max(Duration::from_millis(50))));
        }
    }
}

/// Serial ports present on this machine, for `--list-ports`.
pub fn describe_available_ports() -> Vec<String> {
    match serialport::available_ports() {
        Ok(ports) => ports
            .into_iter()
            .map(|p| {
                let kind = match p.port_type {
                    serialport::SerialPortType::UsbPort(info) => {
                        let mut s = format!("USB {:04X}:{:04X}", info.vid, info.pid);
                        if let Some(m) = info.manufacturer {
                            s.push_str(&format!(" {m}"));
                        }
                        if let Some(prod) = info.product {
                            s.push_str(&format!(" {prod}"));
                        }
                        s
                    }
                    serialport::SerialPortType::BluetoothPort => "Bluetooth".to_string(),
                    serialport::SerialPortType::PciPort => "PCI".to_string(),
                    serialport::SerialPortType::Unknown => "Unknown".to_string(),
                };
                format!("{:<16} {}", p.port_name, kind)
            })
            .collect(),
        Err(e) => vec![format!("Could not list serial ports: {e}")],
    }
}
