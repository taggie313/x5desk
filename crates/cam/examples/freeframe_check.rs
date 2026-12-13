//! Verify the active FreeFrame Auto profile without recording or switching modes.
//! See docs/camera-api.md. Only --write changes camera settings.
use cam::capture::{Cmd, Out, St, Worker};
use link::{Camera, pb};
use std::time::{Duration, Instant};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const WAIT: Duration = Duration::from_secs(15);

fn apply(w: &Worker, seq: &mut u64, key: &str, value: &str) -> Result<St> {
    *seq += 1;
    w.tx.send(Cmd::Ask {
        n: *seq,
        c: Box::new(Cmd::Set(key.into(), value.into())),
        seen: None,
    })?;
    let end = Instant::now() + WAIT;
    loop {
        let (_, s) =
            w.rx.recv_timeout(end.saturating_duration_since(Instant::now()))?;
        if let Some((n, ref out)) = s.out
            && n == *seq
        {
            return if matches!(out, Out::Sent(_)) {
                Ok(s)
            } else {
                Err(format!("{key}={value}: {out:?}").into())
            };
        }
    }
}

fn exercise(c: &Camera, write: bool) -> Result<()> {
    let w = Worker::spawn(|| {});
    w.tx.send(Cmd::Cam(1, Some(c.clone())))?;
    let (_, s) = w.rx.recv_timeout(WAIT)?;
    if c.is_x6() != s.x6
        || !s.freeframe_exposure_controls()
        || s.po.video_exposure != Some(Default::default())
    {
        return Err("select supported FreeFrame Auto (X6 Pro), MegaView and horizon on".into());
    }
    let lens = s.o.lens;
    let read = || -> Result<pb::Params> {
        use pb::Setting::*;
        let o = c
            .settings(&[Lens, VideoMode, PhotoMode, Stitching])
            .wait()?;
        if c.capture_status().wait()?.state != 0
            || o.lens != lens
            || o.stitching
            || o.video_mode() != pb::VideoMode::VideoSuper
            || o.photo_mode() != pb::PhotoMode::PhotoNone
            || c.active_sensor().wait()?.device != lens
        {
            return Err("camera state changed".into());
        }
        let keys = s
            .param_keys
            .iter()
            .map(|&v| pb::Param::try_from(v))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let reply = c.params(&keys, pb::Profile::VideoSuper).wait()?;
        if !s.param_keys.iter().all(|k| reply.keys.contains(k)) {
            return Err("missing profile keys".into());
        }
        Ok(reply.params.ok_or("missing profile")?)
    };
    let initial = read()?;
    if initial != s.po {
        return Err("inconsistent initial profile".into());
    }
    let tests = [
        ("white_balance", "5600"),
        ("exposure_bias", "-0.3"),
        ("video_iso_top_limit", "800"),
    ];
    for (k, v) in tests {
        let choices = s.allowed(k);
        println!("{k} {}", choices.join(" "));
        if ![v, "0"]
            .iter()
            .all(|value| choices.iter().any(|a| a == value))
        {
            return Err("test values unavailable".into());
        }
    }
    if !write {
        return Ok(());
    }
    if initial.ev != 0 || initial.white_balance != 0 || initial.iso_max != 0 {
        return Err("start with zero EV, automatic white balance and automatic ISO ceiling".into());
    }
    let mut seq = 0;
    for (key, value) in tests {
        let mut expected = initial;
        match key {
            "white_balance" => expected.white_balance = 5600,
            "exposure_bias" => expected.ev = -3,
            "video_iso_top_limit" => expected.iso_max = 800,
            _ => unreachable!(),
        }
        if read()? != initial {
            return Err("profile changed before test".into());
        }
        let sent = apply(&w, &mut seq, key, value);
        // A failed request can still have taken effect. Undo only a known
        // test state on the same idle camera and never replay a failed write.
        let got = read()?;
        if got == expected {
            apply(&w, &mut seq, key, "0")?;
        }
        if read()? != initial {
            return Err(format!("inspect {key}: original profile not confirmed").into());
        }
        if got != expected || sent?.po != expected {
            return Err(format!("unconfirmed {key}").into());
        }
        println!("{key} {value} verified and restored");
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if !matches!(args.len(), 1 | 2) || args.len() == 2 && args[1] != "--write" {
        return Err("expected x5 or x6 and optional --write".into());
    }
    let (c, _events) = match args[0].as_str() {
        "x5" => Camera::usb(),
        "x6" => Camera::x6_usb(),
        _ => return Err("expected x5 or x6".into()),
    }
    .wait()?;
    let result = exercise(&c, args.len() == 2);
    let closed = c.close().wait();
    result?;
    Ok(closed?)
}
