//! X6 USB framing. The CRC consumes each byte as a zero-extended 32-bit word.
use crate::wire::Pkt;

const TABLE: [u32; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = (i as u32) << 24;
        let mut k = 0;
        while k < 8 {
            c = (c << 1) ^ if c >> 31 != 0 { 0x04c1_1db7 } else { 0 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

fn check(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..4 {
            crc = (crc << 8) ^ TABLE[(crc >> 24) as usize];
        }
    }
    crc
}

/// One outgoing counter per X6 USB session, shared by all packet types.
/// The X6 v1.4.165 stopped replying to status reads sent with counter 0.
/// Leave the codec unrestricted for received packets and generated test packets.
pub(super) fn next_host_seq(previous: u8) -> u8 {
    previous.wrapping_add(1).max(1)
}

/// Every envelope's start: the magic, version 1 and the header's length, 12 (no options).
pub(super) const HEAD: &[u8] = b"UCD2\x01\x0c";
/// Envelope kinds: a tunnel, a stream, a message in the 9-byte header of `wire`'s, and a heartbeat.
pub(super) const MESSAGE: u8 = 4;
pub(super) const TUNNEL: u8 = 7;
const STREAM: u8 = 1;
pub(super) const HEARTBEAT: u8 = 5;

pub(super) fn encode(kind: u8, seq: u8, payload: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(16 + payload.len());
    b.extend_from_slice(HEAD);
    b.extend([kind, seq]);
    b.extend(
        u32::try_from(payload.len())
            .expect("UCD2 payload size")
            .to_le_bytes(),
    );
    b.extend_from_slice(payload);
    b.extend(check(&b).to_le_bytes());
    b
}

#[derive(Debug, PartialEq)]
pub(super) enum Packet<'a> {
    Heartbeat(u8),
    Message {
        seq: u8,
        code: u16,
        notification: bool,
        end: bool,
        id: u32,
        body: &'a [u8],
    },
    Other(u8),
}

/// A complete USB transfer holding one UCD2 packet.
pub fn decode(b: &[u8]) -> Result<Packet<'_>, &'static str> {
    if b.len() < 16 || !b.starts_with(HEAD) {
        return Err("unknown or incomplete UCD2 header");
    }
    let len = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
    if len != b.len() - 16 {
        return Err("UCD2 length mismatch");
    }
    if check(&b[..b.len() - 4]).to_le_bytes() != b[b.len() - 4..] {
        return Err("UCD2 check mismatch");
    }
    let p = &b[12..b.len() - 4];
    let seq = b[7];
    match b[6] {
        HEARTBEAT if p.is_empty() => Ok(Packet::Heartbeat(seq)),
        MESSAGE if p.len() < 9 => Err("short message"),
        // Raw trailer records (1) and protobuf replies (2) share the message header.
        MESSAGE if matches!(p[2], 1 | 2) => {
            // Same 9-byte message header as link::wire, inside a different envelope.
            let flags = u32::from_le_bytes(p[3..7].try_into().unwrap());
            Ok(Packet::Message {
                seq,
                code: u16::from_le_bytes([p[0], p[1]]),
                notification: flags & (1 << 30) != 0,
                end: flags & (1 << 31) != 0,
                id: flags & 0x3fff_ffff,
                body: &p[9..],
            })
        }
        kind => Ok(Packet::Other(kind)),
    }
}

#[test]
fn captured_notifications() {
    for (hex, seq, code, id, body) in [
        (
            "55434432010c04050d0000000620024dbf8bc3000008001003f6b8b042",
            5,
            8198,
            0x038bbf4d,
            &[8, 0, 16, 3][..],
        ),
        (
            "55434432010c04060b0000001b20029d4efedb00000803a281c5b9",
            6,
            8219,
            0x1bfe4e9d,
            &[8, 3][..],
        ),
    ] {
        let mut b = unhex(hex);
        assert_eq!(
            decode(&b),
            Ok(Packet::Message {
                seq,
                code,
                notification: true,
                end: true,
                id,
                body
            })
        );
        assert_eq!(encode(4, seq, &b[12..b.len() - 4]), b);
        for n in 0..b.len() {
            assert!(decode(&b[..n]).is_err());
        }
        b[21] ^= 1;
        assert!(decode(&b).is_err());
    }
}

#[test]
fn heartbeat_check() {
    let mut b = encode(5, 255, &[]);
    assert_eq!(decode(&b), Ok(Packet::Heartbeat(255)));
    b[7] = 0;
    assert!(decode(&b).is_err());
}

#[cfg(test)]
fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn model_exchange() {
    let query = unhex("0800020100008000000830081e");
    assert_eq!(
        encode(4, 1, &query),
        unhex("55434432010c04010d0000000800020100008000000830081ea728fa24")
    );
    let reply = unhex(
        "55434432010c049428000000c800020100008000000830081e1219f2010876312e342e31363582030b496e737461333630205836e4cbc1e3",
    );
    assert!(matches!(
        decode(&reply),
        Ok(Packet::Message {
            code: 200,
            notification: false,
            id: 1,
            end: true,
            ..
        })
    ));
}

/// One checked envelope at the start of a stream, possibly split across reads, as `wire`'s packets.
pub(super) fn next(b: &[u8]) -> Result<Option<(Pkt<'_>, usize)>, ()> {
    if b.len() < 12 {
        return Ok(None);
    }
    if !b.starts_with(HEAD) {
        return Err(());
    }
    let len = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
    // Both HTTP responses and raw trailer replies can span multiple USB reads.
    let limit = if matches!(b[6], TUNNEL | MESSAGE) {
        16
    } else {
        2
    };
    if len > limit * 1024 * 1024 {
        return Err(());
    }
    let n = len + 16;
    if b.len() < n {
        return Ok(None);
    }
    let pkt = match decode(&b[..n]).map_err(|_| ())? {
        Packet::Other(TUNNEL) if len >= 14 => Pkt::Tunnel {
            c: u32::from_le_bytes(b[12..16].try_into().unwrap()),
            flags: u16::from_le_bytes(b[16..18].try_into().unwrap()),
            data: &b[26..12 + len],
        },
        Packet::Other(TUNNEL) => return Err(()),
        Packet::Other(STREAM) if len >= 9 => Pkt::Stream {
            kind: b[12],
            ts: u64::from_le_bytes(b[13..21].try_into().unwrap()),
            data: &b[21..12 + len],
        },
        Packet::Other(STREAM) => return Err(()),
        Packet::Message {
            code,
            notification: note,
            id,
            end,
            body,
            ..
        } => Pkt::Msg {
            code,
            note,
            id,
            end,
            body,
        },
        _ => Pkt::Other,
    };
    Ok(Some((pkt, n)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_counter_skips_zero_on_every_rollover() {
        let mut seq = 0;
        for i in 0..1060 {
            seq = next_host_seq(seq);
            assert_eq!(usize::from(seq), i % 255 + 1);
        }
    }

    #[test]
    fn generated_notification() {
        let mut payload = crate::wire::message_header(8198, 123, true).to_vec();
        payload[6] |= 0x40;
        payload.extend([8, 7]);
        let frame = encode(4, 0, &payload);
        assert_eq!(
            decode(&frame),
            Ok(Packet::Message {
                seq: 0,
                code: 8198,
                notification: true,
                end: true,
                id: 123,
                body: &[8, 7],
            })
        );
        assert!(decode(&encode(4, 1, &[0; 8])).is_err());
        let mut damaged = frame;
        damaged[7] ^= 1;
        assert!(decode(&damaged).is_err());
    }

    #[test]
    fn generated_heartbeat_has_known_check() {
        let frame = encode(5, 1, &[]);
        // Independent bitwise calculation over the generated header.
        assert_eq!(&frame[12..], &0xb2342811u32.to_le_bytes());
        assert_eq!(decode(&frame), Ok(Packet::Heartbeat(1)));
        assert!(decode(&frame[..15]).is_err());
        let mut wrong_length = frame;
        wrong_length[8] = 1;
        assert_eq!(decode(&wrong_length), Err("UCD2 length mismatch"));
    }

    #[test]
    fn stream_boundaries() {
        let hb = encode(HEARTBEAT, 255, &[]);
        assert_eq!(hb[12..], 0xd78b4454u32.to_le_bytes());
        let mut payload = crate::wire::message_header(200, 42, true).to_vec();
        payload.extend([8, 3]);
        let msg = encode(MESSAGE, 0, &payload);
        for n in 0..msg.len() {
            assert_eq!(next(&msg[..n]), Ok(None));
        }
        let mut stream = [hb.as_slice(), &msg].concat();
        let (pkt, n) = next(&stream).unwrap().unwrap();
        assert_eq!((pkt, n), (Pkt::Other, hb.len()));
        assert_eq!(
            next(&stream[n..]),
            Ok(Some((
                Pkt::Msg {
                    code: 200,
                    note: false,
                    id: 42,
                    end: true,
                    body: &[8, 3],
                },
                msg.len()
            )))
        );
        stream[n + 15] ^= 1;
        assert!(next(&stream[n..]).is_err());
        stream[n + 8..n + 12].fill(255);
        assert!(next(&stream[n..n + 12]).is_err());
    }
}

#[test]
fn x6_stream_boundaries() {
    let mut payload = vec![crate::stream::VIDEO];
    payload.extend(0x123456789abcdef0u64.to_le_bytes());
    payload.extend([1, 2, 3]);
    let mut frame = encode(STREAM, 7, &payload);
    for n in 0..frame.len() {
        assert_eq!(next(&frame[..n]), Ok(None));
    }
    assert_eq!(
        next(&frame),
        Ok(Some((
            Pkt::Stream {
                kind: crate::stream::VIDEO,
                ts: 0x123456789abcdef0,
                data: &[1, 2, 3]
            },
            frame.len()
        )))
    );
    frame[12] ^= 1;
    assert!(next(&frame).is_err());
    assert!(next(&encode(STREAM, 1, &[0; 8])).is_err());
}

#[test]
fn tunnel_and_message_size_limits() {
    let mut header = encode(TUNNEL, 1, &[]);
    header.truncate(12);
    header[8..].copy_from_slice(&0x297791u32.to_le_bytes());
    assert_eq!(next(&header), Ok(None));
    header[6] = MESSAGE;
    assert_eq!(next(&header), Ok(None));
    header[6] = STREAM;
    assert!(next(&header).is_err());
    header[6] = TUNNEL;
    header[8..].copy_from_slice(&0x01000001u32.to_le_bytes());
    assert!(next(&header).is_err());
}
