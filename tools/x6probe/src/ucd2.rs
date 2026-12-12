//! Diagnostic decoding only. The type-04 trailer check is still unknown.
#[derive(Debug, PartialEq)]
pub enum Packet<'a> {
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
    if b.len() < 16 || !b.starts_with(b"UCD2\x01\x0c") {
        return Err("unknown or incomplete UCD2 header");
    }
    let len = u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize;
    if len != b.len() - 16 {
        return Err("UCD2 length mismatch");
    }
    let p = &b[12..b.len() - 4];
    let seq = b[7];
    match b[6] {
        5 if p.is_empty() => {
            if b != super::ucd2_empty(5, seq) {
                return Err("heartbeat check mismatch");
            }
            Ok(Packet::Heartbeat(seq))
        }
        4 if p.len() < 9 => Err("short message"),
        4 if p[2] == 2 => {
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
        let b = super::unhex(hex);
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
        for n in 0..b.len() {
            assert!(decode(&b[..n]).is_err());
        }
    }
}

#[test]
fn heartbeat_check() {
    let mut b = super::ucd2_empty(5, 255);
    assert_eq!(decode(&b), Ok(Packet::Heartbeat(255)));
    b[7] = 0;
    assert!(decode(&b).is_err());
}
