//! Read the EXIF exposure of selected recent INSP originals. No files are written.
use link::{
    Camera,
    pb::{Media, Setting::*, Volume},
};
use std::collections::BTreeSet;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, PartialEq)]
struct Photo {
    iso: u16,
    program: u16,
    white_balance: Option<u32>,
    shutter_ns: u64,
    dims: [u32; 2],
}

// Only the primary EXIF pointer. Never follow thumbnail or maker-note chains.
fn exposure(jpeg: &[u8]) -> Option<Photo> {
    let mut rest = jpeg.strip_prefix(&[255, 216])?;
    let t = loop {
        rest = rest.strip_prefix(&[255])?;
        while rest.first() == Some(&255) {
            rest = &rest[1..];
        }
        let (&marker, tail) = rest.split_first()?;
        if matches!(marker, 0 | 0xd9 | 0xda) {
            return None;
        }
        let n = u16::from_be_bytes(tail.get(..2)?.try_into().ok()?) as usize;
        let bytes = tail.get(2..n)?;
        rest = tail.get(n..)?;
        if marker == 0xe1
            && let Some(t) = bytes.strip_prefix(b"Exif\0\0")
        {
            break t;
        }
    };
    let little = match t.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let short = |b: &[u8]| {
        let v = [b[0], b[1]];
        if little {
            u16::from_le_bytes(v)
        } else {
            u16::from_be_bytes(v)
        }
    };
    let long = |b: &[u8]| {
        let v = [b[0], b[1], b[2], b[3]];
        if little {
            u32::from_le_bytes(v)
        } else {
            u32::from_be_bytes(v)
        }
    };
    let entry = |offset: u32, tag: u16| {
        let dir = t.get(offset as usize..)?;
        let len = short(dir.get(..2)?) as usize * 12;
        let mut found = dir
            .get(2..2 + len)?
            .chunks_exact(12)
            .filter(|b| short(b) == tag);
        let b = found.next()?;
        if found.next().is_some() || long(&b[4..]) != 1 {
            return None;
        }
        Some((short(&b[2..]), &b[8..]))
    };
    let (4, ptr) = entry(long(t.get(4..8)?), 0x8769)? else {
        return None;
    };
    let dir = long(ptr);
    let (5, time) = entry(dir, 0x829a)? else {
        return None;
    };
    let rational = t.get(long(time) as usize..)?.get(..8)?;
    let numerator = u64::from(long(rational)) * 1_000_000_000;
    let denominator = u64::from(long(&rational[4..]));
    let shutter_ns = (numerator + denominator / 2).checked_div(denominator)?;
    let number = |tag| match entry(dir, tag)? {
        (3, b) => Some(u32::from(short(b))),
        (4, b) => Some(long(b)),
        _ => None,
    };
    let iso = number(0x8827)?.try_into().ok()?;
    let program = number(0x8822)?.try_into().ok()?;
    let dims = [number(0xa002)?, number(0xa003)?];
    if iso == 0 || shutter_ns == 0 || dims.contains(&0) {
        return None;
    }
    Some(Photo {
        iso,
        program,
        white_balance: number(0xa403),
        shutter_ns,
        dims,
    })
}

fn inspect(c: &Camera, model: &str, targets: &BTreeSet<u64>) -> Result<()> {
    let idle = || -> Result<()> {
        if c.capture_status().wait()?.state != 0 {
            return Err("camera busy".into());
        }
        Ok(())
    };
    let state = || -> Result<_> {
        idle()?;
        let o = c
            .settings(&[
                Model, Firmware, Lens, PhotoMode, VideoMode, Storage, Stitching,
            ])
            .wait()?;
        if o.model != model || o.stitching || o.lens != c.active_sensor().wait()?.device {
            return Err("check camera and lens".into());
        }
        Ok((o.firmware, o.lens, o.photo_mode, o.video_mode, o.storage))
    };
    let saved = state()?;
    let mut files = c.files(Media::VideoPhoto, Volume::Camera).wait()?;
    files.retain(|s| s.to_ascii_lowercase().ends_with(".insp"));
    files.sort_unstable();
    files.dedup();
    let mut selected = std::collections::BTreeMap::new();
    for file in files.iter().rev().take(36) {
        idle()?;
        let m = media::insv::Meta::parse(&c.file_extra(file, 1).wait()?);
        if m.camera == model
            && targets.contains(&m.first_frame)
            && selected
                .insert(m.first_frame, (file, m.dimension))
                .is_some()
        {
            return Err("ambiguous timestamp".into());
        }
    }
    if selected.len() != targets.len() {
        return Err("requested timestamp absent from recent photos".into());
    }
    for (stamp, (file, dims)) in selected {
        idle()?;
        let bytes = c.get(file).wait()?;
        let p = exposure(&bytes).ok_or("missing or unsupported INSP EXIF")?;
        if p.dims != dims {
            return Err("EXIF dimensions disagree with trailer".into());
        }
        println!(
            "PHOTO first_us={stamp} iso={} program={} shutter_ns={} dims={}x{} wb_mode={:?}",
            p.iso, p.program, p.shutter_ns, dims[0], dims[1], p.white_balance
        );
    }
    if state()? != saved {
        return Err("mode or storage changed".into());
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let model = match args.next().as_deref() {
        Some("x5") => "Insta360 X5",
        Some("x6") => "Insta360 X6",
        _ => return Err("usage: usb_photo_exposure x5|x6 FIRST_US ...".into()),
    };
    let mut targets = BTreeSet::new();
    for arg in args {
        let stamp = arg.parse::<u64>()?;
        if stamp == 0 || !targets.insert(stamp) || targets.len() > 36 {
            return Err("expected up to 36 unique positive timestamps".into());
        }
    }
    if targets.is_empty() {
        return Err("supply at least one first_us from a PHOTO or SHOT line".into());
    }
    let (c, _events) = if model == "Insta360 X6" {
        Camera::x6_usb()
    } else {
        Camera::usb()
    }
    .wait()?;
    let result = inspect(&c, model, &targets);
    let close = c.close().wait();
    result?;
    Ok(close?)
}

#[test]
fn bounded_primary_exif_fields() {
    // Header-only fixture. No entropy stream or image data.
    for le in [true, false] {
        let short = |x: u16| if le { x.to_le_bytes() } else { x.to_be_bytes() };
        let long = |x: u32| if le { x.to_le_bytes() } else { x.to_be_bytes() };
        let mut t = if le { b"II".to_vec() } else { b"MM".to_vec() };
        t.extend(short(42));
        t.extend(long(8));
        t.extend(short(1));
        t.extend(short(0x8769));
        t.extend(short(4));
        t.extend(long(1));
        t.extend(long(26));
        t.extend(long(0));
        t.extend(short(5));
        for (tag, kind, val) in [
            (0x829a, 5, 92),
            (0x8827, 3, 200),
            (0x8822, 3, 1),
            (0xa002, 4, 15520),
            (0xa003, 4, 7760),
        ] {
            t.extend(short(tag));
            t.extend(short(kind));
            t.extend(long(1));
            if kind == 3 {
                t.extend(short(val as u16));
                t.extend(short(0));
            } else {
                t.extend(long(val));
            }
        }
        t.extend(long(0));
        t.extend(long(1));
        t.extend(long(100));
        let mut b = vec![255, 216, 255, 224, 0, 2, 255, 225];
        b.extend(((t.len() + 8) as u16).to_be_bytes());
        b.extend(b"Exif\0\0");
        b.extend(t);
        assert_eq!(
            exposure(&b),
            Some(Photo {
                iso: 200,
                program: 1,
                white_balance: None,
                shutter_ns: 10_000_000,
                dims: [15520, 7760]
            })
        );
        for n in 0..b.len() {
            assert_eq!(exposure(&b[..n]), None);
        }
        let mut invalid = b.clone();
        invalid[16 + 18..16 + 22].fill(255);
        assert_eq!(exposure(&invalid), None);
        let n = b.len();
        b[n - 4..].fill(0);
        assert_eq!(exposure(&b), None);
    }
}
