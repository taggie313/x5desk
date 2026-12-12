//! Optional display aids. Never modify the source texture shared with the viewer.
use super::*;
use crate::player::Tgt;
use wgpu::{BindGroupEntry as Entry, BindingResource as Resource, BufferUsages as Usage};

#[derive(Default)]
pub(super) struct Exposure {
    pub(super) histogram: bool,
    pub(super) zebra: bool,
    shadows: bool,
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
        }
        if viewer::row(
            ui,
            "Zebras",
            self.zebra,
            "Stripe bright areas in the preview only",
        ) {
            self.zebra = !self.zebra;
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
        if !self.histogram && !self.zebra {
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
            0.,
        ];
        meter.update(g, rs, source, size, settings, self.histogram, self.zebra)
    }

    pub(super) fn paint(&self, ui: &Ui, rect: Rect, chips_end: f32, lines_end: f32) {
        let Some(bins) = self
            .meter
            .as_ref()
            .and_then(|m| m.bins.as_ref())
            .filter(|_| self.histogram)
        else {
            return;
        };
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

struct Meter {
    hist: wgpu::ComputePipeline,
    stripes: wgpu::ComputePipeline,
    params: wgpu::Buffer,
    counts: wgpu::Buffer,
    read: wgpu::Buffer,
    pending: Option<mpsc::Receiver<bool>>,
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
            params: buffer(32, Usage::UNIFORM | Usage::COPY_DST),
            counts: buffer(1024, Usage::STORAGE | Usage::COPY_SRC | Usage::COPY_DST),
            read: buffer(1024, Usage::MAP_READ | Usage::COPY_DST),
            pending: None,
            last: None,
            bins: None,
            target: None,
        }
    }
    // Only the 256 counts cross back to the CPU, asynchronously, at most 10 times/s.
    fn collect(&mut self) {
        if let Some(rx) = &self.pending
            && let Ok(ok) = rx.try_recv()
        {
            self.pending = None;
            if ok {
                if let Ok(data) = self.read.slice(..).get_mapped_range() {
                    self.bins = Some(bytemuck::pod_read_unaligned(&data));
                }
                self.read.unmap();
            }
        }
    }
    fn update(
        &mut self,
        g: &Gpu,
        rs: &RenderState,
        source: &wgpu::TextureView,
        size: [u32; 2],
        params: [f32; 8],
        histogram: bool,
        zebra: bool,
    ) -> Option<egui::TextureId> {
        self.collect();
        let sample = histogram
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
        if sample {
            enc.clear_buffer(&self.counts, 0, None);
            dispatch(
                &mut enc,
                &self.hist,
                Entry {
                    binding: 2,
                    resource: self.counts.as_entire_binding(),
                },
                [32, 18],
            );
            enc.copy_buffer_to_buffer(&self.counts, 0, &self.read, 0, 1024);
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
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx.send(r.is_ok());
                });
            self.pending = Some(rx);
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
    e.histogram = false;
    assert!(draw(&mut e).is_none() && e.meter.is_none());
}
