//! Fallback fonts for everything Inter doesn't cover (Japanese, Chinese,
//! Korean, Thai, Arabic, ...): names can be in any language. Same as
//! RSOverlay's. Nothing is bundled; the fonts already on the system are
//! used, memory-mapped once, so only the glyphs shown cost memory.
//!
//! egui draws character by character: scripts that need shaping (Arabic
//! joining, Indic conjuncts) are readable letters, not typeset text, and
//! right-to-left text isn't reordered.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub(crate) struct SysFont {
    pub name: String,
    pub bytes: &'static [u8],
    pub index: u32,
}

/// The system's fallback fonts, in the order to try them.
pub(crate) fn fallbacks() -> &'static [SysFont] {
    static FONTS: OnceLock<Vec<SysFont>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut out: Vec<SysFont> = Vec::new();
        for (path, index) in candidates() {
            let name = format!("sys:{}#{index}", path.display());
            if out.iter().any(|f| f.name == name) {
                continue;
            }
            if let Some(bytes) = map(&path) {
                // egui panics on a font it can't parse: check first.
                if ab_glyph::FontRef::try_from_slice_and_index(bytes, index).is_ok() {
                    out.push(SysFont { name, bytes, index });
                }
            }
        }
        tracing::debug!("{} system fallback fonts", out.len());
        out
    })
}

/// Map a font file for the life of the process.
fn map(path: &Path) -> Option<&'static [u8]> {
    let file = std::fs::File::open(path).ok()?;
    // SAFETY: read-only mapping of an installed system font. Windows keeps
    // a mapped file from being truncated; Linux package managers replace
    // fonts by rename, which leaves the mapped file intact.
    let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    Some(Box::leak(Box::new(map)))
}

/// Chinese and Japanese share characters drawn differently in each
/// language: the system's own language goes first, else Japanese.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn han_order(locale: &str) -> [&'static str; 3] {
    let l = locale.to_ascii_lowercase().replace('_', "-");
    if l.starts_with("zh") {
        if ["tw", "hk", "mo", "hant"]
            .iter()
            .any(|r| l.split(['-', '.']).any(|p| p == *r))
        {
            ["zh-tw", "zh-cn", "ja"]
        } else {
            ["zh-cn", "zh-tw", "ja"]
        }
    } else {
        ["ja", "zh-cn", "zh-tw"]
    }
}

#[cfg(windows)]
fn candidates() -> Vec<(PathBuf, u32)> {
    use windows::Win32::Globalization::GetUserDefaultLocaleName;
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(&mut buf) };
    let locale = String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize]);
    let dir = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
        .join("Fonts");
    // Segoe UI: Latin extras, Greek, Cyrillic, Arabic, Hebrew, Armenian,
    // Georgian. Yu Gothic isn't on every edition: Meiryo, MS Gothic.
    let mut names = vec!["segoeui.ttf"];
    for lang in han_order(&locale) {
        names.extend_from_slice(match lang {
            "ja" => &["YuGothR.ttc", "YuGothM.ttc", "meiryo.ttc", "msgothic.ttc"],
            "zh-cn" => &["msyh.ttc", "simsun.ttc"],
            _ => &["msjh.ttc"],
        });
    }
    // Korean, Thai / Lao / Khmer, Indic (one file since 11 24H2, .ttf
    // before), Burmese, Ethiopic / African, Cherokee / Canadian, Tibetan,
    // Mongolian, Yi, symbols, then rare Han.
    names.extend_from_slice(&[
        "malgun.ttf",
        "LeelawUI.ttf",
        "Nirmala.ttc",
        "Nirmala.ttf",
        "mmrtext.ttf",
        "ebrima.ttf",
        "gadugi.ttf",
        "himalaya.ttf",
        "monbaiti.ttf",
        "msyi.ttf",
        "seguisym.ttf",
        "seguihis.ttf",
        "simsunb.ttf",
        "SimsunExtG.ttf",
    ]);
    names.into_iter().map(|n| (dir.join(n), 0)).collect()
}

/// Ask fontconfig for the desktop's font per language.
#[cfg(target_os = "linux")]
fn candidates() -> Vec<(PathBuf, u32)> {
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default();
    let mut langs = vec!["el", "ru"];
    langs.extend(han_order(&locale));
    langs.extend([
        "ko", "th", "lo", "km", "ar", "he", "hy", "ka", "hi", "bn", "ta", "te", "kn", "ml", "gu",
        "pa", "si", "my", "am", "bo",
    ]);
    langs
        .into_iter()
        .filter_map(|lang| {
            let pattern = format!("sans-serif:lang={lang}");
            let out = std::process::Command::new("fc-match")
                .args(["-f", "%{file}\n%{index}", pattern.as_str()])
                .output()
                .ok()?;
            parse_fc(&String::from_utf8_lossy(&out.stdout))
        })
        .collect()
}

#[cfg(not(any(windows, target_os = "linux")))]
fn candidates() -> Vec<(PathBuf, u32)> {
    Vec::new()
}

/// `fc-match`'s "file\nindex"; the index's high half is a variable font's
/// named instance.
#[cfg(any(target_os = "linux", test))]
fn parse_fc(out: &str) -> Option<(PathBuf, u32)> {
    let (file, index) = out.trim().split_once('\n')?;
    (!file.is_empty()).then(|| {
        (
            PathBuf::from(file),
            index.trim().parse::<u32>().unwrap_or(0) & 0xFFFF,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn han_follows_the_system_language() {
        assert_eq!(han_order("en-US")[0], "ja");
        assert_eq!(han_order("zh-CN")[0], "zh-cn");
        assert_eq!(han_order("zh_TW.UTF-8")[0], "zh-tw");
        assert_eq!(han_order("zh-Hant-HK")[0], "zh-tw");
    }

    #[test]
    fn fc_match_output() {
        assert_eq!(
            parse_fc("/f/NotoSansCJK.ttc\n2"),
            Some((PathBuf::from("/f/NotoSansCJK.ttc"), 2))
        );
        assert_eq!(
            parse_fc("/f/V.ttf\n65536"),
            Some((PathBuf::from("/f/V.ttf"), 0))
        );
        assert_eq!(parse_fc(""), None);
    }

    /// Every family can draw names in the scripts Windows ships fonts for.
    /// (CI's Windows Server image lacks some, so only what's there counts.)
    #[test]
    fn installed_scripts_have_glyphs() {
        let ctx = egui::Context::default();
        crate::theme::install_style(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        for (file, text) in [
            ("YuGothR.ttc", "日本語ひらカナ"),
            ("msyh.ttc", "简体中文"),
            ("msjh.ttc", "繁體中文"),
            ("malgun.ttf", "한국어"),
            ("LeelawUI.ttf", "ภาษาไทย"),
            ("segoeui.ttf", "РусскийΕλληνικάעבריתالعربية"),
            ("Nirmala.ttc", "हिन्दीবাংলাதமிழ்"),
        ] {
            if !fallbacks().iter().any(|f| f.name.contains(file)) {
                continue;
            }
            for family in [
                egui::FontFamily::Proportional,
                egui::FontFamily::Monospace,
                egui::FontFamily::Name("medium".into()),
            ] {
                assert!(
                    ctx.fonts(|f| f.has_glyphs(&egui::FontId::new(15.0, family.clone()), text)),
                    "{text} in {family:?}"
                );
            }
        }
    }
}
