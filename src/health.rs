//! Minimal read-only HTTP endpoint: `/health`, `/status`, `/metrics`.

use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::runtime::join_with_timeout;
use crate::status::{Counter, Shared};
use crate::VERSION;

pub struct HealthServer {
    pub port: u16,
    /// `listen_host` and allowed client IPs it was started with (a change needs a restart).
    pub host: String,
    pub allowed_hosts: HashSet<String>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl HealthServer {
    /// Start serving on `host:port`. Clients whose IP is not in a non-empty
    /// `allowed_hosts` get 403. Logs and returns a stopped server on failure.
    pub fn start(
        host: &str,
        port: u16,
        allowed_hosts: HashSet<String>,
        shared: Arc<Shared>,
    ) -> HealthServer {
        let stop = Arc::new(AtomicBool::new(false));
        let mut server = HealthServer {
            port,
            host: host.to_string(),
            allowed_hosts: allowed_hosts.clone(),
            stop: stop.clone(),
            thread: None,
        };
        if port == 0 {
            return server;
        }
        let host = if host.trim().is_empty() {
            "0.0.0.0"
        } else {
            host.trim()
        };
        let listener = (host, port)
            .to_socket_addrs()
            .and_then(|mut a| a.next().ok_or_else(|| io::Error::other("no address")))
            .and_then(TcpListener::bind)
            .and_then(|l| l.set_nonblocking(true).map(|_| l));
        let listener = match listener {
            Ok(l) => l,
            Err(e) => {
                log::error!("Failed to start health HTTP on {host}:{port}: {e}");
                return server;
            }
        };
        log::info!("Health HTTP listening on {host}:{port} (/health, /status, /metrics)");
        server.thread = thread::Builder::new()
            .name("HealthHTTP".into())
            .spawn(move || {
                while !stop.load(Ordering::SeqCst) && !shared.stopping() {
                    match listener.accept() {
                        Ok((stream, addr)) => {
                            let shared = shared.clone();
                            let allowed = allowed_hosts.is_empty()
                                || allowed_hosts.contains(&addr.ip().to_string());
                            if !allowed {
                                log::warn!("HTTP: Rejected {addr} (not in health_allowed_hosts)");
                            }
                            let _ = thread::Builder::new().name("HealthHTTP-conn".into()).spawn(
                                move || {
                                    if let Err(e) = handle_conn(stream, allowed, &shared) {
                                        log::debug!("HTTP: {e}");
                                    }
                                },
                            );
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(100));
                        }
                        Err(e) => {
                            log::debug!("HTTP accept: {e}");
                            thread::sleep(Duration::from_millis(200));
                        }
                    }
                }
            })
            .ok();
        server
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.thread.take() {
            join_with_timeout(h, Duration::from_secs(2));
        }
    }
}

impl Drop for HealthServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn handle_conn(mut stream: TcpStream, allowed: bool, shared: &Shared) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > 16 * 1024 {
            return respond(
                &mut stream,
                431,
                "application/json",
                b"{\"error\":\"headers too large\"}",
            );
        }
    }
    // Answer only after the request is read: closing with unread data resets the
    // connection (Windows), and the client would never see the 403.
    if !allowed {
        return respond(
            &mut stream,
            403,
            "application/json",
            b"{\"error\":\"forbidden\"}",
        );
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let accept = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("accept"))
        .map(|(_, v)| v.trim().to_string())
        .unwrap_or_default();
    if method != "GET" && method != "HEAD" {
        return respond(
            &mut stream,
            405,
            "application/json",
            b"{\"error\":\"method not allowed\"}",
        );
    }
    let path = target.split(['?', '#']).next().unwrap_or("/");
    let (code, content_type, body) = route(path, &accept, shared);
    if method == "HEAD" {
        return respond_head(&mut stream, code, content_type, body.len());
    }
    respond(&mut stream, code, content_type, &body)
}

/// Build the response for a path: (status code, content type, body).
pub fn route(path: &str, accept: &str, shared: &Shared) -> (u16, &'static str, Vec<u8>) {
    let snap = shared.snapshot();
    let any_listen = snap.values().any(|p| p.tcp_listening);
    let any_serial = snap.values().any(|p| p.serial_connection);
    match path {
        "/health" | "/healthz" | "/" => {
            let ok = any_listen || snap.is_empty();
            let body = json!({
                "status": if ok { "ok" } else { "degraded" },
                "version": VERSION,
                "ports": snap.len(),
                "listening": any_listen,
                "serial_up": any_serial,
            });
            (
                if ok { 200 } else { 503 },
                "application/json",
                body.to_string().into_bytes(),
            )
        }
        "/metrics" if accept.contains("text/plain") => {
            let mut lines = vec![
                "# HELP gateway_connected_clients Current TCP clients".to_string(),
                "# TYPE gateway_connected_clients gauge".to_string(),
            ];
            for (port, data) in &snap {
                let name = data.name.replace('\\', "\\\\").replace('"', "\\\"");
                let labels = format!("tcp_port=\"{port}\",name=\"{name}\"");
                lines.push(format!(
                    "gateway_connected_clients{{{labels}}} {}",
                    data.connected_clients
                ));
                for c in Counter::ALL {
                    lines.push(format!(
                        "gateway_{}{{{labels}}} {}",
                        c.key(),
                        data.counter(c)
                    ));
                }
                lines.push(format!(
                    "gateway_serial_up{{{labels}}} {}",
                    if data.serial_connection { 1 } else { 0 }
                ));
            }
            let text = lines.join("\n") + "\n";
            (200, "text/plain; version=0.0.4", text.into_bytes())
        }
        "/metrics" | "/status" => {
            let ports: Map<String, Value> = snap
                .iter()
                .map(|(p, d)| (p.to_string(), d.to_json()))
                .collect();
            let body = json!({
                "version": VERSION,
                "stopping": shared.stopping(),
                "ports": Value::Object(ports),
            });
            let text = serde_json::to_string_pretty(&body).unwrap_or_else(|_| "{}".into());
            (200, "application/json", text.into_bytes())
        }
        _ => (
            404,
            "application/json",
            b"{\"error\":\"not found\"}".to_vec(),
        ),
    }
}

fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "OK",
    }
}

fn respond_head(
    stream: &mut TcpStream,
    code: u16,
    content_type: &str,
    len: usize,
) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {code} {}\r\nContent-Type: {content_type}\r\nContent-Length: {len}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        reason(code)
    );
    stream.write_all(head.as_bytes())?;
    stream.flush()
}

fn respond(stream: &mut TcpStream, code: u16, content_type: &str, body: &[u8]) -> io::Result<()> {
    respond_head(stream, code, content_type, body.len())?;
    stream.write_all(body)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_and_metrics() {
        let shared = Shared::new();
        let (code, _, body) = route("/health", "", &shared);
        assert_eq!(code, 200);
        assert!(String::from_utf8(body).unwrap().contains("\"ok\""));

        shared.init_port(502, "Solis", "modbus_rtu_gateway", "COM3");
        let (code, _, _) = route("/health", "", &shared);
        assert_eq!(code, 503);
        shared.set_listening(502, true, None);
        shared.bump(502, Counter::Timeouts);
        let (code, _, _) = route("/health", "", &shared);
        assert_eq!(code, 200);

        let (code, ct, body) = route("/metrics", "text/plain", &shared);
        assert_eq!((code, ct), (200, "text/plain; version=0.0.4"));
        let text = String::from_utf8(body).unwrap();
        assert!(text.contains("gateway_timeouts{tcp_port=\"502\",name=\"Solis\"} 1"));

        let (_, ct, body) = route("/status", "", &shared);
        assert_eq!(ct, "application/json");
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["ports"]["502"]["timeouts"], 1);
        assert_eq!(route("/nope", "", &shared).0, 404);
    }
}
