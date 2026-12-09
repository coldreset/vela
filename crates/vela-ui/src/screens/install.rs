//! Install: pick a source, pick a package, check the target, start the write.

use vela_core::tokens::*;
use vela_core::{human_size, pick, Icon, Lang, SigState, State};

use crate::action::{self, Act, Hit};
use crate::canvas::Canvas;
use crate::widgets;
use crate::{icons, Weight};

const ROW_H: f32 = 64.0;
const SEG_Y: f32 = 110.0;
const SEG_H: f32 = 34.0;
const HINT_Y: f32 = 160.0;
const LABEL_Y: f32 = 182.0;
const LIST_Y: f32 = 194.0;
const DOWNLOAD_Y: f32 = 146.0;
const DOWNLOAD_W: f32 = 96.0;
const DOWNLOAD_H: f32 = 24.0;

/// Short labels for the segmented source control (the long names are on the
/// source itself and shown in the hint line underneath).
fn seg_label(id: &str, lang: Lang) -> &'static str {
    match (id, lang) {
        ("official", Lang::Zh) => "官方",
        ("official", Lang::En) => "OTA",
        ("gsi", Lang::Zh) => "GSI",
        ("gsi", Lang::En) => "GSI",
        ("rom", Lang::Zh) => "ROM",
        ("rom", Lang::En) => "ROM",
        ("img", Lang::Zh) => "镜像",
        ("img", Lang::En) => "IMG",
        ("rootfs", Lang::Zh) => "多系统",
        ("rootfs", Lang::En) => "Rootfs",
        ("recipe", Lang::Zh) => "配方",
        ("recipe", Lang::En) => "Recipe",
        ("local", Lang::Zh) => "本地",
        ("local", Lang::En) => "LOCAL",
        _ => "—",
    }
}

pub fn hits(st: &State, lang: Lang) -> Vec<Hit> {
    let _ = lang;
    let x = MARGIN;
    let w = SCREEN_W - MARGIN * 2.0;
    let mut v = Vec::new();

    let cell = w / st.sources.len().max(1) as f32;
    for i in 0..st.sources.len() {
        v.push(Hit::new(
            x + cell * i as f32,
            SEG_Y,
            cell,
            SEG_H,
            17.0,
            Act::SetSource(i),
        ));
    }

    // the download queue lives on its own page; this is the way in
    v.push(Hit::new(
        x + w - DOWNLOAD_W,
        DOWNLOAD_Y,
        DOWNLOAD_W,
        DOWNLOAD_H,
        RADIUS_SM,
        Act::Go("transfer"),
    ));

    if st.source().map(|s| s.id) == Some("recipe") {
        for i in 0..st.recipes.len() {
            let ry = LIST_Y + ROW_H * i as f32;
            v.push(Hit::new(x, ry, w, ROW_H, RADIUS_INNER, Act::SetRecipe(i)));
        }
        let by = LIST_Y + ROW_H * st.recipes.len() as f32 + 14.0;
        v.push(Hit::new(x, by, w, 50.0, 25.0, Act::StartInstall));
        return action::with_nav(v);
    }

    if st.packages().is_empty() {
        return action::with_nav(v);
    }

    let list_h = ROW_H * st.packages().len() as f32;
    for i in 0..st.packages().len() {
        let ry = LIST_Y + ROW_H * i as f32;
        v.push(Hit::new(x, ry, w, ROW_H, RADIUS_INNER, Act::SetPackage(i)));
    }

    let ty = LIST_Y + list_h + 14.0;
    v.push(Hit::new(x, ty, w, 48.0, 14.0, Act::Go("boot")));

    let oy = ty + 48.0 + 26.0;
    let card_y = oy + 10.0;
    v.push(Hit::new(x, card_y, w, 56.0, RADIUS, Act::ToggleVerify));
    v.push(Hit::new(
        x,
        card_y + 56.0,
        w,
        56.0,
        RADIUS,
        Act::ToggleReboot,
    ));

    let note_y = card_y + 112.0 + 24.0;
    v.push(Hit::new(x, note_y + 14.0, w, 50.0, 25.0, Act::StartInstall));

    action::with_nav(v)
}

pub fn draw(c: &mut Canvas, st: &State, lang: Lang) {
    widgets::status_bar(c, st, lang);
    widgets::header(
        c,
        "INSTALL · SOURCE",
        pick(lang, "安装系统", "Install system"),
    );

    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let pkgs = st.packages();

    // ---- source segmented control ---------------------------------------
    widgets::rounded_card(c, x, SEG_Y, w, SEG_H, 17.0, SURFACE);
    let cell = w / st.sources.len().max(1) as f32;
    for (i, s) in st.sources.iter().enumerate() {
        let on = i == st.source;
        let cx = x + cell * i as f32;
        if on {
            c.rounded(
                cx + 2.0,
                SEG_Y + 2.0,
                cell - 4.0,
                SEG_H - 4.0,
                15.0,
                MINT.fade(0.16),
            );
            c.rounded_stroke(
                cx + 2.0,
                SEG_Y + 2.0,
                cell - 4.0,
                SEG_H - 4.0,
                15.0,
                1.0,
                MINT.fade(0.40),
            );
        }
        c.text_center(
            seg_label(s.id, lang),
            cx + cell * 0.5,
            SEG_Y + SEG_H * 0.5 + 3.6,
            9.5,
            Weight::Mono,
            if on { MINT } else { TEXT_DIM },
            1.0,
        );
    }

    widgets::mini_button(
        c,
        x + w - DOWNLOAD_W,
        DOWNLOAD_Y,
        DOWNLOAD_W,
        DOWNLOAD_H,
        pick(lang, "下载包", "Download"),
        CYAN,
    );

    // what this source means
    if let Some(s) = st.source() {
        c.text(
            s.hint.get(lang),
            x,
            HINT_Y,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.3,
        );
    }

    if st.source().map(|s| s.id) == Some("recipe") {
        recipe_list(c, st, lang, x, w);
        widgets::nav(c, lang, 1);
        return;
    }

    if pkgs.is_empty() {
        widgets::card(c, x, LIST_Y, w, 140.0);
        icons::draw(c, Icon::Files, x + 18.0, LIST_Y + 20.0, 18.0, TEXT_FAINT);
        c.text(
            pick(lang, "没有可安装的包", "no packages to install"),
            x + 46.0,
            LIST_Y + 34.0,
            13.0,
            Weight::Medium,
            TEXT,
            0.0,
        );
        c.text(
            pick(
                lang,
                "把包放到 /data/vela/in 后重新打开 Vela（当前只读扫描）",
                "put packages in /data/vela/in and reopen Vela (read-only scan)",
            ),
            x + 18.0,
            LIST_Y + 62.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.3,
        );
        widgets::nav(c, lang, 1);
        return;
    }

    // ---- packages -------------------------------------------------------
    let total_bytes: u64 = pkgs.iter().map(|p| p.size).sum();
    let hint = format!("{} · {}", pkgs.len(), human_size(total_bytes));
    widgets::section_label(c, LABEL_Y, pick(lang, "安装包", "PACKAGES"), Some(&hint));

    let list_h = ROW_H * pkgs.len() as f32;
    widgets::card(c, x, LIST_Y, w, list_h);

    for (i, p) in pkgs.iter().enumerate() {
        let ry = LIST_Y + ROW_H * i as f32;
        let selected = i == st.selected_pkg;
        if selected {
            c.rounded(
                x + 5.0,
                ry + 5.0,
                w - 10.0,
                ROW_H - 10.0,
                RADIUS_INNER,
                SURFACE_HI,
            );
            c.rounded_stroke(
                x + 5.0,
                ry + 5.0,
                w - 10.0,
                ROW_H - 10.0,
                RADIUS_INNER,
                1.0,
                MINT.fade(0.35),
            );
        }
        let icon = match p.kind {
            "ZIP" => Icon::Layers,
            "ROOTFS" => Icon::Storage,
            "PAYLOAD" => Icon::Download,
            _ => Icon::Chip,
        };
        let tint = if selected { MINT } else { widgets::accent(i) };
        widgets::icon_tile(c, x + 18.0, ry + 15.0, 34.0, 12.0, tint, icon, 18.0);

        let name_w = w - 62.0 - 44.0;
        let name = c.ellipsize(&p.name, name_w, 11.5, Weight::Mono, 0.1);
        c.text(&name, x + 62.0, ry + 29.0, 11.5, Weight::Mono, TEXT, 0.1);

        // provenance: a file that came in through the transfer page says so,
        // because "where did this come from" is part of the answer
        let from_fetch =
            i == 0 && st.fetched.is_some() && st.source().map(|s| s.id) == Some("official");
        let note_text = if from_fetch {
            format!(
                "{} · {}",
                pick(lang, "下载已校验", "verified download"),
                p.note.get(lang)
            )
        } else {
            p.note.get(lang).to_string()
        };
        let note = c.ellipsize(&note_text, name_w - 16.0, 9.5, Weight::Mono, 0.2);
        let note_color = if from_fetch {
            MINT
        } else if p.verified {
            TEXT_DIM
        } else {
            AMBER
        };
        c.text(
            &note,
            x + 62.0,
            ry + 47.0,
            9.5,
            Weight::Mono,
            note_color,
            0.2,
        );
        if p.verified {
            let nw = c.text_width(&note, 9.5, Weight::Mono, 0.2);
            icons::draw(c, Icon::Check, x + 62.0 + nw + 7.0, ry + 38.0, 11.0, MINT);
        }

        // radio
        let cx = x + w - 26.0;
        let cy = ry + ROW_H * 0.5;
        c.circle_stroke(
            cx,
            cy,
            8.5,
            1.2,
            if selected { MINT.fade(0.7) } else { BORDER_HI },
        );
        if selected {
            c.circle(cx, cy, 4.5, MINT);
        }

        if i + 1 < pkgs.len() {
            widgets::divider(c, x + 18.0, ry + ROW_H, w - 36.0);
        }
    }

    // ---- target ---------------------------------------------------------
    let ty = LIST_Y + list_h + 14.0;
    widgets::rounded_card(c, x, ty, w, 48.0, 14.0, SURFACE);
    let rootfs = st.source().map(|s| s.id) == Some("rootfs");
    let slot = if st.slot == 0 { "A" } else { "B" };
    if rootfs {
        icons::draw(c, Icon::Storage, x + 15.0, ty + 16.0, 15.0, CYAN);
        c.text(
            pick(lang, "写入目标", "TARGET"),
            x + 40.0,
            ty + 21.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            1.0,
        );
        c.text(
            &format!("/data/vela/rootfs · {} GB", st.rootfs_gb),
            x + 40.0,
            ty + 39.0,
            10.5,
            Weight::Mono,
            TEXT_MUTED,
            0.2,
        );
        c.text_right(
            "SAFE",
            x + w - 16.0,
            ty + 29.0,
            9.0,
            Weight::Mono,
            MINT,
            1.0,
        );
    } else {
        icons::draw(c, Icon::Layers, x + 15.0, ty + 16.0, 15.0, CYAN);
        c.text(
            pick(lang, "目标槽位", "TARGET SLOT"),
            x + 40.0,
            ty + 21.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            1.0,
        );
        c.text(
            &format!(
                "SLOT {} · boot_{} / super_{}",
                slot,
                slot.to_lowercase(),
                slot.to_lowercase()
            ),
            x + 40.0,
            ty + 39.0,
            10.5,
            Weight::Mono,
            TEXT_MUTED,
            0.2,
        );
        c.text_right(
            "AVB OFF",
            x + w - 16.0,
            ty + 29.0,
            9.0,
            Weight::Mono,
            AMBER,
            1.0,
        );
    }

    // ---- options --------------------------------------------------------
    let oy = ty + 48.0 + 26.0;
    widgets::section_label(c, oy, pick(lang, "选项", "OPTIONS"), Some("ADVANCED"));
    let card_y = oy + 10.0;
    widgets::card(c, x, card_y, w, 112.0);
    let options: [(Icon, &str, bool); 2] = [
        (
            Icon::Shield,
            pick(lang, "安装后校验 SHA-256", "Verify SHA-256 after write"),
            st.install_verify,
        ),
        (
            Icon::Power,
            pick(lang, "完成后自动重启", "Reboot when finished"),
            st.install_reboot,
        ),
    ];
    for (i, (icon, title, on)) in options.iter().enumerate() {
        let ry = card_y + 56.0 * i as f32;
        let cy = ry + 28.0;
        icons::draw(c, *icon, x + 17.0, cy - 8.0, 16.0, TEXT_DIM);
        c.text(
            title,
            x + 45.0,
            cy + 4.6,
            13.0,
            Weight::Medium,
            TEXT_MUTED,
            0.0,
        );
        widgets::toggle(c, x + w - 16.0 - 38.0, cy, *on);
        if i == 0 {
            widgets::divider(c, x + 18.0, ry + 56.0, w - 36.0);
        }
    }

    // ---- action ---------------------------------------------------------
    let note_y = card_y + 112.0 + 24.0;
    let is_recipe = st.source().map(|s| s.id) == Some("recipe");
    let note = if st.plan_apply_allowed {
        let target = st.plan_apply_target.as_deref().unwrap_or("target");
        if lang == vela_core::Lang::Zh {
            format!("可写入 {target} · 非活动槽物理分区 · 二次确认")
        } else {
            format!("can write {target} · inactive physical partition · two taps")
        }
    } else if !st.plan_apply_refusal.is_empty() {
        pick(lang, &st.plan_apply_refusal, &st.plan_apply_refusal).to_string()
    } else if st.plan_super_locked {
        pick(
            lang,
            &format!("super 写入未开放 · {} 个步骤只读预演", st.plan.len()),
            &format!(
                "super writes disabled · {} preview-only steps",
                st.plan.len()
            ),
        )
        .to_string()
    } else if st.plan_preview_only {
        pick(
            lang,
            &format!("{} 个步骤 · 只读预演，不会写盘", st.plan.len()),
            &format!("{} steps · preview only, nothing is written", st.plan.len()),
        )
        .to_string()
    } else if is_recipe {
        pick(
            lang,
            &format!("配方 {} 步 · 下一步是审阅计划，不写盘", st.recipe_steps()),
            &format!(
                "{} recipe steps · next you review the plan, nothing is written",
                st.recipe_steps()
            ),
        )
        .to_string()
    } else {
        pick(
            lang,
            "将写入 3 个分区 · 预计 1 分 40 秒",
            "3 partitions · about 1m 40s",
        )
        .to_string()
    };
    c.text(&note, x, note_y, 9.5, Weight::Mono, TEXT_FAINT, 0.4);
    let picked = pkgs.get(st.selected_pkg).map(|p| p.size).unwrap_or(0);
    c.text_right(
        &human_size(picked),
        x + w,
        note_y,
        9.5,
        Weight::Mono,
        TEXT_DIM,
        0.4,
    );

    let by = note_y + 14.0;
    let label = if st.plan_apply_allowed {
        pick(lang, "查看并写入计划", "Review & write")
    } else if st.plan_super_locked {
        pick(lang, "查看只读计划", "Review preview")
    } else if st.plan_preview_only {
        pick(lang, "查看写入计划", "Review plan")
    } else {
        pick(lang, "开始安装", "Start install")
    };
    widgets::button_solid(c, x, by, w, 50.0, label, Icon::Chevron, MINT);

    widgets::nav(c, lang, 1);
}

/// Recipes in the folder, each with what its signature proved.
fn recipe_list(c: &mut Canvas, st: &State, lang: Lang, x: f32, w: f32) {
    widgets::section_label(
        c,
        LABEL_Y,
        pick(lang, "配方", "RECIPES"),
        Some(&format!("{:02}", st.recipes.len())),
    );

    if st.recipes.is_empty() {
        widgets::card(c, x, LIST_Y, w, 140.0);
        icons::draw(c, Icon::Files, x + 18.0, LIST_Y + 20.0, 18.0, TEXT_FAINT);
        c.text(
            pick(lang, "没有配方", "no recipes"),
            x + 46.0,
            LIST_Y + 34.0,
            13.0,
            Weight::Medium,
            TEXT,
            0.0,
        );
        c.text(
            pick(
                lang,
                "把 .toml 放进 /data/vela/recipes；带 .sig 的才会校验",
                "put .toml files in /data/vela/recipes; a .sig is what gets checked",
            ),
            x + 18.0,
            LIST_Y + 62.0,
            9.0,
            Weight::Mono,
            TEXT_FAINT,
            0.3,
        );
        return;
    }

    let list_h = ROW_H * st.recipes.len() as f32;
    widgets::card(c, x, LIST_Y, w, list_h);
    for (i, r) in st.recipes.iter().enumerate() {
        let ry = LIST_Y + ROW_H * i as f32;
        let selected = i == st.recipe;
        if selected {
            c.rounded(
                x + 5.0,
                ry + 5.0,
                w - 10.0,
                ROW_H - 10.0,
                RADIUS_INNER,
                SURFACE_HI,
            );
            c.rounded_stroke(
                x + 5.0,
                ry + 5.0,
                w - 10.0,
                ROW_H - 10.0,
                RADIUS_INNER,
                1.0,
                MINT.fade(0.35),
            );
        }
        let (tag, color) = match r.sig {
            SigState::Verified => (pick(lang, "已校验", "verified"), MINT),
            SigState::Bad => (pick(lang, "签名不符", "bad signature"), RED),
            SigState::Unsigned => (pick(lang, "未签名", "unsigned"), AMBER),
        };
        let tint = if selected { MINT } else { widgets::accent(i) };
        widgets::icon_tile(c, x + 18.0, ry + 15.0, 34.0, 12.0, tint, Icon::Layers, 18.0);

        let name_w = w - 62.0 - 44.0;
        let name = c.ellipsize(r.name.get(lang), name_w, 11.5, Weight::Mono, 0.1);
        c.text(&name, x + 62.0, ry + 29.0, 11.5, Weight::Mono, TEXT, 0.1);

        let meta = format!("{} · {} {}", r.file, r.steps, pick(lang, "步", "steps"));
        let meta = c.ellipsize(&meta, name_w - 16.0, 9.5, Weight::Mono, 0.2);
        c.text(&meta, x + 62.0, ry + 47.0, 9.5, Weight::Mono, TEXT_DIM, 0.2);

        c.text_right(tag, x + w - 44.0, ry + 36.0, 9.0, Weight::Mono, color, 0.4);

        let cx = x + w - 26.0;
        let cy = ry + ROW_H * 0.5;
        c.circle_stroke(
            cx,
            cy,
            8.5,
            1.2,
            if selected { MINT.fade(0.7) } else { BORDER_HI },
        );
        if selected {
            c.circle(cx, cy, 4.5, MINT);
        }
        if i + 1 < st.recipes.len() {
            widgets::divider(c, x + 18.0, ry + ROW_H, w - 36.0);
        }
    }

    let by = LIST_Y + list_h + 14.0;
    let label = if st.recipes.get(st.recipe).map(|r| r.sig) == Some(SigState::Verified) {
        pick(
            lang,
            "查看配方计划（可执行）",
            "Review recipe plan (can run)",
        )
    } else {
        pick(
            lang,
            "查看配方计划（只读）",
            "Review recipe plan (read only)",
        )
    };
    widgets::button_solid(c, x, by, w, 50.0, label, Icon::Chevron, MINT);
}
