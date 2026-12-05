//! Validated gateway / port configuration. Same keys and defaults as the
//! Python version's `gateway/config.py`, so existing `config.ini` files work.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::ini::Ini;

pub const PROTO_GENERIC: &str = "generic_request_response";
pub const PROTO_MODBUS: &str = "modbus_rtu_gateway";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Generic,
    Modbus,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Protocol::Generic => PROTO_GENERIC,
            Protocol::Modbus => PROTO_MODBUS,
        }
    }
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

pub fn normalize_protocol(raw: &str) -> Option<Protocol> {
    match raw.trim().to_lowercase().as_str() {
        "generic" | "generic_request_response" => Some(Protocol::Generic),
        "modbus" | "modbus_tcp" | "modbus_tcp_rtu" | "modbus_gateway" | "modbus_rtu_gateway" => {
            Some(Protocol::Modbus)
        }
        _ => None,
    }
}

pub fn get_boolean(value: Option<&str>, fallback: bool) -> bool {
    let Some(v) = value else { return fallback };
    match v.trim().to_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => true,
        "false" | "no" | "off" | "0" => false,
        "" => fallback,
        other => {
            log::warn!("Unrecognized boolean '{other}'; using fallback {fallback}");
            fallback
        }
    }
}

/// Parse a terminator like `\r`, `\n`, `0x0d`, or literal text.
pub fn parse_escape_bytes(raw: Option<&str>, default: &[u8]) -> Vec<u8> {
    let Some(raw) = raw else {
        return default.to_vec();
    };
    let s = raw.trim();
    if s.is_empty() {
        return default.to_vec();
    }
    if s.len() >= 2 && s[..2].eq_ignore_ascii_case("0x") {
        let hex: String = s[2..].chars().filter(|c| *c != ' ').collect();
        if hex.len() % 2 == 0 && !hex.is_empty() {
            let parsed: Result<Vec<u8>, _> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
                .collect();
            if let Ok(bytes) = parsed {
                return bytes;
            }
        }
        log::warn!("Bad hex terminator {raw:?}; using default");
        return default.to_vec();
    }
    let out = unescape(s);
    if out.is_empty() {
        default.to_vec()
    } else {
        out
    }
}

/// Python `unicode_escape` subset: \r \n \t \\ \' \" \0 \a \b \f \v \xHH, then latin-1.
fn unescape(s: &str) -> Vec<u8> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            let n = chars[i + 1];
            let simple = match n {
                'r' => Some(b'\r'),
                'n' => Some(b'\n'),
                't' => Some(b'\t'),
                '\\' => Some(b'\\'),
                '\'' => Some(b'\''),
                '"' => Some(b'"'),
                '0' => Some(0),
                'a' => Some(7),
                'b' => Some(8),
                'f' => Some(12),
                'v' => Some(11),
                _ => None,
            };
            if let Some(b) = simple {
                out.push(b);
                i += 2;
                continue;
            }
            if n == 'x' && i + 3 < chars.len() {
                let hex: String = chars[i + 2..i + 4].iter().collect();
                if let Ok(b) = u8::from_str_radix(&hex, 16) {
                    out.push(b);
                    i += 4;
                    continue;
                }
            }
        }
        let code = c as u32;
        out.push(if code <= 0xFF { code as u8 } else { b'?' });
        i += 1;
    }
    out
}

#[derive(Debug, Clone)]
pub struct GatewayConfig {
    pub listen_host: String,
    pub log_level: String,
    /// 0 = disabled.
    pub health_http_port: u16,
    /// Client IPs allowed on the health port; empty = all.
    pub health_allowed_hosts: HashSet<String>,
    /// Poll interval for config changes; 0 = disabled.
    pub config_reload_sec: f64,
    pub config_path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopBits {
    One,
    Two,
}

#[derive(Debug, Clone)]
pub struct PortConfig {
    pub section: String,
    pub name: String,
    pub protocol: Protocol,
    pub tcp_port: u16,
    pub serial_port_path: String,
    pub baudrate: u32,
    pub bytesize: u8,
    pub parity: char,
    pub stopbits: StopBits,
    pub serial_read_timeout_sec: f64,
    pub serial_write_timeout_sec: f64,
    pub modbus_timeout_sec: f64,
    pub inter_request_delay_ms: u64,
    pub serial_reconnect_sec: f64,
    pub serial_reconnect_max_sec: f64,
    pub xonxoff: bool,
    pub rtscts: bool,
    pub dsrdtr: bool,
    pub force_unit_id: Option<u8>,
    pub max_clients: usize,
    pub serial_queue_max: usize,
    pub client_idle_timeout_sec: f64,
    pub allowed_hosts: HashSet<String>,
    pub rtu_silence_ms: Option<f64>,
    pub request_terminator: Vec<u8>,
    pub response_terminator: Vec<u8>,
    pub max_frame_buffer: usize,
}

impl PortConfig {
    /// A port with the documented defaults. Used by tests and as a base for parsing.
    pub fn new(section: &str, name: &str, protocol: Protocol, tcp_port: u16, serial: &str) -> Self {
        PortConfig {
            section: section.to_string(),
            name: name.to_string(),
            protocol,
            tcp_port,
            serial_port_path: serial.to_string(),
            baudrate: 9600,
            bytesize: 8,
            parity: 'N',
            stopbits: StopBits::One,
            serial_read_timeout_sec: 2.0,
            serial_write_timeout_sec: 1.0,
            modbus_timeout_sec: 1.5,
            inter_request_delay_ms: 50,
            serial_reconnect_sec: 3.0,
            serial_reconnect_max_sec: 30.0,
            xonxoff: false,
            rtscts: false,
            dsrdtr: false,
            force_unit_id: None,
            max_clients: 16,
            serial_queue_max: 100,
            client_idle_timeout_sec: 300.0,
            allowed_hosts: HashSet::new(),
            rtu_silence_ms: None,
            request_terminator: b"\r".to_vec(),
            response_terminator: b"\r".to_vec(),
            max_frame_buffer: 4096,
        }
    }

    pub fn serial_timeout_sec(&self) -> f64 {
        match self.protocol {
            Protocol::Modbus => self.modbus_timeout_sec,
            Protocol::Generic => self.serial_read_timeout_sec,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

fn get<'a>(raw: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    raw.get(key).map(|s| s.as_str())
}

fn parse_int(raw: &HashMap<String, String>, key: &str, default: i64) -> Result<i64, String> {
    match get(raw, key) {
        None => Ok(default),
        Some(v) => v
            .trim()
            .parse::<i64>()
            .map_err(|_| format!("{key} must be a whole number, got '{v}'")),
    }
}

fn parse_float(raw: &HashMap<String, String>, key: &str, default: f64) -> Result<f64, String> {
    match get(raw, key) {
        None => Ok(default),
        Some(v) => match v.trim().parse::<f64>() {
            Ok(f) if f.is_finite() => Ok(f),
            _ => Err(format!("{key} must be a number, got '{v}'")),
        },
    }
}

fn parse_port_section(section: &str, raw: &HashMap<String, String>) -> Result<PortConfig, String> {
    let required = [
        "name",
        "protocol",
        "tcp_port",
        "serial_port_path",
        "baudrate",
    ];
    let missing: Vec<&str> = required
        .iter()
        .copied()
        .filter(|k| !raw.contains_key(*k))
        .collect();
    if !missing.is_empty() {
        return Err(format!("missing keys: {}", missing.join(", ")));
    }
    let proto_raw = get(raw, "protocol").unwrap_or("");
    let protocol = normalize_protocol(proto_raw)
        .ok_or_else(|| format!("unsupported protocol '{proto_raw}'"))?;

    let tcp_port = parse_int(raw, "tcp_port", 0)?;
    if !(1..=65535).contains(&tcp_port) {
        return Err(format!("tcp_port out of range: {tcp_port}"));
    }
    let baudrate = parse_int(raw, "baudrate", 9600)?;
    if baudrate < 300 {
        return Err(format!("baudrate too low: {baudrate}"));
    }
    if baudrate > u32::MAX as i64 {
        return Err(format!("baudrate too high: {baudrate}"));
    }

    let mut cfg = PortConfig::new(
        section,
        get(raw, "name").unwrap_or(""),
        protocol,
        tcp_port as u16,
        get(raw, "serial_port_path").unwrap_or(""),
    );
    cfg.baudrate = baudrate as u32;

    let bytesize = parse_int(raw, "bytesize", 8)?;
    if !(5..=8).contains(&bytesize) {
        return Err(format!("bytesize must be 5..8, got {bytesize}"));
    }
    cfg.bytesize = bytesize as u8;

    let parity = get(raw, "parity").unwrap_or("N");
    let p = parity
        .chars()
        .next()
        .ok_or_else(|| "parity is empty".to_string())?
        .to_ascii_uppercase();
    if !matches!(p, 'N' | 'E' | 'O') {
        return Err(format!("parity must be N, E or O, got '{parity}'"));
    }
    cfg.parity = p;

    let stop = parse_float(raw, "stopbits", 1.0)?;
    cfg.stopbits = if stop == 1.0 {
        StopBits::One
    } else if stop == 2.0 {
        StopBits::Two
    } else {
        return Err(format!("stopbits must be 1 or 2, got {stop}"));
    };

    cfg.serial_read_timeout_sec = parse_float(raw, "serial_read_timeout_sec", 2.0)?;
    cfg.serial_write_timeout_sec = parse_float(raw, "serial_write_timeout_sec", 1.0)?;
    cfg.modbus_timeout_sec = if raw.contains_key("modbus_timeout_sec") {
        parse_float(raw, "modbus_timeout_sec", 1.5)?
    } else {
        parse_float(raw, "serial_read_timeout_sec", 1.5)?
    };
    let delay_key = if raw.contains_key("inter_request_delay_ms") {
        "inter_request_delay_ms"
    } else {
        "serial_inter_request_delay_ms"
    };
    cfg.inter_request_delay_ms = parse_int(raw, delay_key, 50)?.max(0) as u64;
    cfg.serial_reconnect_sec = parse_float(raw, "serial_reconnect_sec", 3.0)?;
    cfg.serial_reconnect_max_sec = parse_float(raw, "serial_reconnect_max_sec", 30.0)?;
    for (key, value) in [
        ("serial_read_timeout_sec", cfg.serial_read_timeout_sec),
        ("serial_write_timeout_sec", cfg.serial_write_timeout_sec),
        ("modbus_timeout_sec", cfg.modbus_timeout_sec),
    ] {
        if value <= 0.0 {
            return Err(format!("{key} must be greater than 0"));
        }
    }
    cfg.xonxoff = get_boolean(get(raw, "xonxoff"), false);
    cfg.rtscts = get_boolean(get(raw, "rtscts"), false);
    cfg.dsrdtr = get_boolean(get(raw, "dsrdtr"), false);

    if let Some(v) = get(raw, "force_unit_id") {
        if !v.trim().is_empty() {
            let id: i64 = v
                .trim()
                .parse()
                .map_err(|_| format!("force_unit_id must be a whole number, got '{v}'"))?;
            if !(0..=255).contains(&id) {
                return Err("force_unit_id must be 0..255".to_string());
            }
            cfg.force_unit_id = Some(id as u8);
        }
    }

    cfg.max_clients = parse_int(raw, "max_clients", 16)?.max(1) as usize;
    cfg.serial_queue_max = parse_int(raw, "serial_queue_max", 100)?.max(1) as usize;
    cfg.client_idle_timeout_sec = parse_float(raw, "client_idle_timeout_sec", 300.0)?;
    cfg.allowed_hosts = parse_host_list(get(raw, "allowed_hosts").unwrap_or(""));
    if let Some(v) = get(raw, "rtu_silence_ms") {
        if !v.trim().is_empty() {
            cfg.rtu_silence_ms = Some(parse_float(raw, "rtu_silence_ms", 0.0)?);
        }
    }
    cfg.request_terminator = parse_escape_bytes(get(raw, "request_terminator"), b"\r");
    cfg.response_terminator = parse_escape_bytes(get(raw, "response_terminator"), b"\r");
    cfg.max_frame_buffer = parse_int(raw, "max_frame_buffer", 4096)?.max(256) as usize;
    Ok(cfg)
}

/// Comma-separated client IPs (`allowed_hosts`, `health_allowed_hosts`); empty = all.
pub fn parse_host_list(value: &str) -> HashSet<String> {
    value
        .split(',')
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect()
}

pub const DEFAULT_CONFIG: &str = "\
; TCP Serial Modbus Gateway - default config written on first start.
; Set serial_port_path to your adapter (run with --list-ports to see them),
; match baud / parity / stop bits to the device, then restart.

[gateway]
listen_host = 0.0.0.0
log_level = INFO
health_http_port = 8080
; health_allowed_hosts = 127.0.0.1,192.168.1.10
config_reload_sec = 2

[serial_port_1]
name = SeplosBMS_Example
protocol = generic_request_response
tcp_port = 5022
serial_port_path = COM3
baudrate = 19200
bytesize = 8
parity = N
stopbits = 1
serial_read_timeout_sec = 2.0
serial_write_timeout_sec = 1.0
inter_request_delay_ms = 50
serial_reconnect_sec = 3
serial_reconnect_max_sec = 30
max_clients = 16
request_terminator = \\r
response_terminator = \\r
xonxoff = False
rtscts = False
dsrdtr = False

[serial_port_2]
name = SolisInverter_Example
protocol = modbus_rtu_gateway
tcp_port = 502
serial_port_path = COM4
baudrate = 9600
bytesize = 8
parity = N
stopbits = 1
modbus_timeout_sec = 1.5
serial_read_timeout_sec = 2.0
serial_write_timeout_sec = 1.0
inter_request_delay_ms = 200
serial_reconnect_sec = 3
serial_reconnect_max_sec = 30
max_clients = 16
xonxoff = False
rtscts = False
dsrdtr = False
";

/// Parse config text. Invalid port sections are skipped (logged); duplicate
/// `tcp_port` sections are skipped; shared serial ports are warned about.
pub fn parse_configs(
    text: &str,
    config_path: &Path,
) -> Result<(GatewayConfig, Vec<PortConfig>), ConfigError> {
    let ini = Ini::parse(text).map_err(|e| ConfigError(format!("Error parsing config: {e}")))?;
    if ini.section_names().is_empty() {
        return Err(ConfigError(format!(
            "Config file '{}' has no sections",
            config_path.display()
        )));
    }
    let g = ini.section("gateway").unwrap_or_default();
    let health_http_port = match g.get("health_http_port").map(|s| s.trim()) {
        None | Some("") => 0,
        Some(v) => v.parse::<u16>().map_err(|_| {
            ConfigError(format!(
                "[gateway] health_http_port must be 0..65535, got '{v}'"
            ))
        })?,
    };
    let config_reload_sec = match g.get("config_reload_sec").map(|s| s.trim()) {
        None => 2.0,
        Some("") => 0.0,
        Some(v) => v
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite() && *f >= 0.0)
            .ok_or_else(|| {
                ConfigError(format!(
                    "[gateway] config_reload_sec must be a number, got '{v}'"
                ))
            })?,
    };
    let gateway = GatewayConfig {
        listen_host: g
            .get("listen_host")
            .cloned()
            .unwrap_or_else(|| "0.0.0.0".into()),
        log_level: g
            .get("log_level")
            .cloned()
            .unwrap_or_else(|| "INFO".into())
            .to_uppercase(),
        health_http_port,
        health_allowed_hosts: parse_host_list(
            g.get("health_allowed_hosts")
                .map(String::as_str)
                .unwrap_or(""),
        ),
        config_reload_sec,
        config_path: config_path.to_path_buf(),
    };

    let mut ports = Vec::new();
    let mut seen_tcp: HashMap<u16, String> = HashMap::new();
    let mut seen_serial: HashMap<String, String> = HashMap::new();
    for section in ini.section_names() {
        if !section.starts_with("serial_port_") {
            continue;
        }
        let raw = ini.section(&section).unwrap_or_default();
        let port = match parse_port_section(&section, &raw) {
            Ok(p) => p,
            Err(e) => {
                log::error!("Skipping [{section}]: {e}");
                continue;
            }
        };
        if let Some(other) = seen_tcp.get(&port.tcp_port) {
            log::error!(
                "Skipping [{section}]: tcp_port {} already used by [{other}]",
                port.tcp_port
            );
            continue;
        }
        seen_tcp.insert(port.tcp_port, section.clone());
        if let Some(other) = seen_serial.get(&port.serial_port_path) {
            log::warn!(
                "[{section}] shares serial_port_path {} with [{other}]",
                port.serial_port_path
            );
        } else {
            seen_serial.insert(port.serial_port_path.clone(), section.clone());
        }
        if port.dsrdtr {
            log::warn!("[{section}] dsrdtr flow control is not supported; DTR is held on instead.");
        }
        ports.push(port);
    }
    Ok((gateway, ports))
}

/// Load and validate a config file. Optionally writes a default one when missing.
pub fn load_configs(
    config_path: &Path,
    create_default_if_missing: bool,
) -> Result<(GatewayConfig, Vec<PortConfig>), ConfigError> {
    if !config_path.exists() {
        log::error!("Config '{}' not found.", config_path.display());
        if create_default_if_missing {
            fs::write(config_path, DEFAULT_CONFIG)
                .map_err(|e| ConfigError(format!("Could not write default config: {e}")))?;
            log::info!(
                "Default config written to '{}'. Review settings and restart.",
                config_path.display()
            );
            return Err(ConfigError(format!(
                "Default config created at '{}'. Edit it, then restart.",
                config_path.display()
            )));
        }
        return Err(ConfigError(format!(
            "Config file '{}' not found",
            config_path.display()
        )));
    }
    let bytes = fs::read(config_path).map_err(|e| {
        ConfigError(format!(
            "Config file '{}' could not be read: {e}",
            config_path.display()
        ))
    })?;
    if bytes.is_empty() {
        return Err(ConfigError(format!(
            "Config file '{}' is empty",
            config_path.display()
        )));
    }
    let text = String::from_utf8(bytes).map_err(|_| {
        ConfigError(format!(
            "Config file '{}' is not UTF-8 text. Save it as UTF-8.",
            config_path.display()
        ))
    })?;
    parse_configs(&text, config_path)
}

/// (modified time, size) for hot-reload detection.
pub fn config_fingerprint(config_path: &Path) -> Option<(SystemTime, u64)> {
    let meta = fs::metadata(config_path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_terminators() {
        assert_eq!(parse_escape_bytes(Some("\\r"), b"\r"), b"\r");
        assert_eq!(parse_escape_bytes(Some("\\n"), b"\r"), b"\n");
        assert_eq!(parse_escape_bytes(Some("0x0d"), b"\r"), b"\r");
        assert_eq!(parse_escape_bytes(Some("0x0D 0A"), b"\r"), b"\r\n");
        assert_eq!(parse_escape_bytes(Some("\\r\\n"), b"\r"), b"\r\n");
        assert_eq!(parse_escape_bytes(Some("\\x7e"), b"\r"), b"~");
        assert_eq!(parse_escape_bytes(Some("END"), b"\r"), b"END");
        assert_eq!(parse_escape_bytes(Some(""), b"\r"), b"\r");
        assert_eq!(parse_escape_bytes(Some("0xZZ"), b"\r"), b"\r");
        assert_eq!(parse_escape_bytes(None, b"\n"), b"\n");
    }

    #[test]
    fn protocols() {
        assert_eq!(normalize_protocol("modbus"), Some(Protocol::Modbus));
        assert_eq!(normalize_protocol(" Generic "), Some(Protocol::Generic));
        assert_eq!(normalize_protocol("nope"), None);
    }

    #[test]
    fn example_config_loads() {
        let text = include_str!("../config.ini.example");
        let (g, ports) = parse_configs(text, Path::new("config.ini")).unwrap();
        assert_eq!(g.listen_host, "0.0.0.0");
        assert_eq!(g.health_http_port, 8080);
        assert!(g.health_allowed_hosts.is_empty());
        assert_eq!(ports.len(), 2);
        let seplos = &ports[0];
        assert_eq!(seplos.protocol, Protocol::Generic);
        assert_eq!(seplos.tcp_port, 5022);
        assert_eq!(seplos.baudrate, 19200);
        assert_eq!(seplos.serial_read_timeout_sec, 3.0);
        assert_eq!(seplos.inter_request_delay_ms, 100);
        assert_eq!(seplos.response_terminator, b"\r");
        let solis = &ports[1];
        assert_eq!(solis.protocol, Protocol::Modbus);
        assert_eq!(solis.tcp_port, 502);
        assert_eq!(solis.modbus_timeout_sec, 1.5);
        assert_eq!(solis.serial_timeout_sec(), 1.5);
        assert!(solis.force_unit_id.is_none());
    }

    #[test]
    fn health_allowed_hosts_parsed() {
        let text = "[gateway]\nhealth_http_port = 8080\nhealth_allowed_hosts = 127.0.0.1, 192.168.1.10 ,\n";
        let (g, _) = parse_configs(text, Path::new("config.ini")).unwrap();
        assert_eq!(g.health_allowed_hosts.len(), 2);
        assert!(g.health_allowed_hosts.contains("127.0.0.1"));
        assert!(g.health_allowed_hosts.contains("192.168.1.10"));
    }

    #[test]
    fn default_config_loads() {
        let (_, ports) = parse_configs(DEFAULT_CONFIG, Path::new("config.ini")).unwrap();
        assert_eq!(ports.len(), 2);
        assert_eq!(ports[1].inter_request_delay_ms, 200);
    }

    #[test]
    fn invalid_sections_skipped_and_duplicates_rejected() {
        let text = "[gateway]\n\
            [serial_port_1]\nname=a\nprotocol=modbus\ntcp_port=502\nserial_port_path=COM1\nbaudrate=9600\n\
            [serial_port_2]\nname=b\nprotocol=modbus\ntcp_port=502\nserial_port_path=COM2\nbaudrate=9600\n\
            [serial_port_3]\nname=c\nprotocol=bogus\ntcp_port=503\nserial_port_path=COM3\nbaudrate=9600\n\
            [serial_port_4]\nname=d\nprotocol=generic\ntcp_port=504\nserial_port_path=COM4\n\
            [serial_port_5]\nname=e\nprotocol=generic\ntcp_port=505\nserial_port_path=COM5\nbaudrate=9600\nstopbits=1.5\n\
            [serial_port_6]\nname=f\nprotocol=generic\ntcp_port=506\nserial_port_path=COM6\nbaudrate=19200\nforce_unit_id=7\nallowed_hosts=127.0.0.1, 10.0.0.2\nparity=even\n";
        let (_, ports) = parse_configs(text, Path::new("c.ini")).unwrap();
        let names: Vec<&str> = ports.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["a", "f"]);
        let f = &ports[1];
        assert_eq!(f.force_unit_id, Some(7));
        assert_eq!(f.parity, 'E');
        assert!(f.allowed_hosts.contains("10.0.0.2"));
        assert_eq!(f.allowed_hosts.len(), 2);
    }

    #[test]
    fn modbus_timeout_falls_back_to_read_timeout() {
        let text = "[serial_port_1]\nname=a\nprotocol=modbus\ntcp_port=502\nserial_port_path=COM1\nbaudrate=9600\nserial_read_timeout_sec=2.5\n";
        let (_, ports) = parse_configs(text, Path::new("c.ini")).unwrap();
        assert_eq!(ports[0].modbus_timeout_sec, 2.5);
    }
}
