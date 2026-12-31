//! A TCP port on this computer only. Any program could connect to it, so each connection must
//! first say the secret that is written next to the port number in the address file.
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

pub(crate) type Stream = TcpStream;

const SECRET: usize = 64;

pub(crate) struct Listener {
    listener: TcpListener,
    secret: String,
}

impl Listener {
    pub(crate) fn bind(path: &Path) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let mut random = [0u8; SECRET / 2];
        getrandom::fill(&mut random).map_err(|e| Error::other(e.to_string()))?;
        let secret: String = random.iter().map(|b| format!("{b:02x}")).collect();
        std::fs::write(path, format!("{} {secret}", listener.local_addr()?.port()))?;
        Ok(Self { listener, secret })
    }

    pub(crate) fn accept(&self) -> Result<Stream> {
        self.listener.accept().map(|(stream, _)| stream)
    }

    pub(crate) fn secret(&self) -> &str {
        &self.secret
    }
}

/// Hears the secret from whoever connected.
pub(crate) fn admit(secret: &str, stream: &Stream) -> bool {
    let mut said = [0u8; SECRET];
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut stream = stream;
    if stream.read_exact(&mut said).is_err() {
        return false;
    }
    // Compared whole, so the time it takes says nothing about how much was right.
    secret.len() == SECRET && said.iter().zip(secret.as_bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

pub(crate) fn connect(path: &Path) -> Result<Stream> {
    let address = std::fs::read_to_string(path)?;
    let bad = || Error::from(ErrorKind::InvalidData);
    let (port, secret) = address.split_once(' ').ok_or_else(bad)?;
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse().map_err(|_| bad())?))?;
    stream.set_nodelay(true)?;
    stream.write_all(secret.as_bytes())?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_who_can_read_the_address_file_is_let_in() {
        let path = std::env::temp_dir().join(format!("genshorts-port-{}", std::process::id()));
        let listener = Listener::bind(&path).unwrap();
        let accept = || loop {
            match listener.accept() {
                Ok(s) => return s,
                Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(2)),
                Err(e) => panic!("{e}"),
            }
        };
        let mut friend = connect(&path).unwrap();
        friend.write_all(b"hello\n").unwrap();
        let mut heard = accept();
        assert!(admit(listener.secret(), &heard));
        let mut line = [0u8; 6];
        heard.read_exact(&mut line).unwrap();
        assert_eq!(&line, b"hello\n");

        let port = listener.listener.local_addr().unwrap().port();
        let mut stranger = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stranger.write_all(&[b'0'; SECRET]).unwrap();
        assert!(!admit(listener.secret(), &accept()));
        std::fs::remove_file(&path).unwrap();
    }
}
