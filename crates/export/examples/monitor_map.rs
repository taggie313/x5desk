//! Static calibrated lens lookup for the offline multicamera monitor.
use std::io::{self, Write};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let m = media::insv::Trailer::open(std::env::args_os().nth(1).ok_or("missing path")?)?.meta;
    let cal = export::recorded_calibration(&m)?;
    if m.stream != 4 || m.crop <= 0. || m.dimension[0] != m.dimension[1] {
        return Err("expected dual square video tracks".into());
    }
    let mut out = io::BufWriter::new(io::stdout().lock());
    let scale = 1024. / m.crop as f64;
    let shift = m.shift.map(|v| (cal.side - m.crop as f64) / 2. + v as f64);
    for row in 0..512 {
        let (z, r) = ((255.5 - row as f64) * std::f64::consts::PI / 512.).sin_cos();
        for col in 0..1024 {
            let (y, x) = ((-0.5 - col as f64) * std::f64::consts::PI / 512.).sin_cos();
            let mut samples = [0f32; 6];
            for (i, lens) in cal.lens.iter().enumerate() {
                let p = lens.rot.map(|[a, b, c]| a * x * r + b * y * r + c * z);
                if p[2] <= (cal.fov / 2.).to_radians().cos() {
                    continue;
                }
                let [u, v] = cal.project(i, p);
                let u = (u - shift[0]) * scale - 0.5;
                let v = (v - shift[1]) * scale - 0.5;
                if (0.0..=1023.).contains(&u) && (0.0..=1023.).contains(&v) {
                    samples[3 * i] = u as f32;
                    samples[3 * i + 1] = v as f32;
                    samples[3 * i + 2] = (p[2] + 0.05236).clamp(0., 0.10472) as f32;
                }
            }
            if m.reversed_tracks() {
                samples.rotate_left(3);
            }
            for value in samples {
                out.write_all(&value.to_le_bytes())?;
            }
        }
    }
    Ok(out.flush()?)
}
