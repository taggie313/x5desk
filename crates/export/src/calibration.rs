//! Optics shared by stills, video, effects and the player.
use stitch::Calib;

/// Parse the original's lens geometry once per source. The player uses
/// the same main-file metadata for a proxy. Live USB lacks a recorded tag.
pub fn recorded_calibration(m: &media::insv::Meta) -> Result<Calib, String> {
    Ok(guard_projection(m, Calib::parse(&m.calib)?))
}

struct Correction {
    camera: &'static str,
    guard: u64,
    lens_type: u32,
    focal_scale: f64,
    radial_delta: f64,
    mask: f64,
}

// Empirical fit on one X6 still. Keep the original projection for other
// accessories and for files outside the layouts checked without refitting.
const CORRECTIONS: &[Correction] = &[Correction {
    camera: "Insta360 X6",
    guard: 5,
    lens_type: 193,
    focal_scale: 1.018,
    radial_delta: 0.056,
    mask: 192.,
}];

fn guard_projection(m: &media::insv::Meta, mut cal: Calib) -> Calib {
    let Some(fit) = CORRECTIONS.iter().find(|fit| {
        m.camera == fit.camera && m.guard_code == Some(fit.guard) && cal.lens_type == fit.lens_type
    }) else {
        return cal;
    };
    let supported = match (m.stream, m.dimension, m.firmware.as_str()) {
        (1, [15520, 7760] | [7776, 3888], "v1.4.165") => true,
        (4, [3840, 3840], "v1.3.59") => m.crop == 7680. && m.fps.round() == 50.,
        (4, [3840, 3840], "v1.4.165") => m.crop == 7680. && matches!(m.fps.round() as u32, 30 | 50),
        (4, [1920, 1920], "v1.4.165") => m.crop == 7680. && m.fps.round() == 30.,
        _ => false,
    };
    if supported
        && m.category == 2
        && cal.version == 6
        && cal.side == 7744.
        && cal
            .lens
            .iter()
            .all(|l| matches!(&l.model, stitch::Model::Omni { d, .. } if d.len() == 13))
    {
        for lens in &mut cal.lens {
            if let stitch::Model::Omni { fx, fy, d, .. } = &mut lens.model {
                *fx *= fit.focal_scale;
                *fy *= fit.focal_scale;
                d[0] += fit.radial_delta;
            }
        }
        // Keep the projected mask inside the original image circle.
        cal.fov = fit.mask;
    }
    cal
}

#[test]
fn premium_guard_only_affects_qualified_x6_originals() {
    use stitch::{Calib, Lens, Model};
    let d = vec![0.; 13];
    let lens = Lens {
        cx: 3872.,
        cy: 3872.,
        rot: glam::DMat3::IDENTITY.to_cols_array_2d(),
        model: Model::Omni {
            xi: 2.5,
            fx: 7200.,
            fy: 7200.,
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
        assert_eq!(corrected.fov, 192.);
        let Model::Omni { fx, fy, d, .. } = &corrected.lens[i].model else {
            panic!()
        };
        assert_eq!((*fx, *fy, d[0]), (7200. * 1.018, 7200. * 1.018, 0.056));
        assert!(at(&corrected, i, 75.) > at(&source, i, 75.));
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
        video.guard_code = Some(0);
        let bare = guard_projection(&video, source.clone());
        assert_eq!(bare.fov, source.fov);
        for i in 0..2 {
            assert_eq!(at(&bare, i, 95.), at(&source, i, 95.));
        }
        video.guard_code = Some(5);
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
