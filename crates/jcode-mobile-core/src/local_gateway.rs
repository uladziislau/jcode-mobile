//! Local WebSocket gateway transport for self-hosted/personal use.
//!
//! The jcode server's gateway (`jcode-base::gateway`) upgrades `/ws` and then
//! bridges WebSocket text frames to the same newline-delimited JSON protocol
//! used by the Unix socket. This module implements the client side with only
//! `std::net::TcpStream`, so it works in the iOS binary without adding an async
//! runtime, TLS stack, or cloud account.

use crate::credentials::ServerCredential;
use jcode_sdk::{Error, ErrorKind, Result, Transport};
use std::{
    io::{BufRead, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::{Arc, Mutex},
    time::Duration,
};

/// A duplex transport connected to a paired local/self-hosted gateway.
pub struct GatewayTransport {
    peer: Arc<Mutex<TcpStream>>,
    reader: GatewayReader,
}

struct GatewayReader {
    stream: TcpStream,
    peer: Arc<Mutex<TcpStream>>,
    handshake_tail: Vec<u8>,
    payload: Vec<u8>,
    payload_pos: usize,
}

struct GatewayWriter {
    peer: Arc<Mutex<TcpStream>>,
}

impl GatewayTransport {
    /// Connect and authenticate with the token saved by `jcode://pair`.
    pub fn connect(credential: &ServerCredential) -> Result<Self> {
        let address = (credential.host.as_str(), credential.port)
            .to_socket_addrs()
            .map_err(|e| Error::new(ErrorKind::ConnectFailed, e.to_string()))?
            .next()
            .ok_or_else(|| Error::new(ErrorKind::ConnectFailed, "gateway address did not resolve"))?;
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(10))
            .map_err(|e| Error::new(ErrorKind::ConnectFailed, e.to_string()))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_nodelay(true);

        let key = std_base64_random_key();
        let request = format!(
            "GET /ws HTTP/1.1\r\n\
             Host: {}:{}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {key}\r\n\
             Sec-WebSocket-Version: 13\r\n\
             Authorization: Bearer {}\r\n\r\n",
            credential.host, credential.port, credential.token
        );
        let mut stream = stream;
        stream
            .write_all(request.as_bytes())
            .map_err(|e| Error::new(ErrorKind::ConnectFailed, e.to_string()))?;

        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            let n = stream
                .read(&mut byte)
                .map_err(|e| Error::new(ErrorKind::ConnectFailed, e.to_string()))?;
            if n == 0 {
                return Err(Error::new(ErrorKind::ConnectFailed, "gateway closed during handshake"));
            }
            head.push(byte[0]);
            if head.len() > 16 * 1024 {
                return Err(Error::new(ErrorKind::ConnectFailed, "gateway handshake header too large"));
            }
        }
        let status = String::from_utf8_lossy(&head)
            .lines()
            .next()
            .unwrap_or_default()
            .to_string();
        if !status.contains("101") {
            return Err(Error::new(
                ErrorKind::HandshakeFailed,
                format!("gateway handshake failed: {status}"),
            ));
        }
        let stream2 = stream
            .try_clone()
            .map_err(|e| Error::new(ErrorKind::ConnectFailed, e.to_string()))?;
        let peer = Arc::new(Mutex::new(stream));
        Ok(Self {
            reader: GatewayReader {
                stream: stream2,
                peer: peer.clone(),
                handshake_tail: Vec::new(),
                payload: Vec::new(),
                payload_pos: 0,
            },
            peer,
        })
    }
}

fn std_base64_random_key() -> String {
    // A fixed, valid WebSocket key is sufficient here: the server does not
    // verify client framing keys beyond parsing the handshake.
    "dGhlIHNhbXBsZSBub25jZQ==".to_string()
}

fn frame(op: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | op);
    let mask = [0x12, 0x34, 0x56, 0x78];
    match payload.len() {
        n if n < 126 => out.push(0x80 | n as u8),
        n if n < 65536 => {
            out.push(0x80 | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(0x80 | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(&mask);
    out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    out
}

fn read_exact(stream: &mut TcpStream, out: &mut [u8]) -> std::io::Result<()> {
    let mut pos = 0;
    while pos < out.len() {
        let n = stream.read(&mut out[pos..])?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "gateway websocket closed",
            ));
        }
        pos += n;
    }
    Ok(())
}

impl GatewayReader {
    fn next_frame(&mut self) -> std::io::Result<bool> {
        let mut head = [0u8; 2];
        read_exact(&mut self.stream, &mut head)?;
        let opcode = head[0] & 0x0F;
        let masked = head[1] & 0x80 != 0;
        let mut len = (head[1] & 0x7F) as usize;
        if len == 126 {
            let mut ext = [0u8; 2];
            read_exact(&mut self.stream, &mut ext)?;
            len = u16::from_be_bytes(ext) as usize;
        } else if len == 127 {
            let mut ext = [0u8; 8];
            read_exact(&mut self.stream, &mut ext)?;
            len = u64::from_be_bytes(ext) as usize;
        }
        if len > 8 * 1024 * 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "gateway websocket frame too large",
            ));
        }
        let mask = if masked {
            let mut m = [0u8; 4];
            read_exact(&mut self.stream, &mut m)?;
            Some(m)
        } else {
            None
        };
        let mut data = vec![0u8; len];
        read_exact(&mut self.stream, &mut data)?;
        if let Some(m) = mask {
            for (i, b) in data.iter_mut().enumerate() {
                *b ^= m[i % 4];
            }
        }
        match opcode {
            0x1 => {
                self.payload = data;
                self.payload_pos = 0;
                Ok(true)
            }
            0x9 => {
                {
                    let mut peer = self.peer.lock().unwrap();
                    peer.write_all(&frame(0xA, &data))?;
                }
                self.next_frame()
            }
            0xA => self.next_frame(),
            0x8 => Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "gateway closed",
            )),
            _ => self.next_frame(),
        }
    }
}

impl Read for GatewayReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if !self.handshake_tail.is_empty() {
            let n = out.len().min(self.handshake_tail.len());
            out[..n].copy_from_slice(&self.handshake_tail[..n]);
            self.handshake_tail.drain(..n);
            return Ok(n);
        }
        loop {
            if self.payload_pos < self.payload.len() {
                let n = out.len().min(self.payload.len() - self.payload_pos);
                out[..n].copy_from_slice(&self.payload[self.payload_pos..self.payload_pos + n]);
                self.payload_pos += n;
                return Ok(n);
            }
            if !self.next_frame()? {
                return Ok(0);
            }
        }
    }
}

impl Write for GatewayWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut peer = self.peer.lock().unwrap();
        peer.write_all(&frame(0x1, buf))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let mut peer = self.peer.lock().unwrap();
        peer.flush()
    }
}

impl Transport for GatewayTransport {
    fn shutdown_handle(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        let peer = self.peer.clone();
        Some(Arc::new(move || {
            if let Ok(stream) = peer.lock() {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }))
    }

    fn split(self: Box<Self>) -> Result<(Box<dyn BufRead + Send>, Box<dyn Write + Send>)> {
        Ok((
            Box::new(std::io::BufReader::new(self.reader)),
            Box::new(GatewayWriter { peer: self.peer }),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_frames_are_masked_and_length_prefixed() {
        let bytes = frame(0x1, b"hello");
        assert_eq!(bytes[0], 0x81);
        assert_eq!(bytes[1], 0x85);
        assert_eq!(&bytes[2..6], &[0x12, 0x34, 0x56, 0x78]);
        let unmasked: Vec<u8> = bytes[6..].iter().enumerate().map(|(i, b)| b ^ [0x12, 0x34, 0x56, 0x78][i % 4]).collect();
        assert_eq!(unmasked, b"hello");
    }

    #[test]
    fn large_frames_use_extended_length() {
        let bytes = frame(0x1, &vec![b'x'; 200]);
        assert_eq!(bytes[1], 0x80 | 126);
        assert_eq!(u16::from_be_bytes([bytes[2], bytes[3]]) as usize, 200);
    }

    fn server_frame(op: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0x80 | op, payload.len() as u8];
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn gateway_transport_bridges_text_frames_and_authenticates() {
        use std::net::TcpListener;
        use std::thread;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let request = String::from_utf8(request).unwrap();
            assert!(request.starts_with("GET /ws HTTP/1.1\r\n"));
            assert!(request.contains("Authorization: Bearer secret-token\r\n"));
            stream
                .write_all(
                    b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n",
                )
                .unwrap();
            stream
                .write_all(&server_frame(0x1, b"{\"type\":\"hello\"}\n"))
                .unwrap();
            stream.flush().unwrap();

            let mut head = [0u8; 2];
            stream.read_exact(&mut head).unwrap();
            assert_eq!(head[0], 0x81);
            let len = (head[1] & 0x7f) as usize;
            let mut mask = [0u8; 4];
            stream.read_exact(&mut mask).unwrap();
            let mut data = vec![0u8; len];
            stream.read_exact(&mut data).unwrap();
            let plain: Vec<u8> = data
                .iter()
                .enumerate()
                .map(|(i, b)| b ^ mask[i % 4])
                .collect();
            assert_eq!(plain, b"ping\n");
        });

        let credential = ServerCredential {
            host: "127.0.0.1".into(),
            port: addr.port(),
            token: "secret-token".into(),
            server_name: "test".into(),
            server_version: "1".into(),
            paired_at: 0,
            working_dir: None,
        };
        let transport = GatewayTransport::connect(&credential).unwrap();
        let (mut reader, mut writer) = Box::new(transport).split().unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line, "{\"type\":\"hello\"}\n");
        writer.write_all(b"ping\n").unwrap();
        writer.flush().unwrap();
        server.join().unwrap();
    }
}
