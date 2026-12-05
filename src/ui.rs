//! Live console status table (q = quit, r = reload). Pure Rust via crossterm:
//! works in Windows Terminal, the classic Windows console, Linux and macOS
//! terminals without curses.

use std::io::{self, Write};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::style::{Attribute, Color, Print, ResetColor, SetAttribute, SetForegroundColor};
use crossterm::terminal::{self, ClearType};
use crossterm::{cursor, execute, queue};

use crate::status::{PortStatus, Shared};

pub const TITLE: &str = "--- TCP Serial Modbus Gateway (q=quit r=reload) ---";

const COLUMNS: [(&str, usize); 8] = [
    ("TCP", 5),
    ("Name", 18),
    ("Proto", 14),
    ("Serial", 12),
    ("Clients", 4),
    ("RxB", 8),
    ("TxB", 8),
    ("Status", 48),
];

fn clip(value: &str, width: usize) -> String {
    let mut s: String = value.chars().take(width).collect();
    let len = s.chars().count();
    if len < width {
        s.push_str(&" ".repeat(width - len));
    }
    s
}

fn row_values(tcp_port: u16, data: &PortStatus) -> [String; 8] {
    [
        tcp_port.to_string(),
        data.name.clone(),
        data.protocol.clone(),
        data.rtu_port.clone(),
        data.connected_clients.to_string(),
        data.bytes_received.to_string(),
        data.bytes_sent.to_string(),
        data.display_status(),
    ]
}

/// Plain-text table, used for tests and as the screen content.
pub fn render_plain_status(shared: &Shared) -> String {
    let header: Vec<String> = COLUMNS.iter().map(|(n, w)| clip(n, *w)).collect();
    let header = header.join(" ");
    let mut lines = vec![
        TITLE.to_string(),
        String::new(),
        header.clone(),
        "-".repeat(header.len()),
    ];
    let snap = shared.snapshot();
    if snap.is_empty() {
        lines.push("No servers configured...".into());
    } else {
        for (port, data) in &snap {
            let values = row_values(*port, data);
            let cells: Vec<String> = values
                .iter()
                .zip(COLUMNS.iter())
                .map(|(v, (_, w))| clip(v, *w))
                .collect();
            lines.push(cells.join(" "));
        }
    }
    lines.push(String::new());
    lines.push("q = quit    r = reload    Ctrl+C = stop".into());
    lines.join("\n")
}

fn status_color(status: &str) -> Color {
    let s = status.to_lowercase();
    if ["active", "serial ok"].iter().any(|k| s.contains(k)) {
        Color::Green
    } else if ["reconnect", "down", "connecting"]
        .iter()
        .any(|k| s.contains(k))
    {
        Color::Yellow
    } else if [
        "err", "fail", "n/a", "bad", "stop", "disabled", "timeout", "crash",
    ]
    .iter()
    .any(|k| s.contains(k))
    {
        Color::Red
    } else if s.contains("listen") {
        Color::Green
    } else {
        Color::White
    }
}

fn draw(out: &mut impl Write, shared: &Shared) -> io::Result<()> {
    let (cols, rows) = terminal::size().unwrap_or((120, 30));
    let (cols, rows) = (cols as usize, rows as usize);
    queue!(out, cursor::MoveTo(0, 0), terminal::Clear(ClearType::All))?;
    if cols > TITLE.len() {
        queue!(
            out,
            cursor::MoveTo(((cols - TITLE.len()) / 2) as u16, 0),
            SetAttribute(Attribute::Reverse),
            Print(TITLE),
            SetAttribute(Attribute::Reset)
        )?;
    }
    let mut x = 1usize;
    for (name, width) in COLUMNS {
        if x + width < cols {
            queue!(
                out,
                cursor::MoveTo(x as u16, 2),
                SetForegroundColor(Color::Green),
                Print(clip(name, width)),
                ResetColor
            )?;
        }
        x += width + 1;
    }
    if cols > 1 && rows > 3 {
        queue!(out, cursor::MoveTo(0, 3), Print("-".repeat(cols - 1)))?;
    }

    let snap = shared.snapshot();
    let mut row = 4usize;
    if snap.is_empty() {
        queue!(
            out,
            cursor::MoveTo(1, row as u16),
            Print("No servers configured...")
        )?;
    }
    for (port, data) in &snap {
        if row + 1 >= rows {
            queue!(
                out,
                cursor::MoveTo(1, row as u16),
                SetForegroundColor(Color::Red),
                Print("... (more)"),
                ResetColor
            )?;
            break;
        }
        let values = row_values(*port, data);
        let mut x = 1usize;
        for (i, (name, width)) in COLUMNS.iter().enumerate() {
            let color = match *name {
                "Clients" | "RxB" | "TxB" => Color::Cyan,
                "Status" => status_color(&values[i]),
                _ => Color::White,
            };
            if x + width < cols {
                queue!(
                    out,
                    cursor::MoveTo(x as u16, row as u16),
                    SetForegroundColor(color),
                    Print(clip(&values[i], *width)),
                    ResetColor
                )?;
            }
            x += width + 1;
        }
        row += 1;
    }
    if rows > row + 2 {
        queue!(
            out,
            cursor::MoveTo(1, (row + 1) as u16),
            Print("q = quit    r = reload    Ctrl+C = stop")
        )?;
    }
    out.flush()
}

/// Restores the terminal even if the UI thread panics.
struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> io::Result<TerminalGuard> {
        terminal::enable_raw_mode()?;
        let mut out = io::stdout();
        if let Err(e) = execute!(out, terminal::EnterAlternateScreen, cursor::Hide) {
            let _ = terminal::disable_raw_mode();
            return Err(e);
        }
        Ok(TerminalGuard)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut out = io::stdout();
        let _ = execute!(out, cursor::Show, terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

/// Run the status screen until quit. Returns an error if the terminal cannot be used.
pub fn run_status_ui(shared: Arc<Shared>) -> io::Result<()> {
    let _guard = TerminalGuard::enter()?;
    let mut out = io::stdout();
    while !shared.console_stop.load(Ordering::SeqCst) {
        if let Err(e) = draw(&mut out, &shared) {
            log::debug!("Status redraw failed: {e}");
        }
        if event::poll(Duration::from_millis(500))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Release {
                    continue;
                }
                let ctrl_c = key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'));
                match key.code {
                    KeyCode::Char('q') | KeyCode::Char('Q') => {
                        log::info!("Console 'q' pressed, signaling shutdown.");
                        shared.request_stop();
                        break;
                    }
                    _ if ctrl_c => {
                        log::info!("Ctrl+C pressed, signaling shutdown.");
                        shared.request_stop();
                        break;
                    }
                    KeyCode::Char('r') | KeyCode::Char('R') => {
                        log::info!("Console 'r' pressed, requesting config reload.");
                        shared.reload_requested.store(true, Ordering::SeqCst);
                    }
                    _ => {}
                }
            }
        }
    }
    log::info!("Status UI loop finished.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_table() {
        let shared = Shared::new();
        assert!(render_plain_status(&shared).contains("No servers configured..."));
        shared.init_port(
            5022,
            "Seplos_BMS_GatewayPort_LongName",
            "generic_request_response",
            "COM4",
        );
        let text = render_plain_status(&shared);
        assert!(text.contains("5022"));
        assert!(text.contains("Seplos_BMS_Gateway"));
        assert!(!text.contains("LongName"));
        assert!(text.contains("Initializing"));
    }

    #[test]
    fn colors() {
        assert_eq!(status_color("Listen | Modbus Serial Active"), Color::Green);
        assert_eq!(
            status_color("Listen | Serial Down, reconnect in 3s"),
            Color::Yellow
        );
        assert_eq!(status_color("TCP Bind Error"), Color::Red);
    }
}
