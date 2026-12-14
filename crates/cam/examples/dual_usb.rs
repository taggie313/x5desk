//! One USB host per process. See tools/dual-camera.py.
use link::{
    Camera,
    pb::{self, CaptureState as C, RecordMode as R, Setting::*, VideoMode as V},
};
use std::{
    io::{self, BufRead, Write},
    thread::sleep,
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn check(ok: bool, msg: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(msg.to_owned().into())
    }
}
// An explicit interval must be echoed before the coordinator sends go.
// Preserve the two-word request and bare ARMED response for older clients.
fn interval(action: &str, seconds: Option<&str>) -> Result<(u64, String)> {
    if action == "interval" {
        check(seconds == Some("30"), "expected 30 seconds")?;
        return Ok((30_000_000, "ARMED seconds=30".into()));
    }
    if action == "timelapse" {
        return match seconds {
            Some("30") => Ok((30_000_000, "ARMED seconds=30 interval_ms=2000".into())),
            Some("60") => Ok((60_000_000, "ARMED seconds=60 interval_ms=5000".into())),
            _ => Err("unsupported timelapse interval".into()),
        };
    }
    let Some(seconds) = seconds else {
        return Ok((7_000_000, "ARMED".into()));
    };
    let n = seconds.parse::<u64>()?;
    check(
        action == "record" && (7..=60).contains(&n),
        "invalid duration",
    )?;
    Ok((n * 1_000_000, format!("ARMED seconds={n}")))
}

#[test]
fn bounded_recording_interval() {
    assert_eq!(
        interval("interval", Some("30")).unwrap(),
        (30_000_000, "ARMED seconds=30".into())
    );
    for arg in [None, Some("60"), Some("7")] {
        assert!(interval("interval", arg).is_err());
    }
    assert_eq!(
        interval("record", None).unwrap(),
        (7_000_000, "ARMED".into())
    );
    assert_eq!(
        interval("timelapse", Some("30")).unwrap(),
        (30_000_000, "ARMED seconds=30 interval_ms=2000".into())
    );
    for arg in [None, Some("7"), Some("31")] {
        assert!(interval("timelapse", arg).is_err());
    }
    for n in [7, 12, 60] {
        assert_eq!(
            interval("record", Some(&n.to_string())).unwrap(),
            (n * 1_000_000, format!("ARMED seconds={n}"))
        );
    }
    for value in ["0", "6", "61", "-1", "12.5", "18446744073709551615"] {
        assert!(interval("record", Some(value)).is_err());
    }
    for action in ["preview", "photo"] {
        assert!(interval(action, Some("12")).is_err());
    }
}

fn highlight_time(
    action: &str,
    token: Option<&str>,
    duration_us: u64,
    supported: bool,
) -> Result<Option<u64>> {
    let Some(value) = token else {
        return Ok(None);
    };
    let sec = value
        .strip_prefix("highlight=")
        .ok_or("expected highlight")?
        .parse::<u64>()?;
    check(
        action == "record" && supported && (4..=duration_us / 1_000_000 - 3).contains(&sec),
        "unsupported highlight time or profile",
    )?;
    Ok(Some(sec))
}

#[test]
fn highlight_requires_supported_recording_and_stop_margin() {
    assert_eq!(
        highlight_time("record", Some("highlight=4"), 7_000_000, true).unwrap(),
        Some(4)
    );
    assert_eq!(
        highlight_time("photo", None, 7_000_000, false).unwrap(),
        None
    );
    for (action, token, ok) in [
        ("preview", "highlight=4", true),
        ("record", "highlight=4", false),
        ("record", "highlight=3", true),
        ("record", "highlight=5", true),
        ("record", "4", true),
    ] {
        assert!(highlight_time(action, Some(token), 7_000_000, ok).is_err());
    }
}

fn pause(ms: u64) {
    sleep(Duration::from_millis(ms))
}
// The record can include samples outside the encoded track. Only compare
// a continuous run beginning exactly at field 24, using presentation order.
#[derive(Debug, PartialEq)]
struct ExposureSpan {
    leading: usize,
    trailing: usize,
    low_ns: u64,
    high_ns: u64,
    last_error_us: i64,
    max_error_us: u64,
}

fn exposure_span(
    samples: &[media::insv::Exposure],
    first: u64,
    rate: (u32, u32, usize),
) -> Option<ExposureSpan> {
    let (scale, ticks, count) = rate;
    if first == 0 || scale == 0 || ticks == 0 || count < 2 {
        return None;
    }
    let leading = samples.iter().position(|e| e.t == first)?;
    let frames = samples.get(leading..)?.get(..count)?;
    if samples.iter().filter(|e| e.t == first).count() != 1 {
        return None;
    }
    let mut span = ExposureSpan {
        leading,
        trailing: samples.len() - leading - count,
        low_ns: u64::MAX,
        high_ns: 0,
        last_error_us: 0,
        max_error_us: 0,
    };
    let mut previous = 0;
    let period = 1e6 * f64::from(ticks) / f64::from(scale);
    for (i, s) in frames.iter().enumerate() {
        let error = s.t.checked_sub(first)? as f64 - i as f64 * period;
        let ns = (1e9 * s.time).round();
        if s.t <= previous || error.abs() >= period / 2. || !(1.0..=1e9).contains(&ns) {
            return None;
        }
        previous = s.t;
        span.low_ns = span.low_ns.min(ns as u64);
        span.high_ns = span.high_ns.max(ns as u64);
        span.last_error_us = error.round() as i64;
        span.max_error_us = span.max_error_us.max(span.last_error_us.unsigned_abs());
    }
    Some(span)
}

fn primary_span(tr: &media::insv::Trailer, rate: (u32, u32, usize)) -> Option<ExposureSpan> {
    use media::insv::{EXPOSURE, exposure};
    let mut records = tr.recs.iter().filter(|r| r.kind == EXPOSURE);
    let size = records.next()?.size as usize;
    if records.next().is_some() || size % 16 != 0 || size > 16 * 1024 * 1024 {
        return None;
    }
    let mut data = vec![];
    tr.get(EXPOSURE, &mut data).ok()?;
    exposure_span(&exposure(&data), tr.meta.first_frame, rate)
}

#[test]
fn primary_cadence_needs_an_unbroken_run() {
    use media::insv::Exposure;
    let mut a = [1, 40001, 80002, 120000, 160001].map(|t| Exposure { t, time: 0.02 });
    let measure = |v: &[Exposure]| exposure_span(v, 40001, (25, 1, 3));
    a[3].time = 0.01;
    assert_eq!(
        measure(&a),
        Some(ExposureSpan {
            leading: 1,
            trailing: 1,
            low_ns: 10000000,
            high_ns: 20000000,
            max_error_us: 1,
            last_error_us: -1
        })
    );
    assert!(measure(&a[..3]).is_none());
    for t in [40001, 60001, 100001, 120000] {
        a[2].t = t;
        assert!(measure(&a).is_none());
    }
    a[2].t = 80001;
    a[2].time = f64::NAN;
    assert!(measure(&a).is_none());
}

/// Only report a cadence for the complete, uncut presentation, including
/// both eyes when present. Decode order can differ from display order.
fn cadence(tracks: &[media::mp4::Track], movie_ts: u32) -> Option<(u32, u32, usize)> {
    let mut result = None;
    for t in tracks.iter().filter(|t| &t.handler == b"vide") {
        let delta = t.samples.first()?.dur;
        if movie_ts == 0
            || t.timescale == 0
            || delta == 0
            || t.samples.len() < 2
            || t.edits.len() > 1
            || t.edits.iter().any(|e| e.rate != 1. || e.start < 0)
            || t.samples.iter().any(|sample| sample.dur != delta)
            || t.duration != (t.samples.len() as u64).checked_mul(delta as u64)?
        {
            return None;
        }
        let shift = t.shift(movie_ts);
        let mut times = t.samples.iter().map(|s| s.pts).collect::<Vec<_>>();
        times.sort_unstable();
        if times[0].checked_add(shift)? != 0
            || !times
                .windows(2)
                .all(|w| w[0].checked_add(delta as i64) == Some(w[1]))
            || t.end(movie_ts).is_some_and(|end| {
                end.abs_diff(t.duration as i64) > 1 + (t.timescale / movie_ts) as u64
            })
        {
            return None;
        }
        let current = (t.timescale, delta, t.samples.len());
        if result.is_some_and(|v| v != current) {
            return None;
        }
        result = Some(current);
    }
    result
}

fn photo_params(c: &Camera) -> Result<pb::Params> {
    still_params(c, pb::Profile::PhotoSingle)
}
fn still_params(c: &Camera, profile: pb::Profile) -> Result<pb::Params> {
    use pb::Param::*;
    let keys = [Format, Timer, PhotoHdr, PhotoResolution];
    let reply = c.params(&keys, profile).wait()?;
    let p = reply.params.ok_or("no photo parameters")?;
    check(
        keys.iter().all(|&k| reply.keys.contains(&(k as i32)))
            && p.format == 3
            && p.timer == 0
            && p.photo_hdr == 0
            && match (c.is_x6(), profile) {
                (true, pb::Profile::PhotoInterval) => matches!(p.photo_resolution, 25 | 27),
                (false, pb::Profile::PhotoInterval) => matches!(p.photo_resolution, 11 | 12),
                (true, _) => p.photo_resolution == 25,
                _ => p.photo_resolution == 11,
            },
        "select supported 360 resolution (high for singles), PureShot, timer off, HDR off",
    )?;
    Ok(p)
}

fn valid_storage(s: &pb::Storage) -> bool {
    s.card == pb::Card::Ok as i32 && s.free > 5_000_000_000 && s.free <= s.total
}

fn compare_lists(
    default: &[String],
    active: &[String],
    other: &[String],
    before: Option<&[String]>,
) -> Result<usize> {
    use std::collections::HashSet;
    let unique: HashSet<_> = default.iter().collect();
    let selected: HashSet<_> = active.iter().collect();
    check(
        unique.len() == default.len() && selected.len() == active.len() && unique == selected,
        "default and active inventories disagree or contain duplicate entries",
    )?;
    let other_set: HashSet<_> = other.iter().collect();
    check(
        other_set.len() == other.len(),
        "duplicate alternate volume entries",
    )?;
    if let Some(old) = before {
        let previous: HashSet<_> = old.iter().collect();
        check(
            unique
                .intersection(&other_set)
                .all(|u| previous.contains(u)),
            "new URI also present on other volume",
        )?;
    }
    Ok(unique.intersection(&other_set).count())
}

// READ_EXTRA and download take a URI without a volume. Check all new files
// in one pass so an interval sequence doesn't relist both volumes per image.
fn inventory(
    c: &Camera,
    s: &pb::Storage,
    files: &[String],
    before: Option<&[String]>,
) -> Result<String> {
    use pb::Volume::{Internal, Sd};
    let idle = || {
        check(
            c.capture_status().wait()?.state == 0,
            "inventory needs idle",
        )
    };
    let summary = if c.is_x6() {
        let (active, other) = match pb::Volume::try_from(s.volume) {
            Ok(Sd) => (Sd, Internal),
            Ok(Internal) => (Internal, Sd),
            _ => return Err("unknown X6 volume".into()),
        };
        idle()?;
        let selected = c.files(pb::Media::VideoPhoto, active).wait()?;
        idle()?;
        let alternate = c.files(pb::Media::VideoPhoto, other).wait()?;
        let duplicates = compare_lists(files, &selected, &alternate, before)?;
        format!(
            "source={active:?} other={other:?} other_files={} shared_paths={duplicates}",
            alternate.len()
        )
    } else {
        "source=Camera".to_owned()
    };
    idle()?;
    let current = c
        .settings(&[Storage])
        .wait()?
        .storage
        .ok_or("storage unavailable")?;
    check(
        current.volume == s.volume
            && current.total == s.total
            && matches!(
                pb::Card::try_from(current.card),
                Ok(pb::Card::Ok | pb::Card::Full)
            ),
        "storage changed",
    )?;
    Ok(summary)
}

#[test]
fn inventory_distinguishes_volume_and_order() {
    let selected = ["a".to_string(), "b".to_string()];
    let reversed = [selected[1].clone(), selected[0].clone()];
    assert_eq!(compare_lists(&selected, &reversed, &[], None).unwrap(), 0);
    assert_eq!(
        compare_lists(&selected, &reversed, &selected[..1], Some(&selected[..1])).unwrap(),
        1
    );
    assert!(compare_lists(&selected, &selected[..1], &[], None).is_err());
    assert!(compare_lists(&selected, &reversed, &selected[1..], Some(&selected[..1])).is_err());
    let dup = ["a".to_string(), "a".to_string()];
    assert!(compare_lists(&dup, &dup, &[], None).is_err());
    let mut s = pb::Storage {
        total: 10_000_000_000,
        free: 6_000_000_000,
        ..Default::default()
    };
    assert!(valid_storage(&s));
    s.card = pb::Card::Locked as i32;
    assert!(!valid_storage(&s));
    s.card = 0;
    s.free = s.total + 1;
    assert!(!valid_storage(&s));
}

fn shoot(
    c: &Camera,
    storage: &pb::Storage,
    before: &[String],
    p: pb::Params,
    late: u64,
) -> Result<u64> {
    let sent = Instant::now();
    let reply = c
        .take_photo(pb::TakePhoto {
            kind: pb::take_photo::Kind::Single as i32,
            format: p.format,
        })
        .wait();
    let ack = sent.elapsed().as_micros();
    // Timed out requests may still produce a file. Never issue a second shutter.
    let uri = match reply {
        Ok(v) => v.photo.map(|file| file.uri).unwrap_or_default(),
        Err(link::Error::Timeout) => String::new(),
        Err(e) => return Err(e.into()),
    };
    while sent.elapsed() < Duration::from_secs(90) {
        pause(500);
        if c.capture_status().wait()?.state != 0 {
            continue;
        }
        let files = c.files(pb::Media::VideoPhoto, pb::Volume::Camera).wait()?;
        let mut added = files.iter().filter(|f| !before.contains(f));
        let Some(file) = added.next() else { continue };
        check(
            added.next().is_none()
                && file.to_ascii_lowercase().ends_with(".insp")
                && (uri.is_empty() || uri == *file),
            "unexpected photo result",
        )?;
        let saved = sent.elapsed().as_micros();
        inventory(c, storage, &files, Some(before))?;
        let m = media::insv::Meta::parse(&c.file_extra(file, 1).wait()?);
        check(
            m.camera
                == if c.is_x6() {
                    "Insta360 X6"
                } else {
                    "Insta360 X5"
                }
                && m.dimension[0] > 0
                && m.dimension[1] > 0,
            "unverified photo metadata",
        )?;
        check(photo_params(c)? == p, "photo profile changed")?;
        println!(
            "PHOTO late_us={late} reply_us={ack} saved_us={saved} uri_confirmed={} dims={}x{} guard={:?} first_us={}",
            !uri.is_empty(),
            m.dimension[0],
            m.dimension[1],
            m.guard_code,
            m.first_frame
        );
        return Ok(m.first_frame);
    }
    Err("no new idle photo confirmed".into())
}

// This optional check never programs a camera. Full Auto on X5 can
// remember both numeric axes, so program 3 is required on each host.
fn manual_pair(c: &Camera, o: &pb::Settings, wb: bool) -> Result<String> {
    use pb::Param::*;
    if o.photo_mode == pb::PhotoMode::PhotoSingle as i32 && o.lens() == pb::Lens::Both {
        let mut keys = vec![PhotoExposure];
        if wb {
            keys.push(WhiteBalance);
        }
        let r = c.params(&keys, pb::Profile::PhotoSingle).wait()?;
        check(
            keys.iter().all(|k| r.keys.contains(&(*k as i32))),
            "missing photo exposure setting",
        )?;
        let p = r.params.ok_or("missing photo params")?;
        let e = p.photo_exposure.ok_or("missing photo exposure")?;
        return manual_token(e, None, wb.then_some(p.white_balance));
    }
    check(
        o.video_mode() == V::VideoSuper && matches!(o.lens(), pb::Lens::Front | pb::Lens::Rear),
        "select single-lens FreeFrame",
    )?;
    let mut keys = vec![Resolution, Fov, Horizon, VideoExposure];
    if wb {
        keys.push(WhiteBalance);
    }
    if c.is_x6() {
        keys.push(ExposureControl);
    }
    let reply = c.params(&keys, pb::Profile::VideoSuper).wait()?;
    check(
        keys.iter().all(|k| reply.keys.contains(&(*k as i32))),
        "missing FreeFrame setting",
    )?;
    let p = reply.params.ok_or("missing FreeFrame params")?;
    let e = p.video_exposure.ok_or("missing exposure")?;
    check(
        matches!(p.resolution, 24 | 48)
            && p.fov == 14
            && p.horizon == 1
            && (!c.is_x6() || p.exposure_control == Some(2)),
        "select manual FreeFrame 4K25 or 4K30 MegaView with horizon on",
    )?;
    let fps = if p.resolution == 48 { 25 } else { 30 };
    manual_token(e, Some(fps), wb.then_some(p.white_balance))
}

fn manual_token(e: pb::params::Exposure, fps: Option<u32>, balance: Option<u32>) -> Result<String> {
    check(
        e.program == 3 && link::x6::freeframe_exposure(e),
        "select a supported manual ISO and shutter",
    )?;
    let d = link::x6::freeframe_denominator(e.shutter).ok_or("unknown shutter")?;
    check(
        d >= fps.unwrap_or(30),
        "shutter too slow for paired capture",
    )?;
    let mut token = format!("manual={}/{}", e.iso, (1_000_000 + d / 2) / d);
    if fps == Some(25) {
        token.push_str(" fps=25");
    }
    if let Some(wb) = balance {
        check(
            wb != 0 && link::x6::freeframe_wb(wb),
            "select a fixed white balance",
        )?;
        token.push_str(&format!(" wb={wb}"));
    }
    Ok(token)
}

#[test]
fn manual_still_settings() {
    let e = pb::params::Exposure {
        program: 3,
        iso: 200,
        shutter: 0.01,
    };
    assert_eq!(
        manual_token(e, None, Some(5000)).unwrap(),
        "manual=200/10000 wb=5000"
    );
    assert!(manual_token(e, None, Some(0)).is_err());
    assert!(manual_token(pb::params::Exposure { program: 5, ..e }, None, None).is_err());
    assert!(manual_token(pb::params::Exposure { shutter: 0.04, ..e }, None, None).is_err());
}

// X5 can acknowledge STOP_LAPSE with an empty URI. Accept only a
// unique new main file and still check its trailer, lens and profile.
fn lapse_original<'a>(before: &[String], files: &'a [String], reply: &str) -> Result<&'a str> {
    let mut added = files
        .iter()
        .filter(|f| !before.contains(f) && f.to_ascii_lowercase().ends_with(".insv"));
    let main = added.next().ok_or("no new timelapse")?;
    check(added.next().is_none(), "ambiguous timelapse")?;
    check(
        reply.is_empty() || reply == main,
        "unexpected timelapse path",
    )?;
    Ok(main)
}

#[test]
fn timelapse_requires_one_new_original() {
    let old = vec!["old.insv".to_owned()];
    let mut now = old.clone();
    now.push("new.lrv".to_owned());
    assert!(lapse_original(&old, &now, "").is_err());
    now.push("new.INSV".to_owned());
    assert_eq!(lapse_original(&old, &now, "").unwrap(), "new.INSV");
    assert!(lapse_original(&old, &now, "new.INSV").is_ok());
    assert!(lapse_original(&old, &now, "old.insv").is_err());
    now.push("second.insv".to_owned());
    assert!(lapse_original(&old, &now, "new.INSV").is_err());
}

// Float ranges only, without assigning subject or tracking semantics.
fn framing_range<'a>(
    packets: impl Iterator<Item = &'a link::telemetry::InstaFrame>,
) -> Option<(usize, [f32; 8], [f32; 8])> {
    let mut low = [f32::INFINITY; 8];
    let mut high = [f32::NEG_INFINITY; 8];
    let mut count = 0;
    for packet in packets {
        for (i, &v) in packet.values[6..].iter().enumerate() {
            low[i] = low[i].min(v);
            high[i] = high[i].max(v);
        }
        count += 1;
    }
    (count != 0).then_some((count, low, high))
}

#[test]
fn stationary_framing_fields_can_move_with_angle() {
    use link::telemetry::InstaFrame;
    let mut a = InstaFrame {
        header: (6, 0),
        values: [0.; 14],
    };
    a.values[6..].copy_from_slice(&[0.9984375, 0.408934, 1. / 640., 1. / 360., 0., 1., 0., 0.]);
    let mut b = a;
    b.values[6..8].copy_from_slice(&[0.8419488, 0.4505926]);
    let (n, low, high) = framing_range([&a, &b].into_iter()).unwrap();
    assert_eq!(n, 2);
    assert_eq!(low[0], b.values[6]);
    assert_eq!(high[1], b.values[7]);
    assert_eq!(high[2..], low[2..]);
    assert!(framing_range(std::iter::empty()).is_none());
}

// Decode a small luma plane on the camera host. Keep pixels out of
// the coordinator pipe and avoid comparing limited- and full-range codes.
fn light_report(pixels: &[u8]) -> Result<String> {
    let size = 64 * 64;
    check(
        pixels.len() % size == 0 && pixels.len() >= 10 * size,
        "incomplete preview decode",
    )?;
    let frames = pixels.len() / size;
    let mut dark = 0;
    let mut flat = 0;
    let mut sum = 0u64;
    let mut peak = 0;
    for frame in pixels.chunks_exact(size) {
        let mut min = 255;
        let mut max = 0;
        let mut shadows = 0;
        for &v in frame {
            shadows += usize::from(v <= 24);
            sum += v as u64;
            min = min.min(v);
            max = max.max(v);
        }
        peak = peak.max(max);
        flat += usize::from(max - min <= 1);
        dark += usize::from(shadows * 100 >= size * 95);
    }
    let status = if flat * 10 >= frames * 9 {
        "flat"
    } else if dark * 10 >= frames * 9 {
        "dark"
    } else {
        "variation"
    };
    Ok(format!(
        "LIGHT frames={frames} flat={flat} dark={dark} mean={:.2} peak={peak} status={status}",
        sum as f64 / pixels.len() as f64
    ))
}

fn preview_light(encoded: Vec<u8>, x6: bool) -> Result<String> {
    use std::process::{Command, Stdio};
    check(!encoded.is_empty(), "missing preview video")?;
    let mut child = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            if x6 { "hevc" } else { "h264" },
            "-i",
            "pipe:0",
            "-vf",
            "scale=64:64:flags=area:out_range=full,format=gray",
            "-frames:v",
            "600",
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().ok_or("decoder input")?;
    let send = std::thread::spawn(move || input.write_all(&encoded));
    let output = child.wait_with_output()?;
    send.join().map_err(|_| "decoder input failed")??;
    check(output.status.success(), "ffmpeg preview decode failed")?;
    light_report(&output.stdout)
}

#[test]
fn light_check_separates_flat_and_dark() {
    let mut b = vec![16; 4096 * 10];
    assert!(light_report(&b).unwrap().ends_with("status=flat"));
    for f in b.chunks_exact_mut(4096) {
        f[0] = 21;
    }
    assert!(light_report(&b).unwrap().ends_with("status=dark"));
    for f in b.chunks_exact_mut(4096) {
        f[0] = 190;
    }
    assert!(light_report(&b).unwrap().ends_with("status=dark"));
    for f in b.chunks_exact_mut(4096) {
        f[..512].fill(190);
    }
    assert!(light_report(&b).unwrap().ends_with("status=variation"));
    assert!(light_report(&b[..b.len() - 1]).is_err());
}

fn operate(c: &Camera, rx: &std::sync::mpsc::Receiver<link::Event>) -> Result<()> {
    let series = std::env::args().any(|s| s == "--series");
    for _ in 0..if series { 3 } else { 1 } {
        run(c, rx, series)?;
        if series {
            println!("SAVED");
            io::stdout().flush()?;
        }
    }
    Ok(())
}

fn run(c: &Camera, rx: &std::sync::mpsc::Receiver<link::Event>, paced: bool) -> Result<()> {
    let epoch = Instant::now();
    let us = || epoch.elapsed().as_micros() as u64;
    let wait = |at: u64| {
        while let Some(left) = at.checked_sub(us()) {
            if left > 1500 {
                sleep(Duration::from_micros((left - 1000).min(20000)))
            } else {
                std::hint::spin_loop()
            }
        }
    };
    let read = || {
        c.settings(&[
            Model, Firmware, Lens, VideoMode, PhotoMode, Battery, Storage, Temp, Stitching,
        ])
        .wait()
    };
    let idle = || check(c.capture_status().wait()?.state == 0, "not idle");
    let list = || c.files(pb::Media::VideoPhoto, pb::Volume::Camera).wait();
    let preflight = || -> Result<_> {
        idle()?;
        let o = read()?;
        check(
            if c.is_x6() {
                o.model == "Insta360 X6" && o.firmware == "v1.4.165"
            } else {
                o.model == "Insta360 X5" && o.firmware == "v1.14.21"
            },
            "firmware",
        )?;
        check(
            o.battery
                .as_ref()
                .is_some_and(|b| (31..=100).contains(&cam::camera::level(b).0))
                && o.temp < 50
                && !o.stitching
                && o.storage.as_ref().is_some_and(valid_storage)
                && (o.photo_mode == 100
                    || (matches!(
                        o.photo_mode(),
                        pb::PhotoMode::PhotoSingle | pb::PhotoMode::PhotoInterval
                    ) && o.video_mode == V::VideoNone as i32
                        && o.lens() == pb::Lens::Both))
                && o.lens == c.active_sensor().wait()?.device,
            "preflight",
        )?;
        Ok(o)
    };
    let o = preflight()?;
    let wb = std::env::args().any(|a| a == "--match-wb");
    let matched = (wb || std::env::args().any(|a| a == "--match-manual"))
        .then(|| manual_pair(c, &o, wb))
        .transpose()?;
    let photo = if o.photo_mode == pb::PhotoMode::PhotoSingle as i32 {
        Some(photo_params(c)?)
    } else {
        None
    };
    let stills = o.photo_mode == pb::PhotoMode::PhotoInterval as i32;
    let series = if stills {
        Some(still_params(c, pb::Profile::PhotoInterval)?)
    } else {
        None
    };
    let kind = if stills {
        pb::LapseMode::Interval
    } else {
        pb::LapseMode::Video
    };
    let lapse = o.video_mode() == V::VideoTimelapse;
    let verify_lapse = || -> Result<u32> {
        if stills {
            check(
                Some(still_params(c, pb::Profile::PhotoInterval)?) == series,
                "interval photo settings changed",
            )?;
        } else {
            check(o.lens() == pb::Lens::Both && lapse, "select 360 timelapse")?;
            let p = c
                .params(&[pb::Param::Resolution], pb::Profile::VideoTimelapse)
                .wait()?;
            check(
                p.keys.contains(&(pb::Param::Resolution as i32))
                    && p.params.ok_or("no profile")?.resolution == 167,
                "select 8K30",
            )?;
        }
        let opts = c
            .call::<pb::ReadLapseReply>(
                link::code::READ_LAPSE,
                &pb::ReadLapse { mode: kind as i32 },
                Duration::from_secs(4),
            )
            .wait()?
            .options;
        let opts = opts.ok_or("missing interval")?;
        check(
            matches!(
                (stills, opts.interval_ms),
                (true, 5000 | 10000) | (false, 2000 | 5000)
            ) && opts
                == pb::LapseOptions {
                    interval_ms: opts.interval_ms,
                    ..Default::default()
                },
            "select 5 or 10 s for photos, 2 or 5 s for video with default duration, speed and output",
        )?;
        Ok(opts.interval_ms)
    };
    let photo_spacing = if stills { verify_lapse()? } else { 0 };
    let video = match o.video_mode() {
        V::VideoTimelapse => None,
        V::VideoNone if photo.is_some() || stills => None,
        V::VideoGimbal => Some((R::Gimbal, C::GimbalRecording)),
        V::VideoNormal => Some((R::Normal, C::Recording)),
        V::VideoSuper => Some((R::Super, C::SuperRecording)),
        V::VideoPure => Some((R::Pure, C::PureRecording)),
        _ => return Err("unsupported recording mode".into()),
    };
    let before = list()?;
    let storage = o.storage.as_ref().ok_or("missing storage")?;
    let origin = inventory(c, storage, &before, None)?;
    let (percent, charging) = cam::camera::level(o.battery.as_ref().ok_or("missing battery")?);
    let health = format!("{origin} battery_pct={percent} charging={charging}");
    let clock = || -> Result<(u64, i64)> {
        let mut best = (u64::MAX, 0);
        for i in 0..if paced { 40 } else { 20 } {
            if i >= 7 && best.0 <= 12_000 {
                break;
            }
            let a = us();
            let t = c.settings(&[MediaClock]).wait()?.media_clock;
            let b = us();
            if t > 0 && b - a < best.0 {
                best = (b - a, ((a + b) / 2) as i64 - t * 1000);
            }
        }
        check(best.0 != u64::MAX, "media clock unavailable")?;
        Ok(best)
    };
    use pb::{Param as P, Profile as F};
    let mut supports_mark = false;
    let mut rear_freeframe_4k30 = false;
    if let Some(p) = photo {
        println!(
            "READY {} photo timer={} res={} files={} {health}{}",
            if c.is_x6() { "x6" } else { "x5" },
            p.timer,
            p.photo_resolution,
            before.len(),
            matched
                .as_ref()
                .map(|m| format!(" {m}"))
                .unwrap_or_default()
        );
    } else if stills {
        println!(
            "READY {} interval interval_ms={photo_spacing} timer=0 files={} {health}",
            if c.is_x6() { "x6" } else { "x5" },
            before.len()
        );
    } else if lapse {
        let ms = verify_lapse()?;
        println!(
            "READY {} timelapse interval_ms={ms} res=167 files={} {health}",
            if c.is_x6() { "x6" } else { "x5" },
            before.len()
        );
    } else if let Some((mode, _)) = video {
        let accessory = c.settings(&[RemoteVersion, RemoteType]).wait()?;

        let profile = match mode {
            R::Gimbal => F::VideoGimbal,
            R::Pure => F::VideoPure,
            R::Super => F::VideoSuper,
            _ => F::VideoNormal,
        };
        let mut keys = vec![
            P::Resolution,
            P::ColorMode,
            P::Hdr,
            P::Bitrate,
            P::LensExposure,
            P::MeteringEnable,
            P::Log,
            P::VideoExposure,
        ];
        if mode == R::Super {
            keys.extend([P::Fov, P::Horizon]);
        }
        let params = c.params(&keys, profile).wait()?;
        let p = params.params.ok_or("no params")?;
        rear_freeframe_4k30 = c.is_x6()
            && mode == R::Super
            && o.lens() == pb::Lens::Rear
            && p.resolution == 24
            && p.fov == 14
            && p.horizon == 1;
        supports_mark = matches!(
            (c.is_x6(), o.lens(), mode, p.resolution),
            (true, pb::Lens::Front, R::Super, 418)
                | (false, pb::Lens::Both, R::Pure, 167)
                | (_, pb::Lens::Front | pb::Lens::Rear, R::Super, 24 | 48)
        );
        print!(
            "READY {} remote={:?}/{} res={} color={:?} hdr={} bitrate={:?} lens_exp={} log={} metering={:?} keys={:?} ",
            if c.is_x6() { "x6" } else { "x5" },
            accessory.remote_type,
            accessory.remote_version.is_some(),
            p.resolution,
            p.color_mode,
            p.hdr,
            p.bitrate,
            p.lens_exposure,
            p.log,
            p.metering_enable
                .filter(|_| params.keys.contains(&(P::MeteringEnable as i32))),
            params.keys
        );
        println!(
            " {:?} {:?} files={} free={} temp={} {health}{}",
            o.lens(),
            mode,
            before.len(),
            o.storage.as_ref().unwrap().free,
            o.temp,
            matched
                .as_ref()
                .map(|v| format!(" {v}"))
                .unwrap_or_default()
        );
    }
    io::stdout().flush()?;
    check(!paced || photo.is_some(), "series requires single photos")?;
    let mut lines = io::stdin().lock().lines();
    while let Some(line) = lines.next() {
        let line = line?;
        if line == "ping" {
            println!("{}", us());
            io::stdout().flush()?;
            continue;
        }
        let mut args = line.split_whitespace();
        let action = args.next().ok_or("action")?;
        let light = std::env::args().any(|a| a == "--light");
        check(!light || action == "preview", "light check needs preview")?;
        let at = args.next().ok_or("deadline")?.parse::<u64>()?;
        let (duration_us, mut armed) = interval(action, args.next())?;
        if light {
            armed.push_str(" light");
        }
        let highlight = highlight_time(action, args.next(), duration_us, supports_mark)?;
        if let Some(sec) = highlight {
            armed.push_str(&format!(" highlight={sec}"));
        }
        check(args.next().is_none(), "unexpected arguments")?;
        let gimbal = matches!(video, Some((R::Gimbal, _)));
        if let Some(p) = photo {
            check(
                action == "photo" && photo_params(c)? == p,
                "photo action or profile changed",
            )?;
        } else if stills {
            check(
                action == "interval" && verify_lapse()? == photo_spacing,
                "interval profile changed",
            )?;
            armed.push_str(&format!(" interval_ms={photo_spacing}"));
        } else if lapse {
            check(action == "timelapse", "timelapse action required")?;
            check(
                verify_lapse()?
                    == if duration_us == 30_000_000 {
                        2000
                    } else {
                        5000
                    },
                "spacing changed",
            )?;
        } else {
            check(
                action == "preview" || (action == "record" && !gimbal),
                "unsupported action for mode",
            )?;
        }
        let selected = if gimbal {
            let reply = c.params(&[P::ViewAngle], F::VideoGimbal).wait()?;
            reply
                .params
                .filter(|_| reply.keys.contains(&(P::ViewAngle as i32)))
                .and_then(|v| v.view_angle)
        } else {
            None
        };
        let initial = if action != "preview" {
            Some(clock()?)
        } else {
            None
        };
        if paced {
            check(
                initial.is_some_and(|v| v.0 <= 20_000),
                "unreliable series clock",
            )?;
        }
        if let Some(expected) = &matched {
            check(
                matches!(action, "record" | "photo" | "preview")
                    && manual_pair(c, &o, wb)? == *expected,
                "manual profile changed",
            )?;
            armed.push(' ');
            armed.push_str(expected);
        }
        let fresh = preflight()?;
        check(
            fresh.photo_mode == o.photo_mode
                && fresh.video_mode == o.video_mode
                && fresh.lens == o.lens
                && fresh.storage == o.storage,
            "state changed",
        )?;
        check(
            (100_000..=8_000_000).contains(&at.saturating_sub(us())),
            "deadline missed",
        )?;
        println!("{armed}");
        io::stdout().flush()?;
        if lines.next().transpose()?.as_deref() != Some("go") {
            return Err("cancelled".into());
        }
        wait(at);
        let start = us();
        check(start - at < 50_000, "late wake")?;
        if let Some(p) = photo {
            let stamp = shoot(c, storage, &before, p, start - at)?;
            let pre = initial.ok_or("missing clock")?;
            let post = clock()?;
            println!(
                "MEDIA rtt_us={}/{} drift_us={}",
                pre.0,
                post.0,
                post.1 - pre.1
            );
            if stamp > 0 {
                println!(
                    "FIRST relative_us={} post_us={}",
                    stamp as i64 + pre.1 - at as i64,
                    stamp as i64 + post.1 - at as i64
                );
            }
            let end = preflight()?;
            if let Some(expected) = &matched {
                check(
                    manual_pair(c, &end, wb)? == *expected,
                    "photo exposure changed",
                )?;
            }
            check(
                end.photo_mode == o.photo_mode && end.lens == o.lens,
                "mode changed",
            )?;
            return Ok(());
        }
        if action == "preview" {
            let (mode, _) = video.ok_or("video setup missing")?;
            let mut first = None;
            let mut times = vec![];
            let mut encoded = Vec::new();
            let mut overflow = false;
            let mut bytes = 0;
            let mut kinds = std::collections::BTreeMap::new();
            let mut dims = None;
            let mut packets = std::collections::BTreeMap::new();
            let mut headers = std::collections::BTreeSet::new();
            let mut unknown = 0;
            let mut history = link::telemetry::History::default();
            let mut video = std::collections::BTreeSet::new();
            match c.live_start().wait() {
                Err(link::Error::Status(500, _)) if c.is_x6() => {
                    pause(1800);
                    c.live_start().wait()?
                }
                Err(link::Error::Timeout) if c.is_x6() => {
                    c.live_stop().wait()?;
                    pause(500);
                    c.live_start().wait()?
                }
                r => r?,
            }
            while us() < at + 6_000_000 {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(link::Event::Frame(f)) => {
                        *kinds.entry(f.kind).or_insert(0usize) += 1;
                        history.push(&f);
                        if f.kind == link::stream::INSTAFRAME {
                            if let Some(v) = f.instaframe() {
                                headers.insert(v.header);
                                packets.insert(f.ts, v);
                            } else {
                                unknown += 1;
                            }
                        } else if f.kind == link::stream::VIDEO {
                            video.insert(f.ts);
                            if light && !overflow {
                                overflow = encoded.len() + f.data.len() > 32 * 1024 * 1024;
                                if !overflow {
                                    encoded.extend_from_slice(&f.data);
                                }
                            }
                            first.get_or_insert(
                                f.at.saturating_duration_since(epoch)
                                    .as_micros()
                                    .saturating_sub(at as u128),
                            );
                            if !times.is_empty() {
                                bytes += f.data.len();
                            }
                            times.push(f.at);
                        }
                    }
                    Ok(link::Event::Note(link::Note::Live(v))) => {
                        dims = Some((v.width, v.height, v.fps))
                    }
                    Ok(link::Event::Closed(e)) => return Err(e.into()),
                    _ => {}
                }
            }
            c.live_stop().wait()?;
            idle()?;
            check(times.len() > 1, "no preview")?;
            if !packets.is_empty() || unknown != 0 {
                let mut angles = std::collections::BTreeMap::new();
                let mut matched = 0;
                let mut unresolved = 0;
                for (ts, packet) in &packets {
                    if video.contains(ts) {
                        matched += 1;
                        if let Some(n) = packet.observed_angle() {
                            *angles.entry(n).or_insert(0usize) += 1;
                        } else {
                            unresolved += 1;
                        }
                    }
                }
                if mode == R::Gimbal {
                    if let Some((n, low, high)) = framing_range(
                        packets
                            .iter()
                            .filter_map(|(ts, p)| video.contains(ts).then_some(p)),
                    ) {
                        println!("RAW83 offsets=40..68 samples={n} min={low:?} max={high:?}");
                    }
                    println!(
                        "FRAMING selected={selected:?} matched={matched} degrees={angles:?} unresolved={unresolved}"
                    );
                }
                println!(
                    "EXTRA83 valid={} unmatched={} unknown={unknown} headers={headers:?}",
                    packets.len(),
                    packets.len() - matched
                );
            }
            if let Some((ts, value)) = video.iter().rev().find_map(|&t| {
                let reading = if o.lens() == pb::Lens::Both {
                    history.at(t)
                } else {
                    history.single_at(t, rear_freeframe_4k30)
                };
                reading.map(|v| (t, v))
            }) {
                println!("LIVE ts_ms={ts} {value:?}");
            }
            if light {
                check(!overflow, "preview exceeded 32 MiB")?;
                println!("{}", preview_light(encoded, c.is_x6())?);
            }
            let span = times.last().unwrap().duration_since(times[0]).as_secs_f64();
            println!(
                "PREVIEW first_packet_us={first:?} dims={dims:?} fps={:.2} mbps={:.2} kinds={kinds:x?}",
                (times.len() - 1) as f64 / span,
                bytes as f64 * 8e-6 / span
            );
            return Ok(());
        }

        let initial = initial.ok_or("missing clock")?;
        // Do not write to stdout until stopped, even if the coordinator disconnects.
        let (state, ack) = if let Some((mode, state)) = video {
            (state, c.start_capture(mode).wait())
        } else {
            check(lapse || stills, "video setup missing")?;
            (
                if stills {
                    C::IntervalPhotos
                } else {
                    C::TimelapseRecording
                },
                c.start_timelapse(kind).wait(),
            )
        };
        let ack_at = us();
        wait(at + 3_000_000);
        let active = c.capture_status().wait();
        // Collect the reply after the stop. A mark timeout can exceed the remaining interval.
        let mark = highlight.map(|sec| {
            let target = at + sec * 1_000_000;
            wait(target);
            let late = us() - target;
            let sent = if late < 50_000
                && ack.is_ok()
                && active.as_ref().is_ok_and(|s| s.state == state as i32)
            {
                Some(c.highlight(sec * 1000))
            } else {
                None
            };
            (late, sent)
        });
        wait(at + duration_us);
        let stop = us();
        let finish = || {
            if let Some((mode, _)) = video {
                c.stop_capture(mode).wait()
            } else {
                c.stop_timelapse(kind).wait()
            }
        };
        let mut file = if ack.is_ok() || active.as_ref().is_ok_and(|s| s.state == state as i32) {
            finish()
        } else {
            Err(link::Error::Changed)
        };
        let stop_ack = us();
        pause(1800);
        let mut after = c
            .capture_status()
            .wait()
            .or_else(|_| c.capture_status().wait())?;
        if after.state == state as i32 {
            pause(1300);
            let again = c.capture_status().wait()?;
            if !stills && again.state == after.state && again.elapsed > after.elapsed {
                file = finish();
                pause(2500);
                after = c.capture_status().wait()?;
            }
        }
        for _ in 0..24 {
            if after.state == 0 {
                break;
            }
            pause(500);
            after = c.capture_status().wait()?;
        }
        println!(
            "TIMING start={} ack={} stop={} stop_ack={} active={:?} idle={}",
            start - at,
            ack_at - at,
            stop - at - duration_us,
            stop_ack - at - duration_us,
            active.as_ref().map(|s| s.state),
            after.state == 0
        );
        check(after.state == 0, "check camera recording state")?;
        ack?;
        check(active?.state == state as i32, "unexpected state")?;
        let mut uri = file?.uri;
        let mut files = list()?;
        if stills {
            let post = clock()?;
            println!(
                "MEDIA rtt_us={}/{} drift_us={}",
                initial.0,
                post.0,
                post.1 - initial.1
            );
            let mut stable = 0;
            for _ in 0..12 {
                pause(750);
                idle()?;
                let updated = list()?;
                stable = if updated == files { stable + 1 } else { 0 };
                files = updated;
                if stable >= 4 && files.iter().any(|f| !before.contains(f)) {
                    break;
                }
            }
            check(stable >= 4, "interval files still changing")?;
            check(
                uri.is_empty() || (!before.contains(&uri) && files.contains(&uri)),
                "interval reply missing from new files",
            )?;
            inventory(c, storage, &files, Some(&before))?;
            let mut shots = vec![];
            for file in files.iter().filter(|f| !before.contains(f)) {
                check(
                    file.to_ascii_lowercase().ends_with(".insp"),
                    "unexpected interval file",
                )?;
                let m = media::insv::Meta::parse(&c.file_extra(file, 1).wait()?);
                check(
                    m.camera == o.model && m.dimension[0] > 0 && m.dimension[1] > 0,
                    "interval metadata",
                )?;
                shots.push((m.first_frame, m.dimension, uri == *file));
            }
            shots.sort();
            check(!shots.is_empty(), "no interval photos saved")?;
            for (stamp, dims, reply) in shots {
                println!(
                    "SHOT first_us={stamp} relative_us={} post_us={} dims={}x{} reply={reply}",
                    stamp as i64 + initial.1 - at as i64,
                    stamp as i64 + post.1 - at as i64,
                    dims[0],
                    dims[1]
                );
            }
            let end = preflight()?;
            check(
                end.photo_mode == o.photo_mode
                    && end.lens == o.lens
                    && verify_lapse()? == photo_spacing,
                "interval changed",
            )?;
            return Ok(());
        }
        if lapse {
            for _ in 0..10 {
                if files
                    .iter()
                    .any(|f| !before.contains(f) && f.to_ascii_lowercase().ends_with(".insv"))
                {
                    break;
                }
                pause(500);
                idle()?;
                files = list()?;
            }
            let main = lapse_original(&before, &files, &uri)?;
            println!(
                "LAPSE reply_empty={} reply_matches={}",
                uri.is_empty(),
                uri == main
            );
            uri = main.to_owned();
        }
        check(
            !uri.is_empty() && !before.contains(&uri) && files.contains(&uri),
            "missing new clip",
        )?;
        let end = read()?;
        let post = clock()?;
        println!(
            "MEDIA rtt_us={}/{} drift_us={}",
            initial.0,
            post.0,
            post.1 - initial.1
        );
        check(
            (o.lens, o.video_mode) == (end.lens, end.video_mode),
            "mode changed",
        )?;
        inventory(c, storage, &files, Some(&before))?;
        println!(
            "SAVED additions={} mode_unchanged=true",
            files.iter().filter(|f| !before.contains(f)).count()
        );
        let raw = c.file_extra(&uri, 1).wait()?;
        let m = media::insv::Meta::parse(&raw);
        check(
            m.camera == o.model && m.duration_ms > 0,
            "invalid clip metadata",
        )?;
        println!(
            "META ms={} fps={} frames={} guard={:?}",
            m.duration_ms, m.fps, m.frames, m.guard_code
        );
        if m.first_frame > 0 {
            println!(
                "FIRST relative_us={} post_us={}",
                m.first_frame as i64 + initial.1 - at as i64,
                m.first_frame as i64 + post.1 - at as i64
            );
        }
        if lapse {
            check(
                m.group.kind == 2
                    && m.stream == 4
                    && m.dimension == [3840, 3840]
                    && m.first_frame > 0,
                "unexpected timelapse metadata",
            )?;
            check(
                verify_lapse()?
                    == if duration_us == 30_000_000 {
                        2000
                    } else {
                        5000
                    },
                "spacing changed",
            )?;
        }
        let saved_mark = if let Some((late, sent)) = mark {
            sent.ok_or("highlight skipped, check saved recording")?
                .wait()?;
            let data = c.file_extra(&uri, media::insv::HIGHLIGHT.into()).wait()?;
            let marks = media::insv::marks(&data);
            let [stamp] = marks.as_slice() else {
                return Err("expected one saved highlight".into());
            };
            check(
                m.first_frame > 0 && *stamp >= m.first_frame as u64,
                "invalid highlight timestamp",
            )?;
            let offset = stamp - m.first_frame as u64;
            check(
                offset < m.duration_ms as u64 * 1000,
                "highlight outside clip",
            )?;
            println!("HIGHLIGHT late_us={late} offset_us={offset}");
            Some(*stamp)
        } else {
            None
        };
        if std::env::args().any(|a| a == "--measure") {
            let dir = std::env::temp_dir().join(format!("dual-usb-{}", std::process::id()));
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(&dir)?;
            let path = dir.join("take.insv");
            let begin = Instant::now();
            let measured = (|| -> Result<()> {
                c.download(&uri, &path, 1).done.wait()?;
                let dt = begin.elapsed().as_secs_f64();
                let size = path.metadata()?.len();
                let mp = media::mp4::Mp4::open(&path)?;
                let rate = mp.video_mbps().ok_or("missing video rate")?;
                print_tracks(&mp)?;
                let tr = media::insv::Trailer::open(&path)?;
                check(
                    tr.meta.first_frame == m.first_frame && rate > 0.,
                    "file mismatch",
                )?;
                if lapse {
                    let mut data = vec![];
                    tr.get(media::insv::EXPOSURE, &mut data)?;
                    check(data.len() % 16 == 0, "truncated exposure data")?;
                    let samples = media::insv::exposure(&data);
                    let elapsed = samples
                        .iter()
                        .filter_map(|q| q.t.checked_sub(m.first_frame))
                        .collect::<Vec<_>>();
                    println!("LAPSE exposure_us={elapsed:?}");
                }
                if let Some(stamp) = saved_mark {
                    let mut data = vec![];
                    tr.get(media::insv::HIGHLIGHT, &mut data)?;
                    check(
                        media::insv::marks(&data) == [stamp],
                        "saved highlight mismatch",
                    )?;
                    println!("HIGHLIGHT verified_in_file=true");
                }
                let rate_info = cadence(&mp.tracks, mp.timescale);
                if let Some((scale, ticks, count)) = rate_info {
                    println!(
                        "CADENCE scale={scale} ticks={ticks} count={count} first_us={}",
                        m.first_frame
                    );
                }
                if !lapse {
                    if let Some(rate) = rate_info
                        && let Some(span) = primary_span(&tr, rate)
                    {
                        println!(
                            "PRIMARY frames={} leading={} trailing={} min_ns={} max_ns={} last_error_us={} max_error_us={}",
                            rate.2,
                            span.leading,
                            span.trailing,
                            span.low_ns,
                            span.high_ns,
                            span.last_error_us,
                            span.max_error_us
                        );
                    } else {
                        println!("PRIMARY unverified");
                    }
                }
                let reading = cam::shutter::local(&tr);
                if let Some(cam::shutter::Reading::FreeFrameFirstSecond(ms)) = reading {
                    println!("SHUTTER first_second_ns={:.0}", ms * 1e6);
                }
                println!(
                    "MEASURE bytes={size} MBps={:.2} video_mbps={rate:.2} shutters={:?}",
                    size as f64 * 1e-6 / dt,
                    reading
                );
                Ok(())
            })();
            if path.exists() {
                std::fs::remove_file(&path)?;
            }
            std::fs::remove_dir(&dir)?;
            measured?;
        }
        return Ok(());
    }
    check(!paced, "series cancelled")
}

fn print_tracks(mp: &media::mp4::Mp4) -> Result<()> {
    for t in mp.tracks.iter().filter(|t| &t.handler == b"vide") {
        check(t.secs() > 0. && !t.samples.is_empty(), "empty track")?;

        println!(
            "TRACK {}x{} frames={} secs={:.6}",
            t.width,
            t.height,
            t.samples.len(),
            t.secs()
        );
    }
    Ok(())
}

// Replay verification reads the local file only. Keep serials and paths out
// of the response, including when the extension differs from the container.
fn inspect_original() -> Result<()> {
    let mut args = std::env::args_os().skip(2);
    let path = std::path::PathBuf::from(args.next().ok_or("expected original")?);
    check(args.next().is_none() && path.is_file(), "expected one file")?;
    let tr = media::insv::Trailer::open(&path)?;
    let model = match tr.meta.camera.as_str() {
        "Insta360 X5" => "x5",
        "Insta360 X6" => "x6",
        _ => return Err("unknown camera".into()),
    };
    let mp = media::mp4::Mp4::open(&path)?;
    let (scale, ticks, count) = cadence(&mp.tracks, mp.timescale).ok_or("invalid track timing")?;
    let first = tr.meta.first_frame;
    check(first > 0, "missing first frame")?;
    println!("ORIGINAL {model} bytes={}", path.metadata()?.len());
    print_tracks(&mp)?;
    println!("CADENCE scale={scale} ticks={ticks} count={count} first_us={first}");
    let mut data = vec![];
    if tr.get(media::insv::HIGHLIGHT, &mut data)? {
        for stamp in media::insv::marks(&data) {
            println!("MARK {}", stamp.checked_sub(first).ok_or("invalid mark")?);
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("inspect")) {
        return inspect_original();
    }
    let (c, rx) = match std::env::args().nth(1).as_deref() {
        Some("x5") => Camera::usb(),
        Some("x6") => Camera::x6_usb(),
        _ => return Err("expected x5 or x6".into()),
    }
    .wait()?;
    let result = operate(&c, &rx);
    let close = c.close().wait();
    result?;
    Ok(close?)
}

#[test]
fn frame_spacing_requires_equal_uncut_video_timelines() {
    use media::mp4::{Codec, Edit, Sample, Track};
    let t = Track {
        id: 1,
        handler: *b"vide",
        fourcc: *b"hvc1",
        codec: Codec::Other(*b"hvc1"),
        timescale: 30000,
        duration: 3003,
        width: 3840,
        height: 3840,
        edits: vec![],
        samples: [0, 2002, 1001]
            .map(|pts| Sample {
                pts,
                dur: 1001,
                ..Default::default()
            })
            .to_vec(),
    };
    let pair = |other| cadence(&[t.clone(), other], 1000);
    assert_eq!(pair(t.clone()), Some((30000, 1001, 3)));
    let mut delayed = t.clone();
    for s in &mut delayed.samples {
        s.pts += 1001;
    }
    assert_eq!(pair(delayed.clone()), None);
    delayed.edits.push(Edit {
        dur: 100,
        start: 1001,
        rate: 1.,
    });
    assert_eq!(pair(delayed.clone()), Some((30000, 1001, 3)));
    delayed.edits[0].dur = 60;
    assert_eq!(pair(delayed), None);
    let mut other = t.clone();
    other.samples[1].pts += 1;
    assert_eq!(pair(other), None);
    let mut other = t.clone();
    other.samples[1].dur -= 1;
    assert_eq!(pair(other), None);
    let mut other = t.clone();
    other.timescale = 25000;
    assert_eq!(pair(other), None);
    assert_eq!(cadence(&[], 1000), None);
}
