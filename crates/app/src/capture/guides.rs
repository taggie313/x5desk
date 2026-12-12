//! Composition overlays in the displayed picture's coordinates.
use super::*;

#[derive(Default)]
pub(super) struct Guides {
    pub(super) thirds: bool,
    pub(super) ratio: usize,
}

const FRAMES: [(&str, f32); 4] = [
    ("Off", 0.),
    ("16:9", 16. / 9.),
    ("9:16", 9. / 16.),
    ("1:1", 1.),
];

impl Guides {
    pub(super) fn menu(&mut self, ui: &mut Ui) {
        if viewer::row(
            ui,
            "Rule of thirds",
            self.thirds,
            "Divide the framing guide or whole picture into thirds",
        ) {
            self.thirds = !self.thirds;
        }
        ui.label(t("Framing guide"));
        ui.horizontal(|ui| {
            for (i, (label, _)) in FRAMES.iter().enumerate() {
                ui.selectable_value(&mut self.ratio, i, t(label));
            }
        });
        ui.separator();
    }

    fn frame(&self, image: Rect) -> Rect {
        let aspect = FRAMES[self.ratio].1;
        if aspect == 0. {
            return image;
        }
        let size = vec2(
            image.width().min(image.height() * aspect),
            image.height().min(image.width() / aspect),
        );
        Rect::from_center_size(image.center(), size)
    }

    pub(super) fn paint(&self, p: &egui::Painter, r: Rect, size: [u32; 2], viewport: [f32; 4]) {
        if self.ratio == 0 && !self.thirds {
            return;
        }
        let [x, y, w, h] = viewport;
        let scale = r.size() / vec2(size[0] as f32, size[1] as f32);
        let image =
            Rect::from_min_size(r.min + vec2(x, y) * scale, vec2(w, h) * scale).intersect(r);
        if !image.is_positive() {
            return;
        }
        let p = p.with_clip_rect(image);
        let frame = self.frame(image);
        let white = Color32::from_white_alpha(185);
        if self.ratio != 0 {
            let shade = Color32::from_black_alpha(115);
            for mask in [
                Rect::from_min_max(image.min, pos2(image.right(), frame.top())),
                Rect::from_min_max(pos2(image.left(), frame.bottom()), image.max),
                Rect::from_min_max(pos2(image.left(), frame.top()), frame.left_bottom()),
                Rect::from_min_max(frame.right_top(), pos2(image.right(), frame.bottom())),
            ] {
                if mask.is_positive() {
                    p.rect_filled(mask, 0., shade);
                }
            }
            p.rect_stroke(frame, 0., (1., white), egui::StrokeKind::Inside);
        }
        if self.thirds {
            for f in [1. / 3., 2. / 3.] {
                for stroke in [(2., Color32::from_black_alpha(105)), (1., white)] {
                    p.vline(frame.left() + frame.width() * f, frame.y_range(), stroke);
                    p.hline(frame.x_range(), frame.top() + frame.height() * f, stroke);
                }
            }
        }
    }
}

#[test]
fn centered_frames() {
    for size in [vec2(1200., 600.), vec2(300., 640.), vec2(321., 321.)] {
        let r = Rect::from_min_size(pos2(40., 74.), size);
        for (ratio, (_, aspect)) in FRAMES.iter().enumerate() {
            let g = Guides {
                thirds: true,
                ratio,
            };
            let f = g.frame(r);
            assert!(f.center().distance(r.center()) < 0.001 && r.expand(0.001).contains_rect(f));
            if ratio == 0 {
                assert_eq!(f, r)
            } else {
                assert!((f.width() / f.height() - aspect).abs() < 0.001)
            }
        }
    }
}
