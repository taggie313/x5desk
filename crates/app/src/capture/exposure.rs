//! Optional display aids. Never modify the source texture shared with the viewer.
use super::*;
use crate::player::Tgt;
use wgpu::{BindGroupEntry as Entry, BindingResource as Resource, BufferUsages as Usage};

#[derive(Default)]
pub(super) struct Exposure {
    pub(super) histogram: bool,
    pub(super) waveform: bool,
    pub(super) zebra: bool,
    shadows: bool,
    false_color: bool,
    peaking: bool,
    sensitivity: usize,
    threshold: usize,
    meter: Option<Meter>,
}

const LEVELS: [u32; 3] = [95, 90, 100];

impl Exposure {
    pub(super) fn menu(&mut self, ui: &mut Ui) {
        if viewer::row(
            ui,
            "Histogram",
            self.histogram,
            "Luma of the displayed view, with percentages near black and white",
        ) {
            self.histogram = !self.histogram;
            self.waveform = false;
        }
        if viewer::row(
            ui,
            "Waveform",
            self.waveform,
            "Brightness by horizontal position, from black at the bottom to white at the top",
        ) {
            self.waveform = !self.waveform;
            self.histogram = false;
        }
        if viewer::row(
            ui,
            "Zebras",
            self.zebra,
            "Stripe bright areas in the preview only",
        ) {
            self.zebra = !self.zebra;
            self.false_color = false;
            self.peaking = false;
        }
        if self.zebra {
            ui.horizontal(|ui| {
                ui.label(t("Highlights"));
                for i in [1, 0, 2] {
                    ui.selectable_value(&mut self.threshold, i, format!("{}%", LEVELS[i]));
                }
            });
            if viewer::row(
                ui,
                "Shadow stripes",
                self.shadows,
                "Mark preview luma at or below 5% in blue",
            ) {
                self.shadows = !self.shadows;
            }
        }
        if viewer::row(
            ui,
            "False color",
            self.false_color,
            "Luma bands in the preview only. Blue shadows, green midtones, yellow highlights, red clipping risk.",
        ) {
            self.false_color = !self.false_color;
            self.zebra = false;
            self.peaking = false;
        }
        if self.false_color {
            ui.label(t("Blue ≤5% · Green 40–50% · Yellow ≥90% · Red ≥95%"));
        }
        if viewer::row(
            ui,
            "Focus peaking",
            self.peaking,
            "Highlight high-contrast edges in cyan. This does not change lens focus.",
        ) {
            self.peaking = !self.peaking;
            self.zebra = false;
            self.false_color = false;
        }
        if self.peaking {
            ui.horizontal(|ui| {
                ui.label(t("Sensitivity"));
                for (i, label) in ["Low", "Medium", "High"].iter().enumerate() {
                    ui.selectable_value(&mut self.sensitivity, i, t(label));
                }
            });
        }
        ui.separator();
    }

    pub(super) fn clear(&mut self) {
        self.meter = None;
    }

    pub(super) fn picture(
        &mut self,
        g: &Gpu,
        rs: &RenderState,
        source: &wgpu::TextureView,
        size: [u32; 2],
        viewport: [f32; 4],
        ppp: f32,
    ) -> Option<egui::TextureId> {
        let overlay = self.zebra || self.peaking || self.false_color;
        if !self.histogram && !self.waveform && !overlay {
            self.clear();
            return None;
        }
        let meter = self.meter.get_or_insert_with(|| Meter::new(g));
        let [x, y, w, h] = viewport;
        let settings = [
            x,
            y,
            w,
            h,
            LEVELS[self.threshold] as f32 / 100.,
            (4. * ppp).max(1.),
            self.shadows as u8 as f32,
            self.waveform as u8 as f32,
            self.false_color as u8 as f32,
            if self.peaking {
                [0.24, 0.14, 0.07][self.sensitivity]
            } else {
                0.
            },
            0.,
            0.,
        ];
        meter.update(
            g,
            rs,
            source,
            size,
            settings,
            self.histogram || self.waveform,
            overlay,
        )
    }

    pub(super) fn paint(&mut self, ui: &Ui, rect: Rect, chips_end: f32, lines_end: f32) {
        let Some(meter) = &mut self.meter else { return };
        if !self.histogram && !self.waveform {
            return;
        }
        let width = (rect.width() - 32.).min(218.);
        let left = rect.right() - 16. - width;
        let top = if chips_end < left && lines_end <= rect.top() + 46. {
            rect.top() + 16.
        } else {
            lines_end
        };
        if width < 160. || top + 100. > rect.bottom() - 96. {
            return;
        }
        let panel = Rect::from_min_size(pos2(left, top), vec2(width, 96.));
        if self.waveform {
            meter.paint_wave(ui, panel);
            return;
        }
        let Some(bins) = meter.bins.as_ref() else {
            return;
        };
        let p = ui.painter_at(panel);
        p.rect_filled(panel, 8., SCRIM);
        let chart = panel.shrink2(vec2(10., 9.));
        let base = chart.bottom() - 19.;
        let peak = bins
            .chunks_exact(2)
            .map(|v| v[0] + v[1])
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        let dx = chart.width() / 128.;
        for i in 0..=4 {
            p.vline(
                chart.left() + chart.width() * i as f32 / 4.,
                chart.top()..=base,
                (1., Color32::from_white_alpha(42)),
            );
        }
        for (i, b) in bins.chunks_exact(2).enumerate() {
            let count = b[0] + b[1];
            if count == 0 {
                continue;
            }
            let h = ((count as f32 / peak).sqrt() * (base - chart.top())).max(1.);
            let x = chart.left() + dx * i as f32;
            p.rect_filled(
                Rect::from_min_max(pos2(x, base - h), pos2(x + dx, base)),
                0.,
                if i < 6 {
                    Color32::from_rgb(88, 178, 255)
                } else if i >= 121 {
                    AMBER
                } else {
                    TEXT
                },
            );
        }
        p.hline(chart.x_range(), base, (1., QUIET));
        let pct = |b: &[u32]| b.iter().sum::<u32>() as f32 * 100. / (256. * 144.);
        let y = chart.bottom();
        p.text(
            pos2(chart.left(), y),
            Align2::LEFT_BOTTOM,
            format!("≤5%  {:.1}%", pct(&bins[..13])),
            FontId::monospace(10.),
            Color32::from_rgb(110, 190, 255),
        );
        p.text(
            pos2(chart.right(), y),
            Align2::RIGHT_BOTTOM,
            format!("≥95%  {:.1}%", pct(&bins[243..])),
            FontId::monospace(10.),
            AMBER,
        );
    }
}

const WAVE_BYTES: u64 = 128 * 64 * 4;
struct Meter {
    wave: Option<egui::TextureHandle>,
    image: Option<egui::ColorImage>,
    hist: wgpu::ComputePipeline,
    stripes: wgpu::ComputePipeline,
    params: wgpu::Buffer,
    counts: wgpu::Buffer,
    read: wgpu::Buffer,
    pending: Option<(mpsc::Receiver<bool>, u64)>,
    last: Option<Instant>,
    bins: Option<[u32; 256]>,
    target: Option<Tgt>,
}

impl Meter {
    fn new(g: &Gpu) -> Self {
        let d = &g.device;
        let shader = d.create_shader_module(wgpu::include_wgsl!("exposure.wgsl"));
        let pipe = |name| {
            d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: None,
                module: &shader,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let buffer = |size, usage| {
            d.create_buffer(&wgpu::BufferDescriptor {
                label: Some("preview exposure"),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            hist: pipe("histogram"),
            stripes: pipe("zebra"),
            params: buffer(48, Usage::UNIFORM | Usage::COPY_DST),
            counts: buffer(
                WAVE_BYTES,
                Usage::STORAGE | Usage::COPY_SRC | Usage::COPY_DST,
            ),
            read: buffer(WAVE_BYTES, Usage::MAP_READ | Usage::COPY_DST),
            wave: None,
            image: None,
            pending: None,
            last: None,
            bins: None,
            target: None,
        }
    }
    // Asynchronous readback, at most ten times/s. Remember the layout
    // requested even when a different scope is selected before completion.
    fn collect(&mut self) {
        if let Some((rx, len)) = &self.pending
            && let Ok(ok) = rx.try_recv()
        {
            let len = *len;
            self.pending = None;
            if ok {
                if let Ok(data) = self.read.slice(..len).get_mapped_range() {
                    if len == WAVE_BYTES {
                        let mut rgba = Vec::with_capacity(data.len());
                        for n in data.chunks_exact(4) {
                            let count = bytemuck::pod_read_unaligned::<u32>(n);
                            let alpha = if count == 0 {
                                0
                            } else {
                                (65. + 42. * (count as f32).sqrt()).min(255.) as u8
                            };
                            rgba.extend([100, 245, 188, alpha]);
                        }
                        self.image =
                            Some(egui::ColorImage::from_rgba_unmultiplied([128, 64], &rgba));
                    } else {
                        self.bins = Some(bytemuck::pod_read_unaligned(&data));
                    }
                }
                self.read.unmap();
            }
        }
    }

    fn paint_wave(&mut self, ui: &Ui, panel: Rect) {
        if let Some(img) = self.image.take() {
            let options = egui::TextureOptions::NEAREST;
            if let Some(t) = &mut self.wave {
                t.set(img, options);
            } else {
                self.wave = Some(ui.ctx().load_texture("preview waveform", img, options));
            }
        }
        let Some(wave) = &self.wave else { return };
        let p = ui.painter_at(panel);
        p.rect_filled(panel, 8., SCRIM);
        let chart = Rect::from_min_max(panel.min + vec2(34., 10.), panel.max - vec2(10., 10.));
        for i in 0..=4 {
            let y = chart.bottom() - i as f32 * chart.height() / 4.;
            p.hline(chart.x_range(), y, (1., Color32::from_white_alpha(55)));
            if i % 2 == 0 {
                p.text(
                    pos2(chart.left() - 5., y),
                    Align2::RIGHT_CENTER,
                    format!("{}", 25 * i),
                    FontId::monospace(10.),
                    TEXT,
                );
            }
        }
        p.image(
            wave.id(),
            chart,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
    }

    fn update(
        &mut self,
        g: &Gpu,
        rs: &RenderState,
        source: &wgpu::TextureView,
        size: [u32; 2],
        params: [f32; 12],
        scope: bool,
        zebra: bool,
    ) -> Option<egui::TextureId> {
        self.collect();
        let sample = scope
            && self.pending.is_none()
            && self
                .last
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(100));
        if !zebra {
            self.target = None
        }
        if !sample && !zebra {
            return None;
        }
        let d = &g.device;
        let mut enc = d.create_command_encoder(&Default::default());
        g.queue
            .write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        let dispatch = |enc: &mut wgpu::CommandEncoder,
                        pipe: &wgpu::ComputePipeline,
                        last: Entry,
                        groups: [u32; 2]| {
            let bg = d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipe.get_bind_group_layout(0),
                entries: &[
                    Entry {
                        binding: 0,
                        resource: Resource::TextureView(source),
                    },
                    Entry {
                        binding: 1,
                        resource: self.params.as_entire_binding(),
                    },
                    last,
                ],
            });
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(groups[0], groups[1], 1);
        };
        let len = if params[7] > 0. { WAVE_BYTES } else { 1024 };
        if sample {
            enc.clear_buffer(&self.counts, 0, Some(len));
            dispatch(
                &mut enc,
                &self.hist,
                Entry {
                    binding: 2,
                    resource: self.counts.as_entire_binding(),
                },
                [32, 18],
            );
            enc.copy_buffer_to_buffer(&self.counts, 0, &self.read, 0, len);
        }
        if zebra {
            Tgt::fit(&mut self.target, g, rs, size);
            let out = &self.target.as_ref().unwrap().view;
            dispatch(
                &mut enc,
                &self.stripes,
                Entry {
                    binding: 3,
                    resource: Resource::TextureView(out),
                },
                size.map(|n| n.div_ceil(8)),
            );
        }
        g.queue.submit([enc.finish()]);
        if sample {
            let (tx, rx) = mpsc::channel();
            self.read
                .slice(..len)
                .map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx.send(r.is_ok());
                });
            self.pending = Some((rx, len));
            self.last = Some(Instant::now());
        }
        self.target.as_ref().map(|t| t.id)
    }
}

/// A 256-step ramp with letterbox bars, plus an odd-sized backing texture.
#[test]
fn ramp() {
    use wgpu::TextureUsages as U;
    let g = Gpu::new().unwrap();
    let rs = super::tests::render(&g);
    let (w, h) = (259u32, 157u32);
    let src = g.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: crate::player::FMT,
        usage: U::TEXTURE_BINDING | U::COPY_SRC | U::COPY_DST,
        view_formats: &[],
    });
    let bytes: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let v = if (1..257).contains(&x) && (6..150).contains(&y) {
                (x - 1) as u8
            } else {
                0
            };
            [v, v, v, 255]
        })
        .collect();
    g.queue.write_texture(
        src.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * w),
            rows_per_image: None,
        },
        src.size(),
    );
    let view = src.create_view(&Default::default());
    let mut e = Exposure::default();
    let draw = |e: &mut Exposure| e.picture(&g, &rs, &view, [w, h], [1., 6., 256., 144.], 1.);
    assert!(draw(&mut e).is_none() && e.meter.is_none());
    e.histogram = true;
    assert!(draw(&mut e).is_none());
    g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let meter = e.meter.as_mut().unwrap();
    meter.collect();
    assert_eq!(meter.bins.unwrap(), [144; 256]);
    meter.last = None;
    e.histogram = false;
    e.waveform = true;
    draw(&mut e);
    g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let meter = e.meter.as_mut().unwrap();
    meter.collect();
    let image = meter.image.as_ref().unwrap();
    for (i, pixel) in image.pixels.iter().enumerate() {
        assert_eq!(pixel.a() > 0, i / 128 == 63 - (i % 128) / 2);
    }
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(Default::default(), |ui| {
        e.paint(
            ui,
            Rect::from_min_size(pos2(0., 0.), vec2(800., 500.)),
            0.,
            0.,
        );
    });
    output.textures_delta.clear();
    assert!(e.meter.as_ref().unwrap().wave.is_some());
    e.waveform = false;
    e.zebra = true;
    for (i, threshold) in LEVELS.into_iter().enumerate() {
        e.threshold = i;
        e.shadows = i == 0;
        assert!(draw(&mut e).is_some());
        let output = stitch::read_texture(
            &g.device,
            &g.queue,
            &e.meter.as_ref().unwrap().target.as_ref().unwrap().tex,
        );
        for (idx, p) in output.chunks_exact(4).enumerate() {
            let (x, y) = (idx as u32 % w, idx as u32 / w);
            let v = bytes[idx * 4] as u32;
            let band = (x + y + 1) / 4 % 2 == 0 && (1..257).contains(&x) && (6..150).contains(&y);
            if band && v * 100 >= threshold * 255 {
                assert!(p[0] > p[1] && p[1] > p[2], "{x} {y} {p:?}");
            } else if band && e.shadows && v <= 12 {
                assert!(p[2] > p[1] && p[1] > p[0]);
            } else {
                assert_eq!(p, &bytes[idx * 4..idx * 4 + 4], "{x} {y}");
            }
        }
    }
    assert!(stitch::read_texture(&g.device, &g.queue, &src) == bytes);
    e.zebra = false;
    let overlay = |e: &mut Exposure| {
        assert!(draw(e).is_some());
        stitch::read_texture(
            &g.device,
            &g.queue,
            &e.meter.as_ref().unwrap().target.as_ref().unwrap().tex,
        )
    };
    e.false_color = true;
    let bands = overlay(&mut e);
    let pixel = |x: usize, y: usize| 4 * (w as usize * y + x);
    assert_eq!(bands[pixel(256, 10)], 255);
    assert_eq!(bands[pixel(1, 10) + 2], 255);
    assert_eq!(bands[pixel(120, 10) + 1], 255);
    assert_eq!(bands[pixel(250, 1)], 0);
    e.false_color = false;
    e.peaking = true;
    assert_eq!(overlay(&mut e), bytes);
    let mut edge = bytes.clone();
    for y in 6..150 {
        edge[pixel(128, y)..pixel(257, y)].fill(255);
    }
    g.queue.write_texture(
        src.as_image_copy(),
        &edge,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * w),
            rows_per_image: None,
        },
        src.size(),
    );
    let marked = overlay(&mut e);
    assert_eq!(&marked[pixel(127, 10)..pixel(128, 10)], &[0, 255, 255, 255]);
    assert_eq!(marked[pixel(200, 10)], 255);
    assert_eq!(stitch::read_texture(&g.device, &g.queue, &src), edge);
    e.peaking = false;
    e.histogram = false;
    assert!(draw(&mut e).is_none() && e.meter.is_none());
}

#[cfg(test)]
impl Exposure {
    pub(super) fn check_live(&self) {
        let m = self.meter.as_ref().expect("live exposure meter");
        let bins = m.bins.as_ref().expect("histogram readback");
        let occupied = bins.iter().filter(|&&n| n > 0).count();
        assert_eq!(bins.iter().sum::<u32>(), 256 * 144);
        assert!(occupied > 1 && m.wave.is_some() && m.target.is_some());
        eprintln!("live histogram {occupied} occupied levels, waveform and stripes rendered");
    }
}
