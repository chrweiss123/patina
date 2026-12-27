//! The messages between a Patina device and the relay (protocol version 1). The relay only
//! reads this outer layer; what a device sends to another (`Send.payload`) is an end-to-end
//! encrypted link frame the relay cannot open and never looks into.
//!
//! On a TLS stream every message is a frame with a 4-byte big-endian length in front; in
//! WebSocket mode every message is one binary WebSocket message. Parsing is strict: a wrong
//! length or an unknown type ends the connection.

use zeroize::Zeroizing;

pub const VERSION: u8 = 1;
pub const NONCE_LEN: usize = 32;
pub const ADDR_LEN: usize = 32;
pub type Addr = [u8; ADDR_LEN];

/// Bytes of a `Send`/`Deliver` frame besides the payload.
pub const ROUTE_OVERHEAD: usize = 1 + 2 * ADDR_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Refusal {
    /// Unknown, revoked or expired access key or invitation (after the brake's wait).
    Denied = 1,
    /// A limit was reached (connections, addresses).
    Limit = 2,
    /// The address is held by another connection.
    Taken = 3,
    /// The message was not allowed in this state or malformed.
    Protocol = 4,
    /// The client speaks another protocol version.
    Version = 5,
}

impl Refusal {
    fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => Self::Denied,
            2 => Self::Limit,
            3 => Self::Taken,
            4 => Self::Protocol,
            5 => Self::Version,
            _ => return None,
        })
    }
}

/// Client to relay.
#[derive(Debug, PartialEq, Eq)]
pub enum Up {
    Hello {
        version: u8,
        nonce: [u8; NONCE_LEN],
    },
    Auth {
        key: Zeroizing<Vec<u8>>,
    },
    Redeem {
        code: Zeroizing<String>,
    },
    /// Claims the address that `secret` hashes to (see [`address_of`]).
    Register {
        secret: Zeroizing<[u8; 32]>,
    },
    Unregister {
        addr: Addr,
    },
    Send {
        from: Addr,
        to: Addr,
        payload: Vec<u8>,
    },
    Ping {
        data: [u8; 8],
    },
}

/// Relay to client.
#[derive(Debug, PartialEq, Eq)]
pub enum Down {
    Hello {
        version: u8,
        nonce: [u8; NONCE_LEN],
        /// Whether the signature covers a TLS exporter value (the relay terminates TLS).
        bound: bool,
        identity: Vec<u8>,
        signature: Vec<u8>,
    },
    AuthOk {
        max_frame: u32,
        max_addresses: u16,
    },
    Redeemed {
        key: Zeroizing<String>,
        id: String,
        max_frame: u32,
        max_addresses: u16,
    },
    Registered {
        addr: Addr,
    },
    Deliver {
        from: Addr,
        to: Addr,
        payload: Vec<u8>,
    },
    Unreachable {
        to: Addr,
    },
    Pong {
        data: [u8; 8],
    },
    Refused {
        reason: Refusal,
    },
}

/// The address a `Register` secret claims: the first 32 bytes of SHA-384 over a label and the
/// secret. Only the holder of the secret can receive at an address; peers only know the
/// address. Each device picks a fresh secret per relay, so addresses on two relays cannot be
/// linked.
pub fn address_of(secret: &[u8; 32]) -> Addr {
    let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA384);
    ctx.update(b"patina-relay address v1\0");
    ctx.update(secret);
    ctx.finish().as_ref()[..ADDR_LEN]
        .try_into()
        .expect("32 bytes")
}

/// The message the relay hello signature covers.
pub fn hello_transcript(
    client_nonce: &[u8; NONCE_LEN],
    relay_nonce: &[u8; NONCE_LEN],
    exporter: Option<&[u8]>,
) -> Vec<u8> {
    let mut m = b"patina-relay hello v1\0".to_vec();
    m.push(VERSION);
    m.extend_from_slice(client_nonce);
    m.extend_from_slice(relay_nonce);
    match exporter {
        Some(value) => {
            m.push(1);
            m.extend_from_slice(value);
        }
        None => m.push(0),
    }
    m
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Some(head)
    }
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.array()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.array()?))
    }
    fn short(&mut self) -> Option<&'a [u8]> {
        let n = self.u8()? as usize;
        self.take(n)
    }
    fn long(&mut self) -> Option<&'a [u8]> {
        let n = self.u16()? as usize;
        self.take(n)
    }
    fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }
    fn end(&self) -> Option<()> {
        self.0.is_empty().then_some(())
    }
}

fn push_short(out: &mut Vec<u8>, data: &[u8]) {
    out.push(u8::try_from(data.len()).expect("short field"));
    out.extend_from_slice(data);
}

fn push_long(out: &mut Vec<u8>, data: &[u8]) {
    out.extend_from_slice(&u16::try_from(data.len()).expect("long field").to_be_bytes());
    out.extend_from_slice(data);
}

impl Up {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Up::Hello { version, nonce } => {
                out.extend([0x01, *version]);
                out.extend_from_slice(nonce);
            }
            Up::Auth { key } => {
                out.push(0x02);
                push_short(&mut out, key);
            }
            Up::Redeem { code } => {
                out.push(0x03);
                push_short(&mut out, code.as_bytes());
            }
            Up::Register { secret } => {
                out.push(0x04);
                out.extend_from_slice(secret.as_ref());
            }
            Up::Unregister { addr } => {
                out.push(0x05);
                out.extend_from_slice(addr);
            }
            Up::Send { from, to, payload } => {
                out.reserve(ROUTE_OVERHEAD + payload.len());
                out.push(0x06);
                out.extend_from_slice(from);
                out.extend_from_slice(to);
                out.extend_from_slice(payload);
            }
            Up::Ping { data } => {
                out.push(0x07);
                out.extend_from_slice(data);
            }
        }
        out
    }

    pub fn decode(frame: &[u8]) -> Option<Self> {
        let mut r = Reader(frame);
        let msg = match r.u8()? {
            0x01 => Up::Hello {
                version: r.u8()?,
                nonce: r.array()?,
            },
            0x02 => Up::Auth {
                key: Zeroizing::new(r.short()?.to_vec()),
            },
            0x03 => Up::Redeem {
                code: Zeroizing::new(String::from_utf8(r.short()?.to_vec()).ok()?),
            },
            0x04 => Up::Register {
                secret: Zeroizing::new(r.array()?),
            },
            0x05 => Up::Unregister { addr: r.array()? },
            0x06 => Up::Send {
                from: r.array()?,
                to: r.array()?,
                payload: r.rest().to_vec(),
            },
            0x07 => Up::Ping { data: r.array()? },
            _ => return None,
        };
        r.end()?;
        Some(msg)
    }
}

impl Down {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Down::Hello {
                version,
                nonce,
                bound,
                identity,
                signature,
            } => {
                out.extend([0x81, *version]);
                out.extend_from_slice(nonce);
                out.push(u8::from(*bound));
                push_long(&mut out, identity);
                push_long(&mut out, signature);
            }
            Down::AuthOk {
                max_frame,
                max_addresses,
            } => {
                out.push(0x82);
                out.extend_from_slice(&max_frame.to_be_bytes());
                out.extend_from_slice(&max_addresses.to_be_bytes());
            }
            Down::Redeemed {
                key,
                id,
                max_frame,
                max_addresses,
            } => {
                out.push(0x83);
                push_short(&mut out, key.as_bytes());
                push_short(&mut out, id.as_bytes());
                out.extend_from_slice(&max_frame.to_be_bytes());
                out.extend_from_slice(&max_addresses.to_be_bytes());
            }
            Down::Registered { addr } => {
                out.push(0x84);
                out.extend_from_slice(addr);
            }
            Down::Deliver { from, to, payload } => {
                out.reserve(ROUTE_OVERHEAD + payload.len());
                out.push(0x86);
                out.extend_from_slice(from);
                out.extend_from_slice(to);
                out.extend_from_slice(payload);
            }
            Down::Unreachable { to } => {
                out.push(0x87);
                out.extend_from_slice(to);
            }
            Down::Pong { data } => {
                out.push(0x88);
                out.extend_from_slice(data);
            }
            Down::Refused { reason } => out.extend([0x8f, *reason as u8]),
        }
        out
    }

    pub fn decode(frame: &[u8]) -> Option<Self> {
        let mut r = Reader(frame);
        let msg = match r.u8()? {
            0x81 => Down::Hello {
                version: r.u8()?,
                nonce: r.array()?,
                bound: match r.u8()? {
                    0 => false,
                    1 => true,
                    _ => return None,
                },
                identity: r.long()?.to_vec(),
                signature: r.long()?.to_vec(),
            },
            0x82 => Down::AuthOk {
                max_frame: r.u32()?,
                max_addresses: r.u16()?,
            },
            0x83 => Down::Redeemed {
                key: Zeroizing::new(String::from_utf8(r.short()?.to_vec()).ok()?),
                id: String::from_utf8(r.short()?.to_vec()).ok()?,
                max_frame: r.u32()?,
                max_addresses: r.u16()?,
            },
            0x84 => Down::Registered { addr: r.array()? },
            0x86 => Down::Deliver {
                from: r.array()?,
                to: r.array()?,
                payload: r.rest().to_vec(),
            },
            0x87 => Down::Unreachable { to: r.array()? },
            0x88 => Down::Pong { data: r.array()? },
            0x8f => Down::Refused {
                reason: Refusal::from_u8(r.u8()?)?,
            },
            _ => return None,
        };
        r.end()?;
        Some(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_round_trips() {
        let ups = [
            Up::Hello {
                version: 1,
                nonce: [7; 32],
            },
            Up::Auth {
                key: Zeroizing::new(vec![1; 32]),
            },
            Up::Redeem {
                code: Zeroizing::new("abcd-efgh".into()),
            },
            Up::Register {
                secret: Zeroizing::new([9; 32]),
            },
            Up::Unregister { addr: [3; 32] },
            Up::Send {
                from: [1; 32],
                to: [2; 32],
                payload: b"sealed".to_vec(),
            },
            Up::Ping { data: [5; 8] },
        ];
        for up in ups {
            assert_eq!(Up::decode(&up.encode()), Some(up));
        }
        let downs = [
            Down::Hello {
                version: 1,
                nonce: [1; 32],
                bound: true,
                identity: vec![2; 300],
                signature: vec![3; 5000],
            },
            Down::AuthOk {
                max_frame: 65536,
                max_addresses: 8,
            },
            Down::Redeemed {
                key: Zeroizing::new("prk1-00".into()),
                id: "pc".into(),
                max_frame: 1,
                max_addresses: 2,
            },
            Down::Registered { addr: [4; 32] },
            Down::Deliver {
                from: [1; 32],
                to: [2; 32],
                payload: vec![],
            },
            Down::Unreachable { to: [6; 32] },
            Down::Pong { data: [0; 8] },
            Down::Refused {
                reason: Refusal::Taken,
            },
        ];
        for down in downs {
            assert_eq!(Down::decode(&down.encode()), Some(down));
        }
    }

    #[test]
    fn truncated_padded_and_unknown_frames_are_refused() {
        let hello = Up::Hello {
            version: 1,
            nonce: [7; 32],
        }
        .encode();
        assert_eq!(Up::decode(&hello[..hello.len() - 1]), None);
        let mut long = hello.clone();
        long.push(0);
        assert_eq!(Up::decode(&long), None);
        assert_eq!(Up::decode(&[0x7f]), None);
        assert_eq!(Up::decode(&[]), None);
        assert_eq!(Down::decode(&[0x8f, 99]), None);
    }

    #[test]
    fn addresses_depend_on_the_secret_only() {
        assert_eq!(address_of(&[1; 32]), address_of(&[1; 32]));
        assert_ne!(address_of(&[1; 32]), address_of(&[2; 32]));
        assert_ne!(address_of(&[1; 32])[..], [1; 32][..]);
    }
}
