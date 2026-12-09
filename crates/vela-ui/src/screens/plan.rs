//! Write plan: what an install *would* do, before it does anything.

use vela_core::tokens::*;
use vela_core::{human_size, mmss, pick, Icon, Lang, Level, PlanRisk, State, Txt};

use crate::action::{Act, Hit};
use crate::canvas::Canvas;
use crate::widgets;
use crate::{icons, Weight};

/// The steps list starts here; everything under it flows from the row count, so
/// a two-step recipe does not leave a hole in the page.
const LIST_Y: f32 = 226.0;
const ROW_H: f32 = 66.0;

fn risk_y(st: &State) -> f32 {
    LIST_Y + st.plan.len() as f32 * ROW_H + 14.0
}

fn facts_y(st: &State) -> f32 {
    risk_y(st) + 60.0 + 12.0
}

fn actions_y(st: &State) -> f32 {
    facts_y(st) + 76.0 + 12.0
}

pub fn hits(st: &State, _lang: Lang) -> Vec<Hit> {
    let x = MARGIN;
    let w = 328.0;
    let h = st.plan.len() as f32 * ROW_H;
    let ry = risk_y(st);
    let fy = facts_y(st);
    let ay = actions_y(st);
    let mut v = vec![
        Hit::new(
            x,
            112.0,
            w,
            84.0,
            RADIUS,
            Act::Note(Txt::new("预演不会动盘", "a dry run touches nothing")),
        ),
        Hit::new(
            x,
            LIST_Y,
            w,
            h,
            RADIUS,
            Act::Note(Txt::new("预演不会写入任何字节", "a dry run writes nothing")),
        ),
        Hit::new(x, ry, w, 60.0, RADIUS_INNER, Act::Go("tools")),
        Hit::new(
            x,
            fy,
            w,
            76.0,
            RADIUS,
            Act::Note(Txt::new(
                "失败自动回滚 · 原块已备份",
                "auto rollback · blocks backed up",
            )),
        ),
        Hit::new(x + 204.0, ay, w - 204.0, 48.0, 24.0, Act::Export),
    ];
    v.push(if st.plan_preview_only && !st.plan_apply_allowed {
        // a dead button still answers: it says why it is dead
        let (zh, en) = if !st.plan_apply_refusal.is_empty() {
            (
                st.plan_apply_refusal.to_string(),
                st.plan_apply_refusal.to_string(),
            )
        } else if st.plan_super_locked {
            (
                "super 写入未开放 · VABC 需快照".to_string(),
                "super writes disabled · VABC needs snapshots".to_string(),
            )
        } else {
            (
                "只读预演 · 本版不写入".to_string(),
                "preview only · this build does not write".to_string(),
            )
        };
        Hit::new(x, ay, 196.0, 48.0, 24.0, Act::Note(Txt::owned(zh, en)))
    } else {
        Hit::new(x, ay, 196.0, 48.0, 24.0, Act::RunPlan)
    });
    crate::action::with_nav(v)
}

pub fn draw(c: &mut Canvas, st: &State, lang: Lang) {
    widgets::status_bar(c, st, lang);
    widgets::header(c, "INSTALL · PLAN", pick(lang, "写入预演", "Write plan"));

    verdict(c, st, lang);
    steps(c, st, lang);
    risk(c, st, lang);
    facts(c, st, lang);
    actions(c, st, lang);

    widgets::nav(c, lang, usize::MAX);
}

fn total(st: &State) -> u64 {
    st.plan.iter().map(|p| p.bytes).sum()
}

fn verdict(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let y = 112.0;
    let h = 84.0;

    widgets::card(c, x, y, w, h);
    c.rounded_vgrad(x, y, w, 56.0, RADIUS, CYAN.fade(0.07), CYAN.fade(0.0));

    widgets::icon_tile(
        c,
        x + 16.0,
        y + 20.0,
        44.0,
        RADIUS_INNER,
        CYAN,
        Icon::Download,
        22.0,
    );

    // a second system is one file in /data, not a set of partitions
    let on_rootfs = st.source().map(|s| s.id) == Some("rootfs");
    let title = format!(
        "{} {} · {}",
        st.plan.len(),
        if on_rootfs {
            pick(lang, "个文件", "file")
        } else {
            pick(lang, "个分区", "partitions")
        },
        human_size(total(st))
    );
    c.text(&title, x + 74.0, y + 38.0, 16.0, Weight::Medium, TEXT, 0.0);
    c.text(
        pick(
            lang,
            "未写入任何字节 · 先看后做",
            "nothing written yet · preview only",
        ),
        x + 74.0,
        y + 58.0,
        10.5,
        Weight::Mono,
        TEXT_DIM,
        0.2,
    );

    let tag = pick(lang, "预演", "DRY RUN");
    let tw = c.text_width(tag, 8.5, Weight::Mono, 1.2);
    c.text_right(tag, x + w - 16.0, y + 28.0, 8.5, Weight::Mono, CYAN, 1.2);
    c.circle(x + w - 16.0 - tw - 8.0, y + 24.5, 2.2, CYAN);
}

fn steps(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let top = 216.0;

    widgets::section_label(
        c,
        top,
        pick(lang, "写入内容", "PLANNED WRITES"),
        Some(pick(lang, "按顺序", "in order")),
    );

    let card_y = top + 10.0;
    let row_h = ROW_H;
    let h = st.plan.len() as f32 * row_h;
    widgets::card(c, x, card_y, w, h);
    c.rounded_vgrad(
        x,
        card_y,
        w,
        h,
        RADIUS,
        SURFACE_HI.fade(0.35),
        SURFACE_HI.fade(0.0),
    );

    for (i, step) in st.plan.iter().enumerate() {
        let ry = card_y + i as f32 * row_h;
        let color = widgets::level_color(step.level);
        if i > 0 {
            widgets::divider(c, x + 16.0, ry, w - 32.0);
        }

        c.rounded(x, ry + 14.0, 3.0, row_h - 28.0, 1.5, color.fade(0.85));

        c.text(
            &step.part,
            x + 16.0,
            ry + 26.0,
            11.5,
            Weight::Mono,
            TEXT,
            0.3,
        );
        c.text(
            step.action.get(lang),
            x + 16.0,
            ry + 46.0,
            10.0,
            Weight::Regular,
            TEXT_DIM,
            0.0,
        );

        // a step that writes nothing (erase, slot switch) has no size to show
        let size = if step.bytes == 0 {
            "—".to_string()
        } else {
            human_size(step.bytes)
        };
        c.text_right(
            &size,
            x + w - 16.0,
            ry + 26.0,
            11.0,
            Weight::Mono,
            TEXT_MUTED,
            0.3,
        );
        let note = step.note.get(lang);
        let nw = c.text_width(note, 8.5, Weight::Mono, 0.3);
        c.text(
            note,
            x + w - 16.0 - nw,
            ry + 46.0,
            8.5,
            Weight::Mono,
            if step.level == Level::Warn {
                AMBER.fade(0.9)
            } else {
                TEXT_FAINT
            },
            0.3,
        );
    }
}

fn risk(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let y = risk_y(st);
    let h = 60.0;
    // the pool the plan draws from: super for package writes, /data for a
    // second system, which is just a file
    let pool = if st.source().map(|s| s.id) == Some("rootfs") {
        "/data"
    } else {
        "super"
    };

    let (color, mark, head, body) = match st.plan_risk {
        PlanRisk::Ok { free } => (
            MINT,
            "✓",
            pick(lang, "空间足够", "enough room").to_string(),
            if free == 0 && pool == "super" {
                pick(
                    lang,
                    "目标分区可直接覆盖，不占 super 空间",
                    "physical partitions only; super is not used",
                )
                .to_string()
            } else {
                format!(
                    "{} {} {}",
                    pool,
                    pick(lang, "仍空闲", "still has"),
                    human_size(free)
                )
            },
        ),
        PlanRisk::Tight { free, size, .. } => (
            AMBER,
            "!",
            format!(
                "{} {}",
                pick(lang, "写入后接近上限", "lands close to the limit"),
                human_size(size)
            ),
            format!(
                "{} {} {} {}",
                pool,
                pick(lang, "只剩", "has"),
                human_size(free),
                pick(lang, "，低于 2% 预留，下次 OTA 可能失败。", "left — under the 2% reserve, the next OTA may fail."),
            ),
        ),
        PlanRisk::NoSpace { free, size } => (
            RED,
            "×",
            if lang == Lang::Zh {
                format!("放不下：需要 {}，只有 {}", human_size(size), human_size(free))
            } else {
                format!(
                    "does not fit: needs {}, {} free",
                    human_size(size),
                    human_size(free)
                )
            },
            pick(lang, "先清理 super 里的空闲块，或换一个小一点的包。", "free up super first, or pick a smaller package.")
                .to_string(),
        ),
        PlanRisk::NoDataSpace { free, size } => (
            RED,
            "×",
            if lang == Lang::Zh {
                format!("放不下：需要 {}，/data 只有 {}", human_size(size), human_size(free))
            } else {
                format!(
                    "does not fit: needs {}, /data has {}",
                    human_size(size),
                    human_size(free)
                )
            },
            pick(
                lang,
                "第二系统的镜像只能放在 /data，先调小空间或清理文件。",
                "a second system lives in /data only — pick a smaller size or free space.",
            )
            .to_string(),
        ),
        PlanRisk::Missing => (
            RED,
            "×",
            pick(lang, "设备上没有这个分区", "no such partition on this device").to_string(),
            pick(
                lang,
                "配方或包里的分区名和这台机器对不上。",
                "the recipe or package names a partition this device does not have.",
            )
            .to_string(),
        ),
        PlanRisk::Delta => (
            RED,
            "×",
            pick(lang, "这是增量包，这一版不写它", "delta payload: this build will not write it")
                .to_string(),
            pick(
                lang,
                "差分包要拿设备上已有的旧镜像来重建；现在只支持完整包。",
                "a delta patches the image already on the device; only full packages are supported.",
            )
            .to_string(),
        ),
    };

    c.rounded(x, y, w, h, RADIUS_INNER, color.fade(0.07));
    c.rounded_stroke(x, y, w, h, RADIUS_INNER, 1.0, color.fade(0.22));
    c.rounded(x, y + 12.0, 3.0, h - 24.0, 1.5, color.fade(0.85));

    c.text(mark, x + 16.0, y + 26.0, 12.0, Weight::Mono, color, 0.0);
    c.text(&head, x + 30.0, y + 26.0, 11.5, Weight::Medium, color, 0.0);
    c.text(
        &body,
        x + 30.0,
        y + 45.0,
        9.5,
        Weight::Regular,
        TEXT_DIM,
        0.0,
    );
}

fn facts(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let y = facts_y(st);
    let h = 76.0;

    widgets::card(c, x, y, w, h);
    let col = w * 0.5;

    widgets::metric(
        c,
        x + 16.0,
        y + 20.0,
        pick(lang, "原块备份", "BLOCK BACKUP"),
        &human_size(st.plan_backup),
        MINT,
    );
    widgets::metric(
        c,
        x + col + 4.0,
        y + 20.0,
        pick(lang, "预计耗时", "ESTIMATE"),
        &mmss(st.plan_eta_secs),
        TEXT_MUTED,
    );

    icons::draw(c, Icon::Check, x + 16.0, y + 52.0, 11.0, MINT.fade(0.8));
    c.text(
        pick(lang, "sha256 逐块校验", "sha256 per block"),
        x + 31.0,
        y + 61.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        0.3,
    );
    icons::draw(c, Icon::Shield, x + col + 6.0, y + 52.0, 11.0, TEXT_DIM);
    c.text(
        // a fresh file has nothing to roll back to; say that instead of
        // promising an undo that does not exist
        if st.plan_backup == 0 {
            pick(
                lang,
                "新建文件 · 失败即停止",
                "a new file · stops on failure",
            )
        } else {
            pick(lang, "失败自动回滚", "auto rollback on failure")
        },
        x + col + 21.0,
        y + 61.0,
        9.0,
        Weight::Mono,
        TEXT_FAINT,
        0.3,
    );
}

fn actions(c: &mut Canvas, st: &State, lang: Lang) {
    let x = MARGIN;
    let w = c.width() - MARGIN * 2.0;
    let y = actions_y(st);

    if st.plan_apply_allowed {
        let target = st.plan_apply_target.as_deref().unwrap_or("target");
        let label = if st.plan_apply_confirm {
            if lang == Lang::Zh {
                format!("再次确认写入 {target}")
            } else {
                format!("Confirm write {target}")
            }
        } else if lang == Lang::Zh {
            format!("写入 {target}")
        } else {
            format!("Write {target}")
        };
        widgets::button_solid(
            c,
            x,
            y,
            196.0,
            48.0,
            &label,
            Icon::Check,
            if st.plan_apply_confirm { RED } else { AMBER },
        );
    } else if st.plan_preview_only {
        let locked = st.plan_super_locked;
        c.rounded(x, y, 196.0, 48.0, 24.0, SURFACE_HI.fade(0.7));
        c.rounded_stroke(
            x,
            y,
            196.0,
            48.0,
            24.0,
            1.0,
            if locked {
                RED.fade(0.35)
            } else {
                MINT.fade(0.35)
            },
        );
        let label = if !st.plan_apply_refusal.is_empty() {
            pick(lang, "不能写 · 点按看原因", "cannot write · tap for why")
        } else if locked {
            pick(lang, "super 写入未开放", "super writes disabled")
        } else {
            pick(lang, "只读预演 · 不写入", "preview only")
        };
        let tw = c.text_width(label, 13.0, Weight::Medium, 0.2);
        c.text(
            label,
            x + (196.0 - tw) * 0.5,
            y + 30.0,
            13.0,
            Weight::Medium,
            if locked {
                RED.fade(0.9)
            } else {
                MINT.fade(0.9)
            },
            0.2,
        );
    } else if st.plan_risk.blocked() {
        // A blocked plan must not look like a button you can press.
        c.rounded(x, y, 196.0, 48.0, 24.0, SURFACE_HI.fade(0.7));
        c.rounded_stroke(x, y, 196.0, 48.0, 24.0, 1.0, RED.fade(0.35));
        // the label says *why* it is dead, not just that it is dead
        let label = match st.plan_risk {
            PlanRisk::Delta => pick(lang, "增量包 · 只支持完整包", "delta payload"),
            PlanRisk::Missing => pick(lang, "设备缺这个分区", "no such partition"),
            _ => pick(lang, "空间不足 · 先清理", "Not enough space"),
        };
        let tw = c.text_width(label, 13.0, Weight::Medium, 0.2);
        c.text(
            label,
            x + (196.0 - tw) * 0.5,
            y + 30.0,
            13.0,
            Weight::Medium,
            RED.fade(0.9),
            0.2,
        );
    } else {
        widgets::button_solid(
            c,
            x,
            y,
            196.0,
            48.0,
            pick(lang, "确认执行", "Run plan"),
            Icon::Check,
            MINT,
        );
    }
    widgets::button_ghost(
        c,
        x + 204.0,
        y,
        w - 204.0,
        48.0,
        pick(lang, "导出", "Export"),
        Icon::Download,
    );

    // the footer says where the plan came from, and what its signature proved
    let footer = match st.plan_from_recipe {
        Some(sig) => {
            let file = st
                .recipes
                .get(st.recipe)
                .map(|r| r.file.as_ref())
                .unwrap_or("recipe");
            match sig {
                vela_core::SigState::Verified => pick(
                    lang,
                    &format!("配方 {file} · 签名已用内置公钥校验通过"),
                    &format!("recipe {file} · signature checked against the built-in key"),
                )
                .to_string(),
                vela_core::SigState::Bad => pick(
                    lang,
                    &format!("配方 {file} · 签名与内容不符 · 不会执行"),
                    &format!("recipe {file} · signature does not match · never runs"),
                )
                .to_string(),
                vela_core::SigState::Unsigned => pick(
                    lang,
                    &format!("配方 {file} · 未签名 · 只会预演，不会执行"),
                    &format!("recipe {file} · unsigned · preview only, never runs"),
                )
                .to_string(),
            }
        }
        None if st.plan_apply_allowed => pick(
            lang,
            "真实文件 · 只写非活动槽物理分区 · 原块自动备份",
            "real file · inactive-slot physical partition only · original blocks backed up",
        )
        .to_string(),
        None if st.plan_super_locked => pick(
            lang,
            "super 写入未开放 · VABC 需要快照语义 · 当前只读",
            "super writes disabled · VABC needs snapshot semantics · read only",
        )
        .to_string(),
        None if st.plan_preview_only => pick(
            lang,
            "真实文件 · 只读预演 · 本版不写入",
            "real file · preview only · this build does not write",
        )
        .to_string(),
        None => pick(
            lang,
            "计划生成于 09:41 · 4 个引用包 · 可签名",
            "planned at 09:41 · 4 packages · signable",
        )
        .to_string(),
    };
    // a refusal outranks the source line: it is the answer to "why is this dead"
    let (footer, footer_color) = if !st.plan_apply_refusal.is_empty() {
        (st.plan_apply_refusal.to_string(), RED.fade(0.9))
    } else {
        (footer, TEXT_FAINT)
    };
    // a long plan pushes this line down; it must never slide under the nav bar
    let footer_y = (y + 74.0).min(SCREEN_H - NAV_GAP - NAV_H - 10.0);
    let footer = c.ellipsize(&footer, w, 9.0, Weight::Mono, 0.4);
    c.text(&footer, x, footer_y, 9.0, Weight::Mono, footer_color, 0.4);
}
