//! Local helper for tools/benchmark-seam.py. No footage or identifiers in stdout.
use media::insv::Trailer;
use std::io::{self, Write};
use stitch::Calib;

fn main() -> Result<(), String> {
    let path = std::env::args_os().nth(1).ok_or("expected INSV")?;
    let mut m = Trailer::open(path).map_err(|e| e.to_string())?.meta;
    let [width, height] = m.dimension;
    // Explicit control mode emits the same unmodified X5 geometry in both slots.
    let control = std::env::args_os()
        .nth(2)
        .is_some_and(|s| s == "--x5-control");
    let camera = if control {
        "Insta360 X5"
    } else {
        "Insta360 X6"
    };
    if m.camera != camera || m.stream != 4 || width != height || m.crop <= 0. {
        return Err("expected matching dual-lens video".into());
    }
    let bare = Calib::parse(&m.calib)?;
    let selected = export::recorded_calibration(&m)?;
    let guard = m.guard_code.ok_or("missing guard code")?;
    // Counterfactual only in memory. Never modify the original.
    if control && guard != 0 {
        return Err("X5 control requires guard code zero".into());
    }
    if !control {
        m.guard_code = Some(5);
    }
    let fit = export::recorded_calibration(&m)?;
    if (fit.fov == bare.fov) != control
        || !matches!(guard, 0 | 5)
        || selected.fov != if guard == 5 { fit.fov } else { bare.fov }
    {
        return Err("unsupported fit or unexpected guard selection".into());
    }
    let mut out = io::BufWriter::new(io::stdout().lock());
    writeln!(
        out,
        "{} {guard} {width} {} {}",
        m.firmware, m.fps, selected.fov
    )
    .map_err(|e| e.to_string())?;
    // 10 samples/degree along and across the seam. Mirror stitch.wgsl's static
    // look/project and calib.rs pack, using pixel-centre coordinates for remap.
    // Optional full-width great-circle map for local video experiments.
    let globe = std::env::args_os().nth(3).is_some_and(|s| s == "--globe");
    let extent = if globe { 900 } else { 75 };
    let stride = if globe { 2 } else { 1 };
    let calibrations = if globe {
        vec![selected]
    } else {
        vec![bare, fit]
    };
    for cal in calibrations {
        let s = width as f64 / m.crop as f64;
        let lim = (cal.fov / 2.).to_radians();
        let offset = m.shift.map(|v| (cal.side - m.crop as f64) / 2. + v as f64);
        for (i, l) in cal.lens.iter().enumerate() {
            let radius = cal.project(i, [lim.sin(), 0., lim.cos()])[0] - l.cx;
            for row in (0..3600).step_by(stride) {
                let (sa, ca) = (row as f64 / 10.).to_radians().sin_cos();
                for col in (-extent..=extent).step_by(stride) {
                    let (sb, cb) = (col as f64 / 10.).to_radians().sin_cos();
                    let p = l.rot.map(|[x, y, z]| x * sb + y * sa * cb + z * ca * cb);
                    let [u, v] = cal.project(i, p);
                    let x = (u - offset[0]) * s - 0.5;
                    let y = (v - offset[1]) * s - 0.5;
                    let mask = if p[2] < lim.cos() - 0.01
                        || x < 0.
                        || y < 0.
                        || x > width as f64 - 1.
                        || y > height as f64 - 1.
                    {
                        0.
                    } else {
                        ((radius - (u - l.cx).hypot(v - l.cy)) * s * 0.2439).clamp(0., 1.)
                    };
                    for a in [x, y, mask] {
                        out.write_all(&(a as f32).to_le_bytes())
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
        }
    }
    out.flush().map_err(|e| e.to_string())
}
