//! Recorded dual-sensor shutter times in sensor order. Video track order can be reversed.
use link::{Camera, Error, pb};
use media::insv::{self, EXPOSURE, EXPOSURE1, Exposure, Meta, Trailer};

const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reading {
    Clip([f64; 2]),
    FirstSecond {
        primary_ms: f64,
        secondary_ms: Option<f64>,
    },
}

fn window(m: &Meta) -> Option<usize> {
    if m.first_frame == 0 {
        return None;
    }
    match m.camera.as_str() {
        "Insta360 X6"
            if matches!(m.stream, 3 | 4) && m.frames > 0 && m.frames as usize <= MAX_BYTES / 16 =>
        {
            Some(m.frames as usize)
        }
        // X5 field 40 is unset. Both records can extend beyond the video.
        "Insta360 X5"
            if m.stream == 4 && m.duration_ms >= 1000 && (1.0..=120.0).contains(&m.fps) =>
        {
            Some(m.fps.round() as usize)
        }
        _ => None,
    }
}

/// Read the exposure records of a local dual-track original.
pub fn local(t: &Trailer) -> Option<Reading> {
    let n = window(&t.meta)?;
    let read = |kind| {
        let len = t.recs.iter().find(|r| r.kind == kind)?.size as usize;
        if len % 16 != 0 || len > MAX_BYTES || len / 16 < n {
            return None;
        }
        t.frames(kind).ok()
    };
    let a = read(EXPOSURE)?;
    let b = if t.recs.iter().any(|r| r.kind == EXPOSURE1) {
        Some(read(EXPOSURE1)?)
    } else {
        None
    };
    summarize(&t.meta, a, b)
}

/// READ_EXTRA lacks a volume field. Require the active album and exactly one
/// matching volume, with stable routing through the last metadata read.
pub fn camera(c: &Camera, uri: &str) -> link::Result<Reading> {
    use pb::{Media::VideoPhoto, Setting::*, Volume};
    if !(c.is_x6() || c.is_x5_usb()) || !uri.to_ascii_lowercase().ends_with(".insv") {
        return Err(Error::Changed);
    }
    let idle = || {
        if c.capture_status().wait()?.state == 0 {
            Ok(())
        } else {
            Err(Error::Busy)
        }
    };
    let keys: &[_] = if c.is_x6() {
        &[Model, Firmware, Storage, Storages]
    } else {
        &[Model, Firmware, Storage]
    };
    let state = || c.settings(keys).wait();
    idle()?;
    let before = state()?;
    let volumes: &[_] = if c.is_x6() {
        if before.model != "Insta360 X6" || before.firmware != "v1.4.165" {
            return Err(Error::Changed);
        }
        &[Volume::Camera, Volume::Internal, Volume::Sd]
    } else {
        if before.model != "Insta360 X5" || before.firmware != "v1.14.21" {
            return Err(Error::Changed);
        }
        &[Volume::Camera]
    };
    let active = before.storage.as_ref().ok_or(Error::Changed)?.volume;
    if c.is_x6() && !matches!(Volume::try_from(active), Ok(Volume::Internal | Volume::Sd)) {
        return Err(Error::Changed);
    }
    for &v in volumes {
        idle()?;
        let found = c.files(VideoPhoto, v).wait()?.iter().any(|u| u == uri);
        if found != (v == Volume::Camera || v as i32 == active) {
            return Err(Error::Changed);
        }
    }
    idle()?;
    let m = Meta::parse(&c.file_extra(uri, insv::METADATA.into()).wait()?);
    if m.camera != before.model || window(&m).is_none() {
        return Err(Error::Desync);
    }
    let read = |k| -> link::Result<_> {
        idle()?;
        let b = c.file_extra(uri, u32::from(k)).wait()?;
        if b.len() % 16 != 0 || b.len() > MAX_BYTES {
            return Err(Error::Desync);
        }
        Ok(insv::exposure(&b))
    };
    let a = read(EXPOSURE)?;
    let b = match read(EXPOSURE1) {
        Ok(samples) => Some(samples),
        Err(Error::Status(400, _)) if c.is_x5_usb() => None,
        Err(e) => return Err(e),
    };
    let result = summarize(&m, a, b).ok_or(Error::Desync)?;
    idle()?;
    let after = state()?;
    if before.storage != after.storage || before.storages != after.storages {
        return Err(Error::Changed);
    }
    Ok(result)
}

fn aligned<'a>(m: &Meta, data: &'a mut [Exposure]) -> Option<&'a mut [Exposure]> {
    let n = window(m)?;
    let i = data
        .iter()
        .position(|x| x.t.abs_diff(m.first_frame) <= 100)?;
    let samples = data.get_mut(i..i + n)?;
    for w in samples.windows(2) {
        let dt = w[1].t.checked_sub(w[0].t)?;
        if dt == 0
            || (m.camera == "Insta360 X5" && (dt as f64 * m.fps - 1_000_000.).abs() > 100_000.)
        {
            return None;
        }
    }
    Some(samples)
}

fn summarize(m: &Meta, mut a: Vec<Exposure>, mut b: Option<Vec<Exposure>>) -> Option<Reading> {
    let a = aligned(m, &mut a)?;
    let secondary_ms = if let Some(b) = b.as_mut() {
        let b = aligned(m, b)?;
        if a.iter().zip(b.iter()).any(|(x, y)| x.t.abs_diff(y.t) > 100) {
            return None;
        }
        Some(median_shutter_ms(b)?)
    } else {
        None
    };
    let primary_ms = median_shutter_ms(a)?;
    Some(if m.camera == "Insta360 X5" {
        Reading::FirstSecond {
            primary_ms,
            secondary_ms,
        }
    } else {
        Reading::Clip([primary_ms, secondary_ms?])
    })
}

fn median_shutter_ms(samples: &mut [media::insv::Exposure]) -> Option<f64> {
    if samples.is_empty() || samples.iter().any(|e| !e.time.is_finite() || e.time <= 0.) {
        return None;
    }
    let n = samples.len();
    let (lower, middle, _) =
        samples.select_nth_unstable_by(n / 2, |x, y| x.time.total_cmp(&y.time));
    let median = if n % 2 == 0 {
        (lower.iter().map(|e| e.time).max_by(f64::total_cmp)? + middle.time) / 2.
    } else {
        middle.time
    };
    let ms = median * 1000.;
    ms.is_finite().then_some(ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shutter_median_handles_even_odd_and_invalid_samples() {
        use media::insv::Exposure;
        let median = |times: &[f64]| {
            median_shutter_ms(
                &mut times
                    .iter()
                    .map(|&time| Exposure { t: 0, time })
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(median(&[0.025, 0.01, 0.02]), Some(20.));
        assert_eq!(median(&[0.025, 0.01, 0.02, 0.005]), Some(15.));
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[0., 0.01]), None);
        assert_eq!(median(&[f64::NAN]), None);
    }

    #[test]
    fn require_aligned_complete_frames() {
        let m = Meta {
            camera: "Insta360 X6".into(),
            stream: 4,
            frames: 2,
            first_frame: 1000,
            ..Default::default()
        };
        let a = vec![
            Exposure {
                t: 1000,
                time: 0.01,
            },
            Exposure {
                t: 34000,
                time: 0.01,
            },
        ];
        let mut b = vec![
            Exposure {
                t: 1030,
                time: 0.02,
            },
            Exposure {
                t: 34030,
                time: 0.02,
            },
        ];
        assert_eq!(
            summarize(&m, a.clone(), Some(b.clone())),
            Some(Reading::Clip([10., 20.]))
        );
        assert!(summarize(&m, a.clone(), None).is_none());
        b[1].t += 101;
        assert!(summarize(&m, a, Some(b)).is_none());
    }

    #[test]
    fn x5_window_excludes_padding_and_requires_valid_timing() {
        let mut m = Meta {
            camera: "Insta360 X5".into(),
            stream: 4,
            first_frame: 40000,
            fps: 25.,
            duration_ms: 1000,
            ..Default::default()
        };
        let a: Vec<_> = (0..60)
            .map(|i| Exposure {
                t: i * 40000,
                time: if (1..=25).contains(&i) { 0.01 } else { 0. },
            })
            .collect();
        let expected = |secondary_ms| {
            Some(Reading::FirstSecond {
                primary_ms: 10.,
                secondary_ms,
            })
        };
        assert_eq!(summarize(&m, a.clone(), None), expected(None));
        let mut b = a.clone();
        assert_eq!(
            summarize(&m, a.clone(), Some(b.clone())),
            expected(Some(10.))
        );
        b[12].t += 101;
        assert!(summarize(&m, a.clone(), Some(b)).is_none());
        assert!(summarize(&m, a[..25].to_vec(), None).is_none());
        let mut gap = a.clone();
        gap.remove(12);
        assert!(summarize(&m, gap, None).is_none());
        m.duration_ms = 999;
        assert!(summarize(&m, a, None).is_none());
    }
}
