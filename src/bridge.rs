//! Protocol adapters: Modbus TCP <-> RTU, and a terminator-framed opaque bridge.

use std::io;
use std::thread;
use std::time::{Duration, Instant};

use crate::config::{PortConfig, Protocol};
use crate::modbus::{
    append_modbus_crc, build_modbus_exception_tcp, extract_modbus_tcp_frames,
    extract_terminated_frames, find, read_modbus_rtu_response, rtu_adu_to_tcp, rtu_silence,
    tcp_adu_to_rtu, verify_modbus_crc, MODBUS_EXC_GATEWAY_PATH_UNAVAILABLE,
    MODBUS_EXC_GATEWAY_TARGET_FAILED,
};
use crate::serial_io::{read_waiting_bytes, SerialIo, SERIAL_POLL};
use crate::status::{Counter, Shared};

/// Request details needed to build a Modbus reply. Empty for the generic bridge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Meta {
    pub transaction_id: u16,
    pub unit_id: u8,
    pub function_code: u8,
}

/// Result of one serial transaction: bytes for the TCP client (if any) and an
/// error tag for logs. An `Err` means the port itself failed and must be reopened.
pub type ExecResult = io::Result<(Option<Vec<u8>>, Option<String>)>;

#[derive(Debug, Clone)]
pub struct Bridge {
    cfg: PortConfig,
    silence: Duration,
}

impl Bridge {
    pub fn new(cfg: PortConfig) -> Self {
        let silence = rtu_silence(cfg.baudrate, cfg.rtu_silence_ms);
        Bridge { cfg, silence }
    }

    pub fn protocol(&self) -> Protocol {
        self.cfg.protocol
    }

    pub fn active_serial_status(&self) -> &'static str {
        match self.cfg.protocol {
            Protocol::Modbus => "Modbus Serial Active",
            Protocol::Generic => "Serial Active",
        }
    }

    /// How long a TCP client waits for the serial executor.
    pub fn request_timeout(&self) -> Duration {
        let secs = match self.cfg.protocol {
            Protocol::Modbus => self.cfg.modbus_timeout_sec + 1.0,
            Protocol::Generic => self.cfg.serial_read_timeout_sec + 2.0,
        };
        Duration::from_secs_f64(secs)
    }

    /// Complete requests from a client's receive buffer.
    pub fn extract_requests(&self, buffer: &mut Vec<u8>) -> Vec<(Vec<u8>, Meta)> {
        match self.cfg.protocol {
            Protocol::Modbus => extract_modbus_tcp_frames(buffer)
                .into_iter()
                .filter_map(|tcp_adu| match tcp_adu_to_rtu(&tcp_adu) {
                    Some((rtu, transaction_id, unit_id)) => {
                        let function_code = tcp_adu.get(7).copied().unwrap_or(0);
                        Some((
                            rtu,
                            Meta {
                                transaction_id,
                                unit_id,
                                function_code,
                            },
                        ))
                    }
                    None => {
                        log::warn!("Invalid Modbus TCP ADU discarded: {:02X?}", tcp_adu);
                        None
                    }
                })
                .collect(),
            Protocol::Generic => {
                let (frames, overflowed) = extract_terminated_frames(
                    buffer,
                    &self.cfg.request_terminator,
                    self.cfg.max_frame_buffer,
                );
                if overflowed {
                    log::warn!("Generic TCP buffer overflow; discarded.");
                }
                frames.into_iter().map(|f| (f, Meta::default())).collect()
            }
        }
    }

    fn modbus_exception(&self, meta: &Meta, code: u8) -> Option<Vec<u8>> {
        match self.cfg.protocol {
            Protocol::Modbus => Some(build_modbus_exception_tcp(
                meta.transaction_id,
                meta.unit_id,
                meta.function_code,
                code,
            )),
            // Generic: no reply body; the caller closes or keeps the connection.
            Protocol::Generic => None,
        }
    }

    pub fn on_queue_full(&self, meta: &Meta) -> Option<Vec<u8>> {
        self.modbus_exception(meta, MODBUS_EXC_GATEWAY_PATH_UNAVAILABLE)
    }

    pub fn on_timeout(&self, meta: &Meta) -> Option<Vec<u8>> {
        self.modbus_exception(meta, MODBUS_EXC_GATEWAY_TARGET_FAILED)
    }

    pub fn on_serial_unavailable(&self, meta: &Meta) -> Option<Vec<u8>> {
        self.on_queue_full(meta)
    }

    /// Send one request on the serial port and read the reply.
    pub fn execute(
        &self,
        ser: &mut dyn SerialIo,
        payload: &[u8],
        meta: &Meta,
        shared: &Shared,
    ) -> ExecResult {
        match self.cfg.protocol {
            Protocol::Modbus => self.execute_modbus(ser, payload, meta, shared),
            Protocol::Generic => self.execute_generic(ser, payload, shared),
        }
    }

    fn execute_modbus(
        &self,
        ser: &mut dyn SerialIo,
        payload: &[u8],
        meta: &Meta,
        shared: &Shared,
    ) -> ExecResult {
        let tcp_port = self.cfg.tcp_port;
        let wire_request = match self.cfg.force_unit_id {
            Some(id) if payload.len() >= 3 => {
                let mut body = vec![id];
                body.extend_from_slice(&payload[1..payload.len() - 2]);
                append_modbus_crc(&body)
            }
            _ => payload.to_vec(),
        };

        ser.clear_input()?;
        ser.write_all(&wire_request)?;
        ser.flush()?;

        let timeout = Duration::from_secs_f64(self.cfg.modbus_timeout_sec);
        let response = read_modbus_rtu_response(ser, timeout, self.silence)?;
        if let Some(mut rtu) = response.clone() {
            if verify_modbus_crc(&rtu) {
                if self.cfg.force_unit_id.is_some() && rtu.len() >= 3 {
                    let mut body = vec![meta.unit_id];
                    body.extend_from_slice(&rtu[1..rtu.len() - 2]);
                    rtu = append_modbus_crc(&body);
                }
                return match rtu_adu_to_tcp(&rtu, meta.transaction_id) {
                    Some(tcp) => Ok((Some(tcp), None)),
                    None => {
                        shared.bump(tcp_port, Counter::CrcErrors);
                        Ok((
                            self.modbus_exception(meta, MODBUS_EXC_GATEWAY_TARGET_FAILED),
                            Some("rtu_to_tcp failed".into()),
                        ))
                    }
                };
            }
        }
        if response.is_some() {
            shared.bump(tcp_port, Counter::CrcErrors);
        }
        shared.bump(tcp_port, Counter::Timeouts);
        Ok((
            self.modbus_exception(meta, MODBUS_EXC_GATEWAY_TARGET_FAILED),
            Some("no/invalid RTU response".into()),
        ))
    }

    fn execute_generic(
        &self,
        ser: &mut dyn SerialIo,
        payload: &[u8],
        shared: &Shared,
    ) -> ExecResult {
        ser.clear_input()?;
        ser.write_all(payload)?;
        // A failed flush is not fatal: the bytes are queued in the driver.
        let _ = ser.flush();
        let raw = self.read_until_terminator(ser)?;
        if raw.is_empty() {
            shared.bump(self.cfg.tcp_port, Counter::Timeouts);
            return Ok((None, Some("empty serial response".into())));
        }
        Ok((Some(raw), None))
    }

    /// Read up to and including the response terminator, or until the timeout.
    /// A reply without a terminator by the deadline is returned as received.
    fn read_until_terminator(&self, ser: &mut dyn SerialIo) -> io::Result<Vec<u8>> {
        let term = &self.cfg.response_terminator;
        let deadline = Instant::now() + Duration::from_secs_f64(self.cfg.serial_read_timeout_sec);
        let mut buf = Vec::new();
        loop {
            let chunk = read_waiting_bytes(ser)?;
            if !chunk.is_empty() {
                let search_from = buf.len().saturating_sub(term.len().saturating_sub(1));
                buf.extend_from_slice(&chunk);
                if !term.is_empty() {
                    if let Some(idx) = find(&buf[search_from..], term) {
                        buf.truncate(search_from + idx + term.len());
                        return Ok(buf);
                    }
                }
                if buf.len() >= self.cfg.max_frame_buffer {
                    return Ok(buf);
                }
                continue;
            }
            if Instant::now() >= deadline {
                return Ok(buf);
            }
            thread::sleep(SERIAL_POLL);
        }
    }
}
