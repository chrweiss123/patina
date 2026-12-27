//! The three ways frames travel: TLS with a length prefix, WebSocket inside TLS, plain
//! WebSocket behind a reverse proxy. All give the same reader and writer of whole frames.

use crate::config::{ForwardedHeader, Mode};
use futures_util::{SinkExt, StreamExt};
use std::net::IpAddr;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::protocol::{Message, WebSocketConfig};
use tokio_tungstenite::WebSocketStream;

const CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send + 'static {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + 'static> Io for T {}

type Boxed = Box<dyn Io>;

pub enum FrameReader {
    Stream(ReadHalf<Boxed>),
    Ws(futures_util::stream::SplitStream<WebSocketStream<Boxed>>),
}

pub enum FrameWriter {
    Stream(WriteHalf<Boxed>),
    Ws(futures_util::stream::SplitSink<WebSocketStream<Boxed>, Message>),
}

/// What the transport learnt while it was set up.
pub struct Setup {
    pub reader: FrameReader,
    pub writer: FrameWriter,
    /// The TLS exporter value the relay hello signs; `None` behind a reverse proxy.
    pub exporter: Option<[u8; crate::tls::EXPORTER_LEN]>,
    /// The negotiated key exchange group; `None` behind a reverse proxy.
    pub group: Option<rustls::NamedGroup>,
    /// The client address the limits and the brake use.
    pub client_ip: IpAddr,
}

#[derive(Debug)]
pub enum Error {
    Closed,
    TooLarge,
    Io(String),
}

pub async fn accept(
    tcp: TcpStream,
    peer: IpAddr,
    mode: Mode,
    tls: Option<Arc<rustls::ServerConfig>>,
    trusted_proxies: &[IpAddr],
    forwarded_header: ForwardedHeader,
    max_frame: usize,
) -> Result<Setup, Error> {
    let _ = tcp.set_nodelay(true);
    let (io, exporter, group): (Boxed, _, _) = match (mode, tls) {
        (Mode::Tls | Mode::Wss, Some(config)) => {
            let stream = tokio_rustls::TlsAcceptor::from(config)
                .accept(tcp)
                .await
                .map_err(|e| Error::Io(e.to_string()))?;
            let (_, conn) = stream.get_ref();
            let exporter = conn
                .export_keying_material(
                    [0u8; crate::tls::EXPORTER_LEN],
                    crate::tls::EXPORTER_LABEL,
                    None,
                )
                .map_err(|e| Error::Io(e.to_string()))?;
            let group = conn.negotiated_key_exchange_group().map(|g| g.name());
            (Box::new(stream), Some(exporter), group)
        }
        (Mode::Ws, _) => (Box::new(tcp), None, None),
        _ => return Err(Error::Io("TLS mode without a TLS config".into())),
    };
    if mode == Mode::Tls {
        let (r, w) = tokio::io::split(io);
        return Ok(Setup {
            reader: FrameReader::Stream(r),
            writer: FrameWriter::Stream(w),
            exporter,
            group,
            client_ip: peer,
        });
    }
    let trusted = trusted_proxies.contains(&peer);
    let mut forwarded = None;
    let callback = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        if trusted {
            forwarded = forwarded_for(req, forwarded_header);
        }
        Ok(resp)
    };
    let mut config = WebSocketConfig::default();
    config.max_message_size = Some(max_frame);
    config.max_frame_size = Some(max_frame);
    // Unlimited by default: the pongs to a client that pings but never reads would pile up.
    config.max_write_buffer_size = config.write_buffer_size + 2 * max_frame;
    let ws = tokio_tungstenite::accept_hdr_async_with_config(io, callback, Some(config))
        .await
        .map_err(|e| Error::Io(e.to_string()))?;
    let (w, r) = ws.split();
    Ok(Setup {
        reader: FrameReader::Ws(r),
        writer: FrameWriter::Ws(w),
        exporter,
        group,
        client_ip: forwarded.unwrap_or(peer),
    })
}

/// The client address a trusted proxy names in `header`, and only there: for
/// `X-Forwarded-For` its last entry (the one the proxy itself added). Several header lines count
/// as one list in order (RFC 9110, 5.3): a proxy may append its own line after one the client
/// sent.
fn forwarded_for(req: &Request, header: ForwardedHeader) -> Option<IpAddr> {
    let headers = req.headers();
    let value = match header {
        ForwardedHeader::XForwardedFor => headers.get_all("x-forwarded-for").iter().next_back()?,
        ForwardedHeader::XRealIp => headers.get_all("x-real-ip").iter().next_back()?,
    };
    let ip: IpAddr = value
        .to_str()
        .ok()?
        .rsplit(',')
        .next()?
        .trim()
        .parse()
        .ok()?;
    Some(ip.to_canonical())
}

impl FrameReader {
    /// The next frame; frames above `max` end the connection.
    pub async fn next(&mut self, max: usize) -> Result<Vec<u8>, Error> {
        match self {
            FrameReader::Stream(r) => {
                let mut len = [0u8; 4];
                r.read_exact(&mut len).await.map_err(|_| Error::Closed)?;
                let len = u32::from_be_bytes(len) as usize;
                if len > max {
                    return Err(Error::TooLarge);
                }
                let mut frame = vec![0u8; len];
                r.read_exact(&mut frame).await.map_err(|_| Error::Closed)?;
                Ok(frame)
            }
            FrameReader::Ws(r) => loop {
                match r.next().await {
                    Some(Ok(Message::Binary(data))) if data.len() <= max => {
                        return Ok(data.to_vec())
                    }
                    Some(Ok(Message::Binary(_))) => return Err(Error::TooLarge),
                    // tungstenite answers pings itself; text frames are not part of the protocol.
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    Some(Err(tokio_tungstenite::tungstenite::Error::Capacity(_))) => {
                        return Err(Error::TooLarge)
                    }
                    _ => return Err(Error::Closed),
                }
            },
        }
    }
}

impl FrameWriter {
    pub async fn send(&mut self, frame: Vec<u8>) -> Result<(), Error> {
        let io = |e: std::io::Error| Error::Io(e.to_string());
        match self {
            FrameWriter::Stream(w) => {
                let len = u32::try_from(frame.len()).map_err(|_| Error::TooLarge)?;
                w.write_all(&len.to_be_bytes()).await.map_err(io)?;
                w.write_all(&frame).await.map_err(io)?;
                w.flush().await.map_err(io)
            }
            FrameWriter::Ws(w) => w
                .send(Message::Binary(frame.into()))
                .await
                .map_err(|e| Error::Io(e.to_string())),
        }
    }

    /// Closes politely, but gives up after [`CLOSE_WAIT`]: a client that reads nothing must not
    /// keep its connection (and its slot) forever.
    pub async fn close(&mut self) {
        let close = async {
            match self {
                FrameWriter::Stream(w) => {
                    let _ = w.shutdown().await;
                }
                FrameWriter::Ws(w) => {
                    let _ = w.close().await;
                }
            }
        };
        let _ = tokio::time::timeout(CLOSE_WAIT, close).await;
    }
}
