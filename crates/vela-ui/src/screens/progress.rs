//! Install progress: live gauge, rate, and a caret-following log.

use vela_core::tokens::*;
use vela_core::{human_size, mmss, pick, Icon, Lang, State, Txt};

use crate::action::{Act, Hit};
use crate::canvas::Canvas;
use crate::widgets;
use crate::{icons, Weight};

/// Nothing here changes state: the page reports. The log can be tapped.
pub fn hits(st: &State, _lang: Lang) -> Vec<Hit> {
    let note = if st.apply_target.is_some() {
        Txt::new(
            "apply.log 记在 /data/vela/logs（只读时退到 /metadata/vela/logs）",
            "apply.log goes to /data/vela/logs, or /metadata/vela/logs when read-only",
        )
    } else {
        Txt::new(
            "install.log 记在 /data/vela/logs（只读时退到 /metadata/vela/logs）",
            "install.log goes to /data/vela/logs, or /metadata/vela/logs when read-only",
        )
    };
    let v = vec![Hit::new(
        MARGIN,
        424.0,
        328.0,
        250.0,
        RADIUS,
        Act::Note(note),
    )];
    crate::action::with_nav(v)
}

pub fn draw(c: &mut Canvas, st: &State, lang: Lang) {
    widgets::status_bar(c, st, lang);
    if st.apply_target.is_some() {
        widgets::header(c, "WRITE · RUNNING", pick(lang, "正在写入", "Writing"));
    } else {
        widgets::header(c, "INSTALL · RUNNING", pick(lang, "正在安装", "Installing"));
    }

    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let target = st.apply_target.as_deref();

    // ---- gauge ----------------------------------------------------------
    let (cy0, ch) = (110.0, 250.0);
    widgets::card(c, x, cy0, w, ch);
    c.rounded_vgrad(x, cy0, w, 80.0, RADIUS, MINT.fade(0.05), MINT.fade(0.0));

    c.text(
        target.unwrap_or("SUPER_B"),
        x + 18.0,
        cy0 + 26.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        1.2,
    );
    c.text_right(
        st.progress_speed,
        x + w - 18.0,
        cy0 + 26.0,
        9.0,
        Weight::Mono,
        TEXT_DIM,
        0.8,
    );

    let cx = x + w * 0.5;
    let cy = cy0 + 132.0;
    widgets::ring(c, cx, cy, 82.0, 13.0, st.progress, MINT, TRACK);
    // bright cap at the head of the arc, skipped once the ring is closed
    if st.progress > 0.004 && st.progress < 0.996 {
        let a = (360.0 * st.progress).to_radians();
        c.circle(
            cx + a.sin() * 82.0,
            cy - a.cos() * 82.0,
            5.5,
            MINT.mix(TEXT, 0.4),
        );
    }

    let pct = format!("{}%", (st.progress * 100.0).round() as i32);
    c.text_center(&pct, cx, cy + 8.0, 34.0, Weight::Semibold, TEXT, 0.0);
    let written = format!(
        "{} / {}",
        human_size(st.progress_written),
        human_size(st.progress_total)
    );
    c.text_center(&written, cx, cy + 30.0, 10.5, Weight::Mono, TEXT_DIM, 0.3);
    c.text_center(
        &if let Some(target) = target {
            if lang == Lang::Zh {
                format!("写入 {target}")
            } else {
                format!("writing {target}")
            }
        } else {
            pick(lang, "写入 super_b", "writing super_b").to_string()
        },
        cx,
        cy + 48.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        0.8,
    );

    // ---- metrics --------------------------------------------------------
    let my = cy0 + ch + 26.0;
    let col = w / 3.0;
    let eta = mmss((st.progress_eta_secs as f32 * (1.0 - st.progress)).round() as u32);
    let done = (st.progress * st.progress_parts as f32).round() as u32;
    let parts = format!("{} / {}", done.min(st.progress_parts), st.progress_parts);
    widgets::metric(
        c,
        x,
        my,
        pick(lang, "速度", "SPEED"),
        st.progress_speed,
        MINT,
    );
    widgets::metric(
        c,
        x + col,
        my,
        pick(lang, "剩余", "REMAINING"),
        &eta,
        TEXT_MUTED,
    );
    widgets::metric(
        c,
        x + col * 2.0,
        my,
        pick(lang, "分区", "PARTITIONS"),
        &parts,
        CYAN,
    );

    // ---- log ------------------------------------------------------------
    let ly = my + 46.0;
    let n = st.log.len();
    let lh = 56.0 + n as f32 * 21.0 + 26.0;
    widgets::well(c, x, ly, w, lh);
    icons::draw(c, Icon::Terminal, x + 14.0, ly + 12.0, 14.0, MINT);
    c.text(
        if st.apply_target.is_some() {
            "apply.log"
        } else {
            "install.log"
        },
        x + 34.0,
        ly + 23.0,
        10.0,
        Weight::Mono,
        TEXT_DIM,
        0.3,
    );
    let live = pick(lang, "实时", "LIVE");
    let lw = c.text_width(live, 9.0, Weight::Mono, 1.0);
    c.text_right(
        live,
        x + w - 14.0,
        ly + 23.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        1.0,
    );
    c.circle(x + w - 14.0 - lw - 8.0, ly + 19.0, 2.4, MINT);
    widgets::divider(c, x + 14.0, ly + 34.0, w - 28.0);

    for (i, line) in st.log.iter().enumerate() {
        let base = ly + 56.0 + i as f32 * 21.0;
        widgets::log_line(c, x + 14.0, base, line.level, line.text.get(lang));
    }

    let caret_y = ly + 56.0 + n as f32 * 21.0;
    c.text("›", x + 14.0, caret_y, 10.5, Weight::Mono, MINT, 0.0);
    c.rounded(x + 26.0, caret_y - 9.0, 6.0, 12.0, 1.5, MINT);

    widgets::nav(c, lang, 1);
}
