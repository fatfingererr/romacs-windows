use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

use super::{ErrorKind, NetError, NetTimeouts};

static TLS_CONFIG: OnceLock<Result<Arc<ClientConfig>, String>> = OnceLock::new();

/// Blocking TCP stream, either plaintext (pre-STARTTLS) or rustls-encrypted.
pub enum TlsStream {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl TlsStream {
    /// Open a plaintext TCP connection with connect/read/write timeouts.
    ///
    /// # Errors
    ///
    /// Returns `ErrorKind::Network` on DNS resolution, connection, or timeout failure.
    pub fn connect_tcp(host: &str, port: u16, timeouts: NetTimeouts) -> Result<Self, NetError> {
        let tcp = open_tcp(host, port, timeouts)?;
        Ok(Self::Plain(tcp))
    }

    /// Open a TCP connection and immediately complete a TLS handshake.
    ///
    /// # Errors
    ///
    /// Returns `ErrorKind::Network` on TCP connection or TLS handshake failure.
    pub fn connect_tls(host: &str, port: u16, timeouts: NetTimeouts) -> Result<Self, NetError> {
        let tcp = open_tcp(host, port, timeouts)?;
        upgrade_tcp_to_tls(tcp, host)
    }

    /// Upgrade a plaintext `TlsStream` in place (used for SMTP/IMAP STARTTLS).
    ///
    /// # Errors
    ///
    /// Returns `ErrorKind::Network` if already encrypted or if the TLS handshake fails.
    pub fn upgrade_starttls(self, host: &str) -> Result<Self, NetError> {
        match self {
            Self::Plain(tcp) => upgrade_tcp_to_tls(tcp, host),
            Self::Tls(_) => Err(NetError::new(
                ErrorKind::Network,
                "connection is already using TLS",
            )),
        }
    }

    /// Update the underlying socket's read timeout (used by IMAP IDLE).
    ///
    /// # Errors
    ///
    /// Propagates socket `set_read_timeout` I/O errors.
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.socket_ref().set_read_timeout(timeout)
    }

    /// Update the underlying socket's write timeout.
    ///
    /// # Errors
    ///
    /// Propagates socket `set_write_timeout` I/O errors.
    pub fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.socket_ref().set_write_timeout(timeout)
    }

    /// A second handle on the underlying socket, to shut it down from
    /// another thread.
    ///
    /// # Errors
    ///
    /// Propagates `try_clone` I/O errors.
    pub fn try_clone_socket(&self) -> io::Result<TcpStream> {
        self.socket_ref().try_clone()
    }

    fn socket_ref(&self) -> &TcpStream {
        match self {
            Self::Plain(tcp) => tcp,
            Self::Tls(tls) => &tls.sock,
        }
    }
}

impl Read for TlsStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(tcp) => tcp.read(buf),
            Self::Tls(tls) => tls.read(buf),
        }
    }
}

impl Write for TlsStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(tcp) => tcp.write(buf),
            Self::Tls(tls) => tls.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(tcp) => tcp.flush(),
            Self::Tls(tls) => tls.flush(),
        }
    }
}

/// Shared rustls `ClientConfig` using the `ring` provider and `webpki-roots` 1.0.
///
/// # Errors
///
/// Returns `ErrorKind::Network` if rustls protocol configuration fails.
pub fn client_config() -> Result<Arc<ClientConfig>, NetError> {
    let cached = TLS_CONFIG.get_or_init(build_client_config);
    match cached {
        Ok(cfg) => Ok(Arc::clone(cfg)),
        Err(msg) => Err(NetError::new(ErrorKind::Network, msg.clone())),
    }
}

fn build_client_config() -> Result<Arc<ClientConfig>, String> {
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("failed to configure TLS versions: {e}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

fn open_tcp(host: &str, port: u16, timeouts: NetTimeouts) -> Result<TcpStream, NetError> {
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| NetError::new(ErrorKind::Network, format!("DNS lookup {host}:{port}: {e}")))?
        .collect();
    if addrs.is_empty() {
        return Err(NetError::new(
            ErrorKind::Network,
            format!("no addresses resolved for {host}:{port}"),
        ));
    }
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeouts.connect) {
            Ok(tcp) => {
                configure_tcp(&tcp, timeouts)?;
                return Ok(tcp);
            }
            Err(e) => last_err = Some(e),
        }
    }
    let detail = last_err.map_or_else(|| "unknown error".to_string(), |e| e.to_string());
    Err(NetError::new(
        ErrorKind::Network,
        format!("connect {host}:{port} failed: {detail}"),
    ))
}

fn configure_tcp(tcp: &TcpStream, timeouts: NetTimeouts) -> Result<(), NetError> {
    tcp.set_read_timeout(Some(timeouts.read))
        .map_err(|e| NetError::new(ErrorKind::Network, format!("set read timeout: {e}")))?;
    tcp.set_write_timeout(Some(timeouts.write))
        .map_err(|e| NetError::new(ErrorKind::Network, format!("set write timeout: {e}")))?;
    let _ = tcp.set_nodelay(true);
    Ok(())
}

fn upgrade_tcp_to_tls(mut tcp: TcpStream, host: &str) -> Result<TlsStream, NetError> {
    let server_name = ServerName::try_from(host.to_string())
        .map_err(|e| NetError::new(ErrorKind::Network, format!("invalid TLS host {host:?}: {e}")))?;
    let mut conn = ClientConnection::new(client_config()?, server_name)
        .map_err(|e| NetError::new(ErrorKind::Network, format!("TLS init failed: {e}")))?;
    while conn.is_handshaking() {
        conn.complete_io(&mut tcp)
            .map_err(|e| NetError::new(ErrorKind::Network, format!("TLS handshake {host}: {e}")))?;
    }
    Ok(TlsStream::Tls(Box::new(StreamOwned::new(conn, tcp))))
}
