//! Simulated serial devices for tests and the `simulate` example: a Modbus RTU
//! slave and a terminator-framed text device (like a Seplos BMS). Replies
//! arrive after a delay and in several chunks, like a real RS-485 adapter.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::config::PortConfig;
use crate::modbus::{append_modbus_crc, verify_modbus_crc};
use crate::serial_io::{SerialIo, SerialOpener};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimKind {
    /// Modbus RTU slave. Holding/input register N reads as N (wrapping).
    Modbus { unit_id: u8 },
    /// Replies `~ACK` + request (without its first byte), ending with `\r`.
    Text,
}

/// Knobs a test can turn while the gateway runs.
#[derive(Debug, Default)]
pub struct SimState {
    pub unplugged: bool,
    pub corrupt_crc: bool,
    pub silent: bool,
    pub open_failures_left: u32,
    pub opens: u32,
    pub requests: Vec<Vec<u8>>,
}

pub type SimHandle = Arc<Mutex<SimState>>;

pub struct SimDevice {
    kind: SimKind,
    state: SimHandle,
    first_byte_delay: Duration,
    pending: VecDeque<(Instant, Vec<u8>)>,
    rx: Vec<u8>,
    tx: Vec<u8>,
}

fn unplugged_err() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "device unplugged (simulated)")
}

impl SimDevice {
    fn lock(&self) -> std::sync::MutexGuard<'_, SimState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn pump(&mut self) {
        let now = Instant::now();
        while let Some((at, _)) = self.pending.front() {
            if *at > now {
                break;
            }
            let (_, bytes) = self.pending.pop_front().unwrap();
            self.rx.extend_from_slice(&bytes);
        }
    }

    fn schedule(&mut self, reply: Vec<u8>) {
        // First chunk after the device's think time, then two more 3 ms apart.
        let start = Instant::now() + self.first_byte_delay;
        let cut1 = reply.len() / 3;
        let cut2 = 2 * reply.len() / 3;
        let parts = [&reply[..cut1], &reply[cut1..cut2], &reply[cut2..]];
        for (i, part) in parts.iter().enumerate() {
            if !part.is_empty() {
                self.pending
                    .push_back((start + Duration::from_millis(3 * i as u64), part.to_vec()));
            }
        }
    }

    fn modbus_reply(unit_id: u8, frame: &[u8]) -> Option<Vec<u8>> {
        if frame.len() < 4 || !verify_modbus_crc(frame) || frame[0] != unit_id {
            return None;
        }
        let fc = frame[1];
        let body = match fc {
            0x03 | 0x04 if frame.len() == 8 => {
                let addr = u16::from_be_bytes([frame[2], frame[3]]);
                let count = u16::from_be_bytes([frame[4], frame[5]]).min(125);
                let mut b = vec![unit_id, fc, (count * 2) as u8];
                for i in 0..count {
                    b.extend_from_slice(&addr.wrapping_add(i).to_be_bytes());
                }
                b
            }
            0x06 if frame.len() == 8 => frame[..6].to_vec(),
            _ => vec![unit_id, fc | 0x80, 0x01],
        };
        Some(append_modbus_crc(&body))
    }
}

impl SerialIo for SimDevice {
    fn bytes_to_read(&mut self) -> io::Result<usize> {
        if self.lock().unplugged {
            return Err(unplugged_err());
        }
        self.pump();
        Ok(self.rx.len())
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.lock().unplugged {
            return Err(unplugged_err());
        }
        self.pump();
        let n = buf.len().min(self.rx.len());
        buf[..n].copy_from_slice(&self.rx[..n]);
        self.rx.drain(..n);
        Ok(n)
    }

    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        let (silent, corrupt) = {
            let mut st = self.lock();
            if st.unplugged {
                return Err(unplugged_err());
            }
            st.requests.push(data.to_vec());
            (st.silent, st.corrupt_crc)
        };
        self.tx.extend_from_slice(data);
        let request = std::mem::take(&mut self.tx);
        if silent {
            return Ok(());
        }
        let reply = match self.kind {
            SimKind::Modbus { unit_id } => Self::modbus_reply(unit_id, &request),
            SimKind::Text => {
                let mut r = b"~ACK".to_vec();
                r.extend_from_slice(request.get(1..).unwrap_or_default());
                if !r.ends_with(b"\r") {
                    r.push(b'\r');
                }
                Some(r)
            }
        };
        if let Some(mut reply) = reply {
            if corrupt {
                if let Some(last) = reply.last_mut() {
                    *last ^= 0xFF;
                }
            }
            self.schedule(reply);
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.lock().unplugged {
            return Err(unplugged_err());
        }
        Ok(())
    }

    fn clear_input(&mut self) -> io::Result<()> {
        if self.lock().unplugged {
            return Err(unplugged_err());
        }
        self.pump();
        self.rx.clear();
        Ok(())
    }
}

/// Opens simulated devices by `serial_port_path`.
#[derive(Default)]
pub struct SimOpener {
    devices: Mutex<HashMap<String, (SimKind, SimHandle, Duration)>>,
}

impl SimOpener {
    pub fn new() -> Arc<SimOpener> {
        Arc::new(SimOpener::default())
    }

    /// Add a device at `path`; returns a handle to control it.
    pub fn add(&self, path: &str, kind: SimKind, first_byte_delay: Duration) -> SimHandle {
        let handle: SimHandle = Arc::new(Mutex::new(SimState::default()));
        self.devices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.to_string(), (kind, handle.clone(), first_byte_delay));
        handle
    }
}

impl SerialOpener for SimOpener {
    fn open(&self, cfg: &PortConfig) -> Result<Box<dyn SerialIo>, String> {
        let devices = self.devices.lock().unwrap_or_else(|e| e.into_inner());
        let Some((kind, handle, delay)) = devices.get(&cfg.serial_port_path) else {
            return Err(format!(
                "could not open port '{}': no such device (simulated)",
                cfg.serial_port_path
            ));
        };
        {
            let mut st = handle.lock().unwrap_or_else(|e| e.into_inner());
            if st.unplugged {
                return Err(format!(
                    "could not open port '{}': unplugged (simulated)",
                    cfg.serial_port_path
                ));
            }
            if st.open_failures_left > 0 {
                st.open_failures_left -= 1;
                return Err(format!(
                    "could not open port '{}': busy (simulated)",
                    cfg.serial_port_path
                ));
            }
            st.opens += 1;
        }
        Ok(Box::new(SimDevice {
            kind: *kind,
            state: handle.clone(),
            first_byte_delay: *delay,
            pending: VecDeque::new(),
            rx: Vec::new(),
            tx: Vec::new(),
        }))
    }
}
