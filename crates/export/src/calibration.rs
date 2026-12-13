//! Optics shared by stills, video, effects and the player. See docs/x6-footage.md.
use stitch::Calib;

/// Parse the original's lens geometry once per source. The player uses
/// the same main-file metadata for a proxy. Live USB lacks a recorded tag.
pub fn recorded_calibration(m: &media::insv::Meta) -> Result<Calib, String> {
    Ok(guard_projection(m, Calib::parse(&m.calib)?))
}

// X6 v6 strings are identical with and without guards. Use only the
// measured layouts and an explicit premium guard tag on this file.
fn guard_projection(m: &media::insv::Meta, mut cal: stitch::Calib) -> stitch::Calib {
    let supported = match (m.stream, m.dimension, m.firmware.as_str()) {
        (1, [15520, 7760] | [7776, 3888], "v1.4.165") => true,
        (4, [3840, 3840], "v1.3.59") => m.crop == 7680. && m.fps.round() == 50.,
        (4, [3840, 3840], "v1.4.165") => m.crop == 7680. && matches!(m.fps.round() as u32, 30 | 50),
        (4, [1920, 1920], "v1.4.165") => m.crop == 7680. && m.fps.round() == 30.,
        _ => false,
    };
    if supported
        && m.camera == "Insta360 X6"
        && m.category == 2
        && m.guard_code == Some(5)
        && cal.version == 6
        && cal.side == 7744.
        && cal.lens_type == 193
        && cal
            .lens
            .iter()
            .all(|l| matches!(&l.model, stitch::Model::Omni { d, .. } if d.len() == 13))
    {
        for lens in &mut cal.lens {
            if let stitch::Model::Omni { fx, fy, d, .. } = &mut lens.model {
                *fx *= 1.018;
                *fy *= 1.018;
                d[0] += 0.056;
            }
        }
        // Keep the projected mask inside the original image circle.
        cal.fov = 192.;
    }
    cal
}

#[test]
fn premium_guard_only_affects_qualified_x6_originals() {
    use stitch::{Calib, Lens, Model};
    let mut d = vec![0.; 13];
    d[..4].copy_from_slice(&[1.28638, -0.96828, 1.74476, 10.86609]);
    let lens = Lens {
        cx: 3872.,
        cy: 3872.,
        rot: glam::DMat3::IDENTITY.to_cols_array_2d(),
        model: Model::Omni {
            xi: 2.45543,
            fx: 7228.,
            fy: 7228.,
            d,
        },
    };
    let source = Calib {
        version: 6,
        lens_type: 193,
        side: 7744.,
        fov: 200.,
        lens: [lens.clone(), lens],
    };
    let m = media::insv::Meta {
        camera: "Insta360 X6".into(),
        firmware: "v1.4.165".into(),
        category: 2,
        stream: 1,
        dimension: [15520, 7760],
        guard_code: Some(5),
        ..Default::default()
    };
    let corrected = guard_projection(&m, source.clone());
    let at = |c: &Calib, i, deg: f64| {
        let t = deg.to_radians();
        c.project(i, [t.sin(), 0., t.cos()])[0]
    };
    for i in 0..2 {
        assert_eq!(at(&corrected, i, 0.), at(&source, i, 0.));
        assert!((at(&corrected, i, 55.) - at(&source, i, 56.15)).abs() < 5.);
        assert!((at(&corrected, i, 75.) - at(&source, i, 76.79)).abs() < 5.);
        assert!(at(&corrected, i, corrected.fov / 2.) <= at(&source, i, source.fov / 2.));
        assert!((1..=96).all(|x| at(&corrected, i, x as f64) > at(&corrected, i, x as f64 - 1.)));
    }
    let unchanged = |edit: &dyn Fn(&mut media::insv::Meta, &mut Calib)| {
        let (mut meta, mut raw) = (m.clone(), source.clone());
        edit(&mut meta, &mut raw);
        let other = guard_projection(&meta, raw.clone());
        assert_eq!(other.fov, raw.fov);
        for i in 0..2 {
            assert_eq!(at(&other, i, 80.), at(&raw, i, 80.));
        }
    };
    for code in [None, Some(0), Some(1), Some(6)] {
        unchanged(&|m, _| m.guard_code = code);
    }
    unchanged(&|m, _| m.firmware.clear());
    unchanged(&|m, _| m.camera = "Insta360 X5".into());
    unchanged(&|m, _| m.category = 6);
    unchanged(&|m, _| m.stream = 4);
    unchanged(&|m, _| m.dimension = [3840, 3840]);
    unchanged(&|m, _| m.firmware = "v1.3.59".into());
    for (firmware, w, fps) in [
        ("v1.3.59", 3840, 50.),
        ("v1.4.165", 3840, 50.),
        ("v1.4.165", 3840, 30.),
        ("v1.4.165", 1920, 29.97),
    ] {
        let mut video = m.clone();
        video.firmware = firmware.into();
        video.stream = 4;
        video.fps = fps;
        video.crop = 7680.;
        video.dimension = [w, w];
        let cal = guard_projection(&video, source.clone());
        assert_eq!(at(&cal, 0, 80.), at(&corrected, 0, 80.));
        video.fps = 60.;
        assert_eq!(guard_projection(&video, source.clone()).fov, source.fov);
        video.fps = fps;
        video.crop = 7000.;
        assert_eq!(guard_projection(&video, source.clone()).fov, source.fov);
    }
    unchanged(&|_, c| c.side = 5376.);
    unchanged(&|_, c| c.version = 3);
    unchanged(&|_, c| c.lens_type = 113);
}
