//! The Vela mark. Every variant is drawn on a 0..1 square so the same code
//! serves a 20dp status-bar glyph and a 400px poster.

use vela_core::tokens::{Rgba, MINT, TEXT};

use crate::canvas::Canvas;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    /// Two sails of different heights — the original.
    Sail,
    /// Sail plus the three brightest stars of Vela.
    Star,
    /// A folded (origami) sail: two facets, one darker.
    Fold,
    /// The sail inside an instrument dial.
    Dial,
    /// The two sails read as a V.
    Vee,
    /// A sailboat seen head-on: sail over a waterline.
    Bow,
}

pub const ALL: [Mark; 6] = [
    Mark::Sail,
    Mark::Star,
    Mark::Fold,
    Mark::Dial,
    Mark::Vee,
    Mark::Bow,
];

impl Mark {
    pub fn id(self) -> &'static str {
        match self {
            Mark::Sail => "sail",
            Mark::Star => "star",
            Mark::Fold => "fold",
            Mark::Dial => "dial",
            Mark::Vee => "vee",
            Mark::Bow => "bow",
        }
    }

    pub fn title(self) -> (&'static str, &'static str) {
        match self {
            Mark::Sail => ("双帆", "two sails"),
            Mark::Star => ("星帆", "sail + stars"),
            Mark::Fold => ("折帆", "folded sail"),
            Mark::Dial => ("罗盘", "dial"),
            Mark::Vee => ("V 帆", "V of sails"),
            Mark::Bow => ("船首", "bow"),
        }
    }
}

/// The mark used across the UI. Swap this one constant to reskin everything.
pub const CURRENT: Mark = Mark::Sail;

/// Draw `mark` into the square at (`x`, `y`) with side `size`.
pub fn draw(c: &mut Canvas, mark: Mark, x: f32, y: f32, size: f32, fg: Rgba, accent: Rgba) {
    let p = |u: f32, v: f32| (x + u * size, y + v * size);
    match mark {
        Mark::Sail => {
            // the original mark, restored from the first web page: one sail with
            // a lit half and a shadowed half, and a notch where they meet the keel
            let apex = p(0.5, 0.125);
            let notch = p(0.5, 0.642);
            let right = p(0.875, 0.833);
            let left = p(0.125, 0.833);
            c.polygon(&[apex, right, notch], accent);
            c.polygon(&[apex, left, notch], accent.fade(0.42));
        }
        Mark::Star => {
            c.polygon(&[p(0.04, 0.96), p(0.52, 0.20), p(0.52, 0.96)], accent);
            c.polygon(
                &[p(0.58, 0.96), p(0.96, 0.52), p(0.96, 0.96)],
                fg.fade(0.85),
            );
            // the three brightest stars of Vela, above the sail
            c.circle(x + 0.34 * size, y + 0.12 * size, 0.055 * size, fg);
            c.circle(x + 0.62 * size, y + 0.10 * size, 0.042 * size, fg.fade(0.8));
            c.circle(x + 0.84 * size, y + 0.22 * size, 0.05 * size, fg.fade(0.65));
        }
        Mark::Fold => {
            // main sail
            c.polygon(&[p(0.08, 0.94), p(0.52, 0.04), p(0.52, 0.94)], accent);
            // below ~20dp the facets turn into mud, so small sizes stay a clean sail
            if size >= 20.0 {
                c.polygon(
                    &[p(0.52, 0.04), p(0.72, 0.94), p(0.52, 0.94)],
                    accent.fade(0.62),
                );
                c.polygon(
                    &[p(0.78, 0.94), p(0.96, 0.42), p(0.96, 0.94)],
                    fg.fade(0.75),
                );
            }
        }
        Mark::Dial => {
            c.circle_stroke(
                x + 0.5 * size,
                y + 0.5 * size,
                0.43 * size,
                0.075 * size,
                fg.fade(0.35),
            );
            // four dial ticks
            for (a, len) in [
                (0.0_f32, 0.12_f32),
                (90.0, 0.09),
                (180.0, 0.12),
                (270.0, 0.09),
            ] {
                let r0 = 0.43 - 0.02;
                let r1 = r0 - len;
                let rad = a.to_radians();
                let dx = rad.sin();
                let dy = -rad.cos();
                c.line(
                    x + (0.5 + dx * r0) * size,
                    y + (0.5 + dy * r0) * size,
                    x + (0.5 + dx * r1) * size,
                    y + (0.5 + dy * r1) * size,
                    0.03 * size,
                    fg.fade(0.55),
                );
            }
            c.polygon(&[p(0.30, 0.72), p(0.50, 0.26), p(0.50, 0.72)], accent);
            c.polygon(
                &[p(0.55, 0.72), p(0.72, 0.44), p(0.72, 0.72)],
                fg.fade(0.75),
            );
        }
        Mark::Vee => {
            c.polyline(
                &[p(0.08, 0.10), p(0.50, 0.88), p(0.92, 0.10)],
                0.17 * size,
                accent,
            );
            c.polygon(&[p(0.44, 0.62), p(0.56, 0.62), p(0.50, 0.98)], fg.fade(0.8));
        }
        Mark::Bow => {
            // sail
            c.polygon(&[p(0.50, 0.02), p(0.92, 0.78), p(0.08, 0.78)], accent);
            // waterline
            c.rounded(
                x + 0.02 * size,
                y + 0.86 * size,
                0.96 * size,
                0.09 * size,
                0.045 * size,
                fg.fade(0.75),
            );
        }
    }
}

/// The mark followed by the wordmark, as it appears in the status bar.
pub fn lockup(c: &mut Canvas, mark: Mark, x: f32, baseline: f32, size: f32, tracking: f32) {
    draw(c, mark, x, baseline - size * 0.86, size, TEXT, MINT);
    let wx = x + size + 6.0;
    c.text(
        "VELA",
        wx,
        baseline,
        size * 1.06,
        crate::Weight::Mono,
        TEXT,
        tracking,
    );
}
