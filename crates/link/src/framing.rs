//! The I/O thread's packet framing, the one place where it differs by camera. The X5's packets follow a sync marker,
//! and a message is split into fragments. UCD2 envelopes (the X6 over USB) have no sync marker, carry a CRC and one
//! host counter for every packet that skips 0, and share the same fragment header.

use crate::{
    Error, Result, ucd2,
    wire::{self, Pkt},
};
use std::{
    borrow::Cow,
    hash::{BuildHasher, RandomState},
    io,
};

pub(crate) enum Framing {
    X5,
    /// the host counter of the last envelope sent (0: none yet)
    Ucd2(u8),
}

impl Framing {
    // Apply the X6 command subset before registering requests or starting transfers.
    pub(super) fn allows_request(&self, code: u16, body: &[u8]) -> bool {
        matches!(self, Self::X5) || crate::x6::supported(code, body)
    }

    pub(super) fn allows_get(&self, uri: &str) -> bool {
        matches!(self, Self::X5) || uri == "/CONF" || uri.starts_with("/DCIM/")
    }

    /// The id before the session's first request. The X5's sync drops what the camera still queued for the last
    /// session; UCD2 has no sync marker, so ids unlike the last session's keep a late answer from completing a request
    /// of this one.
    pub fn first_id(&self) -> u32 {
        match self {
            Framing::X5 => 0,
            Framing::Ucd2(_) => RandomState::new().hash_one(()) as u32 & 0x3fff_ffff,
        }
    }

    /// What opens the session ahead of the first heartbeat: the X5's sync request. UCD2 has none; the first answer
    /// shows that the camera listens (`x6::Session::open` reads the model).
    pub fn hello(&self) -> Option<&'static [u8]> {
        match self {
            Framing::X5 => Some(wire::SYNC),
            Framing::Ucd2(_) => None,
        }
    }

    /// Drops from `rx` what comes before the stream: `true` once the stream starts at `rx[0]` (the byte after the X5's
    /// sync marker; the first UCD2 header, as a previous download may have left part of a packet on the pipe), else
    /// `false`, keeping what may begin a marker split across reads. The X5 answers `Busy` while another client holds it.
    pub fn start(&self, rx: &mut Vec<u8>) -> Result<bool> {
        let (at, keep) = match self {
            Framing::X5 => {
                if rx.windows(wire::BUSY.len()).any(|w| w == wire::BUSY) {
                    return Err(Error::Busy);
                }
                (wire::mark(rx), wire::MARK.len() - 1)
            }
            Framing::Ucd2(_) => (
                rx.windows(ucd2::HEAD.len()).position(|w| w == ucd2::HEAD),
                ucd2::HEAD.len() - 1,
            ),
        };
        match at {
            Some(i) => {
                rx.drain(..i);
                Ok(true)
            }
            None => {
                rx.drain(..rx.len().saturating_sub(keep));
                Ok(false)
            }
        }
    }

    /// Tunnel control, requests and heartbeats share the host sequence even at rollover.
    pub(crate) fn tunnel(&mut self, out: &mut Vec<u8>, c: u32, flags: u16, win: u64, data: &[u8]) {
        out.clear();
        match self {
            Self::X5 => wire::tunnel(out, c, flags, win, data),
            Self::Ucd2(seq) => {
                out.extend(wire::tunnel_header(c, flags, win));
                out.extend_from_slice(data);
                *out = envelope(seq, ucd2::TUNNEL, out);
            }
        }
    }

    pub fn heartbeat(&mut self) -> Cow<'static, [u8]> {
        match self {
            Framing::X5 => Cow::Borrowed(wire::HB),
            Framing::Ucd2(seq) => Cow::Owned(envelope(seq, ucd2::HEARTBEAT, &[])),
        }
    }

    /// The next whole packet at the start of `b`, and its length; `Err` once the stream lost its framing.
    pub fn next<'a>(&self, b: &'a [u8]) -> std::result::Result<Option<(Pkt<'a>, usize)>, ()> {
        match self {
            Framing::X5 => wire::next(b),
            Framing::Ucd2(_) => ucd2::next(b),
        }
    }

    /// Request `code` with id `id` and `body`, handed to `send` packet by packet (built in `out`): the X5's fragments
    /// of at most [`wire::FRAG`] bytes, the last one marked as the end, or UCD2 envelopes.
    pub fn request(
        &mut self,
        code: u16,
        id: u32,
        body: &[u8],
        out: &mut Vec<u8>,
        mut send: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let n = body.len().div_ceil(wire::FRAG).max(1);
        for i in 0..n {
            out.clear();
            let part = &body[i * wire::FRAG..((i + 1) * wire::FRAG).min(body.len())];
            let end = i + 1 == n;
            match self {
                Self::X5 => {
                    wire::msg(out, code, id, end, part);
                    send(out)?;
                }
                Self::Ucd2(seq) => {
                    out.extend(wire::message_header(code, id, end));
                    out.extend_from_slice(part);
                    send(&envelope(seq, ucd2::MESSAGE, out))?;
                }
            }
        }
        Ok(())
    }
}

/// The next envelope of a session whose last one went out with counter `seq`.
fn envelope(seq: &mut u8, kind: u8, payload: &[u8]) -> Vec<u8> {
    *seq = ucd2::next_host_seq(*seq);
    ucd2::encode(kind, *seq, payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn x6_limits_stay_local_to_the_session() {
        let x6 = Framing::Ucd2(0);
        assert!(x6.allows_get("/CONF") && x6.allows_get("/DCIM/Camera01/a.insv"));
        assert!(!x6.allows_get("/DCIM-other") && !x6.allows_get("/CONFIG"));
        assert!(x6.allows_request(crate::code::CAPTURE_STATUS, &[]));
        assert!(!x6.allows_request(u16::MAX, &[]));
        assert!(Framing::X5.allows_get("/other"));
        assert!(Framing::X5.allows_request(u16::MAX, &[]));
    }

    #[test]
    fn tunnel_shares_sequence_without_legacy_padding() {
        let mut f = Framing::Ucd2(254);
        let mut packet = Vec::new();
        let data = [42; 491];
        f.tunnel(&mut packet, 123, 0x2d, 1024, &data);
        assert_eq!(packet[7], 255);
        assert!(
            matches!(f.next(&packet),Ok(Some((wire::Pkt::Tunnel{c:123,data:body,..},n))) if body==data && n==packet.len())
        );
        let mut pieces = vec![];
        f.request(4, 123, &vec![8; wire::FRAG + 1], &mut packet, |p| {
            let ucd2::Packet::Message {
                seq,
                id,
                code,
                end,
                body,
                ..
            } = ucd2::decode(p).unwrap()
            else {
                panic!("expected request")
            };
            assert_eq!((id, code), (123, 4));
            pieces.push((seq, end, body.len()));
            Ok(())
        })
        .unwrap();
        assert_eq!(pieces, [(1, false, wire::FRAG), (2, true, 1)]);
        let beat = f.heartbeat();
        assert_eq!(ucd2::decode(&beat), Ok(ucd2::Packet::Heartbeat(3)));
        f.tunnel(&mut packet, 123, 2, 0, &[]);
        assert_eq!(packet[7], 4);
    }

    /// The X5's stream starts past the sync marker, also one split across reads, and what came before it is dropped;
    /// another client's claim is `Busy`.
    #[test]
    fn x5_start() {
        let f = Framing::X5;
        let mut rx = b"stale bytes syNce".to_vec();
        assert!(!f.start(&mut rx).unwrap());
        assert!(rx.len() < wire::MARK.len());
        rx.extend_from_slice(b"NdinS\x01\x02");
        assert!(f.start(&mut rx).unwrap());
        assert_eq!(rx, [1, 2]);
        let mut rx = [b"xx", wire::BUSY].concat();
        assert!(matches!(f.start(&mut rx), Err(Error::Busy)));
        assert_eq!((f.first_id(), f.hello()), (0, Some(wire::SYNC)));
    }

    /// A UCD2 stream starts at the first header, also one split across reads, and what a previous download left before
    /// it is dropped; nothing opens it, and its request ids start anywhere below the 30-bit limit.
    #[test]
    fn ucd2_start() {
        let f = Framing::Ucd2(0);
        let hb = ucd2::encode(ucd2::HEARTBEAT, 1, &[]);
        let mut rx = vec![0xaa, 0xbb, b'U', b'C', b'D'];
        assert!(!f.start(&mut rx).unwrap());
        rx.extend_from_slice(&hb[3..]);
        assert!(f.start(&mut rx).unwrap());
        assert_eq!(rx, hb);
        assert!(f.hello().is_none() && f.first_id() <= 0x3fff_ffff);
    }

    /// A request: the X5's fragments of at most `FRAG` bytes, only the last one the end; one UCD2 envelope, on the
    /// host counter that UCD2's heartbeats share and that skips 0.
    #[test]
    fn requests() {
        let mut sent = vec![];
        let mut keep = |p: &[u8]| {
            sent.push(p.to_vec());
            Ok(())
        };
        let mut f = Framing::X5;
        f.request(200, 9, &vec![7; wire::FRAG + 1], &mut vec![], &mut keep)
            .unwrap();
        let mut f = Framing::Ucd2(254);
        f.request(200, 9, &[1, 2], &mut vec![], &mut keep).unwrap();
        let hb = [f.heartbeat(), f.heartbeat()];
        let parts: Vec<(bool, usize)> = (sent[..2].iter())
            .map(|p| match Framing::X5.next(p).unwrap().unwrap().0 {
                Pkt::Msg {
                    code: 200,
                    id: 9,
                    end,
                    body,
                    ..
                } => (end, body.len()),
                _ => panic!("not the request"),
            })
            .collect();
        assert_eq!(parts, [(false, wire::FRAG), (true, 1)]);
        assert!(matches!(
            f.next(&sent[2]).unwrap().unwrap().0,
            Pkt::Msg {
                code: 200,
                id: 9,
                end: true,
                body: &[1, 2],
                ..
            }
        ));
        assert_eq!([sent[2][7], hb[0][7], hb[1][7]], [255, 1, 2]);
    }
}

#[test]
fn tunnel_rollover_and_split_response() {
    let mut f = Framing::Ucd2(254);
    let mut packet = vec![];
    f.tunnel(&mut packet, 123, 0x2d, 1024, &[42; 491]);
    assert_eq!(packet[7], 255);
    for n in 0..packet.len() {
        assert!(f.next(&packet[..n]).unwrap().is_none());
    }
    assert!(
        matches!(f.next(&packet),Ok(Some((wire::Pkt::Tunnel{c:123,flags:0x2d,data},n))) if data==[42;491] && n==packet.len())
    );
    f.tunnel(&mut packet, 123, 2, 1024, &[]);
    assert_eq!(packet[7], 1);
    assert!(f.next(&ucd2::encode(7, 1, &[0; 13])).is_err());
}
