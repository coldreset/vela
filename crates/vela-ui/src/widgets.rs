//! Reusable pieces of the interface: chrome, cards, chips, gauges.

use vela_core::tokens::*;
use vela_core::{pick, Icon, Lang, Level, State};

use crate::canvas::Canvas;
use crate::icons;

/// Accent palette rotation used by tiles and tags.
pub fn accent(i: usize) -> Rgba {
    match i % 3 {
        0 => MINT,
        1 => CYAN,
        _ => AMBER,
    }
}

// ---------------------------------------------------------------------------
// chrome
// ---------------------------------------------------------------------------

/// Top status strip: wordmark on the left, telemetry on the right.
pub fn status_bar(c: &mut Canvas, st: &State, lang: Lang) {
    let w = c.width();
    // mark: same geometry as the poster logo, just 13dp wide
    let (mx, size) = (MARGIN, 13.0);
    crate::logo::draw(c, crate::logo::CURRENT, mx, 8.0, size, TEXT, MINT);
    c.text(
        "VELA",
        mx + size + 5.0,
        21.0,
        11.0,
        crate::Weight::Mono,
        TEXT,
        2.2,
    );
    let after = mx + size + 5.0 + c.text_width("VELA", 11.0, crate::Weight::Mono, 2.2);
    c.text(
        pick(lang, "恢复环境", "RECOVERY"),
        after + 8.0,
        21.0,
        9.0,
        crate::Weight::Mono,
        TEXT_FAINT,
        1.4,
    );

    // right telemetry
    let right = w - MARGIN;
    c.text_right(
        st.time.as_ref(),
        right,
        21.0,
        11.0,
        crate::Weight::Mono,
        TEXT_MUTED,
        0.8,
    );
    let tw = c.text_width(st.time.as_ref(), 11.0, crate::Weight::Mono, 0.8);
    let bx = right - tw - 34.0;
    icons::battery(c, bx, 4.0, 22.0, st.battery as f32 / 100.0, TEXT_DIM, MINT);
    c.text_right(
        &format!("{}%", st.battery),
        bx - 2.0,
        21.0,
        9.5,
        crate::Weight::Mono,
        TEXT_DIM,
        0.4,
    );
}

/// Page title block. Returns the y where content may start.
pub fn header(c: &mut Canvas, kicker: &str, title: &str) -> f32 {
    let x = MARGIN;
    c.text(
        kicker,
        x,
        50.0,
        FS_LABEL,
        crate::Weight::Mono,
        TEXT_DIM,
        TRACK_LABEL,
    );
    c.text(
        title,
        x - 0.5,
        84.0,
        FS_DISPLAY,
        crate::Weight::Semibold,
        TEXT,
        0.0,
    );
    100.0
}

/// Small uppercase section label with an optional trailing hint.
pub fn section_label(c: &mut Canvas, y: f32, text: &str, hint: Option<&str>) {
    c.text(
        text,
        MARGIN,
        y,
        FS_LABEL,
        crate::Weight::Mono,
        TEXT_DIM,
        TRACK_LABEL,
    );
    if let Some(hint) = hint {
        c.text_right(
            hint,
            c.width() - MARGIN,
            y,
            FS_LABEL,
            crate::Weight::Mono,
            TEXT_FAINT,
            TRACK_LABEL * 0.7,
        );
    }
}

/// Standard surface card with a hairline border.
pub fn card(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32) {
    rounded_card(c, x, y, w, h, RADIUS, SURFACE);
}

pub fn rounded_card(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, radius: f32, fill: Rgba) {
    c.rounded(x, y, w, h, radius, fill);
    c.rounded_stroke(x, y, w, h, radius, 1.0, BORDER);
}

/// Recessed well inside a card (console, log viewer).
pub fn well(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32) {
    c.rounded(x, y, w, h, RADIUS_INNER, WELL);
    c.rounded_stroke(x, y, w, h, RADIUS_INNER, 1.0, BORDER);
}

pub fn divider(c: &mut Canvas, x: f32, y: f32, w: f32) {
    c.rounded(x, y, w, 1.0, 0.5, BORDER);
}

// ---------------------------------------------------------------------------
// small pieces
// ---------------------------------------------------------------------------

/// Pill with a status dot. Returns its width.
pub fn chip(c: &mut Canvas, x: f32, y: f32, text: &str, color: Rgba) -> f32 {
    let tw = c.text_width(text, 9.5, crate::Weight::Mono, 1.0);
    let w = tw + 26.0;
    let h = 22.0;
    c.rounded(x, y, w, h, h * 0.5, color.fade(0.12));
    c.rounded_stroke(x, y, w, h, h * 0.5, 1.0, color.fade(0.28));
    c.circle(x + 11.0, y + h * 0.5, 2.4, color);
    c.text(
        text,
        x + 18.0,
        y + h * 0.5 + 3.4,
        9.5,
        crate::Weight::Mono,
        color,
        1.0,
    );
    w
}

/// Tiny uppercase tag without a dot.
pub fn tag(c: &mut Canvas, x: f32, baseline: f32, text: &str, color: Rgba) -> f32 {
    let tw = c.text_width(text, 9.0, crate::Weight::Mono, 0.9);
    c.text(text, x, baseline, 9.0, crate::Weight::Mono, color, 0.9);
    tw
}

/// Label above a mono value.
pub fn metric(c: &mut Canvas, x: f32, y: f32, label: &str, value: &str, color: Rgba) {
    c.text(
        label,
        x,
        y,
        FS_LABEL,
        crate::Weight::Mono,
        TEXT_FAINT,
        TRACK_LABEL * 0.9,
    );
    c.text(value, x, y + 19.0, 14.0, crate::Weight::Mono, color, 0.2);
}

/// Flat progress bar with a rounded track.
pub fn progress(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, frac: f32, color: Rgba) {
    let r = h * 0.5;
    c.rounded(x, y, w, h, r, TRACK);
    let fw = (w * frac.clamp(0.0, 1.0)).max(h);
    c.rounded(x, y, fw, h, r, color);
}

/// Circular gauge. `frac` 0..1 starting at 12 o'clock.
pub fn ring(
    c: &mut Canvas,
    cx: f32,
    cy: f32,
    r: f32,
    width: f32,
    frac: f32,
    color: Rgba,
    track: Rgba,
) {
    c.circle_stroke(cx, cy, r, width, track);
    if frac > 0.0 {
        c.arc(cx, cy, r, width, 0.0, 360.0 * frac.clamp(0.0, 1.0), color);
    }
}

/// Temperature / load sparkline with a soft fill underneath.
pub fn sparkline(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, data: &[f32], color: Rgba) {
    if data.len() < 2 {
        return;
    }
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for v in data {
        lo = lo.min(*v);
        hi = hi.max(*v);
    }
    if (hi - lo).abs() < 0.01 {
        hi = lo + 1.0;
    }
    let step = w / (data.len() - 1) as f32;
    let pts: Vec<(f32, f32)> = data
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let t = (v - lo) / (hi - lo);
            (x + step * i as f32, y + h - t * h)
        })
        .collect();

    let mut fill = pts.clone();
    fill.push((x + w, y + h));
    fill.push((x, y + h));
    c.polygon(&fill, color.fade(0.10));
    c.polyline(&pts, 1.4, color.fade(0.85));
    if let Some(&(lx, ly)) = pts.last() {
        c.circle(lx, ly, 2.0, color);
    }
}

/// Soft square behind an icon.
pub fn icon_tile(
    c: &mut Canvas,
    x: f32,
    y: f32,
    size: f32,
    radius: f32,
    tint: Rgba,
    icon: Icon,
    icon_size: f32,
) {
    c.rounded(x, y, size, size, radius, tint.fade(0.12));
    let inset = (size - icon_size) * 0.5;
    icons::draw(c, icon, x + inset, y + inset, icon_size, tint);
}

/// Primary filled action button. Returns its height.
pub fn button_primary(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, label: &str, icon: Icon) {
    let tint = MINT;
    c.rounded(x, y, w, h, h * 0.5, tint.fade(0.14));
    c.rounded_stroke(x, y, w, h, h * 0.5, 1.0, tint.fade(0.35));
    let tw = c.text_width(label, 14.0, crate::Weight::Medium, 0.2);
    let total = tw + 20.0;
    let start = x + (w - total) * 0.5;
    c.text(
        label,
        start,
        y + h * 0.5 + 5.0,
        14.0,
        crate::Weight::Medium,
        tint,
        0.2,
    );
    icons::draw(c, icon, start + tw + 8.0, y + h * 0.5 - 9.0, 18.0, tint);
}

/// Small chevron used on rows.
pub fn chevron(c: &mut Canvas, x: f32, cy: f32, size: f32, color: Rgba) {
    icons::draw(c, Icon::Chevron, x, cy - size * 0.5, size, color);
}

/// Solid action button in an accent colour, dark label.
pub fn button_solid(
    c: &mut Canvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: &str,
    icon: Icon,
    tint: Rgba,
) {
    c.rounded(x, y, w, h, h * 0.5, tint);
    let tw = c.text_width(label, 14.0, crate::Weight::Medium, 0.2);
    let total = tw + 22.0;
    let start = x + (w - total) * 0.5;
    c.text(
        label,
        start,
        y + h * 0.5 + 5.0,
        14.0,
        crate::Weight::Medium,
        BG,
        0.2,
    );
    icons::draw(c, icon, start + tw + 9.0, y + h * 0.5 - 9.0, 18.0, BG);
}

/// Quiet secondary button: hairline border, muted label.
pub fn button_ghost(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, label: &str, icon: Icon) {
    c.rounded(x, y, w, h, h * 0.5, SURFACE);
    c.rounded_stroke(x, y, w, h, h * 0.5, 1.0, BORDER_HI);
    let tw = c.text_width(label, 13.0, crate::Weight::Medium, 0.2);
    let total = tw + 20.0;
    let start = x + (w - total) * 0.5;
    c.text(
        label,
        start,
        y + h * 0.5 + 4.6,
        13.0,
        crate::Weight::Medium,
        TEXT_MUTED,
        0.2,
    );
    icons::draw(
        c,
        icon,
        start + tw + 8.0,
        y + h * 0.5 - 8.0,
        16.0,
        TEXT_MUTED,
    );
}

/// iOS-style switch, `cy` is the vertical centre.
pub fn toggle(c: &mut Canvas, x: f32, cy: f32, on: bool) {
    let (w, h) = (38.0, 22.0);
    let y = cy - h * 0.5;
    let track = if on {
        MINT.fade(0.85)
    } else {
        Rgba::rgb(0x2A, 0x31, 0x3D)
    };
    c.rounded(x, y, w, h, h * 0.5, track);
    let knob = if on { BG } else { TEXT_MUTED };
    let cx = if on { x + w - 11.0 } else { x + 11.0 };
    c.circle(cx, cy, 8.0, knob);
}

/// Shared divider for rows inside a card.
pub fn row_divider(c: &mut Canvas, x: f32, y: f32, w: f32) {
    divider(c, x, y, w);
}

// ---------------------------------------------------------------------------
// console
// ---------------------------------------------------------------------------

/// A log line: coloured sigil, then mono text.
pub fn log_line(c: &mut Canvas, x: f32, baseline: f32, level: Level, text: &str) {
    let (sigil, color) = match level {
        Level::Cmd => ("›", MINT),
        Level::Ok => ("✓", MINT),
        Level::Info => ("·", TEXT_DIM),
        Level::Warn => ("!", AMBER),
        Level::Err => ("✕", RED),
    };
    c.text(sigil, x, baseline, 10.5, crate::Weight::Mono, color, 0.0);
    let color = match level {
        Level::Cmd => TEXT,
        Level::Ok => TEXT_MUTED,
        Level::Info => TEXT_MUTED,
        Level::Warn => AMBER,
        Level::Err => RED.mix(TEXT, 0.3),
    };
    c.text(
        text,
        x + 12.0,
        baseline,
        10.5,
        crate::Weight::Mono,
        color,
        0.0,
    );
}

/// Colour for a status level.
pub fn level_color(level: Level) -> Rgba {
    match level {
        Level::Ok => MINT,
        Level::Warn => AMBER,
        Level::Err => RED,
        _ => TEXT_DIM,
    }
}

/// Halo drawn around the keyboard-focused element.
pub fn focus_ring(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, radius: f32) {
    c.rounded(
        x - 3.0,
        y - 3.0,
        w + 6.0,
        h + 6.0,
        radius + 3.0,
        MINT.fade(0.10),
    );
    c.rounded_stroke(
        x - 1.5,
        y - 1.5,
        w + 3.0,
        h + 3.0,
        radius + 1.5,
        1.6,
        MINT.fade(0.85),
    );
}

/// Small ghost pill used inside cards (roll back, export…).
pub fn mini_button(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, label: &str, color: Rgba) {
    c.rounded(x, y, w, h, h * 0.5, color.fade(0.10));
    c.rounded_stroke(x, y, w, h, h * 0.5, 1.0, color.fade(0.30));
    c.text_center(
        label,
        x + w * 0.5,
        y + h * 0.5 + 3.6,
        10.0,
        crate::Weight::Medium,
        color,
        0.1,
    );
}

// ---------------------------------------------------------------------------
// navigation
// ---------------------------------------------------------------------------

pub const NAV_ITEMS: [(Icon, &str, &str); 5] = [
    (Icon::Home, "首页", "Home"),
    (Icon::Install, "安装", "Install"),
    (Icon::Layers, "启动", "Boot"),
    (Icon::Tools, "工具", "Tools"),
    (Icon::Settings, "设置", "Settings"),
];

/// Break `text` into lines no wider than `max_w`. Chinese has no spaces, so
/// this breaks per character; a very long single word still breaks the same way.
fn wrap_text(c: &Canvas, text: &str, max_w: f32, size: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        let mut probe = cur.clone();
        probe.push(ch);
        if c.text_width(&probe, size, crate::Weight::Medium, 0.1) > max_w && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            cur.push(ch);
        } else {
            cur = probe;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Short-lived feedback pill, centred just above the nav bar. Long messages
/// wrap instead of running past the right edge: an error the reader cannot
/// finish is the same as no error.
pub fn toast(c: &mut Canvas, text: &str, level: Level) {
    if text.is_empty() {
        return;
    }
    let color = match level {
        Level::Ok => MINT,
        Level::Warn => AMBER,
        Level::Err => RED,
        _ => TEXT_MUTED,
    };
    const SIZE: f32 = 11.0;
    const MAX_LINES: usize = 4;
    // centred and inset, so a toast never lines up with a full-width button
    let limit = c.width() - MARGIN * 2.0 - 60.0;
    let mut lines = wrap_text(c, text, limit, SIZE);
    if lines.len() > MAX_LINES {
        lines.truncate(MAX_LINES);
        if let Some(last) = lines.last_mut() {
            last.pop();
            last.push('…');
        }
    }
    if lines.is_empty() {
        return;
    }
    let tw = lines
        .iter()
        .map(|line| c.text_width(line, SIZE, crate::Weight::Medium, 0.1))
        .fold(0.0_f32, f32::max);
    let w = (tw + 38.0).min(c.width() - MARGIN * 2.0 - 28.0);
    let lh = 17.0;
    let h = 22.0 + lh * lines.len() as f32;
    let x = (c.width() - w) * 0.5;
    let y = c.height() - NAV_GAP - NAV_H - 8.0 - h;

    c.rounded(
        x + 1.0,
        y + 3.0,
        w,
        h,
        h.min(30.0) * 0.5,
        Rgba::rgb(0, 0, 0).fade(0.32),
    );
    c.rounded(x, y, w, h, h.min(30.0) * 0.5, SURFACE_HI);
    c.rounded_stroke(x, y, w, h, h.min(30.0) * 0.5, 1.0, color.fade(0.45));
    c.circle(x + 13.0, y + 15.5, 2.4, color);
    for (i, line) in lines.iter().enumerate() {
        c.text(
            line,
            x + 21.0,
            y + 19.0 + i as f32 * lh,
            SIZE,
            crate::Weight::Medium,
            color,
            0.1,
        );
    }
}

/// Floating bottom navigation. `active` indexes [`NAV_ITEMS`]; `usize::MAX`
/// means the current page is not a root tab (sub-pages such as triage).
pub fn nav(c: &mut Canvas, lang: Lang, active: usize) {
    let w = c.width();
    let x = MARGIN;
    let bar_w = w - MARGIN * 2.0;
    let y = c.height() - NAV_GAP - NAV_H;
    c.rounded(x, y, bar_w, NAV_H, 20.0, SURFACE.fade(0.96));
    c.rounded_stroke(x, y, bar_w, NAV_H, 20.0, 1.0, BORDER);

    let cell = bar_w / NAV_ITEMS.len() as f32;
    for (i, (icon, zh, en)) in NAV_ITEMS.iter().enumerate() {
        let cx = x + cell * i as f32 + cell * 0.5;
        let is_active = i == active;
        let color = if is_active { MINT } else { TEXT_DIM };
        if is_active {
            c.rounded(cx - 22.0, y + 7.0, 44.0, 30.0, 15.0, MINT.fade(0.10));
        }
        let size = 20.0;
        icons::draw(c, *icon, cx - size * 0.5, y + 11.0, size, color);
        c.text_center(
            pick(lang, zh, en),
            cx,
            y + 46.0,
            9.0,
            crate::Weight::Medium,
            color,
            0.2,
        );
    }
}
