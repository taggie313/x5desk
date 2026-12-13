//! Recorded dual-sensor shutter times in sensor order. Video track order can be reversed.
use link::{Camera, Error, pb};
use media::insv::{self, EXPOSURE, EXPOSURE1, Exposure, Meta, Trailer};

const MAX_BYTES: usize = 16 * 1024 * 1024;

fn supported(m: &Meta, model: &str) -> bool {
    m.camera == model
        && matches!(m.stream, 3 | 4)
        && m.frames > 0
        && m.frames as usize <= MAX_BYTES / 16
        && m.first_frame != 0
}

/// Read only the two exposure records of a local dual-track original.
pub fn local(t: &Trailer) -> Option<[f64; 2]> {
    if !supported(&t.meta, "Insta360 X6") {
        return None;
    }
    for kind in [EXPOSURE, EXPOSURE1] {
        let len = t.recs.iter().find(|r| r.kind == kind)?.size as usize;
        if len % 16 != 0 || len > MAX_BYTES || len / 16 < t.meta.frames as usize {
            return None;
        }
    }
    paired(&t.meta, t.frames(EXPOSURE).ok()?, t.frames(EXPOSURE1).ok()?)
}

/// READ_EXTRA lacks a volume field. Require the active album and exactly one
/// matching volume, with stable routing through the last metadata read.
pub fn camera(c: &Camera, uri: &str) -> link::Result<[f64; 2]> {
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
    if !supported(&m, &before.model) {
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
    let result = paired(&m, read(EXPOSURE)?, read(EXPOSURE1)?).ok_or(Error::Desync)?;
    idle()?;
    let after = state()?;
    if before.storage != after.storage || before.storages != after.storages {
        return Err(Error::Changed);
    }
    Ok(result)
}

fn paired(m: &Meta, mut a: Vec<Exposure>, mut b: Vec<Exposure>) -> Option<[f64; 2]> {
    let n = m.frames as usize;
    if n == 0 {
        return None;
    }
    let slice = |data: &[Exposure]| data.iter().position(|x| x.t.abs_diff(m.first_frame) <= 100);
    let i = slice(&a)?;
    let j = slice(&b)?;
    let a = a.get_mut(i..i + n)?;
    let b = b.get_mut(j..j + n)?;
    if a.iter().zip(b.iter()).any(|(x, y)| x.t.abs_diff(y.t) > 100)
        || a.windows(2).chain(b.windows(2)).any(|w| w[0].t >= w[1].t)
    {
        return None;
    }
    Some([median_shutter_ms(a)?, median_shutter_ms(b)?])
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
        assert_eq!(paired(&m, a.clone(), b.clone()), Some([10., 20.]));
        assert!(paired(&m, a.clone(), vec![]).is_none());
        b[1].t += 101;
        assert!(paired(&m, a, b).is_none());
    }
}
