//! Bilingual copy helpers. The recovery ships English and Simplified Chinese;
//! every string is written inline at the call site so the two languages cannot
//! drift apart.

use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh_cn" | "cn" | "chinese" => Some(Lang::Zh),
            "en" | "en-us" | "english" => Some(Lang::En),
            _ => None,
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
        }
    }
}

/// Pick the copy for `lang`.
pub fn pick<'a>(lang: Lang, zh: &'a str, en: &'a str) -> &'a str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

/// How firmware spells a brand versus how people write it.
///
/// Adding a brand here is the whole rule: the model part is never translated,
/// and an unknown brand is shown exactly as reported, so an internal code like
/// `SM-S9180` stays readable instead of being guessed into a marketing name.
fn brand_name(token: &str) -> Option<&'static str> {
    match token.to_ascii_lowercase().as_str() {
        "xiaomi" | "mi" => Some("Xiaomi"),
        "redmi" => Some("Redmi"),
        "poco" => Some("POCO"),
        "samsung" => Some("Samsung"),
        "google" => Some("Google"),
        "oneplus" => Some("OnePlus"),
        "oppo" => Some("OPPO"),
        "vivo" => Some("vivo"),
        "iqoo" => Some("iQOO"),
        "honor" => Some("HONOR"),
        "huawei" => Some("HUAWEI"),
        "realme" => Some("realme"),
        "motorola" => Some("Motorola"),
        "nokia" => Some("Nokia"),
        "sony" => Some("Sony"),
        "asus" => Some("ASUS"),
        "nothing" => Some("Nothing"),
        "lenovo" => Some("Lenovo"),
        "zte" => Some("ZTE"),
        "nubia" => Some("nubia"),
        "meizu" => Some("MEIZU"),
        "blackshark" => Some("Black Shark"),
        _ => None,
    }
}

fn word_at(s: &str, word: &str) -> bool {
    let n = word.len();
    s.len() >= n
        && s.as_bytes()[..n].eq_ignore_ascii_case(word.as_bytes())
        && (s.len() == n || s.as_bytes()[n] == b' ')
}

/// Turn a firmware `brand + model` string into the name people use.
///
/// Xiaomi is the one brand that repeats a word ("Mi") on the box; every other
/// brand is only normalized and de-duplicated.
pub fn familiar_model(model: &str) -> Cow<'_, str> {
    let m = model.trim();
    let Some((first, rest)) = m.split_once(' ') else {
        return Cow::Borrowed(m);
    };
    let rest = rest.trim_start();
    let Some(brand) = brand_name(first) else {
        return Cow::Borrowed(m);
    };
    let mut tail = rest;
    if word_at(tail, brand) {
        tail = tail[brand.len()..].trim_start();
    } else if word_at(tail, first) {
        tail = tail[first.len()..].trim_start();
    }
    if brand == "Xiaomi" && word_at(tail, "Mi") {
        tail = tail[2..].trim_start();
    }
    if tail.is_empty() {
        Cow::Owned(brand.to_string())
    } else {
        Cow::Owned(format!("{brand} {tail}"))
    }
}

/// How the zone picker names a zone in each language. English keeps the IANA
/// id; Chinese uses the city people recognise.
pub fn timezone_label(zone: &str, lang: Lang) -> &str {
    if lang == Lang::En {
        return zone;
    }
    match zone {
        "UTC" => "协调世界时",
        "Pacific/Auckland" => "奥克兰",
        "Australia/Sydney" => "悉尼",
        "Asia/Seoul" => "首尔",
        "Asia/Tokyo" => "东京",
        "Asia/Shanghai" => "上海",
        "Asia/Hong_Kong" => "香港",
        "Asia/Taipei" => "台北",
        "Asia/Singapore" => "新加坡",
        "Asia/Bangkok" => "曼谷",
        "Asia/Kolkata" => "印度标准时间",
        "Asia/Dubai" => "迪拜",
        "Europe/Moscow" => "莫斯科",
        "Europe/Berlin" => "柏林",
        "Europe/London" => "伦敦",
        "America/New_York" => "纽约",
        "America/Chicago" => "芝加哥",
        "America/Denver" => "丹佛",
        "America/Los_Angeles" => "洛杉矶",
        _ => zone,
    }
}

/// A string that carries both translations, so mock data (and later the real
/// service) can expose bilingual copy without a lookup table.
///
/// Borrowed for everything written at the call site; owned when the text comes
/// from a computation (a package name, a byte count, a rule's evidence line).
#[derive(Clone, Debug)]
pub struct Txt {
    pub zh: Cow<'static, str>,
    pub en: Cow<'static, str>,
}

impl Txt {
    pub const fn new(zh: &'static str, en: &'static str) -> Self {
        Self {
            zh: Cow::Borrowed(zh),
            en: Cow::Borrowed(en),
        }
    }

    /// Text built at runtime, in both languages.
    pub fn owned(zh: impl Into<String>, en: impl Into<String>) -> Self {
        Self {
            zh: Cow::Owned(zh.into()),
            en: Cow::Owned(en.into()),
        }
    }

    /// Same text in both languages.
    pub fn same(s: impl Into<String>) -> Self {
        let s = s.into();
        Self {
            zh: Cow::Owned(s.clone()),
            en: Cow::Owned(s),
        }
    }

    pub fn get(&self, lang: Lang) -> &str {
        match lang {
            Lang::Zh => &self.zh,
            Lang::En => &self.en,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn familiar_model_drops_the_mi_prefix() {
        assert_eq!(familiar_model("Xiaomi Mi 11 Pro"), "Xiaomi 11 Pro");
        assert_eq!(familiar_model("Mi 17 Pro"), "Xiaomi 17 Pro");
        assert_eq!(familiar_model("Mi MIX 4"), "Xiaomi MIX 4");
    }

    #[test]
    fn familiar_model_normalizes_other_brands() {
        assert_eq!(familiar_model("Xiaomi 17 Pro"), "Xiaomi 17 Pro");
        assert_eq!(familiar_model("Xiaomi Xiaomi 17 Pro"), "Xiaomi 17 Pro");
        assert_eq!(
            familiar_model("samsung Galaxy S23 Ultra"),
            "Samsung Galaxy S23 Ultra"
        );
        assert_eq!(familiar_model("oneplus 12"), "OnePlus 12");
        assert_eq!(familiar_model("OnePlus OnePlus 12"), "OnePlus 12");
        assert_eq!(familiar_model("Redmi K70 Pro"), "Redmi K70 Pro");
        assert_eq!(familiar_model("HUAWEI Mate 60 Pro"), "HUAWEI Mate 60 Pro");
        assert_eq!(familiar_model("Google Pixel 8"), "Google Pixel 8");
    }

    #[test]
    fn familiar_model_keeps_unknown_names() {
        assert_eq!(familiar_model("SM-S9180"), "SM-S9180");
        assert_eq!(familiar_model("Unihertz Tank"), "Unihertz Tank");
        assert_eq!(familiar_model("Xiaomi"), "Xiaomi");
    }

    #[test]
    fn timezone_labels_follow_the_language() {
        assert_eq!(timezone_label("Asia/Shanghai", Lang::Zh), "上海");
        assert_eq!(timezone_label("Asia/Shanghai", Lang::En), "Asia/Shanghai");
        assert_eq!(timezone_label("Mars/Olympus", Lang::Zh), "Mars/Olympus");
    }
}
