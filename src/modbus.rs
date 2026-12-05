//! Modbus TCP <-> RTU helpers and stream framing.

use std::io;
use std::thread;
use std::time::{Duration, Instant};

use crate::serial_io::{read_waiting_bytes, SerialIo, SERIAL_POLL};

pub const MODBUS_EXC_GATEWAY_PATH_UNAVAILABLE: u8 = 0x0A;
pub const MODBUS_EXC_GATEWAY_TARGET_FAILED: u8 = 0x0B;

/// Largest Modbus TCP ADU: 7-byte MBAP + 253-byte PDU.
const MAX_TCP_ADU: usize = 260;
const MAX_RTU_RESPONSE: usize = 256;

pub fn modbus_crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= b as u16;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

pub fn append_modbus_crc(payload: &[u8]) -> Vec<u8> {
    let mut out = payload.to_vec();
    out.extend_from_slice(&modbus_crc16(payload).to_le_bytes());
    out
}

pub fn verify_modbus_crc(frame: &[u8]) -> bool {
    if frame.len() < 4 {
        return false;
    }
    let (body, crc) = frame.split_at(frame.len() - 2);
    modbus_crc16(body) == u16::from_le_bytes([crc[0], crc[1]])
}

/// Modbus RTU inter-frame silence (~3.5 character times, 11-bit characters),
/// with a 1.75 ms floor. `override_ms` > 0 wins.
pub fn rtu_silence(baudrate: u32, override_ms: Option<f64>) -> Duration {
    if let Some(ms) = override_ms {
        if ms > 0.0 {
            return Duration::from_secs_f64(ms / 1000.0);
        }
    }
    let baud = if baudrate == 0 {
        9600
    } else {
        baudrate.max(300)
    };
    let char_time = 11.0 / baud as f64;
    Duration::from_secs_f64((3.5 * char_time).max(0.00175))
}

/// Modbus TCP ADU -> (RTU frame with CRC, transaction id, unit id).
pub fn tcp_adu_to_rtu(tcp_adu: &[u8]) -> Option<(Vec<u8>, u16, u8)> {
    if tcp_adu.len() < 8 {
        return None;
    }
    let transaction_id = u16::from_be_bytes([tcp_adu[0], tcp_adu[1]]);
    let protocol_id = u16::from_be_bytes([tcp_adu[2], tcp_adu[3]]);
    let length = u16::from_be_bytes([tcp_adu[4], tcp_adu[5]]) as usize;
    if protocol_id != 0 {
        log::warn!("MODBUS: Non-zero protocol ID {protocol_id}; rejecting frame.");
        return None;
    }
    if length < 2 || tcp_adu.len() < 6 + length {
        return None;
    }
    let unit_and_pdu = &tcp_adu[6..6 + length];
    Some((
        append_modbus_crc(unit_and_pdu),
        transaction_id,
        unit_and_pdu[0],
    ))
}

pub fn rtu_adu_to_tcp(rtu_frame: &[u8], transaction_id: u16) -> Option<Vec<u8>> {
    if rtu_frame.len() < 4 || !verify_modbus_crc(rtu_frame) {
        return None;
    }
    let unit_and_pdu = &rtu_frame[..rtu_frame.len() - 2];
    let mut out = Vec::with_capacity(6 + unit_and_pdu.len());
    out.extend_from_slice(&transaction_id.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(unit_and_pdu.len() as u16).to_be_bytes());
    out.extend_from_slice(unit_and_pdu);
    Some(out)
}

pub fn build_modbus_exception_tcp(
    transaction_id: u16,
    unit_id: u8,
    function_code: u8,
    exception_code: u8,
) -> Vec<u8> {
    let pdu = [unit_id, (function_code & 0x7F) | 0x80, exception_code];
    let mut out = Vec::with_capacity(9);
    out.extend_from_slice(&transaction_id.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(pdu.len() as u16).to_be_bytes());
    out.extend_from_slice(&pdu);
    out
}

/// Total RTU response length predicted from the first bytes, if known.
pub fn expected_rtu_response_length(first_bytes: &[u8]) -> Option<usize> {
    if first_bytes.len() < 2 {
        return None;
    }
    let fc = first_bytes[1];
    if fc & 0x80 != 0 {
        return Some(5);
    }
    match fc {
        0x01 | 0x02 | 0x03 | 0x04 | 0x0C | 0x11 | 0x14 | 0x15 | 0x17 => {
            if first_bytes.len() < 3 {
                None
            } else {
                Some(3 + first_bytes[2] as usize + 2)
            }
        }
        0x05 | 0x06 | 0x08 | 0x0B | 0x0F | 0x10 => Some(8),
        _ => None,
    }
}

/// Read one Modbus RTU response. Uses the length predicted from the function
/// code; otherwise stops after `silence` without new bytes.
///
/// Never changes the port timeout: see [`read_waiting_bytes`].
pub fn read_modbus_rtu_response(
    ser: &mut dyn SerialIo,
    timeout: Duration,
    silence: Duration,
) -> io::Result<Option<Vec<u8>>> {
    let silence = silence.max(Duration::from_millis(1));
    let deadline = Instant::now() + timeout;
    let mut buf: Vec<u8> = Vec::new();
    let mut last_rx = Instant::now();
    loop {
        let now = Instant::now();
        let chunk = read_waiting_bytes(ser)?;
        if !chunk.is_empty() {
            buf.extend_from_slice(&chunk);
            last_rx = now;
            if let Some(expected) = expected_rtu_response_length(&buf) {
                if buf.len() >= expected {
                    buf.truncate(expected);
                    return Ok(Some(buf));
                }
            }
            if buf.len() > MAX_RTU_RESPONSE {
                log::warn!("MODBUS RTU: Response exceeded {MAX_RTU_RESPONSE} bytes; truncating.");
                break;
            }
            continue;
        }
        // A length-predicted frame keeps waiting for the rest until the deadline.
        if !buf.is_empty()
            && now.duration_since(last_rx) >= silence
            && expected_rtu_response_length(&buf).is_none()
            && buf.len() >= 4
        {
            break;
        }
        if now >= deadline {
            break;
        }
        thread::sleep(SERIAL_POLL);
    }
    if buf.len() >= 4 && verify_modbus_crc(&buf) {
        return Ok(Some(buf));
    }
    if !buf.is_empty() {
        log::warn!(
            "MODBUS RTU: Incomplete/invalid response ({} bytes): {}",
            buf.len(),
            hex(&buf)
        );
    }
    Ok(None)
}

/// Pull complete Modbus TCP ADUs from a stream buffer; resync one byte at a
/// time past corrupt headers.
pub fn extract_modbus_tcp_frames(buffer: &mut Vec<u8>) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    let mut start = 0usize;
    loop {
        let rest = &buffer[start..];
        if rest.len() < 6 {
            break;
        }
        let protocol_id = u16::from_be_bytes([rest[2], rest[3]]);
        let length = u16::from_be_bytes([rest[4], rest[5]]) as usize;
        let total = 6 + length;
        if protocol_id != 0 || length < 2 || total > MAX_TCP_ADU {
            start += 1;
            continue;
        }
        if rest.len() < total {
            break;
        }
        frames.push(rest[..total].to_vec());
        start += total;
    }
    buffer.drain(..start);
    frames
}

/// Extract messages ending with `terminator`. Returns (frames, overflowed).
/// A buffer above `max_buffer` is discarded.
pub fn extract_terminated_frames(
    buffer: &mut Vec<u8>,
    terminator: &[u8],
    max_buffer: usize,
) -> (Vec<Vec<u8>>, bool) {
    assert!(!terminator.is_empty(), "terminator must be non-empty");
    if buffer.len() > max_buffer {
        buffer.clear();
        return (Vec::new(), true);
    }
    let mut frames = Vec::new();
    while let Some(idx) = find(buffer, terminator) {
        let end = idx + terminator.len();
        frames.push(buffer.drain(..end).collect());
    }
    let mut overflowed = false;
    if buffer.len() > max_buffer {
        buffer.clear();
        overflowed = true;
    }
    (frames, overflowed)
}

pub fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

pub fn hex(data: &[u8]) -> String {
    data.iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_known_vector() {
        // Classic example: 01 03 00 00 00 0A -> CRC C5 CD
        let payload = [0x01, 0x03, 0x00, 0x00, 0x00, 0x0A];
        assert_eq!(modbus_crc16(&payload), 0xCDC5);
        let frame = append_modbus_crc(&payload);
        assert_eq!(&frame[6..], &[0xC5, 0xCD]);
        assert!(verify_modbus_crc(&frame));
        let mut bad = frame.clone();
        bad[2] ^= 1;
        assert!(!verify_modbus_crc(&bad));
    }

    #[test]
    fn tcp_rtu_roundtrip() {
        let tcp = [
            0x00, 0x2A, 0x00, 0x00, 0x00, 0x06, 0x01, 0x03, 0x00, 0x00, 0x00, 0x01,
        ];
        let (rtu, txn, unit) = tcp_adu_to_rtu(&tcp).unwrap();
        assert_eq!((txn, unit), (0x2A, 1));
        assert!(verify_modbus_crc(&rtu));
        let resp = append_modbus_crc(&[0x01, 0x03, 0x02, 0x00, 0x64]);
        let out = rtu_adu_to_tcp(&resp, txn).unwrap();
        assert_eq!(
            out,
            vec![0x00, 0x2A, 0x00, 0x00, 0x00, 0x05, 0x01, 0x03, 0x02, 0x00, 0x64]
        );
    }

    #[test]
    fn rejects_bad_tcp_adus() {
        assert!(tcp_adu_to_rtu(&[0, 1, 0, 1, 0, 6, 1, 3, 0, 0, 0, 1]).is_none());
        assert!(tcp_adu_to_rtu(&[0, 1, 0, 0, 0, 9, 1, 3, 0, 0, 0, 1]).is_none());
        assert!(tcp_adu_to_rtu(&[0, 1, 0, 0]).is_none());
    }

    #[test]
    fn exception_adu() {
        let adu = build_modbus_exception_tcp(1, 2, 0x03, 0x0B);
        assert_eq!(adu, vec![0, 1, 0, 0, 0, 3, 2, 0x83, 0x0B]);
    }

    #[test]
    fn extract_modbus_split() {
        let frame = vec![
            0x00, 0x01, 0x00, 0x00, 0x00, 0x06, 0x01, 0x03, 0x00, 0x00, 0x00, 0x01,
        ];
        let mut buf = frame[..5].to_vec();
        assert!(extract_modbus_tcp_frames(&mut buf).is_empty());
        buf.extend_from_slice(&frame[5..]);
        assert_eq!(extract_modbus_tcp_frames(&mut buf), vec![frame.clone()]);
        assert!(buf.is_empty());
        // Two coalesced frames plus a partial third.
        let mut buf = [frame.clone(), frame.clone(), frame[..3].to_vec()].concat();
        assert_eq!(extract_modbus_tcp_frames(&mut buf).len(), 2);
        assert_eq!(buf, frame[..3].to_vec());
    }

    #[test]
    fn extract_modbus_resyncs_past_garbage() {
        let frame = vec![
            0x00, 0x07, 0x00, 0x00, 0x00, 0x06, 0x01, 0x03, 0x00, 0x00, 0x00, 0x01,
        ];
        let mut buf = [vec![0xFF, 0xEE, 0x01], frame.clone()].concat();
        assert_eq!(extract_modbus_tcp_frames(&mut buf), vec![frame]);
        let mut bad = vec![
            0x00, 0x01, 0x00, 0x01, 0x00, 0x06, 0x01, 0x03, 0x00, 0x00, 0x00, 0x01,
        ];
        assert!(extract_modbus_tcp_frames(&mut bad).is_empty());
    }

    #[test]
    fn silence_from_baud() {
        let s = rtu_silence(9600, None).as_secs_f64();
        assert!((0.00175..0.01).contains(&s));
        assert_eq!(rtu_silence(9600, Some(20.0)), Duration::from_millis(20));
        assert_eq!(rtu_silence(115200, None), Duration::from_secs_f64(0.00175));
    }

    #[test]
    fn terminated_framing_split_and_coalesce() {
        let mut buf = b"AA".to_vec();
        let (frames, ov) = extract_terminated_frames(&mut buf, b"\r", 4096);
        assert!(frames.is_empty() && !ov);
        buf.extend_from_slice(b"BB\rCC\rDD");
        let (frames, ov) = extract_terminated_frames(&mut buf, b"\r", 4096);
        assert_eq!(frames, vec![b"AABB\r".to_vec(), b"CC\r".to_vec()]);
        assert_eq!(buf, b"DD");
        assert!(!ov);
        let mut buf = b"x\r\ny\r\n".to_vec();
        let (frames, _) = extract_terminated_frames(&mut buf, b"\r\n", 4096);
        assert_eq!(frames, vec![b"x\r\n".to_vec(), b"y\r\n".to_vec()]);
    }

    #[test]
    fn terminated_overflow() {
        let mut buf = vec![b'x'; 100];
        let (frames, ov) = extract_terminated_frames(&mut buf, b"\r", 50);
        assert!(ov && frames.is_empty() && buf.is_empty());
    }

    #[test]
    fn expected_lengths() {
        assert_eq!(expected_rtu_response_length(&[1, 0x83]), Some(5));
        assert_eq!(expected_rtu_response_length(&[1, 0x03]), None);
        assert_eq!(expected_rtu_response_length(&[1, 0x03, 4]), Some(9));
        assert_eq!(expected_rtu_response_length(&[1, 0x06]), Some(8));
        assert_eq!(expected_rtu_response_length(&[1, 0x2B]), None);
    }
}
