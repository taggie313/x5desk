// X6 probe. Modes (first arg):
//   listen        claim and read only, send nothing
//   x5            x5desk's SYNC + a heartbeat every second
//   echo          send back each UCD2 packet the camera sends, unchanged
//   echo-seq      send our own UCD2 heartbeat: the camera's last packet with our own counter (check bytes copied)
//   hb            send our own valid UCD2 heartbeat (type 5, own counter, computed check) every second
//   raw=<hex>     send these bytes once, then listen; repeatable `raw=` args go out in order, 300 ms apart
// See docs/x6-protocol.md for what these showed.
// secs=<n> how long to run (default 6). Every byte in and out is printed, bulk 0x81 and interrupt 0x82.
mod ucd2;

use nusb::{MaybeFuture, transfer::{Buffer, Bulk, In, Interrupt, Out}};
use std::time::{Duration, Instant};

const SYNC: &[u8] = b"\x11\0\0\0\x06\0\0syNceNdinS";
const HB: &[u8] = b"\x07\0\0\0\x05\0\0";

/// The check after a UCD2 header: CRC-32 (poly 0x04c11db7, MSB first) over the 12 header bytes and 12 more bytes
/// that never go over the wire, folded into `K`; stored little-endian. Fitted to and verified on 1961 heartbeats.
/// Payload-carrying packets do not match it yet (see docs/x6-protocol.md).
const K: u32 = 0x8235_6c85;

fn ucd2_check(h: &[u8; 12]) -> u32 {
    let mut c = 0u32;
    for &x in h.iter().chain([0u8; 12].iter()) {
        c ^= (x as u32) << 24;
        for _ in 0..8 {
            c = if c & 0x8000_0000 != 0 { (c << 1) ^ 0x04c1_1db7 } else { c << 1 };
        }
    }
    c ^ K
}

/// A UCD2 packet with no payload: magic, version 1, header length 12, type, counter, payload length 0, check.
fn ucd2_empty(t: u8, seq: u8) -> Vec<u8> {
    let mut h = [0u8; 12];
    h[..4].copy_from_slice(b"UCD2");
    h[4..8].copy_from_slice(&[1, 0x0c, t, seq]);
    let mut v = h.to_vec();
    v.extend_from_slice(&ucd2_check(&h).to_le_bytes());
    v
}

fn hex(b: &[u8]) -> String {
    let mut s = String::new();
    for (i, c) in b.chunks(16).enumerate() {
        let h: Vec<String> = c.iter().map(|x| format!("{x:02x}")).collect();
        let a: String = c.iter().map(|&x| if (0x20..0x7f).contains(&x) { x as char } else { '.' }).collect();
        s += &format!("      {:04x}  {:<48} {}\n", i * 16, h.join(" "), a);
    }
    s
}

fn unhex(s: &str) -> Vec<u8> {
    let s: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
}

#[test]
fn check_matches_camera() {
    // heartbeats as the X6 sent them (counter 1, 2, 6)
    assert_eq!(ucd2_empty(5, 1), b"UCD2\x01\x0c\x05\x01\0\0\0\0\x11\x28\x34\xb2");
    assert_eq!(ucd2_empty(5, 2)[12..], [0xf6, 0x7b, 0x41, 0x8a]);
    assert_eq!(ucd2_empty(5, 6)[12..], [0x82, 0xbe, 0x0d, 0xd5]);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().cloned().unwrap_or_default();
    let secs: u64 = args.iter().find_map(|a| a.strip_prefix("secs=").and_then(|v| v.parse().ok())).unwrap_or(6);
    let raws: Vec<Vec<u8>> = args.iter().filter_map(|a| a.strip_prefix("raw=")).map(unhex).collect();
    let d = nusb::list_devices().wait().unwrap().find(|d| d.vendor_id() == 0x2e1a).expect("no Insta360 device");
    println!("{:04x}:{:04x} {:?}  mode {mode}  {secs} s", d.vendor_id(), d.product_id(), d.product_string());
    if d.product_id() != 0x0002 {
        println!("not in app mode");
        return;
    }
    let dev = d.open().wait().unwrap();
    let i = dev.detach_and_claim_interface(0).wait().expect("claim interface 0");
    let mut out = i.endpoint::<Bulk, Out>(0x01).unwrap();
    let mut inp = i.endpoint::<Bulk, In>(0x81).unwrap();
    let mut irq = i.endpoint::<Interrupt, In>(0x82).unwrap();
    let t0 = Instant::now();
    let ts = || format!("{:6.3}", t0.elapsed().as_secs_f32());
    let mut send = |b: &[u8], what: &str| {
        let mut buf = Buffer::new(b.len());
        buf.extend_from_slice(b);
        out.submit(buf);
        let r = out.wait_next_complete(Duration::from_secs(2)).map(|c| c.status);
        println!("{} -> {what} ({} bytes) {:?}", ts(), b.len(), r);
        print!("{}", hex(b));
    };
    for _ in 0..4 {
        inp.submit(inp.allocate(1 << 20));
    }
    for _ in 0..2 {
        irq.submit(irq.allocate(8));
    }
    match mode.as_str() {
        "x5" => {
            send(SYNC, "X5 SYNC");
            send(HB, "X5 HB");
        }
        _ => {}
    }
    for (k, r) in raws.iter().enumerate() {
        send(r, &format!("raw #{k}"));
        std::thread::sleep(Duration::from_millis(300));
    }
    let (mut hb, mut total, mut seq, mut last): (Instant, usize, u32, Option<Vec<u8>>) = (Instant::now(), 0, 1, None);
    while t0.elapsed() < Duration::from_secs(secs) {
        if mode == "x5" && hb.elapsed() >= Duration::from_secs(1) {
            send(HB, "X5 HB");
            hb = Instant::now();
        }
        if mode == "hb" && (seq == 1 || hb.elapsed() >= Duration::from_secs(1)) {
            let p = ucd2_empty(5, seq as u8);
            seq += 1;
            send(&p, "UCD2 HB, computed");
            hb = Instant::now();
        }
        if mode == "echo-seq" && hb.elapsed() >= Duration::from_secs(1) {
            if let Some(mut p) = last.clone() {
                p[7..11].copy_from_slice(&seq.to_le_bytes());
                seq += 1;
                send(&p, "UCD2 HB, own counter");
            }
            hb = Instant::now();
        }
        if let Some(c) = irq.wait_next_complete(Duration::from_millis(1)) {
            match c.status {
                Ok(()) => {
                    println!("{} <- IRQ 0x82 {} bytes", ts(), c.buffer.len());
                    print!("{}", hex(&c.buffer));
                }
                Err(e) => println!("{} <- IRQ error {e:?}", ts()),
            }
            irq.submit(irq.allocate(8));
        }
        if let Some(c) = inp.wait_next_complete(Duration::from_millis(100)) {
            match c.status {
                Ok(()) => {
                    total += c.buffer.len();
                    println!("{} <- {} bytes (total {total})", ts(), c.buffer.len());
                    print!("{}", hex(&c.buffer[..c.buffer.len().min(512)]));
                    if c.buffer.starts_with(b"UCD2") {
                        match ucd2::decode(&c.buffer) {
                            Ok(ucd2::Packet::Heartbeat(_)) => {}
                            Ok(packet) => println!("{} {packet:?} (check unverified)", ts()),
                            Err(e) => println!("{} {e}", ts()),
                        }
                        last = Some(c.buffer.to_vec());
                        if mode == "echo" {
                            let b = c.buffer.to_vec();
                            send(&b, "echo");
                        }
                    }
                }
                Err(e) => println!("{} <- error {e:?}", ts()),
            }
            inp.submit(inp.allocate(1 << 20));
        }
    }
    println!("{} done: {total} bytes in", ts());
}
