//! Render a stabilized 360 proxy or a reframed master segment from an original.
use export::{Cut, Enc, Job, Out, Seg};
use std::{
    io::{self, BufRead},
    sync::{Mutex, RwLock, atomic::AtomicBool},
};
use stitch::{Ctx, View};
use video::{Codec, Gpu, Rate};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<_> = std::env::args().collect();
    if a.len() != 6 {
        return Err("original output start end width (0 for panorama proxy)".into());
    }
    let w: u32 = a[5].parse()?;
    let out = if w == 0 {
        Out::Pano(1920)
    } else {
        let mut poses = Vec::new();
        for line in io::stdin().lock().lines() {
            let p = line?
                .split_whitespace()
                .map(str::parse::<f32>)
                .collect::<Result<Vec<_>, _>>()?;
            if p.len() != 4 || !p.iter().all(|v| v.is_finite()) || !(20.0..=145.0).contains(&p[3]) {
                return Err("invalid pose".into());
            }
            poses.push(View {
                yaw: p[0],
                pitch: p[1],
                roll: p[2],
                fov: p[3],
                ..View::default()
            });
        }
        if poses.is_empty() {
            return Err("missing views".into());
        }
        Out::Flat {
            w,
            h: w / 16 * 9,
            view: Some(Box::new(move |t| {
                poses[((30. * t).round() as usize).min(poses.len() - 1)]
            })),
        }
    };
    static GATE: RwLock<()> = RwLock::new(());
    static BURN: Mutex<()> = Mutex::new(());
    export::locks(&GATE, &BURN);
    let g = Gpu::new()?;
    let cx = Ctx::new(&g.device, &g.queue);
    let job = Job {
        cut: Cut::Segs(vec![Seg {
            files: vec![a[1].clone().into()],
            t: [a[3].parse()?, a[4].parse()?],
        }]),
        path: a[2].clone().into(),
        out,
        enc: Enc::Video {
            codec: Codec::H265,
            deep: w != 0,
            rate: Rate::Cbr(if w == 0 { 16000000 } else { 110000000 }),
            gop: 30,
        },
        raft: false,
        colour: None,
        stab: Some((stab::Lock::Horizon, 0.35)),
        flat: false,
        fx: None,
        pre: None,
    };
    export::run(
        &g,
        &cx,
        &mut None,
        job,
        &AtomicBool::new(false),
        &mut |_| {},
    )?;
    Ok(())
}
