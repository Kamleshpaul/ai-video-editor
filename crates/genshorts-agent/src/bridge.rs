//! How the tool proxies reach the app: a Unix socket, or on Windows a local TCP port. Either way
//! the address is a file in a folder only this user can open.
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod port;

#[cfg(windows)]
pub(crate) use port::{Listener, Stream, admit, connect};
#[cfg(unix)]
pub(crate) use socket::{Listener, Stream, admit, connect};

#[cfg(unix)]
mod socket {
    use std::io::Result;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;

    pub(crate) type Stream = UnixStream;
    pub(crate) struct Listener(UnixListener);

    impl Listener {
        pub(crate) fn bind(path: &Path) -> Result<Self> {
            let listener = UnixListener::bind(path)?;
            listener.set_nonblocking(true)?;
            Ok(Self(listener))
        }

        /// The next connection; `WouldBlock` when there is none.
        pub(crate) fn accept(&self) -> Result<Stream> {
            self.0.accept().map(|(stream, _)| stream)
        }

        pub(crate) fn secret(&self) -> &str {
            ""
        }
    }

    /// Whether whoever connected may use the tools: the folder already keeps others out.
    pub(crate) fn admit(_secret: &str, _stream: &Stream) -> bool {
        true
    }

    pub(crate) fn connect(path: &Path) -> Result<Stream> {
        UnixStream::connect(path)
    }
}

/// Makes a folder others can't open. On Windows the user's own temporary folder is that already.
pub(crate) fn private_dir(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    let made = std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700).create(path);
    #[cfg(not(unix))]
    let made = std::fs::create_dir(path);
    made
}
