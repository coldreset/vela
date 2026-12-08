//! Font loading. The preview and the device build share the same three MiSans
//! weights plus one monospace face for telemetry.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use fontdue::{Font, FontSettings};

/// The four faces the interface uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    /// Body copy.
    Regular,
    /// Slightly heavier: card titles, buttons.
    Medium,
    /// Display headlines.
    Semibold,
    /// Telemetry, labels, numbers, code.
    Mono,
}

pub struct FontBook {
    regular: Font,
    medium: Font,
    semibold: Font,
    mono: Font,
    /// The families actually loaded, so the interface can say which fonts it
    /// uses — a font licence may require exactly that.
    families: Vec<String>,
}

/// The three CJK faces the interface loads. The files are not shipped: the
/// builder supplies them under these names.
const CJK_FILES: [&str; 3] = [
    "MiSans-Regular.ttf",
    "MiSans-Medium.ttf",
    "MiSans-Semibold.ttf",
];
const MONO_FILE: &str = "JetBrainsMono-Regular.ttf";

fn family_of(file: &str) -> String {
    file.trim_end_matches(".ttf")
        .trim_end_matches("-Regular")
        .trim_end_matches("-Medium")
        .trim_end_matches("-Semibold")
        .to_string()
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("cannot read font {}: {e}", path.display()))
}

fn parse<D>(bytes: D, name: &str) -> Result<Font, String>
where
    D: std::ops::Deref<Target = [u8]>,
{
    Font::from_bytes(bytes, FontSettings::default())
        .map_err(|e| format!("cannot parse font {name}: {e}"))
}

/// Directory holding the .ttf assets. `VELA_FONTS_DIR` overrides, otherwise the
/// repository `assets/fonts` next to the crate is used.
pub fn asset_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("VELA_FONTS_DIR") {
        return PathBuf::from(dir);
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")
}

impl FontBook {
    pub fn load() -> Result<Self, String> {
        let dir = asset_dir();
        for file in CJK_FILES {
            if !dir.join(file).exists() {
                return Err(format!(
                    "缺少中文字体 {}：本仓库不携带中文字体，请自行提供后放到 {}（见 README 的“字体与许可”）",
                    file,
                    dir.display()
                ));
            }
        }
        let mut families: Vec<String> = Vec::new();
        for file in CJK_FILES.iter().chain(std::iter::once(&MONO_FILE)) {
            let name = family_of(file);
            if !families.contains(&name) {
                families.push(name);
            }
        }
        Ok(Self {
            regular: parse(read(&dir.join(CJK_FILES[0]))?, CJK_FILES[0])?,
            medium: parse(read(&dir.join(CJK_FILES[1]))?, CJK_FILES[1])?,
            semibold: parse(read(&dir.join(CJK_FILES[2]))?, CJK_FILES[2])?,
            mono: parse(read(&dir.join(MONO_FILE))?, MONO_FILE)?,
            families,
        })
    }

    /// "MiSans · JetBrainsMono" — what the interface says it is drawn with.
    pub fn families(&self) -> String {
        self.families.join(" · ")
    }

    /// Fonts baked into the binary (a build with no filesystem).
    pub fn from_static(
        regular: &'static [u8],
        medium: &'static [u8],
        semibold: &'static [u8],
        mono: &'static [u8],
    ) -> Result<Self, String> {
        Ok(Self {
            regular: parse(regular, "MiSans-Regular")?,
            medium: parse(medium, "MiSans-Medium")?,
            semibold: parse(semibold, "MiSans-Semibold")?,
            mono: parse(mono, "JetBrainsMono-Regular")?,
            families: vec!["MiSans".to_string(), "JetBrains Mono".to_string()],
        })
    }

    pub fn get(&self, weight: Weight) -> &Font {
        match weight {
            Weight::Regular => &self.regular,
            Weight::Medium => &self.medium,
            Weight::Semibold => &self.semibold,
            Weight::Mono => &self.mono,
        }
    }
}

/// Cheap to clone: the font bytes live behind one Rc.
#[derive(Clone)]
pub struct Fonts(pub Rc<FontBook>);

impl Fonts {
    pub fn load() -> Result<Self, String> {
        Ok(Self(Rc::new(FontBook::load()?)))
    }

    pub fn from_static(
        regular: &'static [u8],
        medium: &'static [u8],
        semibold: &'static [u8],
        mono: &'static [u8],
    ) -> Result<Self, String> {
        Ok(Self(Rc::new(FontBook::from_static(
            regular, medium, semibold, mono,
        )?)))
    }
}

impl std::ops::Deref for Fonts {
    type Target = FontBook;
    fn deref(&self) -> &FontBook {
        &self.0
    }
}
