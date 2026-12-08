//! On-screen keyboard shared by the terminal and any later text field.
//!
//! The layout is fixed: six rows, every key carries its own width weight, and
//! both `rects()` and `draw()` walk the same list, so a tap always lands on the
//! key that is painted under it.

use vela_core::tokens::*;
use vela_core::{pick, Lang};

use crate::canvas::Canvas;
use crate::Weight;

/// What one key does when it is pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Lower-case and upper-case form of the same character.
    Char(char, char),
    Space,
    Backspace,
    Enter,
    Caps,
}

pub const ROWS: &[&[Key]] = &[
    &[
        Key::Char('q', 'Q'),
        Key::Char('w', 'W'),
        Key::Char('e', 'E'),
        Key::Char('r', 'R'),
        Key::Char('t', 'T'),
        Key::Char('y', 'Y'),
        Key::Char('u', 'U'),
        Key::Char('i', 'I'),
        Key::Char('o', 'O'),
        Key::Char('p', 'P'),
    ],
    &[
        Key::Char('a', 'A'),
        Key::Char('s', 'S'),
        Key::Char('d', 'D'),
        Key::Char('f', 'F'),
        Key::Char('g', 'G'),
        Key::Char('h', 'H'),
        Key::Char('j', 'J'),
        Key::Char('k', 'K'),
        Key::Char('l', 'L'),
    ],
    &[
        Key::Caps,
        Key::Char('z', 'Z'),
        Key::Char('x', 'X'),
        Key::Char('c', 'C'),
        Key::Char('v', 'V'),
        Key::Char('b', 'B'),
        Key::Char('n', 'N'),
        Key::Char('m', 'M'),
        Key::Backspace,
    ],
    &[
        Key::Char('1', '1'),
        Key::Char('2', '2'),
        Key::Char('3', '3'),
        Key::Char('4', '4'),
        Key::Char('5', '5'),
        Key::Char('6', '6'),
        Key::Char('7', '7'),
        Key::Char('8', '8'),
        Key::Char('9', '9'),
        Key::Char('0', '0'),
    ],
    &[
        Key::Char('-', '_'),
        Key::Char('.', '>'),
        Key::Char('/', '?'),
        Key::Char(':', ';'),
        Key::Char('=', '+'),
        Key::Char('@', '#'),
        Key::Char('%', '^'),
        Key::Char('&', '*'),
        Key::Char('!', '~'),
        Key::Char('\'', '"'),
    ],
    &[Key::Space, Key::Enter],
];

pub const KEY_H: f32 = 34.0;
pub const KEY_GAP: f32 = 4.0;

/// Total height the keyboard takes for `ROWS.len()` rows.
pub fn height() -> f32 {
    ROWS.len() as f32 * KEY_H + (ROWS.len() - 1) as f32 * KEY_GAP
}

/// Every key in row order, which is also the order `Act::TermKey` indexes.
pub fn keys() -> Vec<Key> {
    ROWS.iter().flat_map(|row| row.iter().copied()).collect()
}

fn weight(key: Key) -> f32 {
    match key {
        Key::Char(..) => 1.0,
        Key::Caps | Key::Backspace => 1.5,
        Key::Space => 4.0,
        Key::Enter => 2.0,
    }
}

/// The rectangle of every key, in the same order as [`keys`].
pub fn rects(x: f32, y: f32, w: f32) -> Vec<(Key, f32, f32, f32, f32)> {
    let mut out = Vec::new();
    for (r, row) in ROWS.iter().enumerate() {
        let total: f32 = row.iter().map(|k| weight(*k)).sum();
        let avail = w - KEY_GAP * (row.len() - 1) as f32;
        let ky = y + r as f32 * (KEY_H + KEY_GAP);
        let mut kx = x;
        for key in row.iter() {
            let kw = avail * weight(*key) / total;
            out.push((*key, kx, ky, kw, KEY_H));
            kx += kw + KEY_GAP;
        }
    }
    out
}

/// The same rectangles, but the last row reaches down to `bottom` and out to
/// `left`/`right`.
///
/// A finger that lands a little low would otherwise fall into the gap between
/// the keyboard and the nav bar and do nothing at all, which reads as "that key
/// is broken" rather than "that tap missed".
pub fn hit_rects(
    x: f32,
    y: f32,
    w: f32,
    bottom: f32,
    left: f32,
    right: f32,
) -> Vec<(Key, f32, f32, f32, f32)> {
    let mut out = rects(x, y, w);
    let last_y = y + (ROWS.len() - 1) as f32 * (KEY_H + KEY_GAP);
    let row: Vec<usize> = out
        .iter()
        .enumerate()
        .filter(|(_, (_, _, ky, _, _))| (*ky - last_y).abs() < 0.5)
        .map(|(i, _)| i)
        .collect();
    if let (Some(first), Some(last)) = (row.first().copied(), row.last().copied()) {
        for i in &row {
            out[*i].4 = (bottom - out[*i].2).max(KEY_H);
        }
        let left_pad = out[first].1 - left;
        out[first].1 = left;
        out[first].3 += left_pad;
        out[last].3 = right - out[last].1;
    }
    out
}

fn label(key: Key, caps: bool, lang: Lang) -> String {
    match key {
        Key::Char(lower, upper) => (if caps { upper } else { lower }).to_string(),
        Key::Space => pick(lang, "空格", "space").to_string(),
        Key::Backspace => pick(lang, "删除", "del").to_string(),
        Key::Enter => pick(lang, "运行", "run").to_string(),
        Key::Caps => pick(lang, "大写", "caps").to_string(),
    }
}

pub fn draw(c: &mut Canvas, x: f32, y: f32, w: f32, caps: bool, lang: Lang) {
    for (key, kx, ky, kw, kh) in rects(x, y, w) {
        let active = matches!(key, Key::Caps) && caps;
        let fill = if active { SURFACE_HI } else { SURFACE };
        c.rounded(kx, ky, kw, kh, RADIUS_SM, fill);
        let text = label(key, caps, lang);
        let wide = !matches!(key, Key::Char(..));
        let color = if active {
            MINT
        } else if wide {
            TEXT_MUTED
        } else {
            TEXT
        };
        c.text_center(
            &text,
            kx + kw * 0.5,
            ky + kh * 0.5 + 4.2,
            if wide { 10.0 } else { 13.0 },
            if wide { Weight::Mono } else { Weight::Medium },
            color,
            0.0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_a_rectangle_in_the_same_order() {
        let keys = keys();
        let rects = rects(0.0, 0.0, 328.0);
        assert_eq!(keys.len(), rects.len());
        for (key, (rect_key, _, _, w, h)) in keys.iter().zip(rects.iter()) {
            assert_eq!(key, rect_key);
            assert!(*w > 0.0);
            assert_eq!(*h, KEY_H);
        }
    }

    #[test]
    fn the_last_row_stays_inside_the_given_width() {
        let w = 328.0;
        for (_, x, _, kw, _) in rects(0.0, 0.0, w) {
            assert!(x + kw <= w + 0.01);
        }
    }
}
