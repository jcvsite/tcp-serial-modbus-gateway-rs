//! TCP Serial Modbus Gateway: process orchestration (ports, health HTTP,
//! status screen, config hot-reload, shutdown).

use std::io::{self, BufRead, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use tcp_serial_modbus_gateway::config::{
    config_fingerprint, load_configs, GatewayConfig, PortConfig,
};
use tcp_serial_modbus_gateway::health::HealthServer;
use tcp_serial_modbus_gateway::logging::{self, parse_level, DEFAULT_LOG_FILE};
use tcp_serial_modbus_gateway::runtime::PortRuntime;
use tcp_serial_modbus_gateway::serial_io::{
    describe_available_ports, SerialOpener, SystemSerialOpener,
};
use tcp_serial_modbus_gateway::status::Shared;
use tcp_serial_modbus_gateway::{ui, VERSION};

const HELP: &str = "\
TCP Serial Modbus Gateway

Shares serial (RS-232/RS-485) devices over TCP: Modbus TCP <-> Modbus RTU,
or a terminator-framed bridge for text protocols such as the Seplos BMS.

USAGE:
    tcp-serial-modbus-gateway [OPTIONS]

OPTIONS:
    -c, --config <PATH>     Config file (default: GATEWAY_CONFIG, else config.ini
                            in the current folder, else next to the program)
        --no-ui             No status screen (service / headless mode)
        --health-port <N>   Override health HTTP port (0 disables it)
        --list-ports        List the serial ports on this computer and exit
    -V, --version           Print the version and exit
    -h, --help              Print this help and exit

KEYS (status screen):
    q  quit      r  reload config.ini      Ctrl+C  stop
";

#[derive(Debug, Default)]
struct Args {
    config: Option<PathBuf>,
    no_ui: bool,
    health_port: Option<u16>,
    list_ports: bool,
}

enum ArgsOutcome {
    Run(Args),
    Exit(ExitCode),
}

fn parse_args(argv: &[String]) -> ArgsOutcome {
    let mut args = Args::default();
    let mut i = 0;
    while i < argv.len() {
        let a = argv[i].as_str();
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a, None),
        };
        let mut value = |name: &str| -> Option<String> {
            if let Some(v) = inline.clone() {
                return Some(v);
            }
            i += 1;
            let v = argv.get(i).cloned();
            if v.is_none() {
                eprintln!("error: {name} needs a value. See --help.");
            }
            v
        };
        match flag {
            "-h" | "--help" => {
                print!("{HELP}");
                return ArgsOutcome::Exit(ExitCode::SUCCESS);
            }
            "-V" | "--version" => {
                println!("tcp-serial-modbus-gateway {VERSION}");
                return ArgsOutcome::Exit(ExitCode::SUCCESS);
            }
            "--no-ui" => args.no_ui = true,
            "--list-ports" => args.list_ports = true,
            "-c" | "--config" => match value("--config") {
                Some(v) => args.config = Some(PathBuf::from(v)),
                None => return ArgsOutcome::Exit(ExitCode::from(2)),
            },
            "--health-port" => match value("--health-port").map(|v| v.parse::<u16>()) {
                Some(Ok(p)) => args.health_port = Some(p),
                Some(Err(_)) => {
                    eprintln!("error: --health-port must be 0..65535");
                    return ArgsOutcome::Exit(ExitCode::from(2));
                }
                None => return ArgsOutcome::Exit(ExitCode::from(2)),
            },
            other => {
                eprintln!("error: unknown option '{other}'. See --help.");
                return ArgsOutcome::Exit(ExitCode::from(2));
            }
        }
        i += 1;
    }
    ArgsOutcome::Run(args)
}

/// Explicit path, else GATEWAY_CONFIG, else ./config.ini if present, else
/// config.ini next to the executable (double-click and service starts).
fn resolve_config_path(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(p) = explicit {
        return p;
    }
    if let Ok(env) = std::env::var("GATEWAY_CONFIG") {
        if !env.trim().is_empty() {
            return PathBuf::from(env);
        }
    }
    let cwd_config = PathBuf::from("config.ini");
    if cwd_config.exists() {
        return cwd_config;
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("config.ini")))
        .unwrap_or(cwd_config)
}

/// gateway.log lives next to the config file.
fn log_path_for(config_path: &Path) -> PathBuf {
    match config_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(DEFAULT_LOG_FILE),
        _ => PathBuf::from(DEFAULT_LOG_FILE),
    }
}

struct App {
    config_path: PathBuf,
    no_ui: bool,
    health_override: Option<u16>,
    shared: Arc<Shared>,
    opener: Arc<dyn SerialOpener>,
    gateway: Option<GatewayConfig>,
    ports: Vec<PortConfig>,
    runtimes: Vec<PortRuntime>,
    health: Option<HealthServer>,
    fingerprint: Option<(SystemTime, u64)>,
}

impl App {
    fn health_port(&self, g: &GatewayConfig) -> u16 {
        self.health_override.unwrap_or(g.health_http_port)
    }

    fn load(&mut self) -> bool {
        match load_configs(&self.config_path, true) {
            Ok((g, ports)) => {
                self.gateway = Some(g);
                self.ports = ports;
                self.fingerprint = config_fingerprint(&self.config_path);
                if self.ports.is_empty() {
                    log::error!(
                        "No valid [serial_port_*] sections in {}. Exiting.",
                        self.config_path.display()
                    );
                }
                !self.ports.is_empty()
            }
            Err(e) => {
                log::error!("{e}");
                false
            }
        }
    }

    fn start_ports(&mut self) {
        let Some(g) = self.gateway.clone() else {
            return;
        };
        self.shared.clear_all();
        self.runtimes.clear();
        for cfg in self.ports.clone() {
            let mut rt = PortRuntime::new(
                &g.listen_host,
                cfg.clone(),
                self.shared.clone(),
                self.opener.clone(),
            );
            match rt.start() {
                Ok(()) => {
                    log::info!(
                        "Started port {} ({}) -> {}",
                        cfg.tcp_port,
                        cfg.protocol,
                        cfg.serial_port_path
                    );
                    self.runtimes.push(rt);
                }
                Err(e) => log::error!("Failed to start port {}: {e}", cfg.tcp_port),
            }
        }
    }

    fn stop_ports(&mut self) {
        for mut rt in self.runtimes.drain(..) {
            rt.stop(Duration::from_secs(5));
        }
    }

    fn restart_health(&mut self, g: &GatewayConfig) {
        let wanted = self.health_port(g);
        let unchanged = self.health.as_ref().is_some_and(|h| {
            h.port == wanted && h.host == g.listen_host && h.allowed_hosts == g.health_allowed_hosts
        });
        if unchanged {
            return;
        }
        if let Some(mut h) = self.health.take() {
            h.stop();
        }
        if wanted > 0 {
            self.health = Some(HealthServer::start(
                &g.listen_host,
                wanted,
                g.health_allowed_hosts.clone(),
                self.shared.clone(),
            ));
        }
    }

    fn reload(&mut self) {
        log::info!(
            "Reloading configuration from {} ...",
            self.config_path.display()
        );
        self.shared.reload_requested.store(false, Ordering::SeqCst);
        let (g, ports) = match load_configs(&self.config_path, false) {
            Ok(v) => v,
            Err(e) => {
                log::error!("Reload aborted (keeping current config): {e}");
                self.fingerprint = config_fingerprint(&self.config_path);
                return;
            }
        };
        if ports.is_empty() {
            log::error!("Reload ignored: no valid ports in new config.");
            self.fingerprint = config_fingerprint(&self.config_path);
            return;
        }
        self.stop_ports();
        thread::sleep(Duration::from_millis(400));
        self.restart_health(&g);
        self.gateway = Some(g);
        self.ports = ports;
        self.fingerprint = config_fingerprint(&self.config_path);
        self.start_ports();
        log::info!("Reload complete: {} port(s).", self.runtimes.len());
    }

    fn run(&mut self) -> ExitCode {
        logging::setup(log::LevelFilter::Info, None, false);
        if !self.load() {
            return ExitCode::from(1);
        }
        let g = self.gateway.clone().expect("loaded");
        let mut use_ui = !self.no_ui;
        logging::setup(
            parse_level(&g.log_level),
            Some(&log_path_for(&self.config_path)),
            use_ui,
        );
        log::info!(
            "Gateway {VERSION} starting ({} port(s)), listen_host={}, config={}",
            self.ports.len(),
            g.listen_host,
            self.config_path.display()
        );

        let shared = self.shared.clone();
        if let Err(e) = ctrlc::set_handler(move || shared.request_stop()) {
            log::warn!("Ctrl+C handler not installed: {e}");
        }

        self.restart_health(&g);
        self.start_ports();
        if self.runtimes.is_empty() {
            log::error!("No port runtimes started. Exiting.");
            return ExitCode::from(1);
        }

        let mut ui_thread: Option<JoinHandle<io::Result<()>>> = None;
        if use_ui {
            let shared = self.shared.clone();
            ui_thread = thread::Builder::new()
                .name("StatusUI".into())
                .spawn(move || ui::run_status_ui(shared))
                .ok();
        }

        let reload_every = Duration::from_secs_f64(g.config_reload_sec.max(0.0));
        let mut last_poll = Instant::now();
        let mut warned_all_down = false;
        while !self.shared.stopping() {
            if self.shared.reload_requested.load(Ordering::SeqCst) {
                self.reload();
            }
            if !reload_every.is_zero() && last_poll.elapsed() >= reload_every {
                last_poll = Instant::now();
                let fp = config_fingerprint(&self.config_path);
                if fp.is_some() && self.fingerprint.is_some() && fp != self.fingerprint {
                    log::info!("Config file changed on disk; reloading.");
                    self.reload();
                }
            }
            if ui_thread.as_ref().map(|h| h.is_finished()).unwrap_or(false) {
                match ui_thread.take().map(|h| h.join()) {
                    Some(Ok(Ok(()))) => {
                        log::info!("Status UI stopped; shutting down.");
                        self.shared.request_stop();
                        break;
                    }
                    Some(Ok(Err(e))) => {
                        use_ui = false;
                        logging::setup(parse_level(&g.log_level), None, use_ui);
                        log::warn!("Status screen unavailable ({e}); continuing without it.");
                    }
                    _ => {
                        use_ui = false;
                        logging::setup(parse_level(&g.log_level), None, use_ui);
                        log::error!("Status screen crashed; continuing without it.");
                    }
                }
            }
            let all_down = self.runtimes.iter().all(|r| !r.is_alive());
            if all_down && !warned_all_down {
                log::warn!("All listeners stopped. Waiting for a config reload or Ctrl+C (process stays up).");
            }
            warned_all_down = all_down;
            thread::sleep(Duration::from_millis(250));
        }

        log::info!("--- Gateway Shutdown Sequence ---");
        self.shared.request_stop();
        if let Some(mut h) = self.health.take() {
            h.stop();
        }
        if let Some(h) = ui_thread.take() {
            let _ = h.join();
        }
        self.stop_ports();
        log::info!("Gateway shutdown complete.");
        log::logger().flush();
        ExitCode::SUCCESS
    }
}

/// Keep a double-clicked console window open long enough to read the error.
fn pause_if_interactive(interactive: bool) {
    if interactive && io::stdin().is_terminal() {
        eprintln!("\nPress Enter to close this window.");
        let mut line = String::new();
        let _ = io::stdin().lock().read_line(&mut line);
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&argv) {
        ArgsOutcome::Run(a) => a,
        ArgsOutcome::Exit(code) => return code,
    };
    if args.list_ports {
        let ports = describe_available_ports();
        if ports.is_empty() {
            println!("No serial ports found. Check the USB adapter and its driver.");
        } else {
            println!("Serial ports on this computer:");
            for p in ports {
                println!("  {p}");
            }
        }
        return ExitCode::SUCCESS;
    }

    let interactive = !args.no_ui && io::stdout().is_terminal();
    let mut app = App {
        config_path: resolve_config_path(args.config),
        no_ui: !interactive,
        health_override: args.health_port,
        shared: Shared::new(),
        opener: Arc::new(SystemSerialOpener),
        gateway: None,
        ports: Vec::new(),
        runtimes: Vec::new(),
        health: None,
        fingerprint: None,
    };
    let code = app.run();
    if code != ExitCode::SUCCESS {
        pause_if_interactive(interactive);
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn args() {
        let ArgsOutcome::Run(a) = parse_args(&s(&["-c", "x.ini", "--no-ui", "--health-port=0"]))
        else {
            panic!()
        };
        assert_eq!(a.config, Some(PathBuf::from("x.ini")));
        assert!(a.no_ui);
        assert_eq!(a.health_port, Some(0));
        assert!(matches!(parse_args(&s(&["--bogus"])), ArgsOutcome::Exit(_)));
        assert!(matches!(
            parse_args(&s(&["--health-port", "x"])),
            ArgsOutcome::Exit(_)
        ));
        assert!(matches!(
            parse_args(&s(&["--config"])),
            ArgsOutcome::Exit(_)
        ));
    }

    #[test]
    fn log_next_to_config() {
        assert_eq!(
            log_path_for(Path::new("config.ini")),
            PathBuf::from("gateway.log")
        );
        assert_eq!(
            log_path_for(Path::new("a/b/config.ini")),
            Path::new("a/b").join("gateway.log")
        );
    }
}
