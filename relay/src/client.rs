//! A blocking client of the relay, for Patina and the tests. It runs the outer layer only: TLS
//! (or WebSocket behind a reverse proxy), the check of the pinned relay identity, the access
//! key, addresses and frames. What travels in `send` payloads is the caller's business (sealed
//! link frames).
//!
//! The order matters: the access key leaves the device only after the relay proved its pinned
//! identity, and in the modes where the relay terminates TLS that proof is bound to this TLS
//! connection, so nobody in between can collect access keys.

use crate::identity;
use crate::tls;
use crate::wire::{self, Addr, Down, Up};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};
use zeroize::Zeroizing;

/// How the relay is reached.
#[derive(Debug, Clone)]
pub enum Mode {
    /// TLS terminated by the relay, length-prefixed frames.
    Tls,
    /// TLS terminated by the relay, WebSocket inside; `path` of the WebSocket URL.
    Wss { path: String },
    /// A reverse proxy with a public certificate in front (checked against `roots`), WebSocket
    /// inside. The relay hello cannot be bound to that TLS connection; it is still signed.
    Proxy {
        path: String,
        roots: Arc<rustls::RootCertStore>,
    },
    /// Plain WebSocket without TLS: only for a relay on the same machine (tests).
    PlainWs { path: String },
}

#[derive(Debug, Clone)]
pub struct Options {
    pub host: String,
    pub port: u16,
    pub mode: Mode,
    /// The fingerprint the relay must show (`identity::fingerprint`), from the invitation.
    pub fingerprint: String,
    /// Offer only hybrid post-quantum key exchanges in TLS.
    pub pq_only: bool,
    pub timeout: Duration,
}

/// What the client learnt about the connection, for the status display.
#[derive(Debug, Clone)]
pub struct Info {
    /// The negotiated TLS key exchange group (`None` for plain WebSocket).
    pub group: Option<String>,
    /// Whether that group is a hybrid post-quantum one.
    pub pq: bool,
    /// Whether the relay's identity proof is bound to this TLS connection.
    pub bound: bool,
    pub fingerprint: String,
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Tls(String),
    /// The relay showed another identity than the pinned one, or its proof failed.
    Identity,
    /// The relay refused (unknown key, limit, taken address, version).
    Refused(wire::Refusal),
    /// The relay sent something that is not protocol version 1.
    Protocol,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Tls(e) => write!(f, "TLS: {e}"),
            Error::Identity => write!(f, "the relay's identity does not match the pinned one"),
            Error::Refused(r) => write!(f, "the relay refused: {r:?}"),
            Error::Protocol => write!(f, "the relay broke the protocol"),
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

/// Accepts the relay's throwaway certificate but checks that the TLS handshake was signed with
/// its key; who the relay is, the exporter-bound identity proof decides.
#[derive(Debug)]
struct ThrowawayCert(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for ThrowawayCert {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is not offered".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// The client TLS config: TLS 1.3, 256-bit suites, the hybrid groups first (only them with
/// `pq_only`).
pub fn client_config(mode: &Mode, pq_only: bool) -> Result<Arc<ClientConfig>, Error> {
    let tls_err = |e: rustls::Error| Error::Tls(e.to_string());
    let provider = Arc::new(tls::provider(tls::groups(pq_only)));
    let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(tls_err)?;
    let config = match mode {
        Mode::Proxy { roots, .. } => builder.with_root_certificates(Arc::clone(roots)),
        _ => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(ThrowawayCert(provider))),
    }
    .with_no_client_auth();
    Ok(Arc::new(config))
}

enum Stream {
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
    Plain(TcpStream),
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Tls(s) => s.read(buf),
            Stream::Plain(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Tls(s) => s.write(buf),
            Stream::Plain(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Tls(s) => s.flush(),
            Stream::Plain(s) => s.flush(),
        }
    }
}

enum Frames {
    Prefixed(Stream),
    Ws(Box<WebSocket<Stream>>),
}

pub struct Client {
    frames: Frames,
    tcp: TcpStream,
    pub info: Info,
    /// The relay's limits, known after `auth` or `redeem`.
    pub max_frame: u32,
    pub max_addresses: u16,
}

fn ws_err(e: tungstenite::Error) -> Error {
    match e {
        tungstenite::Error::Io(e) => Error::Io(e),
        other => Error::Io(io::Error::other(other.to_string())),
    }
}

impl Client {
    /// Connects and checks the relay's identity; the access key is not sent yet.
    pub fn connect(options: &Options) -> Result<Self, Error> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "no address");
        let mut tcp = None;
        for addr in (options.host.as_str(), options.port).to_socket_addrs()? {
            match TcpStream::connect_timeout(&addr, options.timeout) {
                Ok(stream) => {
                    tcp = Some(stream);
                    break;
                }
                Err(e) => last = e,
            }
        }
        let tcp = tcp.ok_or(last)?;
        tcp.set_read_timeout(Some(options.timeout))?;
        tcp.set_write_timeout(Some(options.timeout))?;
        tcp.set_nodelay(true)?;
        let control = tcp.try_clone()?;
        let (stream, exporter, group) = match &options.mode {
            Mode::PlainWs { .. } => (Stream::Plain(tcp), None, None),
            mode => {
                let name = ServerName::try_from(options.host.clone())
                    .map_err(|e| Error::Tls(e.to_string()))?;
                let mut conn = ClientConnection::new(client_config(mode, options.pq_only)?, name)
                    .map_err(|e| Error::Tls(e.to_string()))?;
                let mut tcp = tcp;
                while conn.is_handshaking() {
                    conn.complete_io(&mut tcp)
                        .map_err(|e| Error::Tls(e.to_string()))?;
                }
                let group = conn.negotiated_key_exchange_group().map(|g| g.name());
                let exporter = match mode {
                    Mode::Proxy { .. } => None,
                    _ => Some(
                        conn.export_keying_material(
                            [0u8; tls::EXPORTER_LEN],
                            tls::EXPORTER_LABEL,
                            None,
                        )
                        .map_err(|e| Error::Tls(e.to_string()))?,
                    ),
                };
                (
                    Stream::Tls(Box::new(StreamOwned::new(conn, tcp))),
                    exporter,
                    group,
                )
            }
        };
        let frames = match &options.mode {
            Mode::Tls => Frames::Prefixed(stream),
            Mode::Wss { path } | Mode::Proxy { path, .. } | Mode::PlainWs { path } => {
                let scheme = if matches!(options.mode, Mode::PlainWs { .. }) {
                    "ws"
                } else {
                    "wss"
                };
                let url = format!("{scheme}://{}:{}{path}", options.host, options.port);
                let mut config = WebSocketConfig::default();
                config.max_message_size = Some(16 << 20);
                let (ws, _) = tungstenite::client::client_with_config(url, stream, Some(config))
                    .map_err(|e| Error::Io(io::Error::other(e.to_string())))?;
                Frames::Ws(Box::new(ws))
            }
        };
        let mut client = Client {
            frames,
            tcp: control,
            info: Info {
                pq: group.is_some_and(tls::is_pq),
                group: group.map(tls::group_name),
                bound: exporter.is_some(),
                fingerprint: String::new(),
            },
            max_frame: 0,
            max_addresses: 0,
        };
        let nonce = *crate::codes::random::<{ wire::NONCE_LEN }>();
        client.send_up(&Up::Hello {
            version: wire::VERSION,
            nonce,
        })?;
        let Down::Hello {
            version,
            nonce: relay_nonce,
            bound,
            identity: public,
            signature,
        } = client.recv_down()?
        else {
            return Err(Error::Protocol);
        };
        let transcript =
            wire::hello_transcript(&nonce, &relay_nonce, exporter.as_ref().map(|e| &e[..]));
        let fingerprint = identity::fingerprint(&public);
        // Compared in constant time like every secret-dependent check, though a fingerprint is
        // public: it costs nothing.
        let pinned =
            subtle::ConstantTimeEq::ct_eq(fingerprint.as_bytes(), options.fingerprint.as_bytes());
        if version != wire::VERSION
            || bound != exporter.is_some()
            || !bool::from(pinned)
            || !identity::verify(&public, &transcript, &signature)
        {
            return Err(Error::Identity);
        }
        client.info.fingerprint = fingerprint;
        Ok(client)
    }

    fn send_up(&mut self, up: &Up) -> Result<(), Error> {
        let frame = up.encode();
        match &mut self.frames {
            Frames::Prefixed(s) => {
                let len = u32::try_from(frame.len()).map_err(|_| Error::Protocol)?;
                s.write_all(&len.to_be_bytes())?;
                s.write_all(&frame)?;
                s.flush()?;
                Ok(())
            }
            Frames::Ws(ws) => ws.send(Message::Binary(frame.into())).map_err(ws_err),
        }
    }

    fn recv_down(&mut self) -> Result<Down, Error> {
        let frame = match &mut self.frames {
            Frames::Prefixed(s) => {
                let mut len = [0u8; 4];
                s.read_exact(&mut len)?;
                let len = u32::from_be_bytes(len) as usize;
                if len > 16 << 20 {
                    return Err(Error::Protocol);
                }
                let mut frame = vec![0u8; len];
                s.read_exact(&mut frame)?;
                frame
            }
            Frames::Ws(ws) => loop {
                match ws.read().map_err(ws_err)? {
                    Message::Binary(data) => break data.to_vec(),
                    Message::Close(_) => {
                        return Err(Error::Io(io::ErrorKind::ConnectionAborted.into()))
                    }
                    _ => continue,
                }
            },
        };
        let down = Down::decode(&frame).ok_or(Error::Protocol)?;
        if let Down::Refused { reason } = down {
            return Err(Error::Refused(reason));
        }
        Ok(down)
    }

    /// Uses the relay with an access key (the raw 32 bytes of `codes::parse_access_key`).
    pub fn auth(&mut self, key: &[u8]) -> Result<(), Error> {
        self.send_up(&Up::Auth {
            key: Zeroizing::new(key.to_vec()),
        })?;
        match self.recv_down()? {
            Down::AuthOk {
                max_frame,
                max_addresses,
            } => {
                self.max_frame = max_frame;
                self.max_addresses = max_addresses;
                Ok(())
            }
            _ => Err(Error::Protocol),
        }
    }

    /// Redeems an invitation code; returns the new access key (text, to keep in the keyring)
    /// and its id. The connection is usable right away.
    pub fn redeem(&mut self, code: &str) -> Result<(Zeroizing<String>, String), Error> {
        self.send_up(&Up::Redeem {
            code: Zeroizing::new(code.to_string()),
        })?;
        match self.recv_down()? {
            Down::Redeemed {
                key,
                id,
                max_frame,
                max_addresses,
            } => {
                self.max_frame = max_frame;
                self.max_addresses = max_addresses;
                Ok((key, id))
            }
            _ => Err(Error::Protocol),
        }
    }

    /// Claims the address of `secret` (pick a fresh random secret per relay and pairing).
    pub fn register(&mut self, secret: &[u8; 32]) -> Result<Addr, Error> {
        self.send_up(&Up::Register {
            secret: Zeroizing::new(*secret),
        })?;
        match self.recv_down()? {
            Down::Registered { addr } if addr == wire::address_of(secret) => Ok(addr),
            _ => Err(Error::Protocol),
        }
    }

    pub fn unregister(&mut self, addr: &Addr) -> Result<(), Error> {
        self.send_up(&Up::Unregister { addr: *addr })
    }

    /// Passes a sealed frame from one of our addresses to `to`.
    pub fn send(&mut self, from: &Addr, to: &Addr, payload: &[u8]) -> Result<(), Error> {
        self.send_up(&Up::Send {
            from: *from,
            to: *to,
            payload: payload.to_vec(),
        })
    }

    pub fn ping(&mut self, data: [u8; 8]) -> Result<(), Error> {
        self.send_up(&Up::Ping { data })
    }

    /// The next message from the relay (`Deliver`, `Unreachable`, `Pong`); a refusal is an
    /// error. Waits up to the read timeout.
    pub fn recv(&mut self) -> Result<Down, Error> {
        self.recv_down()
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.tcp.set_read_timeout(timeout)
    }

    pub fn close(mut self) {
        if let Frames::Ws(ws) = &mut self.frames {
            let _ = ws.close(None);
            let _ = ws.flush();
        }
        let _ = self.tcp.shutdown(std::net::Shutdown::Both);
    }
}
