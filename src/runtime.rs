//! One TCP listen port + one serial owner thread per `[serial_port_N]` section.
//!
//! Many TCP clients share one half-duplex RS-485 bus: every request goes through
//! a bounded queue to a single executor thread that owns the serial port.
//! Request IDs make sure a late reply can never be sent to the wrong request.
//! A failure in one client, port or thread never stops the process.

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, SendTimeoutError, Sender};

use crate::bridge::{Bridge, Meta};
use crate::config::{PortConfig, Protocol};
use crate::serial_io::{SerialConnectionManager, SerialOpener};
use crate::status::{Counter, Shared};

pub struct SerialJob {
    pub request_id: u64,
    pub reply: Sender<SerialResult>,
    pub payload: Vec<u8>,
    pub meta: Meta,
}

#[derive(Debug, Clone)]
pub struct SerialResult {
    pub request_id: u64,
    pub data: Option<Vec<u8>>,
    pub error: Option<String>,
}

/// Drop any stale or late result so the next wait is clean.
pub fn drain_reply_queue(rx: &Receiver<SerialResult>) {
    while rx.try_recv().is_ok() {}
}

/// Wait for the result with `request_id`; ignore (and count) mismatched ones.
pub fn wait_for_result(
    rx: &Receiver<SerialResult>,
    request_id: u64,
    timeout: Duration,
    shared: &Shared,
    tcp_port: u16,
) -> Option<SerialResult> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            shared.bump(tcp_port, Counter::Timeouts);
            drain_reply_queue(rx);
            return None;
        }
        match rx.recv_timeout(remaining.min(Duration::from_millis(500))) {
            Ok(result) if result.request_id == request_id => return Some(result),
            Ok(result) => {
                shared.bump(tcp_port, Counter::OrphanedReplies);
                log::debug!(
                    "Ignoring stale result id={} (want {request_id}) on port {tcp_port}",
                    result.request_id
                );
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                shared.bump(tcp_port, Counter::Timeouts);
                return None;
            }
        }
    }
}

/// Run `f`, turning a panic into a logged error so one thread cannot take the
/// process down.
fn guarded<F: FnOnce()>(what: &str, f: F) -> bool {
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(()) => true,
        Err(payload) => {
            let msg = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".into());
            log::error!("{what} crashed: {msg}");
            false
        }
    }
}

/// Join a thread, waiting at most `timeout`. A thread that does not finish is left detached.
pub fn join_with_timeout(handle: JoinHandle<()>, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let _ = handle.join();
    true
}

struct PortInner {
    cfg: PortConfig,
    bridge: Bridge,
    shared: Arc<Shared>,
    stop: AtomicBool,
    listen_host: String,
    opener: Arc<dyn SerialOpener>,
    jobs_tx: Sender<SerialJob>,
    jobs_rx: Receiver<SerialJob>,
    clients: Mutex<Vec<JoinHandle<()>>>,
}

impl PortInner {
    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst) || self.shared.stopping()
    }
}

pub struct PortRuntime {
    inner: Arc<PortInner>,
    listener: Option<JoinHandle<()>>,
    executor: Option<JoinHandle<()>>,
}

impl PortRuntime {
    pub fn new(
        listen_host: &str,
        cfg: PortConfig,
        shared: Arc<Shared>,
        opener: Arc<dyn SerialOpener>,
    ) -> Self {
        let (jobs_tx, jobs_rx) = bounded(cfg.serial_queue_max);
        PortRuntime {
            inner: Arc::new(PortInner {
                bridge: Bridge::new(cfg.clone()),
                cfg,
                shared,
                stop: AtomicBool::new(false),
                listen_host: listen_host.to_string(),
                opener,
                jobs_tx,
                jobs_rx,
                clients: Mutex::new(Vec::new()),
            }),
            listener: None,
            executor: None,
        }
    }

    pub fn tcp_port(&self) -> u16 {
        self.inner.cfg.tcp_port
    }

    pub fn start(&mut self) -> io::Result<()> {
        let cfg = &self.inner.cfg;
        self.inner.shared.init_port(
            cfg.tcp_port,
            &cfg.name,
            cfg.protocol.as_str(),
            &cfg.serial_port_path,
        );

        let inner = self.inner.clone();
        self.executor = Some(
            thread::Builder::new()
                .name(format!("SerialExec-{}", cfg.tcp_port))
                .spawn(move || {
                    let port = inner.cfg.tcp_port;
                    if !guarded("Serial executor", || serial_executor(&inner)) {
                        inner.shared.set_status(port, "Serial Exec Crash");
                    }
                })?,
        );

        let inner = self.inner.clone();
        self.listener = Some(
            thread::Builder::new()
                .name(format!("SrvMain-{}", cfg.tcp_port))
                .spawn(move || {
                    let port = inner.cfg.tcp_port;
                    if !guarded("Listener", || tcp_listener(&inner)) {
                        inner.shared.set_status(port, "Listener Crash");
                    }
                })?,
        );
        Ok(())
    }

    pub fn stop(&mut self, join_timeout: Duration) {
        self.inner.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.listener.take() {
            join_with_timeout(h, join_timeout);
        }
        if let Some(h) = self.executor.take() {
            join_with_timeout(h, join_timeout);
        }
        let clients: Vec<JoinHandle<()>> = {
            let mut guard = self.inner.clients.lock().unwrap_or_else(|e| e.into_inner());
            guard.drain(..).collect()
        };
        for h in clients {
            join_with_timeout(h, Duration::from_millis(1500));
        }
        self.inner
            .shared
            .set_listening(self.tcp_port(), false, Some("Stopped"));
    }

    pub fn is_alive(&self) -> bool {
        !self.inner.stop.load(Ordering::SeqCst)
            && self
                .listener
                .as_ref()
                .map(|h| !h.is_finished())
                .unwrap_or(false)
    }
}

impl Drop for PortRuntime {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::SeqCst);
    }
}

fn serial_executor(inner: &Arc<PortInner>) {
    let tcp_port = inner.cfg.tcp_port;
    let mut mgr = SerialConnectionManager::new(
        inner.cfg.clone(),
        inner.opener.clone(),
        inner.shared.clone(),
        inner.bridge.active_serial_status(),
    );
    mgr.ensure_open();
    let delay = Duration::from_millis(inner.cfg.inter_request_delay_ms);

    while !inner.stopping() {
        let job = match inner.jobs_rx.recv_timeout(Duration::from_millis(200)) {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => {
                mgr.idle_maintain(Duration::from_millis(50));
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };

        let mut disconnect_reason: Option<String> = None;
        let (data, err) = if !mgr.ensure_open() {
            let reason = if mgr.disconnect_reason.is_empty() {
                "serial unavailable".to_string()
            } else {
                mgr.disconnect_reason.clone()
            };
            (inner.bridge.on_serial_unavailable(&job.meta), Some(reason))
        } else {
            let conn = mgr.conn.as_mut().expect("ensure_open returned true");
            let mut outcome = None;
            let ran = guarded("Serial request", || {
                outcome = Some(inner.bridge.execute(
                    conn.as_mut(),
                    &job.payload,
                    &job.meta,
                    &inner.shared,
                ));
            });
            match outcome {
                Some(Ok((data, err))) if ran => (data, err),
                Some(Err(e)) => {
                    log::error!("SERIAL [{tcp_port}]: I/O error: {e}");
                    disconnect_reason = Some(format!("I/O error: {e}"));
                    (
                        inner.bridge.on_serial_unavailable(&job.meta),
                        Some(e.to_string()),
                    )
                }
                _ => {
                    disconnect_reason = Some("unexpected error".into());
                    (
                        inner.bridge.on_serial_unavailable(&job.meta),
                        Some("unexpected error".to_string()),
                    )
                }
            }
        };
        if let Some(reason) = disconnect_reason {
            mgr.mark_disconnected(&reason);
        }
        if let Some(e) = &err {
            log::debug!(
                "SERIAL [{tcp_port}]: request {} finished with: {e}",
                job.request_id
            );
        }

        let result = SerialResult {
            request_id: job.request_id,
            data,
            error: err,
        };
        match job.reply.send_timeout(result, Duration::from_millis(500)) {
            Ok(()) => {}
            Err(SendTimeoutError::Timeout(r)) | Err(SendTimeoutError::Disconnected(r)) => {
                inner.shared.bump(tcp_port, Counter::OrphanedReplies);
                log::debug!(
                    "SERIAL [{tcp_port}]: Reply for id={} not delivered",
                    r.request_id
                );
            }
        }
        if !delay.is_zero() {
            thread::sleep(delay);
        }
    }
    mgr.close();
    log::info!("SERIAL [{tcp_port}]: Stopped.");
}

fn resolve_listen_addr(host: &str, port: u16) -> io::Result<SocketAddr> {
    let host = if host.trim().is_empty() {
        "0.0.0.0"
    } else {
        host.trim()
    };
    (host, port).to_socket_addrs()?.next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("cannot resolve '{host}'"),
        )
    })
}

fn tcp_listener(inner: &Arc<PortInner>) {
    let tcp_port = inner.cfg.tcp_port;
    let listener = match resolve_listen_addr(&inner.listen_host, tcp_port)
        .and_then(TcpListener::bind)
    {
        Ok(l) => l,
        Err(e) => {
            log::error!(
                "LISTENER [{tcp_port}]: Cannot listen on {}:{tcp_port}: {e} (is another program, or the Python gateway, using this port?)",
                inner.listen_host
            );
            inner.shared.set_status(tcp_port, "TCP Bind Error");
            inner.stop.store(true, Ordering::SeqCst);
            return;
        }
    };
    if let Err(e) = listener.set_nonblocking(true) {
        log::error!("LISTENER [{tcp_port}]: set_nonblocking failed: {e}");
        inner.shared.set_status(tcp_port, "TCP Bind Error");
        inner.stop.store(true, Ordering::SeqCst);
        return;
    }
    inner.shared.set_listening(tcp_port, true, None);
    let serial_ok = inner.shared.is_serial_connected(tcp_port);
    let part = if serial_ok {
        inner.bridge.active_serial_status()
    } else {
        "Serial connecting..."
    };
    inner
        .shared
        .publish_serial_status(tcp_port, part, serial_ok, None, None, None);
    log::info!(
        "LISTENER [{tcp_port}]: Listening on {}:{tcp_port} ({})",
        inner.listen_host,
        inner.cfg.protocol
    );

    while !inner.stopping() {
        match listener.accept() {
            Ok((stream, addr)) => accept_client(inner, stream, addr),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(100));
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => {
                // Transient on Windows (e.g. a client reset during the handshake).
                // Keep listening instead of giving up on the port.
                log::warn!("LISTENER [{tcp_port}]: Accept error: {e}");
                thread::sleep(Duration::from_millis(500));
            }
        }
    }
    drop(listener);
    inner.shared.set_listening(tcp_port, false, Some("Stopped"));
    log::info!("LISTENER [{tcp_port}]: Finished.");
}

fn accept_client(inner: &Arc<PortInner>, stream: TcpStream, addr: SocketAddr) {
    let tcp_port = inner.cfg.tcp_port;
    let host = addr.ip().to_string();
    if !inner.cfg.allowed_hosts.is_empty() && !inner.cfg.allowed_hosts.contains(&host) {
        inner.shared.bump(tcp_port, Counter::ClientsRejected);
        log::warn!("LISTENER [{tcp_port}]: Rejected {addr} (not in allowed_hosts)");
        return;
    }
    if inner.shared.client_count(tcp_port) as usize >= inner.cfg.max_clients {
        inner.shared.bump(tcp_port, Counter::ClientsRejected);
        log::warn!(
            "LISTENER [{tcp_port}]: Rejected {addr} (max_clients={})",
            inner.cfg.max_clients
        );
        return;
    }
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_nodelay(true);
    let _ = socket2::SockRef::from(&stream).set_keepalive(true);

    let client_id = addr.to_string();
    // Count the client before the thread starts, so max_clients holds under a burst.
    inner.shared.register_client(tcp_port, &client_id);
    let inner2 = inner.clone();
    let id2 = client_id.clone();
    let spawned = thread::Builder::new()
        .name(format!("Client-{tcp_port}-{client_id}"))
        .spawn(move || {
            guarded("Client handler", || client_handler(&inner2, stream, &id2));
            inner2.shared.unregister_client(tcp_port, &id2);
        });
    match spawned {
        Ok(handle) => {
            let mut clients = inner.clients.lock().unwrap_or_else(|e| e.into_inner());
            clients.retain(|h| !h.is_finished());
            clients.push(handle);
        }
        Err(e) => {
            log::error!("LISTENER [{tcp_port}]: Error spawning client: {e}");
            inner.shared.unregister_client(tcp_port, &client_id);
        }
    }
}

fn send_to_client(inner: &PortInner, stream: &mut TcpStream, client_id: &str, data: &[u8]) -> bool {
    match stream.write_all(data) {
        Ok(()) => {
            inner
                .shared
                .add_client_bytes(inner.cfg.tcp_port, client_id, 0, data.len() as u64);
            true
        }
        Err(_) => false,
    }
}

fn client_handler(inner: &Arc<PortInner>, mut stream: TcpStream, client_id: &str) {
    let tcp_port = inner.cfg.tcp_port;
    log::info!("CLIENT [{tcp_port}][{client_id}]: Connected.");
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let (reply_tx, reply_rx) = bounded::<SerialResult>(2);
    let mut recv_buffer: Vec<u8> = Vec::new();
    let mut next_request_id: u64 = 1;
    let mut last_activity = Instant::now();
    let idle_limit = Duration::from_secs_f64(inner.cfg.client_idle_timeout_sec.max(0.0));
    let mut chunk = [0u8; 4096];

    'outer: while !inner.stopping() {
        if !idle_limit.is_zero() && last_activity.elapsed() > idle_limit {
            log::info!(
                "CLIENT [{tcp_port}][{client_id}]: Idle timeout ({:.0}s)",
                idle_limit.as_secs_f64()
            );
            break;
        }
        let n = match stream.read(&mut chunk) {
            Ok(0) => {
                log::info!("CLIENT [{tcp_port}][{client_id}]: Client disconnected.");
                break;
            }
            Ok(n) => n,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                continue
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                log::info!("CLIENT [{tcp_port}][{client_id}]: Socket error: {e}");
                break;
            }
        };
        last_activity = Instant::now();
        recv_buffer.extend_from_slice(&chunk[..n]);
        inner
            .shared
            .add_client_bytes(tcp_port, client_id, n as u64, 0);

        for (payload, meta) in inner.bridge.extract_requests(&mut recv_buffer) {
            let request_id = next_request_id;
            next_request_id += 1;
            drain_reply_queue(&reply_rx);
            let job = SerialJob {
                request_id,
                reply: reply_tx.clone(),
                payload,
                meta,
            };
            if inner
                .jobs_tx
                .send_timeout(job, Duration::from_secs(2))
                .is_err()
            {
                inner.shared.bump(tcp_port, Counter::QueueFull);
                match inner.bridge.on_queue_full(&meta) {
                    Some(fallback) => {
                        if !send_to_client(inner, &mut stream, client_id, &fallback) {
                            break 'outer;
                        }
                        continue;
                    }
                    None => {
                        log::warn!(
                            "CLIENT [{tcp_port}][{client_id}]: Queue full; closing connection."
                        );
                        break 'outer;
                    }
                }
            }

            let result = wait_for_result(
                &reply_rx,
                request_id,
                inner.bridge.request_timeout(),
                &inner.shared,
                tcp_port,
            );
            let Some(result) = result else {
                match inner.bridge.on_timeout(&meta) {
                    Some(fallback) => {
                        if !send_to_client(inner, &mut stream, client_id, &fallback) {
                            break 'outer;
                        }
                    }
                    None => log::warn!(
                        "CLIENT [{tcp_port}][{client_id}]: Timeout; no response body (protocol={}).",
                        inner.cfg.protocol
                    ),
                }
                continue;
            };
            match result.data {
                Some(data) if !data.is_empty() => {
                    if !send_to_client(inner, &mut stream, client_id, &data) {
                        break 'outer;
                    }
                    last_activity = Instant::now();
                }
                _ => {
                    if inner.cfg.protocol == Protocol::Modbus {
                        // The executor always returns an exception ADU for Modbus;
                        // build one if it is somehow missing.
                        if let Some(fallback) = inner.bridge.on_timeout(&meta) {
                            if !send_to_client(inner, &mut stream, client_id, &fallback) {
                                break 'outer;
                            }
                        }
                    }
                }
            }
        }
    }
    log::info!("CLIENT [{tcp_port}][{client_id}]: Cleaning up.");
    let _ = stream.shutdown(Shutdown::Both);
}
