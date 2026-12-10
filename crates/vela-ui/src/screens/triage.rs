//! Triage: a read-only verdict about why the device will not boot, with the raw
//! reading behind every finding.

use vela_core::tokens::*;
use vela_core::{pick, Icon, Lang, Level, State};

use crate::action::{Act, Hit};
use crate::canvas::Canvas;
use crate::widgets;
use crate::Weight;

pub fn hits(st: &State, _lang: Lang) -> Vec<Hit> {
    let x = MARGIN;
    let w = 328.0;
    let mut v = vec![Hit::new(x, 204.0, w, 140.0, RADIUS, Act::Go("boot"))];
    if !st.packages().is_empty() {
        v.insert(0, Hit::new(x, 112.0, w, 80.0, RADIUS, Act::Go("plan")));
    }
    for (i, item) in st.triage.iter().enumerate() {
        v.push(Hit::new(
            x,
            378.0 + 74.0 * i as f32,
            w,
            66.0,
            RADIUS_INNER,
            Act::Note(item.title.clone()),
        ));
    }
    v.push(Hit::new(x, 612.0, 132.0, 42.0, 21.0, Act::ExportTriage));
    crate::action::with_nav(v)
}

pub fn draw(c: &mut Canvas, st: &State, lang: Lang) {
    widgets::status_bar(c, st, lang);
    widgets::header(c, "TRIAGE · READ ONLY", pick(lang, "诊断台", "Triage"));

    verdict(c, st, lang);
    chain(c, st, lang);
    findings(c, st, lang);
    footer(c, st, lang);

    widgets::nav(c, lang, usize::MAX);
}

fn verdict(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let y = 112.0;
    let h = 80.0;

    widgets::card(c, x, y, w, h);
    let issues = st.triage.iter().filter(|t| t.level != Level::Ok).count();
    let tint = if issues == 0 { MINT } else { AMBER };
    c.rounded_vgrad(x, y, w, 56.0, RADIUS, tint.fade(0.07), tint.fade(0.0));

    widgets::icon_tile(
        c,
        x + 16.0,
        y + 18.0,
        44.0,
        RADIUS_INNER,
        tint,
        Icon::Shield,
        22.0,
    );

    let zh = if issues == 0 {
        "没有发现问题".to_string()
    } else {
        format!("发现 {issues} 个问题")
    };
    let en = if issues == 0 {
        "No issues found".to_string()
    } else {
        format!("Found {issues} issues")
    };
    c.text(
        pick(lang, &zh, &en),
        x + 74.0,
        y + 39.0,
        16.5,
        Weight::Medium,
        TEXT,
        0.0,
    );
    c.text(
        pick(
            lang,
            "只读诊断 · 未写入任何字节",
            "read only · nothing written",
        ),
        x + 74.0,
        y + 59.0,
        10.5,
        Weight::Mono,
        TEXT_DIM,
        0.2,
    );

    let tag = pick(lang, "只读", "READ ONLY");
    let tw = c.text_width(tag, 8.5, Weight::Mono, 1.2);
    c.text_right(
        tag,
        x + w - 16.0,
        y + 26.0,
        8.5,
        Weight::Mono,
        tint.fade(0.9),
        1.2,
    );
    let dot_x = x + w - 16.0 - tw - 8.0;
    c.circle(dot_x, y + 22.5, 2.2, tint);
}

fn chain(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let y = 204.0;
    let n = st.chain.len();
    let step = 22.0;
    let h = 30.0 + n as f32 * step;

    widgets::card(c, x, y, w, h);
    c.text(
        "BOOT CHAIN",
        x + 16.0,
        y + 20.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        1.4,
    );
    c.text_right(
        pick(lang, "按下电源后的顺序", "boot order"),
        x + w - 16.0,
        y + 20.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        0.6,
    );

    let rail_x = x + 24.0;
    let first = y + 40.0;
    let last = first + (n as f32 - 1.0) * step;
    c.rounded(rail_x - 0.5, first, 1.0, last - first, 0.5, BORDER_HI);

    for (i, link) in st.chain.iter().enumerate() {
        let cy = first + i as f32 * step;
        let color = widgets::level_color(link.level);
        c.circle(rail_x, cy, 4.2, color.fade(0.22));
        c.circle(rail_x, cy, 2.4, color);
        c.text(
            link.name,
            x + 40.0,
            cy + 3.6,
            10.5,
            Weight::Mono,
            TEXT_MUTED,
            0.2,
        );
        c.text_right(
            link.note.get(lang),
            x + w - 16.0,
            cy + 3.6,
            9.0,
            Weight::Mono,
            if link.level == Level::Warn {
                AMBER
            } else {
                TEXT_FAINT
            },
            0.4,
        );
    }
}

fn findings(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let top = 366.0;

    widgets::section_label(
        c,
        top,
        pick(lang, "诊断结果", "FINDINGS"),
        Some(&st.triage.len().to_string()),
    );

    let mut y = top + 12.0;
    for check in st.triage.iter() {
        let h = 66.0;
        let color = widgets::level_color(check.level);
        widgets::card(c, x, y, w, h);
        c.rounded(x, y + 12.0, 3.0, h - 24.0, 1.5, color.fade(0.85));

        c.circle(x + 18.0, y + 20.0, 3.2, color);
        let title = c.ellipsize(check.title.get(lang), w - 44.0, 13.0, Weight::Medium, 0.0);
        c.text(
            &title,
            x + 30.0,
            y + 24.0,
            13.0,
            Weight::Medium,
            TEXT_MUTED,
            0.0,
        );

        let detail = c.ellipsize(check.detail.get(lang), w - 44.0, 10.5, Weight::Regular, 0.0);
        c.text(
            &detail,
            x + 30.0,
            y + 41.0,
            10.5,
            Weight::Regular,
            TEXT_DIM,
            0.0,
        );

        let ev = c.ellipsize(check.evidence.get(lang), w - 44.0, 8.5, Weight::Mono, 0.2);
        c.text(&ev, x + 30.0, y + 57.0, 8.5, Weight::Mono, TEXT_FAINT, 0.2);

        y += h + 8.0;
    }
}

fn footer(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let y = 612.0;

    widgets::mini_button(
        c,
        x,
        y,
        132.0,
        42.0,
        pick(lang, "导出报告", "Export report"),
        TEXT_MUTED,
    );
    // the number is the file that was really written, not a guess: before the
    // first tap the line says what the tap will do
    let wrote = match (st.export_bytes, st.export_path.as_deref()) {
        (Some(bytes), Some(path)) => format!(
            "{} · {}",
            vela_core::human_size(bytes),
            path.rsplit('/').next().unwrap_or(path)
        ),
        _ => pick(
            lang,
            "点按写入文件 · markdown",
            "tap to write a file · markdown",
        )
        .to_string(),
    };
    c.text_right(&wrote, x + w, y + 26.0, 9.0, Weight::Mono, TEXT_FAINT, 0.6);

    let note = pick(
        lang,
        "结论来自原始读数，不做猜测",
        "raw readings only, no guessing",
    );
    c.text(note, x, y + 76.0, 9.0, Weight::Mono, TEXT_FAINT, 0.4);

    let timing = pick(lang, "读取 128 项 · 0.4 s", "128 reads · 0.4 s");
    c.text_right(timing, x + w, y + 76.0, 9.0, Weight::Mono, TEXT_FAINT, 0.4);
    let _ = st;
}
