//! Photos: calibrated dual fisheyes are stitched once on the GPU. In-camera panoramas
//! use the same viewer directly. Other pictures are displayed flat.

use crate::l10n::t;
use crate::{
    export::Spec,
    player::{Eye, FMT, Tgt},
    theme::{QUIET, caps},
    viewer,
};
use eframe::{egui, egui_wgpu::RenderState};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
};
use stitch::{Ctx, Preview, View};
use video::Gpu;

/// A photo by its extension.
pub fn is(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["jpg", "jpeg", "insp"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}

/// The file decoded: RGBA8 rows, width, height.
pub fn load(p: &Path) -> Result<(Vec<u8>, u32, u32), String> {
    let b = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut px = vec![];
    let (w, h) = media::mjpeg::Mjpeg::default()
        .rgba(&b, &mut px)
        .map_err(|e| format!("{}: {e}", p.display()))?;
    Ok((px, w as u32, h as u32))
}

/// `px` (`w` × `h` RGBA) scaled down by the whole factor `k` (box filter): width, height, RGBA.
pub fn shrink(px: &[u8], w: u32, h: u32, k: u32) -> (u32, u32, Vec<u8>) {
    let (ow, oh) = (w / k, h / k);
    let mut o = Vec::with_capacity((ow * oh * 4) as usize);
    for j in 0..oh {
        for i in 0..ow {
            let mut s = [0u32; 4];
            for y in j * k..(j + 1) * k {
                let a = ((y * w + i * k) * 4) as usize;
                for x in px[a..a + (k * 4) as usize].chunks(4) {
                    (0..4).for_each(|c| s[c] += x[c] as u32);
                }
            }
            o.extend(s.map(|v| (v / (k * k)) as u8));
        }
    }
    (ow, oh, o)
}

/// Check the original pixels before stitching. The Insta360 trailer's file category decides (6
/// equirect; an `.insp` taken with the camera's stitching off is a dual fisheye, 2, possibly 2:1 too); without one (our
/// grabs) a 2:1 picture is an equirect.
pub fn flat(p: &Path, w: u32, h: u32) -> Option<String> {
    match media::insv::Trailer::open(p).map_or(0, |t| t.meta.category) {
        6 => None,
        0 if p
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("insp")) =>
        {
            Some(t("Missing Insta360 photo metadata").into())
        }
        0 if w == 2 * h => None,
        0 => Some(tr!("{w} × {h} is not a 360 photo (2:1)", w, h)),
        2 => Some(t("dual-fisheye photo requires a supported layout and lens calibration").into()),
        5 => Some(t("Unsupported half-fisheye layout").into()),
        c => Some(tr!("not a 360 photo (Insta360 file category {c})", c)),
    }
}

/// `px` as an `Rgba8Unorm` texture (sampled, copy source), or why not.
pub fn upload(g: &Gpu, px: &[u8], w: u32, h: u32) -> Result<wgpu::Texture, String> {
    let max = g.device.limits().max_texture_dimension_2d;
    if w > max || h > max {
        return Err(tr!(
            "{w} × {h}: larger than the GPU's {max} px textures",
            w,
            h,
            max
        ));
    }
    let size = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    };
    let t = g.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("photo"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    g.queue.write_texture(
        t.as_image_copy(),
        px,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * w),
            rows_per_image: None,
        },
        size,
    );
    Ok(t)
}

/// The picture on the GPU: its texture, bound as an equirect, and for a flat one its egui registration.
struct Pic {
    tex: wgpu::Texture,
    pano: stitch::Pano,
    flat: Option<(egui::TextureId, RenderState)>,
}

impl Drop for Pic {
    fn drop(&mut self) {
        if let Some((id, rs)) = &self.flat {
            rs.renderer.write().free_texture(id);
        }
    }
}

/// Shared by the asynchronous viewer and JPEG export.
type Loaded = Result<(wgpu::Texture, Option<String>), String>;

// The X4 single-photo original omits category and stream. Do not
// classify arbitrary 2:1 images without the matching layout and optics.
pub(crate) fn dual_photo(m: &media::insv::Meta) -> bool {
    m.category == 2
        || (m.camera == "Insta360 X4"
            && m.category == 0
            && m.stream == 0
            && m.stitch == 1
            && m.resolution == m.dimension
            && matches!(
                (m.dimension, m.crop),
                ([5888, 2944], 5888.) | ([11904, 5952], 5952.)
            )
            && stitch::Calib::parse(&m.calib).is_ok_and(|c| c.lens_type == 71))
}

pub fn texture(g: &Gpu, cx: &Ctx, p: &Path) -> Loaded {
    let (px, w, h) = load(p)?;
    let _gate = crate::GATE.read();
    let src = upload(g, &px, w, h)?;
    drop(px);
    if w == 2 * h
        && h.is_multiple_of(4)
        && h >= 8
        && let Ok(t) = media::insv::Trailer::open(p)
        && dual_photo(&t.meta)
        && (t.meta.category == 2 || t.meta.dimension == [w, h])
        && let Ok(cal) = export::recorded_calibration(&t.meta)
    {
        let out = stitch_photo(g, cx, &src, &t, &cal)?;
        return Ok((out, None));
    }
    Ok((src, flat(p, w, h)))
}

fn stitch_photo(
    g: &Gpu,
    cx: &Ctx,
    src: &wgpu::Texture,
    t: &media::insv::Trailer,
    cal: &stitch::Calib,
) -> Result<wgpu::Texture, String> {
    let m = &t.meta;
    let side = src.height();
    let frame = stitch::Frame {
        w: side,
        h: side,
        crop: m.crop,
        shift: m.shift,
    };
    let opts = stitch::Opts {
        blend: m.blend.unwrap_or(6.0),
        colour: Some(1.0),
        ..Default::default()
    };
    let st = stitch::Stitcher::new(cx, cal, frame, src.width(), side, opts)?;
    // Keep the same forward lens as video. Level a still only when the
    // mean acceleration is consistent with gravity, in camera body axes.
    let mut pose = stitch::Pose::euler(0., 0., 180.);
    if let Ok(imu) = t.imu()
        && !imu.is_empty()
    {
        let up = imu
            .iter()
            .map(|i| glam::Vec3::from_array(i.acc))
            .sum::<glam::Vec3>()
            / imu.len() as f32;
        let up = stab::AXES.as_mat3() * up;
        if (0.9..=1.1).contains(&up.length()) {
            pose.q = glam::Quat::from_rotation_arc(glam::Vec3::Z, up.normalize()) * pose.q;
        }
    }
    st.pose(&pose);
    let lenses = cx.photo(&src.create_view(&Default::default()));
    let mut enc = g.device.create_command_encoder(&Default::default());
    st.encode(&mut enc, [&lenses[0], &lenses[1]]);
    g.queue.submit([enc.finish()]);
    Ok(st.out)
}

pub struct Photo {
    g: Arc<Gpu>,
    cx: Ctx,
    pub path: PathBuf,
    rx: Option<mpsc::Receiver<Loaded>>,
    pic: Option<Pic>,
    pv: Preview,
    pub eye: Eye,
    pub view: View,
    tgt: Option<Tgt>,
    size: [u32; 2],
    dirty: bool,
    /// why the picture shows as it is (not an equirect)
    note: Option<String>,
    pub err: Option<String>,
}

impl Photo {
    /// Starts decoding `p` on a thread of its own; `eye`: the first lens preset.
    pub fn open(g: &Arc<Gpu>, cx: &Ctx, p: &Path, ctx: &egui::Context, eye: Option<Eye>) -> Photo {
        let (tx, rx) = mpsc::channel();
        let (q, c) = (p.to_path_buf(), ctx.clone());
        let (gpu, ctx) = (g.clone(), cx.clone());
        thread::Builder::new()
            .name("photo".into())
            .spawn(move || {
                let _ = tx.send(crate::export::scoped(&gpu.device, || {
                    texture(&gpu, &ctx, &q)
                }));
                c.request_repaint();
            })
            .expect("photo thread");
        let eye = eye.unwrap_or_default();
        Photo {
            g: g.clone(),
            cx: cx.clone(),
            path: p.to_path_buf(),
            rx: Some(rx),
            pic: None,
            pv: Preview::pano(cx, FMT),
            eye,
            view: eye.view(),
            tgt: None,
            size: [0; 2],
            dirty: true,
            note: None,
            err: None,
        }
    }

    /// Install the texture once the worker finishes decoding and any stitch.
    pub fn tick(&mut self) {
        let Some(r) = self.rx.as_ref().and_then(|r| r.try_recv().ok()) else {
            return;
        };
        self.rx = None;
        match r {
            Ok((tex, n)) => {
                self.note = n;
                let pano = self.cx.pano(&tex.create_view(&Default::default()));
                (self.pic, self.dirty) = (
                    Some(Pic {
                        tex,
                        pano,
                        flat: None,
                    }),
                    true,
                );
            }
            Err(e) => self.err = Some(e),
        }
    }

    /// Picture width, height once decoded.
    pub fn dims(&self) -> Option<[u32; 2]> {
        self.pic.as_ref().map(|p| [p.tex.width(), p.tex.height()])
    }

    fn sphere(&self) -> bool {
        self.pic.is_some() && self.note.is_none()
    }

    /// Decoded (or failed) and drawn.
    pub fn idle(&self) -> bool {
        self.err.is_some() || (self.pic.is_some() && !self.dirty)
    }

    pub fn spec(&self) -> Spec {
        Spec {
            files: vec![self.path.clone()],
            photo: true,
            dur: 0.0,
            t: 0.0,
            view: self.view,
            eye: self.eye,
            stab: None,
            smooth: 0.0,
            follow: None,
            faces: false,
            plates: false,
        }
    }

    /// The side panel's View section (a flat picture: why it shows as it is) and the picture with its overlays.
    pub fn ui(&mut self, ui: &mut egui::Ui, rs: &RenderState) {
        let sphere = self.sphere();
        viewer::side(ui, |ui| {
            viewer::section(ui, true, |ui| match sphere {
                true => self.dirty |= viewer::view(ui, &mut self.eye, &mut self.view),
                false => {
                    caps(ui, "View");
                    let s = match (&self.note, &self.err) {
                        (_, Some(e)) => e.clone(),
                        (Some(n), _) => tr!("Shown as it is: {n}", n),
                        _ => t("Decoding…").into(),
                    };
                    viewer::text(ui, &s, 12.0, QUIET);
                }
            })
        });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let (rect, resp) =
                ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 0.0, crate::theme::VIDEO);
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            let Some(pic) = &mut self.pic else {
                let l = self.err.clone().unwrap_or_else(|| t("Decoding…").into());
                return viewer::chips(&p, rect, &[], &[l]);
            };
            if !sphere {
                // as it is, fitted
                let id = pic
                    .flat
                    .get_or_insert_with(|| {
                        let v = pic.tex.create_view(&Default::default());
                        let id = rs.renderer.write().register_native_texture(
                            &self.g.device,
                            &v,
                            wgpu::FilterMode::Linear,
                        );
                        (id, rs.clone())
                    })
                    .0;
                let (w, h) = (pic.tex.width() as f32, pic.tex.height() as f32);
                let s = (rect.width() / w).min(rect.height() / h);
                p.image(
                    id,
                    egui::Rect::from_center_size(rect.center(), egui::vec2(w * s, h * s)),
                    uv,
                    egui::Color32::WHITE,
                );
                self.dirty = false;
                return;
            }
            let r = self.eye.fit(rect);
            self.dirty |= self.eye.steer(ui, &resp, r, &mut self.view);
            let ppp = ui.ctx().pixels_per_point();
            let size = [r.width(), r.height()].map(|x| ((x * ppp).round() as u32).max(1));
            if self.dirty || size != self.size {
                Tgt::fit(&mut self.tgt, &self.g, rs, size);
                let t = self.tgt.as_ref().unwrap();
                let mut e = self.g.device.create_command_encoder(&Default::default());
                self.pv.render(&mut e, &t.view, size, &self.view, &pic.pano);
                self.g.queue.submit([e.finish()]);
                (self.size, self.dirty) = (size, false);
            }
            if let Some(t) = &self.tgt {
                p.image(t.id, r, uv, egui::Color32::WHITE);
            }
            viewer::chips(&p, rect, &[self.eye.name()], &[]);
            viewer::hint(&p, rect, "Drag to look around · scroll to zoom");
            viewer::compass(&p, rect, &self.view);
            if viewer::flip(ui, rect, &mut self.eye, &mut self.view) {
                self.dirty = true;
                ui.ctx().request_repaint();
            }
        });
    }
}
