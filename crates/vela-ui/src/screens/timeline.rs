//! Change ledger: every write the device has seen, plus the checkpoints it can
//! be rolled back to.

use vela_core::tokens::*;
use vela_core::{human_size, pick, Icon, Lang, State, ROLLBACK_PAGE};

use crate::action::{Act, Hit};
use crate::canvas::Canvas;
use crate::widgets;
use crate::{icons, Weight};

/// Top of the rollback list, below the pool card.
const POOL_H: f32 = 76.0;
const POOL_Y: f32 = 112.0;
const POOL_LIST_Y: f32 = POOL_Y + POOL_H + 30.0;
const POOL_ROW: f32 = 34.0;

fn pool_rows(st: &State) -> usize {
    st.rollback_entries
        .len()
        .saturating_sub(st.rollback_page * ROLLBACK_PAGE)
        .min(ROLLBACK_PAGE)
}

fn pool_pages(st: &State) -> usize {
    st.rollback_entries.len().div_ceil(ROLLBACK_PAGE).max(1)
}

/// Where the change ledger starts: under the pool card, its rows and status.
fn ledger_top(st: &State) -> f32 {
    let list_h = if st.rollback_entries.is_empty() {
        76.0
    } else {
        POOL_ROW * pool_rows(st) as f32
    };
    let mut y = POOL_LIST_Y + list_h + 10.0;
    let status_lines = if st.rollback_error.is_some() || st.rollback_running {
        1
    } else {
        st.rollback_lines.len().min(3)
    };
    y += 13.0 * status_lines as f32;
    if pool_pages(st) > 1 {
        y += 32.0;
    }
    y + 20.0
}

pub fn hits(st: &State, _lang: Lang) -> Vec<Hit> {
    let x = MARGIN;
    let w = 328.0;
    let mut v = Vec::new();
    let base = st.rollback_page * ROLLBACK_PAGE;
    for i in 0..pool_rows(st) {
        v.push(Hit::new(
            x + 8.0,
            POOL_LIST_Y + POOL_ROW * i as f32,
            w - 16.0,
            POOL_ROW,
            RADIUS_SM,
            Act::Rollback(base + i),
        ));
    }
    if pool_pages(st) > 1 {
        v.push(Hit::new(
            x,
            POOL_LIST_Y + POOL_ROW * ROLLBACK_PAGE as f32 + 8.0,
            64.0,
            24.0,
            RADIUS_SM,
            Act::RollbackPage(-1),
        ));
        v.push(Hit::new(
            x + w - 64.0,
            POOL_LIST_Y + POOL_ROW * ROLLBACK_PAGE as f32 + 8.0,
            64.0,
            24.0,
            RADIUS_SM,
            Act::RollbackPage(1),
        ));
    }
    crate::action::with_nav(v)
}

pub fn draw(c: &mut Canvas, st: &State, lang: Lang) {
    widgets::status_bar(c, st, lang);
    widgets::header(
        c,
        "LEDGER · CHANGES",
        pick(lang, "变更记录", "Change ledger"),
    );

    pool(c, st, lang);
    pool_list(c, st, lang);
    ledger(c, st, lang);

    widgets::nav(c, lang, usize::MAX);
}

fn pool(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;

    widgets::card(c, x, POOL_Y, w, POOL_H);
    c.text(
        pick(lang, "回滚池", "ROLLBACK POOL"),
        x + 16.0,
        POOL_Y + 22.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        1.4,
    );
    let bytes: u64 = st.rollback_entries.iter().map(|e| e.len).sum();
    let (tag, tag_color) = if st.rollback_entries.is_empty() {
        (pick(lang, "空", "empty"), TEXT_FAINT)
    } else {
        (pick(lang, "可回滚", "restorable"), MINT)
    };
    c.text_right(
        tag,
        x + w - 16.0,
        POOL_Y + 22.0,
        10.0,
        Weight::Mono,
        tag_color,
        0.3,
    );

    let verified = st
        .rollback_entries
        .iter()
        .filter(|e| !e.sha256.is_empty())
        .count();
    let fill = if st.rollback_entries.is_empty() {
        0.0
    } else {
        verified as f32 / st.rollback_entries.len() as f32
    };
    widgets::progress(
        c,
        x + 16.0,
        POOL_Y + 32.0,
        w - 32.0,
        5.0,
        fill,
        if st.rollback_entries.is_empty() {
            TEXT_FAINT
        } else {
            MINT
        },
    );

    let zh = format!(
        "{} 份 · {} · {} 份带校验",
        st.rollback_entries.len(),
        human_size(bytes),
        verified
    );
    let en = format!(
        "{} entries · {} · {} with a checksum",
        st.rollback_entries.len(),
        human_size(bytes),
        verified
    );
    c.text(
        pick(lang, &zh, &en),
        x + 16.0,
        POOL_Y + 60.0,
        9.0,
        Weight::Mono,
        TEXT_DIM,
        0.3,
    );
}

/// The pool itself: one row per region, tapping arms a rollback.
fn pool_list(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;

    widgets::section_label(
        c,
        POOL_LIST_Y - 16.0,
        pick(lang, "可回滚的块", "RESTORABLE"),
        Some(&st.rollback_entries.len().to_string()),
    );

    if st.rollback_entries.is_empty() {
        widgets::card(c, x, POOL_LIST_Y, w, 76.0);
        icons::draw(
            c,
            Icon::Clock,
            x + 18.0,
            POOL_LIST_Y + 20.0,
            16.0,
            TEXT_FAINT,
        );
        c.text(
            pick(lang, "回滚池是空的", "the pool is empty"),
            x + 46.0,
            POOL_LIST_Y + 32.0,
            12.5,
            Weight::Medium,
            TEXT,
            0.0,
        );
        c.text(
            pick(
                lang,
                "每次写入前，原块会先落到 /data/vela/backup",
                "before every write the original blocks land in /data/vela/backup",
            ),
            x + 18.0,
            POOL_LIST_Y + 56.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.3,
        );
        return;
    }

    let rows = pool_rows(st);
    let h = POOL_ROW * rows as f32;
    widgets::card(c, x, POOL_LIST_Y, w, h);
    let base = st.rollback_page * ROLLBACK_PAGE;
    for (i, entry) in st.rollback_entries[base..base + rows].iter().enumerate() {
        let ry = POOL_LIST_Y + POOL_ROW * i as f32;
        let mid = ry + POOL_ROW * 0.5;
        if i == st.rollback_selected.saturating_sub(base) {
            c.rounded(
                x + 8.0,
                ry + 2.0,
                w - 16.0,
                POOL_ROW - 4.0,
                RADIUS_SM,
                SURFACE_HI,
            );
        }
        if i > 0 {
            widgets::divider(c, x + 16.0, ry, w - 32.0);
        }
        let name = c.ellipsize(&entry.name, w - 190.0, 10.0, Weight::Mono, 0.0);
        c.text(&name, x + 18.0, mid + 3.4, 10.0, Weight::Mono, TEXT, 0.0);
        let where_ = if entry.image {
            pick(lang, "整分区", "whole").to_string()
        } else {
            format!("{}..{}", entry.offset, entry.offset + entry.len)
        };
        c.text_right(
            &where_,
            x + w - 92.0,
            mid + 3.2,
            8.5,
            Weight::Mono,
            TEXT_DIM,
            0.2,
        );
        c.text_right(
            &human_size(entry.len),
            x + w - 52.0,
            mid + 3.2,
            8.5,
            Weight::Mono,
            TEXT_DIM,
            0.2,
        );
        let (tag, color) = if st.rollback_confirm && st.rollback_selected == base + i {
            (pick(lang, "再点一次", "tap again"), AMBER)
        } else if entry.sha256.is_empty() {
            (pick(lang, "无校验", "no hash"), TEXT_FAINT)
        } else {
            (pick(lang, "可回滚", "undo"), MINT)
        };
        c.text_right(tag, x + w - 16.0, mid + 3.2, 8.5, Weight::Mono, color, 0.3);
    }

    let y = POOL_LIST_Y + h + 10.0;
    if let Some(error) = st.rollback_error.as_deref() {
        let line = c.ellipsize(error, w - 32.0, 9.0, Weight::Mono, 0.0);
        c.text(&line, x + 16.0, y + 9.0, 9.0, Weight::Mono, AMBER, 0.0);
    } else if st.rollback_running {
        c.text(
            pick(lang, "正在写回…", "writing back…"),
            x + 16.0,
            y + 9.0,
            9.0,
            Weight::Mono,
            AMBER,
            0.0,
        );
    } else {
        let mut line_y = y;
        for line in st.rollback_lines.iter().rev().take(3).rev() {
            let shown = c.ellipsize(line, w - 32.0, 8.5, Weight::Mono, 0.0);
            c.text(
                &shown,
                x + 16.0,
                line_y + 9.0,
                8.5,
                Weight::Mono,
                TEXT_MUTED,
                0.0,
            );
            line_y += 13.0;
        }
    }
    if pool_pages(st) > 1 {
        let py = POOL_LIST_Y + POOL_ROW * ROLLBACK_PAGE as f32 + 8.0;
        widgets::mini_button(
            c,
            x,
            py,
            64.0,
            24.0,
            pick(lang, "‹ 上页", "‹ prev"),
            TEXT_MUTED,
        );
        widgets::mini_button(
            c,
            x + w - 64.0,
            py,
            64.0,
            24.0,
            pick(lang, "下页 ›", "next ›"),
            TEXT_MUTED,
        );
        let page = format!("{} / {}", st.rollback_page + 1, pool_pages(st));
        c.text_center(
            &page,
            x + w * 0.5,
            py + 16.0,
            9.5,
            Weight::Mono,
            TEXT_DIM,
            0.2,
        );
    }
}

fn ledger(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let top = ledger_top(st);

    widgets::section_label(
        c,
        top,
        pick(lang, "改动", "CHANGES"),
        Some(&st.changes.len().to_string()),
    );

    if st.changes.is_empty() {
        let card_y = top + 14.0;
        widgets::card(c, x, card_y, w, 96.0);
        icons::draw(c, Icon::Clock, x + 18.0, card_y + 22.0, 18.0, TEXT_FAINT);
        c.text(
            pick(
                lang,
                "这台设备还没有被 Vela 改过",
                "Vela has not changed this device yet",
            ),
            x + 46.0,
            card_y + 34.0,
            13.0,
            Weight::Medium,
            TEXT,
            0.0,
        );
        c.text(
            pick(
                lang,
                "每次写入、恢复、回滚和修复都会记一行到 /data/vela/ledger.log",
                "every write, restore, rollback and repair is logged in /data/vela/ledger.log",
            ),
            x + 18.0,
            card_y + 62.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.3,
        );
        return;
    }

    let row_h = 60.0;
    let first = top + 14.0;
    // only what fits above the nav bar; the whole log stays readable in the
    // file browser at /data/vela/ledger.log
    let fit = (((SCREEN_H - 80.0 - 24.0 - first) / row_h).floor() as usize).max(1);
    let shown = st.changes.len().min(fit);
    let last = first + (shown as f32 - 1.0) * row_h;
    let rail = x + 15.0;

    c.rounded(rail - 0.5, first, 1.0, last - first, 0.5, BORDER_HI);

    for (i, ch) in st.changes.iter().take(shown).enumerate() {
        let y = first + i as f32 * row_h;
        let color = if ch.reversible { MINT } else { TEXT_FAINT };

        c.circle(rail, y + 10.0, 4.4, BG);
        c.circle(rail, y + 10.0, 3.4, color.fade(0.9));
        if i == 0 {
            c.circle(rail, y + 10.0, 6.6, MINT.fade(0.14));
        }

        c.text(
            &ch.time,
            x + 28.0,
            y + 14.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.5,
        );
        let src = format!(
            "{} {}",
            if ch.reversible { "✓" } else { "×" },
            ch.source.get(lang)
        );
        c.text_right(
            &src,
            x + w,
            y + 14.0,
            8.5,
            Weight::Mono,
            color.fade(0.85),
            0.5,
        );

        let action = c.ellipsize(ch.action.get(lang), w - 28.0, 12.5, Weight::Medium, 0.0);
        c.text(
            &action,
            x + 28.0,
            y + 33.0,
            12.5,
            Weight::Medium,
            TEXT_MUTED,
            0.0,
        );

        let meta = format!("{} · {}", ch.target, ch.size);
        c.text(&meta, x + 28.0, y + 49.0, 9.5, Weight::Mono, TEXT_DIM, 0.2);
        let hw = c.text_width(&ch.hash, 8.5, Weight::Mono, 0.2);
        c.text(
            &ch.hash,
            x + w - hw,
            y + 49.0,
            8.5,
            Weight::Mono,
            TEXT_FAINT,
            0.2,
        );
    }

    if st.changes.len() > shown {
        let zh = format!(
            "只显示最近 {shown} 条 · 共 {} 条 · 全文在 /data/vela/ledger.log",
            st.changes.len()
        );
        let en = format!(
            "showing the latest {shown} of {} · full log in /data/vela/ledger.log",
            st.changes.len()
        );
        let line = c.ellipsize(pick(lang, &zh, &en), w - 32.0, 8.5, Weight::Mono, 0.0);
        c.text(
            &line,
            x + 16.0,
            last + row_h - 6.0,
            8.5,
            Weight::Mono,
            TEXT_FAINT,
            0.0,
        );
    }
}
