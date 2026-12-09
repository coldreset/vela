//! Release manifests, so Vela can update itself the same way it updates a
//! phone: read a file, check the numbers, then download with verification.
//!
//! The manifest is TOML — the same subset the recipe parser uses — because a
//! release note is something a person edits by hand before tagging.
//!
//! ```toml
//! [release]
//! version = "0.2.0"
//! channel = "stable"
//! notes   = "配方来源、计划导出、断点下载"
//!
//! [[artifact]]
//! kind   = "img"
//! url    = "https://example.org/vela/vela-0.2.0.img"
//! size   = 1188480
//! sha256 = "…"
//! ```

/// One downloadable piece of a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    /// `wasm`, `cli`, `img`, `src` … free-form, but the CLI prints it as-is.
    pub kind: String,
    pub url: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

/// A parsed release manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub channel: String,
    pub notes: String,
    pub artifacts: Vec<Artifact>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseError {
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for ReleaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ReleaseError {}

impl Release {
    pub fn parse(text: &str) -> Result<Release, ReleaseError> {
        let mut version = None;
        let mut channel = String::from("stable");
        let mut notes = String::new();
        let mut artifacts: Vec<Artifact> = Vec::new();
        let mut section = Section::None;
        let mut seen_release = false;

        for (i, raw) in text.lines().enumerate() {
            let n = i + 1;
            let line = strip_comment(raw).trim().to_string();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') {
                if line == "[release]" {
                    section = Section::Release;
                    seen_release = true;
                } else if line == "[[artifact]]" {
                    section = Section::Artifact;
                    artifacts.push(Artifact {
                        kind: String::new(),
                        url: String::new(),
                        size: None,
                        sha256: None,
                    });
                } else {
                    return Err(err(n, format!("unknown section `{line}`")));
                }
                continue;
            }

            let Some((key, value)) = line.split_once('=') else {
                return Err(err(n, "expected `key = value`"));
            };
            let key = key.trim();
            let value = value.trim().trim_matches('"').to_string();

            match section {
                Section::None => return Err(err(n, "`key = value` outside a section")),
                Section::Release => match key {
                    "version" => version = Some(value),
                    "channel" => channel = value,
                    "notes" => notes = value,
                    other => return Err(err(n, format!("unknown key `{other}` in [release]"))),
                },
                Section::Artifact => {
                    let Some(a) = artifacts.last_mut() else {
                        return Err(err(n, "artifact key before [[artifact]]"));
                    };
                    match key {
                        "kind" => a.kind = value,
                        "url" => a.url = value,
                        "sha256" => a.sha256 = Some(value.to_ascii_lowercase()),
                        "size" | "bytes" => {
                            a.size = Some(parse_size(&value).map_err(|m| err(n, m))?)
                        }
                        other => return Err(err(n, format!("unknown artifact key `{other}`"))),
                    }
                }
            }
        }

        if !seen_release {
            return Err(err(1, "missing [release] section"));
        }
        let Some(version) = version else {
            return Err(err(1, "missing release.version"));
        };
        if artifacts.is_empty() {
            return Err(err(1, "a release needs at least one [[artifact]]"));
        }
        for a in &artifacts {
            if a.url.is_empty() {
                return Err(err(1, "an artifact without a url cannot be fetched"));
            }
        }
        Ok(Release {
            version,
            channel,
            notes,
            artifacts,
        })
    }
}

enum Section {
    None,
    Release,
    Artifact,
}

fn err(line: usize, message: impl Into<String>) -> ReleaseError {
    ReleaseError {
        line,
        message: message.into(),
    }
}

/// `41MiB`, `1188480`, `1.1MiB`.
fn parse_size(s: &str) -> Result<u64, String> {
    let end = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let num = &s[..end];
    if num.is_empty() {
        return Err(format!("`{s}` is not a size"));
    }
    let value: f64 = num.parse().map_err(|_| format!("`{s}` is not a number"))?;
    let unit = s[end..].trim().to_ascii_lowercase();
    let mul: u64 = match unit.as_str() {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1024,
        "m" | "mb" | "mib" => 1024 * 1024,
        "g" | "gb" | "gib" => 1024 * 1024 * 1024,
        "t" | "tb" | "tib" => 1024u64 * 1024 * 1024 * 1024,
        other => return Err(format!("unknown unit `{other}`")),
    };
    Ok((value * mul as f64).round() as u64)
}

fn strip_comment(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_quotes = false;
    for (i, ch) in line.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            // a whole-line comment has no whitespace before it, so index 0 counts
            '#' if !in_quotes && (i == 0 || line[..i].ends_with(char::is_whitespace)) => break,
            _ => {}
        }
        out.push(ch);
    }
    out
}

/// `0.2.0` is newer than `0.1.9`; unknown parts compare as 0.
pub fn is_newer(current: &str, candidate: &str) -> bool {
    let a = parts(current);
    let b = parts(candidate);
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return y > x;
        }
    }
    false
}

fn parts(v: &str) -> Vec<u64> {
    v.trim_start_matches('v')
        .split(['.', '-', '+'])
        .map(|p| p.parse::<u64>().unwrap_or(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[release]
version = "0.2.0"
channel = "stable"
notes   = "配方来源、计划导出"   # trailing comment

[[artifact]]
kind   = "img"
url    = "https://example.org/vela/vela-0.2.0.wasm"
size   = "1.1MiB"
sha256 = "ABCDEF"

[[artifact]]
kind = "cli"
url  = "https://example.org/vela/vela-0.2.0.zip"
size = 2048
"#;

    #[test]
    fn parses_a_release() {
        let r = Release::parse(SAMPLE).unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(r.channel, "stable");
        assert_eq!(r.notes, "配方来源、计划导出");
        assert_eq!(r.artifacts.len(), 2);
        assert_eq!(r.artifacts[0].size, Some(1_153_434));
        assert_eq!(r.artifacts[0].sha256.as_deref(), Some("abcdef"));
        assert_eq!(r.artifacts[1].size, Some(2048));
        assert!(r.artifacts[1].sha256.is_none());
    }

    #[test]
    fn refuses_an_unknown_key_with_a_line_number() {
        let text = "[release]\nversion = \"1.0.0\"\nsurprise = 1\n\n[[artifact]]\nurl = \"u\"\n";
        let e = Release::parse(text).unwrap_err();
        assert_eq!(e.line, 3);
        assert!(e.message.contains("surprise"));
    }

    #[test]
    fn refuses_an_unknown_unit() {
        let text = "[release]\nversion = \"1.0.0\"\n\n[[artifact]]\nurl = \"u\"\nsize = 5furlong\n";
        let e = Release::parse(text).unwrap_err();
        assert_eq!(e.line, 6);
        assert!(e.message.contains("furlong"));
    }

    #[test]
    fn refuses_a_release_without_artifacts() {
        let e = Release::parse("[release]\nversion = \"1.0.0\"\n").unwrap_err();
        assert!(e.message.contains("[[artifact]]"));
    }

    #[test]
    fn semver_ordering() {
        assert!(is_newer("0.1.0", "0.2.0"));
        assert!(is_newer("0.1.0", "0.1.1"));
        assert!(is_newer("1.9.0", "1.10.0"), "numeric, not lexicographic");
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.3.0", "0.2.9"));
        assert!(is_newer("v0.1.0", "0.1.1"));
    }
}
