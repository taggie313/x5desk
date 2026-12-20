//! One per open session. Only this layer selects the sync, packet and sequence rules.
use crate::{Error, Link, Result, ucd2, wire};
use std::hash::{BuildHasher, RandomState};

pub(crate) enum Framing {
    Legacy,
    Ucd2 { seq: u8 },
}

impl Framing {
    pub(super) fn new(link: &impl Link) -> Self {
        if link.ucd2() {
            Self::Ucd2 { seq: 0 }
        } else {
            Self::Legacy
        }
    }

    // Apply the X6 command subset before registering requests or starting transfers.
    pub(super) fn allows_request(&self, code: u16, body: &[u8]) -> bool {
        matches!(self, Self::Legacy) || crate::x6::supported(code, body)
    }

    pub(super) fn allows_get(&self, uri: &str) -> bool {
        matches!(self, Self::Legacy) || uri == "/CONF" || uri.starts_with("/DCIM/")
    }

    pub(super) fn initial_id(&self) -> u32 {
        match self {
            Self::Legacy => 0,
            // No sync marker to discard queued answers from the previous UCD2 session.
            Self::Ucd2 { .. } => RandomState::new().hash_one(()) as u32 & 0x3fff_ffff,
        }
    }

    pub(super) fn begin(&self, link: &mut impl Link) -> Result<()> {
        if let Self::Legacy = self {
            link.send(wire::SYNC)?;
        }
        Ok(())
    }

    /// Keep a possible split marker. Legacy consumes it, UCD2 needs it for the first packet.
    pub(super) fn align(&self, rx: &mut Vec<u8>) -> Result<bool> {
        let (start, keep) = match self {
            Self::Legacy => {
                if rx.windows(wire::BUSY.len()).any(|w| w == wire::BUSY) {
                    return Err(Error::Busy);
                }
                (wire::mark(rx), wire::MARK.len() - 1)
            }
            Self::Ucd2 { .. } => {
                const PREFIX: &[u8] = b"UCD2\x01\x0c";
                (
                    rx.windows(PREFIX.len()).position(|w| w == PREFIX),
                    PREFIX.len() - 1,
                )
            }
        };
        rx.drain(..start.unwrap_or_else(|| rx.len().saturating_sub(keep)));
        Ok(start.is_some())
    }

    pub(super) fn next<'a>(&self, bytes: &'a [u8]) -> Result<Option<(wire::Pkt<'a>, usize)>> {
        match self {
            Self::Legacy => wire::next(bytes),
            Self::Ucd2 { .. } => wire::next_ucd2(bytes),
        }
        .map_err(|_| Error::Desync)
    }

    fn envelope(seq: &mut u8, kind: u8, payload: &[u8]) -> Vec<u8> {
        *seq = ucd2::next_host_seq(*seq);
        ucd2::encode(kind, *seq, payload)
    }

    /// Tunnel control, requests and heartbeats share the host sequence even at rollover.
    pub(crate) fn tunnel(&mut self, out: &mut Vec<u8>, c: u32, flags: u16, win: u64, data: &[u8]) {
        out.clear();
        match self {
            Self::Legacy => wire::tunnel(out, c, flags, win, data),
            Self::Ucd2 { seq } => {
                out.extend(wire::tunnel_header(c, flags, win));
                out.extend_from_slice(data);
                *out = Self::envelope(seq, 7, out);
            }
        }
    }

    pub(super) fn heartbeat(&mut self, link: &mut impl Link) -> Result<()> {
        match self {
            Self::Legacy => link.send(wire::HB)?,
            Self::Ucd2 { seq } => link.send(&Self::envelope(seq, 5, &[]))?,
        }
        Ok(())
    }

    pub(super) fn request(
        &mut self,
        mut send: impl FnMut(&[u8]) -> std::io::Result<()>,
        out: &mut Vec<u8>,
        code: u16,
        id: u32,
        body: &[u8],
    ) -> Result<()> {
        let n = body.len().div_ceil(wire::FRAG).max(1);
        for i in 0..n {
            out.clear();
            let part = &body[i * wire::FRAG..((i + 1) * wire::FRAG).min(body.len())];
            let end = i + 1 == n;
            match self {
                Self::Legacy => {
                    wire::msg(out, code, id, end, part);
                    send(out)?;
                }
                Self::Ucd2 { seq } => {
                    out.extend(wire::message_header(code, id, end));
                    out.extend_from_slice(part);
                    send(&Self::envelope(seq, 4, out))?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x6_limits_stay_local_to_the_session() {
        let x6 = Framing::Ucd2 { seq: 0 };
        assert!(x6.allows_get("/CONF") && x6.allows_get("/DCIM/Camera01/a.insv"));
        assert!(!x6.allows_get("/DCIM-other") && !x6.allows_get("/CONFIG"));
        assert!(x6.allows_request(crate::code::CAPTURE_STATUS, &[]));
        assert!(!x6.allows_request(u16::MAX, &[]));
        assert!(Framing::Legacy.allows_get("/other"));
        assert!(Framing::Legacy.allows_request(u16::MAX, &[]));
    }

    #[test]
    fn tunnel_shares_sequence_without_legacy_padding() {
        let mut f = Framing::Ucd2 { seq: 254 };
        let mut packet = Vec::new();
        let data = [42; 491];
        f.tunnel(&mut packet, 123, 0x2d, 1024, &data);
        assert_eq!(packet[7], 255);
        assert!(
            matches!(f.next(&packet),Ok(Some((wire::Pkt::Tunnel{c:123,data:body,..},n))) if body==data && n==packet.len())
        );
        let mut pieces = vec![];
        f.request(
            |p| {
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
            },
            &mut packet,
            4,
            123,
            &vec![8; wire::FRAG + 1],
        )
        .unwrap();
        assert_eq!(pieces, [(1, false, wire::FRAG), (2, true, 1)]);
        let Framing::Ucd2 { ref mut seq } = f else {
            unreachable!()
        };
        let beat = Framing::envelope(seq, 5, &[]);
        assert_eq!(ucd2::decode(&beat), Ok(ucd2::Packet::Heartbeat(3)));
        f.tunnel(&mut packet, 123, 2, 0, &[]);
        assert_eq!(packet[7], 4);
    }

    #[test]
    fn split_markers() {
        for (framing, marker, tail) in [
            (Framing::Legacy, wire::MARK, &[][..]),
            (
                Framing::Ucd2 { seq: 0 },
                &b"UCD2\x01\x0c"[..],
                &b"UCD2\x01\x0c"[..],
            ),
        ] {
            for split in 0..marker.len() {
                let mut rx = vec![0xab; 100];
                rx.extend(&marker[..split]);
                assert!(!framing.align(&mut rx).unwrap());
                assert!(rx.len() < marker.len());
                rx.extend(&marker[split..]);
                rx.push(42);
                assert!(framing.align(&mut rx).unwrap());
                assert_eq!(rx, [tail, &[42]].concat());
            }
        }
        assert!(matches!(
            Framing::Legacy.align(&mut wire::BUSY.to_vec()),
            Err(Error::Busy)
        ));
    }
}
