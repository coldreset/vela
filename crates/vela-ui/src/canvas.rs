//! A tiny immediate-mode canvas on top of `tiny-skia`, plus glyph rasterisation
//! through `fontdue`.
//!
//! All public geometry is expressed in density-independent pixels (dp). The
//! canvas multiplies by `scale` internally, so one page description renders
//! identically at 1x (preview thumbnail) and 3x (review quality), and later on a
//! phone framebuffer where 1 dp is 2.75 physical pixels.

use fontdue::Font;
use tiny_skia::{
    FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder, Point,
    SpreadMode, Stroke, Transform,
};
use vela_core::tokens::Rgba;

// Re-exported so callers can build/own a pixmap without depending on tiny-skia.
pub use tiny_skia::{IntSize, Pixmap};

use crate::fonts::{Fonts, Weight};

const KAPPA: f32 = 0.552_284_8;

/// Rounded rectangle outline as a path, in device pixels.
fn rrect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.max(0.0).min(w * 0.5).min(h * 0.5);
    let mut p = PathBuilder::new();
    if r <= 0.01 {
        p.push_rect(tiny_skia::Rect::from_xywh(x, y, w, h)?);
        return p.finish();
    }
    let k = r * KAPPA;
    let (l, t, rt, b) = (x, y, x + w, y + h);
    p.move_to(l + r, t);
    p.line_to(rt - r, t);
    p.cubic_to(rt - r + k, t, rt, t + r - k, rt, t + r);
    p.line_to(rt, b - r);
    p.cubic_to(rt, b - r + k, rt - r + k, b, rt - r, b);
    p.line_to(l + r, b);
    p.cubic_to(l + r - k, b, l, b - r + k, l, b - r);
    p.line_to(l, t + r);
    p.cubic_to(l, t + r - k, l + r - k, t, l + r, t);
    p.close();
    p.finish()
}

fn circle_path(cx: f32, cy: f32, r: f32) -> Option<Path> {
    let k = r * KAPPA;
    let mut p = PathBuilder::new();
    p.move_to(cx, cy - r);
    p.cubic_to(cx + k, cy - r, cx + r, cy - k, cx + r, cy);
    p.cubic_to(cx + r, cy + k, cx + k, cy + r, cx, cy + r);
    p.cubic_to(cx - k, cy + r, cx - r, cy + k, cx - r, cy);
    p.cubic_to(cx - r, cy - k, cx - k, cy - r, cx, cy - r);
    p.close();
    p.finish()
}

fn to_color(c: Rgba) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.0, c.1, c.2, c.3)
}

pub struct Canvas {
    pub pixmap: Pixmap,
    pub scale: f32,
    pub fonts: Fonts,
    /// Clip rectangle in dp; drawing outside is dropped.
    pub clip: Option<(f32, f32, f32, f32)>,
}

impl Canvas {
    pub fn new(width_dp: f32, height_dp: f32, scale: f32, fonts: Fonts) -> Self {
        let w = (width_dp * scale).round() as u32;
        let h = (height_dp * scale).round() as u32;
        let pixmap = Pixmap::new(w, h).expect("canvas: invalid size");
        Self {
            pixmap,
            scale,
            fonts,
            clip: None,
        }
    }

    pub fn width(&self) -> f32 {
        self.pixmap.width() as f32 / self.scale
    }

    pub fn height(&self) -> f32 {
        self.pixmap.height() as f32 / self.scale
    }

    /// dp -> device pixels
    #[inline]
    fn s(&self, v: f32) -> f32 {
        v * self.scale
    }

    fn visible(&self, x: f32, y: f32) -> bool {
        match self.clip {
            None => true,
            Some((cx, cy, cw, ch)) => {
                x + 0.01 >= cx && y + 0.01 >= cy && x - 0.01 <= cx + cw && y - 0.01 <= cy + ch
            }
        }
    }

    pub fn set_clip(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.clip = Some((x, y, w, h));
    }

    pub fn clear_clip(&mut self) {
        self.clip = None;
    }

    // ------------------------------------------------------------------
    // fills
    // ------------------------------------------------------------------

    pub fn clear(&mut self, color: Rgba) {
        self.pixmap.fill(to_color(color));
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
        if !self.visible(x, y) {
            return;
        }
        if let Some(path) = rrect_path(self.s(x), self.s(y), self.s(w), self.s(h), 0.0) {
            self.fill(&path, color);
        }
    }

    pub fn rounded(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Rgba) {
        if !self.visible(x, y) || w <= 0.0 || h <= 0.0 {
            return;
        }
        if let Some(path) = rrect_path(self.s(x), self.s(y), self.s(w), self.s(h), self.s(radius)) {
            self.fill(&path, color);
        }
    }

    /// Vertical gradient fill inside a rounded rect.
    pub fn rounded_vgrad(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        top: Rgba,
        bottom: Rgba,
    ) {
        if !self.visible(x, y) || w <= 0.0 || h <= 0.0 {
            return;
        }
        let Some(path) = rrect_path(self.s(x), self.s(y), self.s(w), self.s(h), self.s(radius))
        else {
            return;
        };
        let shader = LinearGradient::new(
            Point::from_xy(self.s(x), self.s(y)),
            Point::from_xy(self.s(x), self.s(y + h)),
            vec![
                GradientStop::new(0.0, to_color(top)),
                GradientStop::new(1.0, to_color(bottom)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        );
        let mut paint = Paint::default();
        paint.anti_alias = true;
        match shader {
            Some(s) => {
                paint.shader = s;
                self.pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            None => self.fill(&path, top),
        }
    }

    pub fn rounded_stroke(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        width: f32,
        color: Rgba,
    ) {
        if !self.visible(x, y) {
            return;
        }
        let Some(path) = rrect_path(self.s(x), self.s(y), self.s(w), self.s(h), self.s(radius))
        else {
            return;
        };
        let mut paint = Paint::default();
        paint.anti_alias = true;
        paint.set_color(to_color(color));
        let stroke = Stroke {
            width: (self.s(width)).max(0.6),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, color: Rgba) {
        if !self.visible(cx - r, cy - r) || r <= 0.0 {
            return;
        }
        if let Some(path) = circle_path(self.s(cx), self.s(cy), self.s(r)) {
            self.fill(&path, color);
        }
    }

    pub fn circle_stroke(&mut self, cx: f32, cy: f32, r: f32, width: f32, color: Rgba) {
        if !self.visible(cx - r, cy - r) || r <= 0.0 {
            return;
        }
        let Some(path) = circle_path(self.s(cx), self.s(cy), self.s(r)) else {
            return;
        };
        let mut paint = Paint::default();
        paint.anti_alias = true;
        paint.set_color(to_color(color));
        let stroke = Stroke {
            width: (self.s(width)).max(0.6),
            ..Default::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: Rgba) {
        if !self.visible(x0.min(x1), y0.min(y1)) {
            return;
        }
        let mut p = PathBuilder::new();
        p.move_to(self.s(x0), self.s(y0));
        p.line_to(self.s(x1), self.s(y1));
        let Some(path) = p.finish() else { return };
        let mut paint = Paint::default();
        paint.anti_alias = true;
        paint.set_color(to_color(color));
        let stroke = Stroke {
            width: (self.s(width)).max(0.6),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    pub fn polyline(&mut self, pts: &[(f32, f32)], width: f32, color: Rgba) {
        if pts.len() < 2 {
            return;
        }
        let mut p = PathBuilder::new();
        p.move_to(self.s(pts[0].0), self.s(pts[0].1));
        for pt in &pts[1..] {
            p.line_to(self.s(pt.0), self.s(pt.1));
        }
        let Some(path) = p.finish() else { return };
        let mut paint = Paint::default();
        paint.anti_alias = true;
        paint.set_color(to_color(color));
        let stroke = Stroke {
            width: (self.s(width)).max(0.6),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    /// Filled polygon.
    pub fn polygon(&mut self, pts: &[(f32, f32)], color: Rgba) {
        if pts.len() < 3 {
            return;
        }
        let mut p = PathBuilder::new();
        p.move_to(self.s(pts[0].0), self.s(pts[0].1));
        for pt in &pts[1..] {
            p.line_to(self.s(pt.0), self.s(pt.1));
        }
        p.close();
        if let Some(path) = p.finish() {
            self.fill(&path, color);
        }
    }

    /// Circular arc stroke. `start` is degrees measured clockwise from 12
    /// o'clock, `sweep` degrees.
    pub fn arc(
        &mut self,
        cx: f32,
        cy: f32,
        r: f32,
        width: f32,
        start: f32,
        sweep: f32,
        color: Rgba,
    ) {
        let steps = ((sweep.abs() / 3.0).ceil() as usize).clamp(2, 180);
        let mut pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let a = (start + sweep * (i as f32 / steps as f32)).to_radians();
            pts.push((cx + r * a.sin(), cy - r * a.cos()));
        }
        self.polyline(&pts, width, color);
    }

    /// Soft radial glow, approximated with concentric bands.
    pub fn glow(&mut self, cx: f32, cy: f32, radius: f32, color: Rgba, strength: f32) {
        let bands = 22;
        for i in 0..bands {
            let t = i as f32 / bands as f32;
            let r = radius * (1.0 - t * 0.92);
            let a = (1.0 - t).powf(2.2) * strength;
            self.circle(cx, cy, r, color.fade(a * 0.16));
        }
    }

    fn fill(&mut self, path: &Path, color: Rgba) {
        let mut paint = Paint::default();
        paint.anti_alias = true;
        paint.set_color(to_color(color));
        self.pixmap
            .fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
    }

    // ------------------------------------------------------------------
    // text
    // ------------------------------------------------------------------

    /// Break `text` into lines that each fit `max_w` dp.
    ///
    /// A failure on a page has to be readable in full: the reason a write was
    /// refused is the most useful thing on the screen, and shortening it to
    /// `create /data/vela/backup/….part: Read-only…` hides exactly the part a
    /// person needs. Wrapping keeps every byte.
    pub fn wrap(
        &self,
        text: &str,
        max_w: f32,
        size: f32,
        weight: Weight,
        tracking: f32,
    ) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut line = String::new();
        for ch in text.chars() {
            let mut trial = line.clone();
            trial.push(ch);
            if self.text_width(&trial, size, weight, tracking) > max_w && !line.is_empty() {
                out.push(std::mem::take(&mut line));
                if ch == ' ' {
                    continue;
                }
                line.push(ch);
            } else {
                line = trial;
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
        if out.is_empty() {
            out.push(String::new());
        }
        out
    }

    /// Shorten `text` with an ellipsis so it fits `max_w` dp.
    pub fn ellipsize(
        &self,
        text: &str,
        max_w: f32,
        size: f32,
        weight: Weight,
        tracking: f32,
    ) -> String {
        if self.text_width(text, size, weight, tracking) <= max_w {
            return text.to_string();
        }
        let owner = self.fonts.clone();
        let primary = owner.get(weight);
        let fallback = owner.get(Weight::Regular);
        let px = self.s(size);
        let ell_w = self.text_width("...", size, weight, tracking);
        let mut out = String::new();
        let mut w = 0.0f32;
        for ch in text.chars() {
            let font = if primary.has_glyph(ch) {
                primary
            } else {
                fallback
            };
            let adv = font.metrics(ch, px).advance_width / self.scale + tracking;
            if w + adv + ell_w > max_w {
                break;
            }
            out.push(ch);
            w += adv;
        }
        out.push_str("...");
        out
    }

    /// Advance width of a string in dp.
    pub fn text_width(&self, text: &str, size: f32, weight: Weight, tracking: f32) -> f32 {
        let owner = self.fonts.clone();
        let primary = owner.get(weight);
        let fallback = owner.get(Weight::Regular);
        let px = self.s(size);
        let mut total = 0.0;
        let mut n: usize = 0;
        for ch in text.chars() {
            let font = if primary.has_glyph(ch) {
                primary
            } else {
                fallback
            };
            total += font.metrics(ch, px).advance_width;
            n += 1;
        }
        total / self.scale + tracking * n.saturating_sub(1) as f32
    }

    /// Draw `text` with its left edge at `x` and baseline at `baseline`.
    /// Returns the advance width in dp.
    pub fn text(
        &mut self,
        text: &str,
        x: f32,
        baseline: f32,
        size: f32,
        weight: Weight,
        color: Rgba,
        tracking: f32,
    ) -> f32 {
        if color.3 == 0 || text.is_empty() {
            return 0.0;
        }
        let font_owner = self.fonts.clone();
        let primary: &Font = font_owner.get(weight);
        let fallback: &Font = font_owner.get(Weight::Regular);
        let px = self.s(size);
        let track = self.s(tracking);
        let mut pen = self.s(x);
        let base = self.s(baseline);
        let mut painted = 0.0f32;

        for ch in text.chars() {
            // Mono labels still contain CJK; fall back to MiSans for those.
            let font = if primary.has_glyph(ch) {
                primary
            } else {
                fallback
            };
            let (metrics, bitmap) = font.rasterize(ch, px);
            if metrics.width > 0 && metrics.height > 0 {
                let left = pen + metrics.xmin as f32;
                let top = base - (metrics.ymin as f32 + metrics.height as f32);
                if self.visible(left / self.scale, top / self.scale) {
                    self.blit(&bitmap, metrics.width, metrics.height, left, top, color);
                }
            }
            pen += metrics.advance_width + track;
            painted += (metrics.advance_width + track) / self.scale;
        }
        painted - tracking
    }

    pub fn text_center(
        &mut self,
        text: &str,
        cx: f32,
        baseline: f32,
        size: f32,
        weight: Weight,
        color: Rgba,
        tracking: f32,
    ) {
        let w = self.text_width(text, size, weight, tracking);
        self.text(text, cx - w * 0.5, baseline, size, weight, color, tracking);
    }

    pub fn text_right(
        &mut self,
        text: &str,
        right: f32,
        baseline: f32,
        size: f32,
        weight: Weight,
        color: Rgba,
        tracking: f32,
    ) {
        let w = self.text_width(text, size, weight, tracking);
        self.text(text, right - w, baseline, size, weight, color, tracking);
    }

    /// Blend one glyph coverage bitmap into the pixmap (premultiplied sRGB).
    fn blit(&mut self, bitmap: &[u8], w: usize, h: usize, left: f32, top: f32, color: Rgba) {
        let pw = self.pixmap.width() as i32;
        let ph = self.pixmap.height() as i32;
        let data = self.pixmap.data_mut();
        let x0 = left.round() as i32;
        let y0 = top.round() as i32;
        let sa = color.3 as f32 / 255.0;
        let sr = color.0 as f32 * sa;
        let sg = color.1 as f32 * sa;
        let sb = color.2 as f32 * sa;

        for gy in 0..h {
            let py = y0 + gy as i32;
            if py < 0 || py >= ph {
                continue;
            }
            for gx in 0..w {
                let cov = bitmap[gy * w + gx] as f32 / 255.0;
                if cov <= 0.0 {
                    continue;
                }
                let px = x0 + gx as i32;
                if px < 0 || px >= pw {
                    continue;
                }
                let a = sa * cov;
                let inv = 1.0 - a;
                let i = ((py * pw + px) * 4) as usize;
                let d = &mut data[i..i + 3];
                d[0] = (sr * cov + d[0] as f32 * inv).min(255.0) as u8;
                d[1] = (sg * cov + d[1] as f32 * inv).min(255.0) as u8;
                d[2] = (sb * cov + d[2] as f32 * inv).min(255.0) as u8;
                data[i + 3] = ((a + data[i + 3] as f32 / 255.0 * inv) * 255.0).min(255.0) as u8;
            }
        }
    }

    // ------------------------------------------------------------------
    // output
    // ------------------------------------------------------------------

    pub fn save_png(&self, path: &std::path::Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let png = self.pixmap.encode_png().map_err(|e| e.to_string())?;
        std::fs::write(path, png).map_err(|e| format!("write {}: {e}", path.display()))
    }

    /// Copy another canvas onto this one at (dx, dy) dp, one pixel per pixel.
    pub fn blit_canvas(&mut self, src: &Canvas, dx: f32, dy: f32) {
        let ox = self.s(dx).round() as i32;
        let oy = self.s(dy).round() as i32;
        let sw = src.pixmap.width() as i32;
        let sh = src.pixmap.height() as i32;
        let dw = self.pixmap.width() as i32;
        let dh = self.pixmap.height() as i32;
        let sd = src.pixmap.data().to_vec();
        let data = self.pixmap.data_mut();
        for y in 0..sh {
            let py = oy + y;
            if py < 0 || py >= dh {
                continue;
            }
            for x in 0..sw {
                let px = ox + x;
                if px < 0 || px >= dw {
                    continue;
                }
                let si = ((y * sw + x) * 4) as usize;
                let di = ((py * dw + px) * 4) as usize;
                let a = sd[si + 3] as f32 / 255.0;
                if a <= 0.0 {
                    continue;
                }
                let inv = 1.0 - a;
                data[di] = (sd[si] as f32 + data[di] as f32 * inv).min(255.0) as u8;
                data[di + 1] = (sd[si + 1] as f32 + data[di + 1] as f32 * inv).min(255.0) as u8;
                data[di + 2] = (sd[si + 2] as f32 + data[di + 2] as f32 * inv).min(255.0) as u8;
                data[di + 3] = ((a + data[di + 3] as f32 / 255.0 * inv) * 255.0).min(255.0) as u8;
            }
        }
    }

    /// Cross-fade this canvas towards `prev`: `t = 0` shows `prev`, `t = 1` keeps
    /// the current pixels. Used by the film renderer to soften scene cuts.
    pub fn crossfade_from(&mut self, prev: &Canvas, t: f32) {
        let t = t.clamp(0.0, 1.0);
        if t >= 1.0 {
            return;
        }
        let dw = self.pixmap.width() as usize;
        let dh = self.pixmap.height() as usize;
        if prev.pixmap.width() as usize != dw || prev.pixmap.height() as usize != dh {
            return;
        }
        let src = prev.pixmap.data().to_vec();
        let data = self.pixmap.data_mut();
        for i in 0..(dw * dh * 4) {
            let a = data[i] as f32;
            let b = src[i] as f32;
            data[i] = (b + (a - b) * t).round().clamp(0.0, 255.0) as u8;
        }
    }
}
