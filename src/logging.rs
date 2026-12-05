//! Rotating file log (5 MB x 5 backups) plus stderr, through the `log` facade.
//! Line format matches the Python version's `gateway.log`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use log::{Level, LevelFilter, Log, Metadata, Record};

pub const DEFAULT_LOG_FILE: &str = "gateway.log";
const MAX_BYTES: u64 = 5 * 1024 * 1024;
const BACKUPS: u32 = 5;

struct FileSink {
    path: PathBuf,
    file: File,
    size: u64,
}

impl FileSink {
    fn open(path: &Path) -> io::Result<FileSink> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(FileSink {
            path: path.to_path_buf(),
            file,
            size,
        })
    }

    fn write_line(&mut self, line: &str) {
        if self.size + line.len() as u64 > MAX_BYTES && self.size > 0 {
            self.rotate();
        }
        if self.file.write_all(line.as_bytes()).is_ok() {
            self.size += line.len() as u64;
        }
    }

    fn rotate(&mut self) {
        let name = |i: u32| PathBuf::from(format!("{}.{i}", self.path.display()));
        let _ = fs::remove_file(name(BACKUPS));
        for i in (1..BACKUPS).rev() {
            let _ = fs::rename(name(i), name(i + 1));
        }
        // Rust opens files with delete-sharing on Windows, so the open log can be renamed.
        let _ = fs::rename(&self.path, name(1));
        if let Ok(f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            self.file = f;
            self.size = f_len(&self.file);
        }
    }
}

fn f_len(f: &File) -> u64 {
    f.metadata().map(|m| m.len()).unwrap_or(0)
}

struct GatewayLogger {
    file_level: AtomicUsize,
    console_level: AtomicUsize,
    file: Mutex<Option<FileSink>>,
}

fn level_to_usize(l: LevelFilter) -> usize {
    l as usize
}

fn usize_to_level(v: usize) -> LevelFilter {
    match v {
        0 => LevelFilter::Off,
        1 => LevelFilter::Error,
        2 => LevelFilter::Warn,
        3 => LevelFilter::Info,
        4 => LevelFilter::Debug,
        _ => LevelFilter::Trace,
    }
}

impl Log for GatewayLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        let max = usize_to_level(
            self.file_level
                .load(Ordering::Relaxed)
                .max(self.console_level.load(Ordering::Relaxed)),
        );
        metadata.level() <= max
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S,%3f");
        let level = match record.level() {
            Level::Error => "ERROR",
            Level::Warn => "WARNING",
            Level::Info => "INFO",
            Level::Debug => "DEBUG",
            Level::Trace => "TRACE",
        };
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("unnamed");
        let target = record
            .target()
            .replace("tcp_serial_modbus_gateway", "TCPModbusGateway");
        let line = format!(
            "{ts} - {level} - {thread_name} - {target} - {}\n",
            record.args()
        );

        if record.level() <= usize_to_level(self.file_level.load(Ordering::Relaxed)) {
            if let Ok(mut guard) = self.file.lock() {
                if let Some(sink) = guard.as_mut() {
                    sink.write_line(&line);
                }
            }
        }
        if record.level() <= usize_to_level(self.console_level.load(Ordering::Relaxed)) {
            let _ = io::stderr().write_all(line.as_bytes());
        }
    }

    fn flush(&self) {
        if let Ok(mut guard) = self.file.lock() {
            if let Some(sink) = guard.as_mut() {
                let _ = sink.file.flush();
            }
        }
    }
}

static LOGGER: OnceLock<GatewayLogger> = OnceLock::new();

fn logger() -> &'static GatewayLogger {
    LOGGER.get_or_init(|| GatewayLogger {
        file_level: AtomicUsize::new(level_to_usize(LevelFilter::Info)),
        console_level: AtomicUsize::new(level_to_usize(LevelFilter::Info)),
        file: Mutex::new(None),
    })
}

pub fn parse_level(name: &str) -> LevelFilter {
    match name.trim().to_uppercase().as_str() {
        "DEBUG" => LevelFilter::Debug,
        "TRACE" => LevelFilter::Trace,
        "WARNING" | "WARN" => LevelFilter::Warn,
        "ERROR" | "CRITICAL" => LevelFilter::Error,
        _ => LevelFilter::Info,
    }
}

/// Install the logger (once) and set levels and the log file.
///
/// The console shows WARNING and above while the live status screen is up,
/// INFO and above otherwise (same as the Python version).
pub fn setup(level: LevelFilter, log_file: Option<&Path>, status_screen: bool) {
    let lg = logger();
    let _ = log::set_logger(lg);
    let console = if status_screen {
        LevelFilter::Warn
    } else {
        LevelFilter::Info
    };
    lg.file_level
        .store(level_to_usize(level), Ordering::Relaxed);
    lg.console_level
        .store(level_to_usize(console), Ordering::Relaxed);
    log::set_max_level(level.max(console));

    if let Some(path) = log_file {
        let sink = FileSink::open(path).or_else(|e| {
            let fallback = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("gateway_fallback.log")))
                .unwrap_or_else(|| PathBuf::from("gateway_fallback.log"));
            eprintln!(
                "WARNING: Could not write '{}' ({e}); using '{}'.",
                path.display(),
                fallback.display()
            );
            FileSink::open(&fallback)
        });
        match sink {
            Ok(s) => *lg.file.lock().unwrap_or_else(|e| e.into_inner()) = Some(s),
            Err(e) => eprintln!("CRITICAL: File logging unavailable ({e}). Console only."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_keeps_backups() {
        let dir = std::env::temp_dir().join(format!("gw-log-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gateway.log");
        let mut sink = FileSink::open(&path).unwrap();
        let line = "x".repeat(1024 * 1024) + "\n";
        for _ in 0..12 {
            sink.write_line(&line);
        }
        drop(sink);
        assert!(path.exists());
        assert!(dir.join("gateway.log.1").exists());
        assert!(dir.join("gateway.log.2").exists());
        assert!(fs::metadata(&path).unwrap().len() <= MAX_BYTES);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn levels() {
        assert_eq!(parse_level("debug"), LevelFilter::Debug);
        assert_eq!(parse_level("WARNING"), LevelFilter::Warn);
        assert_eq!(parse_level("CRITICAL"), LevelFilter::Error);
        assert_eq!(parse_level("junk"), LevelFilter::Info);
    }
}
