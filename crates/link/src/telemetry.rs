//! Live preview telemetry. Stream positions do not identify physical lenses.
//! See docs/preview-telemetry.md for firmware, modes and byte layouts.
use crate::{Frame, stream};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exposure {
    pub ms: f64,
    pub iso: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reading {
    X5Shutter(f64),
    /// Words at 24 and 48 match ISO in standard 360 Video 8K30.
    /// Keep them raw in PureVideo and other unverified profiles.
    X5Pair {
        ms: [f64; 2],
        words: [u32; 2],
    },
    X6Shutter(f64),
    X6Pair([Exposure; 2]),
    /// Rear FreeFrame 4K30 only. Channel A corroborated by same-frame 0x40.
    X6Rear(Exposure),
}

fn valid(ms: f64) -> bool {
    ms.is_finite() && ms > 0. && ms <= 1000.
}

fn word(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}

fn stamp(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}

/// Only call after checking the length, revision and outer timestamp.
fn channel(b: &[u8]) -> Option<Exposure> {
    let ms = f32::from_bits(word(b, 0)) as f64;
    let iso = word(b, 12);
    // A second copy of time and ISO in sixteenths cross-check the layout.
    (valid(ms) && word(b, 0) == word(b, 8) && iso > 0 && iso.checked_mul(16) == Some(word(b, 4)))
        .then_some(Exposure { ms, iso })
}

impl Frame {
    pub fn preview_exposure(&self) -> Option<Reading> {
        let b = self.data.as_slice();
        if self.ts == 0 {
            return None;
        }
        match (self.kind, b.len()) {
            (stream::EXPOSURE, 32)
                if stamp(&b[8..]) == self.ts && b[..8] == [0x75, 0x35, 0x0d, 0, 0, 0, 0, 0] =>
            {
                let ms = f64::from_bits(stamp(&b[16..])) * 1000.;
                valid(ms).then_some(Reading::X5Shutter(ms))
            }
            (stream::EXPOSURE, 8) => {
                let ms = f64::from_bits(stamp(b)) * 1000.;
                valid(ms).then_some(Reading::X6Shutter(ms))
            }
            // X5 repeats other times at 28 and 52 even when the recorded
            // shutters change. Only 20 and 44 tracked both validated clips.
            (stream::AUX, 229)
                if stamp(b) == self.ts && b[8..12] == [0, 2, 220, 0] && word(b, 16) == 4 =>
            {
                let ms = [20, 44].map(|i| f32::from_bits(word(b, i)) as f64);
                ms.into_iter().all(valid).then_some(Reading::X5Pair {
                    ms,
                    words: [word(b, 24), word(b, 48)],
                })
            }
            (stream::AUX, 1353)
                if stamp(b) == self.ts && b[8..12] == [0, 2, 0x40, 5] && word(b, 16) == 5 =>
            {
                Some(Reading::X6Pair([
                    channel(&b[20..36])?,
                    channel(&b[44..60])?,
                ]))
            }
            _ => None,
        }
    }

    /// Keep the header words and unit vector opaque. No subject-lock semantics established.
    pub fn instaframe(&self) -> Option<InstaFrame> {
        let b = self.data.as_slice();
        if self.kind != stream::INSTAFRAME || b.len() != 72 || self.ts == 0 || stamp(b) != self.ts {
            return None;
        }
        let values: [f32; 14] = std::array::from_fn(|i| f32::from_bits(word(b, 16 + 4 * i)));
        if values.iter().any(|v| !v.is_finite()) {
            return None;
        }
        Some(InstaFrame {
            header: (word(b, 8), word(b, 12)),
            values,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InstaFrame {
    pub header: (u32, u32),
    pub values: [f32; 14],
}

impl InstaFrame {
    /// Match a measured pair of framing parameters. No interpolation or
    /// conversion from radians, and no assertion about the recorded crop.
    pub fn observed_angle(&self) -> Option<u32> {
        let x5 = self.header == (0, 0);
        if !x5 && self.header != (6, 0) {
            return None;
        }
        [
            (80, 1.396263, 0.0),
            (110, 1.62804, 0.19998),
            (135, 1.631499, 0.486749),
            (160, 1.63488, 0.74999),
        ]
        .into_iter()
        .find_map(|(angle, a, b)| {
            ((x5 || angle != 135)
                && (self.values[0] - a).abs() < 0.0001
                && (self.values[1] - b).abs() < 0.0001)
                .then_some(angle)
        })
    }
}

/// Match only the current picture. Packets can arrive on either side of the video packet.
#[derive(Default)]
pub struct History(std::collections::VecDeque<(u64, std::time::Instant, Reading)>);

impl History {
    pub fn push(&mut self, f: &Frame) {
        let Some(value) = f.preview_exposure() else {
            return;
        };
        if self.0.len() >= 96 {
            self.0.pop_front();
        }
        self.0.push_back((f.ts, f.at, value));
    }
    /// Single-lens video needs the shutter packet even if a dual packet
    /// is present. Its unused second channel can repeat an old exposure.
    pub fn single_at(&self, ts: u64, rear_freeframe_4k30: bool) -> Option<Reading> {
        let mut shutter = None;
        let mut channel = None;
        for &(t, when, r) in self.0.iter().rev() {
            if ts != t || when.elapsed() > std::time::Duration::from_millis(500) {
                continue;
            }
            match r {
                Reading::X5Shutter(_) => return Some(r),
                Reading::X6Shutter(_) if shutter.is_none() => shutter = Some(r),
                Reading::X6Pair([a, _]) if rear_freeframe_4k30 && channel.is_none() => {
                    channel = Some(a)
                }
                _ => {}
            }
        }
        if let (Some(Reading::X6Shutter(ms)), Some(a)) = (shutter, channel)
            && (ms - a.ms).abs() <= 0.001
        {
            return Some(Reading::X6Rear(a));
        }
        shutter
    }

    pub fn at(&self, ts: u64) -> Option<Reading> {
        let mut found = None;
        for &(t, when, r) in self.0.iter().rev() {
            if ts != t || when.elapsed() > std::time::Duration::from_millis(500) {
                continue;
            }
            if matches!(r, Reading::X5Pair { .. } | Reading::X6Pair(_)) {
                return Some(r);
            }
            found.get_or_insert(r);
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(kind: u8, len: usize) -> Frame {
        Frame {
            kind,
            ts: 63890501,
            data: vec![0; len],
            at: std::time::Instant::now(),
        }
    }
    #[test]
    fn exact_frame_only_and_prefer_full_reading() {
        let mut h = History::default();
        let mut f = frame(stream::EXPOSURE, 8);
        f.data.copy_from_slice(&0.01f64.to_le_bytes());
        let pair = Reading::X6Pair([Exposure { ms: 10., iso: 400 }; 2]);
        h.0.push_back((f.ts, f.at, pair));
        h.push(&f);
        assert_eq!(h.at(f.ts), Some(pair));
        assert_eq!(h.at(f.ts + 1), None);
        for _ in 0..100 {
            f.ts += 1;
            h.push(&f);
        }
        assert_eq!(h.0.len(), 96);
        assert_eq!(h.at(f.ts - 100), None);
        f.ts += 1;
        f.at -= std::time::Duration::from_secs(1);
        h.push(&f);
        assert_eq!(h.at(f.ts), None);
    }

    #[test]
    fn rear_requires_independent_shutter_confirmation() {
        let mut h = History::default();
        let at = std::time::Instant::now();
        let a = Exposure { ms: 10., iso: 400 };
        let b = Exposure {
            ms: 33.048,
            iso: 173,
        };
        let pair = Reading::X6Pair([a, b]);
        h.0.push_back((10, at, pair));
        assert_eq!(h.single_at(10, true), None);
        h.0.push_back((11, at, Reading::X6Shutter(10.)));
        assert_eq!(h.single_at(11, true), Some(Reading::X6Shutter(10.)));
        h.0.push_back((10, at, Reading::X6Shutter(10.)));
        assert_eq!(h.single_at(10, true), Some(Reading::X6Rear(a)));
        assert_eq!(h.single_at(10, false), Some(Reading::X6Shutter(10.)));
        h.0.push_back((11, at, pair));
        assert_eq!(h.single_at(11, true), Some(Reading::X6Rear(a)));
        h.0.push_back((12, at, Reading::X6Shutter(33.048)));
        h.0.push_back((12, at, pair));
        assert_eq!(h.single_at(12, true), Some(Reading::X6Shutter(33.048)));
        h.0.push_back((13, at - std::time::Duration::from_secs(1), pair));
        h.0.push_back((13, at, Reading::X6Shutter(10.)));
        assert_eq!(h.single_at(13, true), Some(Reading::X6Shutter(10.)));
    }

    #[test]
    fn preview_shutters() {
        let mut f = frame(stream::EXPOSURE, 8);
        f.data.copy_from_slice(&0.01f64.to_le_bytes());
        assert_eq!(f.preview_exposure(), Some(Reading::X6Shutter(10.)));
        for ms in [0., -0.1, f64::INFINITY, f64::NAN] {
            f.data.copy_from_slice(&ms.to_le_bytes());
            assert_eq!(f.preview_exposure(), None);
        }
        f.data = vec![0; 32];
        f.data[..3].copy_from_slice(&[0x75, 0x35, 0x0d]);
        f.data[8..16].copy_from_slice(&f.ts.to_le_bytes());
        f.data[16..24].copy_from_slice(&0.005f64.to_le_bytes());
        assert_eq!(f.preview_exposure(), Some(Reading::X5Shutter(5.)));
        f.ts += 1;
        assert_eq!(f.preview_exposure(), None);
    }
    #[test]
    fn x5_uses_active_times_and_ignores_secondary_fields() {
        let mut f = frame(stream::AUX, 229);
        f.data[..8].copy_from_slice(&f.ts.to_le_bytes());
        f.data[8..12].copy_from_slice(&[0, 2, 220, 0]);
        f.data[16] = 4;
        for (i, x) in [(20, 30.0f32), (28, 10.), (44, 30.), (52, 20.)] {
            f.data[i..i + 4].copy_from_slice(&x.to_le_bytes());
        }
        f.data[24..28].copy_from_slice(&400u32.to_le_bytes());
        f.data[48..52].copy_from_slice(&800u32.to_le_bytes());
        assert_eq!(
            f.preview_exposure(),
            Some(Reading::X5Pair {
                ms: [30., 30.],
                words: [400, 800]
            })
        );
        f.data[44..48].copy_from_slice(&20f32.to_le_bytes());
        assert_eq!(
            f.preview_exposure(),
            Some(Reading::X5Pair {
                ms: [30., 20.],
                words: [400, 800]
            })
        );
        f.data[16] = 5;
        assert_eq!(f.preview_exposure(), None);
        f.data[16] = 4;
        f.data[44..48].fill(0);
        assert_eq!(f.preview_exposure(), None);
    }

    #[test]
    fn x6_requires_two_complete_channels() {
        let mut f = frame(stream::AUX, 1353);
        f.data[..8].copy_from_slice(&f.ts.to_le_bytes());
        assert_eq!(f.preview_exposure(), None);
        f.data[8..12].copy_from_slice(&[0, 2, 0x40, 5]);
        f.data[16] = 5;
        for (at, ms, iso) in [(20, 10f32, 400u32), (44, 5., 800)] {
            for (i, value) in [ms.to_bits(), iso * 16, ms.to_bits(), iso]
                .into_iter()
                .enumerate()
            {
                f.data[at + i * 4..at + i * 4 + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        assert_eq!(
            f.preview_exposure(),
            Some(Reading::X6Pair([
                Exposure { ms: 10., iso: 400 },
                Exposure { ms: 5., iso: 800 }
            ]))
        );
        for i in [0, 9, 10, 16, 20, 24, 28, 32, 44, 48, 52, 56] {
            f.data[i] ^= 1;
            assert_eq!(f.preview_exposure(), None);
            f.data[i] ^= 1;
        }
        f.data.truncate(1009);
        assert_eq!(f.preview_exposure(), None);
    }
    #[test]
    fn instaframe_requires_both_measured_floats_and_known_header() {
        for (header, a, b, angle) in [
            (0, 1.3962623_f32, 0_f32, 80),
            (0, 1.628071, 0.19995189, 110),
            (0, 1.6314985, 0.4867493, 135),
            (0, 1.6348974, 0.7499712, 160),
            (6, 1.3962634, 0., 80),
            (6, 1.6280104, 0.19999999, 110),
            (6, 1.6348675, 0.75, 160),
        ] {
            let mut f = frame(stream::INSTAFRAME, 72);
            f.data[..8].copy_from_slice(&f.ts.to_le_bytes());
            f.data[8] = header;
            f.data[16..20].copy_from_slice(&a.to_le_bytes());
            f.data[20..24].copy_from_slice(&b.to_le_bytes());
            let v = f.instaframe().unwrap();
            assert_eq!(v.observed_angle(), Some(angle));
            for i in [0, 1] {
                let mut shifted = v;
                shifted.values[i] += 0.001;
                assert_eq!(shifted.observed_angle(), None);
            }
            for h in [(1, 0), (header as u32, 1)] {
                assert_eq!(InstaFrame { header: h, ..v }.observed_angle(), None);
            }
            if angle == 135 {
                assert_eq!(
                    InstaFrame {
                        header: (6, 0),
                        ..v
                    }
                    .observed_angle(),
                    None
                );
            }
        }
    }

    #[test]
    fn instaframe_header_requires_exact_length_and_clock() {
        let mut f = frame(stream::INSTAFRAME, 72);
        f.data[..8].copy_from_slice(&f.ts.to_le_bytes());
        f.data[8] = 6;
        assert_eq!(f.instaframe().unwrap().header, (6, 0));
        f.ts += 1;
        assert!(f.instaframe().is_none());
        f.ts -= 1;
        f.data.pop();
        assert!(f.instaframe().is_none());
    }
}
