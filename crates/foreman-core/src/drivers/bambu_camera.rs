//! The A1 / P1 chamber camera: a JPEG stream on TCP 6000 over TLS.
//!
//! Wire format (as ha-bambulab and Bambu's own tools use it; OpenBambuAPI mqtt.md covers
//! only MQTT): after the TLS handshake the client sends an 80-byte login packet,
//! little-endian: `u32 0x40`, `u32 0x3000`, `u32 0`, `u32 0`, the user `bblp` padded to
//! 32 bytes, the access code padded to 32 bytes. The printer then sends frames, each a
//! 16-byte header (`u32` payload size first, 12 bytes of flags) and a JPEG.
//!
//! The access code goes to the printer only; the server proxies the pictures.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::error::AppError;

/// Largest frame accepted (a 1080p JPEG is ~200 kB).
const MAX_FRAME: usize = 4 << 20;

/// The 80-byte login packet.
pub fn login_packet(access_code: &str) -> Result<[u8; 80], AppError> {
    if access_code.len() > 32 {
        return Err(AppError::InvalidInput("access code is too long".into()));
    }
    let mut p = [0u8; 80];
    p[0..4].copy_from_slice(&0x40u32.to_le_bytes());
    p[4..8].copy_from_slice(&0x3000u32.to_le_bytes());
    p[16..16 + 4].copy_from_slice(b"bblp");
    p[48..48 + access_code.len()].copy_from_slice(access_code.as_bytes());
    Ok(p)
}

/// The payload size in a frame header, if it is a plausible JPEG size.
pub fn frame_len(header: &[u8; 16]) -> Result<usize, AppError> {
    let n = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
    if n == 0 || n > MAX_FRAME {
        return Err(AppError::Driver(format!("camera frame of {n} bytes")));
    }
    Ok(n)
}

/// An open camera session (blocking: use it from a blocking task).
pub struct CameraConn {
    tls: native_tls::TlsStream<TcpStream>,
}

impl CameraConn {
    /// Connect and log in. `host` may carry the MQTT port (`10.0.0.2:8883`): it is dropped.
    pub fn connect(host: &str, access_code: &str, timeout: Duration) -> Result<Self, AppError> {
        let (host, _) = super::bambu::mqtt_host_port(host);
        let addr = (host.as_str(), 6000u16)
            .to_socket_addrs()
            .map_err(|e| AppError::Driver(format!("camera: resolve {host}: {e}")))?
            .next()
            .ok_or_else(|| AppError::Driver(format!("camera: no address for {host}")))?;
        let tcp = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|e| AppError::Driver(format!("camera: port 6000: {e}")))?;
        tcp.set_read_timeout(Some(timeout)).ok();
        tcp.set_write_timeout(Some(timeout)).ok();
        let connector = native_tls::TlsConnector::builder()
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true)
            .build()
            .map_err(|e| AppError::Driver(format!("camera: tls: {e}")))?;
        let mut tls = connector
            .connect(&host, tcp)
            .map_err(|e| AppError::Driver(format!("camera: tls handshake: {e}")))?;
        tls.write_all(&login_packet(access_code)?)
            .map_err(|e| AppError::Driver(format!("camera: login: {e}")))?;
        Ok(Self { tls })
    }

    /// The next JPEG frame.
    pub fn next_frame(&mut self) -> Result<Vec<u8>, AppError> {
        let mut header = [0u8; 16];
        self.tls
            .read_exact(&mut header)
            .map_err(|e| AppError::Driver(format!("camera: no frame: {e}")))?;
        let mut jpeg = vec![0u8; frame_len(&header)?];
        self.tls
            .read_exact(&mut jpeg)
            .map_err(|e| AppError::Driver(format!("camera: short frame: {e}")))?;
        if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
            return Err(AppError::Driver("camera: frame is not a JPEG".into()));
        }
        Ok(jpeg)
    }
}

/// One frame, for a snapshot: connect, read, close.
pub async fn snapshot(host: &str, access_code: &str) -> Result<Vec<u8>, AppError> {
    let (host, code) = (host.to_owned(), access_code.to_owned());
    tokio::task::spawn_blocking(move || {
        CameraConn::connect(&host, &code, Duration::from_secs(8))?.next_frame()
    })
    .await
    .map_err(|e| AppError::Driver(format!("camera task: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_packet_layout() {
        let p = login_packet("12345678").unwrap();
        assert_eq!(&p[0..4], &[0x40, 0, 0, 0]);
        assert_eq!(&p[4..8], &[0, 0x30, 0, 0]);
        assert_eq!(&p[8..16], &[0u8; 8]);
        assert_eq!(&p[16..20], b"bblp");
        assert_eq!(&p[20..48], &[0u8; 28]);
        assert_eq!(&p[48..56], b"12345678");
        assert_eq!(&p[56..80], &[0u8; 24]);
        assert!(login_packet(&"x".repeat(33)).is_err());
    }

    #[test]
    fn frame_header_size() {
        let mut h = [0u8; 16];
        h[0..4].copy_from_slice(&176_879u32.to_le_bytes());
        assert_eq!(frame_len(&h).unwrap(), 176_879);
        assert!(frame_len(&[0u8; 16]).is_err());
        h[0..4].copy_from_slice(&(MAX_FRAME as u32 + 1).to_le_bytes());
        assert!(frame_len(&h).is_err());
    }
}
