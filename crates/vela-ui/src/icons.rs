//! Line-art icon set. Every glyph is drawn on a 0..1 unit grid scaled into the
//! requested box so the same code renders 18 dp nav glyphs and 30 dp tiles.

use vela_core::{tokens::Rgba, Icon};

use crate::canvas::Canvas;

/// Unit-grid drawing helper.
struct Ico<'a> {
    c: &'a mut Canvas,
    x: f32,
    y: f32,
    size: f32,
    stroke: f32,
    color: Rgba,
}

impl<'a> Ico<'a> {
    fn p(&self, u: f32, v: f32) -> (f32, f32) {
        (self.x + u * self.size, self.y + v * self.size)
    }

    fn line(&mut self, u0: f32, v0: f32, u1: f32, v1: f32) {
        let (x0, y0) = self.p(u0, v0);
        let (x1, y1) = self.p(u1, v1);
        self.c.line(x0, y0, x1, y1, self.stroke, self.color);
    }

    fn poly(&mut self, pts: &[(f32, f32)]) {
        let mapped: Vec<(f32, f32)> = pts.iter().map(|&(u, v)| self.p(u, v)).collect();
        self.c.polyline(&mapped, self.stroke, self.color);
    }

    fn arc(&mut self, u: f32, v: f32, r: f32, start: f32, sweep: f32) {
        let (cx, cy) = self.p(u, v);
        self.c
            .arc(cx, cy, r * self.size, self.stroke, start, sweep, self.color);
    }

    fn circle(&mut self, u: f32, v: f32, r: f32, filled: bool) {
        let (cx, cy) = self.p(u, v);
        if filled {
            self.c.circle(cx, cy, r * self.size, self.color);
        } else {
            self.c
                .circle_stroke(cx, cy, r * self.size, self.stroke, self.color);
        }
    }

    fn rrect(&mut self, u: f32, v: f32, w: f32, h: f32, r: f32) {
        let (x, y) = self.p(u, v);
        self.c.rounded_stroke(
            x,
            y,
            w * self.size,
            h * self.size,
            r * self.size,
            self.stroke,
            self.color,
        );
    }
}

/// Draw `icon` inside the box starting at (x, y) with side `size` (dp).
pub fn draw(c: &mut Canvas, icon: Icon, x: f32, y: f32, size: f32, color: Rgba) {
    let stroke = (size * 0.088).max(1.1);
    let mut i = Ico {
        c,
        x,
        y,
        size,
        stroke,
        color,
    };
    match icon {
        Icon::Home => {
            i.poly(&[(0.12, 0.46), (0.5, 0.14), (0.88, 0.46)]);
            i.poly(&[(0.22, 0.42), (0.22, 0.86), (0.78, 0.86), (0.78, 0.42)]);
        }
        Icon::Install | Icon::Download => {
            i.line(0.5, 0.12, 0.5, 0.6);
            i.poly(&[(0.3, 0.42), (0.5, 0.62), (0.7, 0.42)]);
            i.poly(&[(0.14, 0.7), (0.14, 0.86), (0.86, 0.86), (0.86, 0.7)]);
        }
        Icon::Boot | Icon::Power => {
            i.arc(0.5, 0.53, 0.35, 320.0, 280.0);
            i.line(0.5, 0.1, 0.5, 0.44);
        }
        Icon::Tools => {
            // toolbox
            i.arc(0.5, 0.44, 0.17, 270.0, 180.0);
            i.rrect(0.09, 0.44, 0.82, 0.42, 0.09);
            i.line(0.09, 0.64, 0.91, 0.64);
        }
        Icon::Wrench => {
            // open-end spanner
            i.arc(0.64, 0.36, 0.2, 40.0, 285.0);
            i.line(0.64, 0.36, 0.48, 0.52);
            i.line(0.48, 0.52, 0.14, 0.86);
        }
        Icon::Settings => {
            // sliders
            for (y, knob) in [(0.26f32, 0.38f32), (0.5, 0.66), (0.74, 0.44)] {
                i.line(0.1, y, 0.9, y);
                i.circle(knob, y, 0.085, true);
            }
        }
        Icon::Backup => {
            i.line(0.5, 0.62, 0.5, 0.2);
            i.poly(&[(0.32, 0.38), (0.5, 0.2), (0.68, 0.38)]);
            i.poly(&[(0.14, 0.78), (0.86, 0.78)]);
            i.line(0.14, 0.78, 0.14, 0.88);
            i.line(0.86, 0.78, 0.86, 0.88);
        }
        Icon::Terminal => {
            i.poly(&[(0.16, 0.28), (0.42, 0.5), (0.16, 0.72)]);
            i.line(0.5, 0.74, 0.84, 0.74);
        }
        Icon::Adb => {
            i.circle(0.28, 0.5, 0.13, false);
            i.circle(0.72, 0.5, 0.13, false);
            i.line(0.41, 0.5, 0.59, 0.5);
        }
        Icon::Files => {
            i.poly(&[
                (0.1, 0.8),
                (0.1, 0.26),
                (0.42, 0.26),
                (0.5, 0.38),
                (0.9, 0.38),
                (0.9, 0.8),
                (0.1, 0.8),
            ]);
        }
        Icon::Shield => {
            i.poly(&[
                (0.5, 0.1),
                (0.86, 0.26),
                (0.86, 0.52),
                (0.5, 0.9),
                (0.14, 0.52),
                (0.14, 0.26),
                (0.5, 0.1),
            ]);
            i.poly(&[(0.33, 0.48), (0.46, 0.61), (0.68, 0.37)]);
        }
        Icon::Chip => {
            i.rrect(0.26, 0.26, 0.48, 0.48, 0.1);
            i.rrect(0.42, 0.42, 0.16, 0.16, 0.04);
            for k in 0..3 {
                let t = 0.34 + k as f32 * 0.16;
                i.line(t, 0.14, t, 0.26);
                i.line(t, 0.74, t, 0.86);
                i.line(0.14, t, 0.26, t);
                i.line(0.74, t, 0.86, t);
            }
        }
        Icon::Battery => {
            i.rrect(0.06, 0.34, 0.74, 0.32, 0.1);
            i.rrect(0.82, 0.44, 0.1, 0.12, 0.04);
            i.line(0.16, 0.5, 0.44, 0.5);
        }
        Icon::Thermometer => {
            i.circle(0.5, 0.76, 0.15, true);
            i.circle(0.5, 0.76, 0.15, false);
            i.rrect(0.41, 0.14, 0.18, 0.5, 0.09);
            i.line(0.5, 0.3, 0.5, 0.72);
        }
        Icon::Storage => {
            for k in 0..3 {
                let v = 0.16 + k as f32 * 0.25;
                i.rrect(0.12, v, 0.76, 0.2, 0.06);
                i.circle(0.74, v + 0.1, 0.028, true);
            }
        }
        Icon::Check => {
            i.poly(&[(0.18, 0.52), (0.42, 0.76), (0.82, 0.26)]);
        }
        Icon::Chevron => {
            i.poly(&[(0.4, 0.26), (0.62, 0.5), (0.4, 0.74)]);
        }
        Icon::Arrow => {
            i.line(0.16, 0.5, 0.8, 0.5);
            i.poly(&[(0.6, 0.3), (0.8, 0.5), (0.6, 0.7)]);
        }
        Icon::Pause => {
            // two solid rounded bars; outlined rectangles read as "stop"
            for u in [0.34f32, 0.56] {
                let (px, top) = i.p(u, 0.2);
                let (_, bottom) = i.p(u, 0.8);
                let bw = i.size * 0.12;
                i.c.rounded(px, top, bw, bottom - top, bw * 0.45, i.color);
            }
        }
        Icon::Clock => {
            i.circle(0.5, 0.5, 0.38, false);
            i.line(0.5, 0.5, 0.5, 0.28);
            i.line(0.5, 0.5, 0.66, 0.58);
        }
        Icon::Wifi => {
            for k in 0..3 {
                let r = 0.15 + k as f32 * 0.13;
                i.arc(0.5, 0.84, r, -52.0, 104.0);
            }
            i.circle(0.5, 0.84, 0.05, true);
        }
        Icon::Usb => {
            i.rrect(0.34, 0.1, 0.32, 0.26, 0.06);
            i.line(0.42, 0.1, 0.42, 0.04);
            i.line(0.58, 0.1, 0.58, 0.04);
            i.line(0.5, 0.36, 0.5, 0.68);
            i.circle(0.5, 0.78, 0.12, false);
        }
        Icon::Trash => {
            i.line(0.16, 0.26, 0.84, 0.26);
            i.poly(&[(0.38, 0.26), (0.38, 0.14), (0.62, 0.14), (0.62, 0.26)]);
            i.poly(&[(0.26, 0.26), (0.32, 0.88), (0.68, 0.88), (0.74, 0.26)]);
            i.line(0.42, 0.42, 0.44, 0.74);
            i.line(0.58, 0.42, 0.56, 0.74);
        }
        Icon::Lock => {
            i.rrect(0.2, 0.46, 0.6, 0.4, 0.12);
            i.arc(0.5, 0.46, 0.18, 270.0, 180.0);
            i.circle(0.5, 0.64, 0.05, true);
        }
        Icon::Layers => {
            for k in 0..3 {
                let v = 0.16 + k as f32 * 0.24;
                i.poly(&[(0.14, v), (0.5, v + 0.14), (0.86, v)]);
            }
        }
    }
}

/// Battery with a fill level, drawn inside a 24 dp box.
pub fn battery(c: &mut Canvas, x: f32, y: f32, size: f32, frac: f32, color: Rgba, fill: Rgba) {
    let stroke = (size * 0.08).max(1.0);
    let body = (x + size * 0.02, y + size * 0.34, size * 0.8, size * 0.32);
    c.rounded_stroke(body.0, body.1, body.2, body.3, size * 0.1, stroke, color);
    c.rounded(
        x + size * 0.9,
        y + size * 0.42,
        size * 0.07,
        size * 0.16,
        size * 0.03,
        color,
    );
    let inset = size * 0.06;
    let w = (body.2 - inset * 2.0) * frac.clamp(0.0, 1.0);
    if w > 0.5 {
        c.rounded(
            body.0 + inset,
            body.1 + inset,
            w,
            body.3 - inset * 2.0,
            size * 0.05,
            fill,
        );
    }
}
