// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fallback fonts for text a document doesn't carry fonts for: EPUB, FB2,
//! MOBI and TXT in non-Latin scripts, and PDFs with unembedded CJK fonts.
//!
//! MuPDF's own Noto fonts are left out for size, and font-kit's system lookup
//! took 23 s to lay out a small EPUB (it enumerates every installed font on
//! each request). This loader instead maps a script straight to a font file
//! the system ships: a table on Windows and macOS, one `fc-match` call on
//! Linux. MuPDF caches the font it gets for each script, so each script is
//! looked up at most once per process, on a worker thread (never the UI).

use mupdf::font_loader::{FontHints, FontLoader, set_font_loader};
use mupdf::{CjkFontOrdering, Font};
use mupdf_sys::*;
use std::path::{Path, PathBuf};
use std::sync::Once;

/// Install the loader. Call before the first document opens.
pub fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| set_font_loader(SystemFallback));
}

struct SystemFallback;

/// What a document needs: a script, with a language for Han text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Arabic,
    Hebrew,
    /// An Indic script, by the language to ask fontconfig for: no one
    /// font there has them all.
    Indic(&'static str),
    Thai,
    Lao,
    Khmer,
    Myanmar,
    Tibetan,
    Mongolian,
    Ethiopic,
    Armenian,
    Georgian,
    /// Han in simplified Chinese, the default for Han.
    ChineseSimplified,
    ChineseTraditional,
    Japanese,
    Korean,
    /// Anything else (symbols).
    General,
    /// Latin, Greek and Cyrillic: letters the base fonts lack, and text
    /// Kitab draws itself (a bold or italic text box).
    Latin,
}

/// The need for a MuPDF script/language pair (`UCDN_SCRIPT_*`, `FZ_LANG_*`).
pub fn need_for(script: u32, language: fz_text_language) -> Need {
    match script {
        UCDN_SCRIPT_ARABIC | UCDN_SCRIPT_SYRIAC | UCDN_SCRIPT_THAANA => Need::Arabic,
        UCDN_SCRIPT_HEBREW => Need::Hebrew,
        UCDN_SCRIPT_DEVANAGARI => Need::Indic("hi"),
        UCDN_SCRIPT_BENGALI => Need::Indic("bn"),
        UCDN_SCRIPT_GURMUKHI => Need::Indic("pa"),
        UCDN_SCRIPT_GUJARATI => Need::Indic("gu"),
        UCDN_SCRIPT_ORIYA => Need::Indic("or"),
        UCDN_SCRIPT_TAMIL => Need::Indic("ta"),
        UCDN_SCRIPT_TELUGU => Need::Indic("te"),
        UCDN_SCRIPT_KANNADA => Need::Indic("kn"),
        UCDN_SCRIPT_MALAYALAM => Need::Indic("ml"),
        UCDN_SCRIPT_SINHALA => Need::Indic("si"),
        UCDN_SCRIPT_THAI => Need::Thai,
        UCDN_SCRIPT_LAO => Need::Lao,
        UCDN_SCRIPT_KHMER => Need::Khmer,
        UCDN_SCRIPT_MYANMAR => Need::Myanmar,
        UCDN_SCRIPT_TIBETAN => Need::Tibetan,
        UCDN_SCRIPT_MONGOLIAN => Need::Mongolian,
        UCDN_SCRIPT_ETHIOPIC => Need::Ethiopic,
        UCDN_SCRIPT_ARMENIAN => Need::Armenian,
        UCDN_SCRIPT_GEORGIAN => Need::Georgian,
        UCDN_SCRIPT_HIRAGANA | UCDN_SCRIPT_KATAKANA => Need::Japanese,
        UCDN_SCRIPT_HANGUL => Need::Korean,
        // Asked only for a glyph the built-in fonts lack: they stop short of
        // "ẞ" and much else (GitHub #202).
        UCDN_SCRIPT_LATIN | UCDN_SCRIPT_GREEK | UCDN_SCRIPT_CYRILLIC => Need::Latin,
        // MuPDF's language constants are lower case (`FZ_LANG_ja`), so compare
        // rather than match on them.
        UCDN_SCRIPT_HAN | UCDN_SCRIPT_BOPOMOFO => {
            if language == FZ_LANG_ja {
                Need::Japanese
            } else if language == FZ_LANG_ko {
                Need::Korean
            } else if language == FZ_LANG_zh_Hant {
                Need::ChineseTraditional
            } else {
                Need::ChineseSimplified
            }
        }
        _ => Need::General,
    }
}

fn need_for_ordering(ordering: CjkFontOrdering) -> Need {
    match ordering {
        CjkFontOrdering::AdobeCns => Need::ChineseTraditional,
        CjkFontOrdering::AdobeGb => Need::ChineseSimplified,
        CjkFontOrdering::AdobeJapan => Need::Japanese,
        CjkFontOrdering::AdobeKorea => Need::Korean,
    }
}

/// Font files to try for a need, in order: (file name, index in a .ttc).
#[cfg(windows)]
fn candidates(need: Need) -> &'static [(&'static str, i32)] {
    match need {
        Need::Arabic | Need::Hebrew | Need::Armenian | Need::Georgian => {
            &[("segoeui.ttf", 0), ("times.ttf", 0)]
        }
        Need::Indic(_) => &[("Nirmala.ttc", 0), ("Nirmala.ttf", 0)],
        Need::Thai | Need::Lao | Need::Khmer => &[("leelawui.ttf", 0)],
        Need::Myanmar => &[("mmrtext.ttf", 0)],
        Need::Tibetan => &[("himalaya.ttf", 0)],
        Need::Mongolian => &[("monbaiti.ttf", 0)],
        Need::Ethiopic => &[("ebrima.ttf", 0)],
        Need::ChineseSimplified => &[("msyh.ttc", 0), ("simsun.ttc", 0)],
        Need::ChineseTraditional => &[("msjh.ttc", 0), ("mingliu.ttc", 0)],
        Need::Japanese => &[("YuGothR.ttc", 0), ("msgothic.ttc", 0)],
        Need::Korean => &[("malgun.ttf", 0)],
        Need::General => &[("seguisym.ttf", 0), ("segoeui.ttf", 0)],
        Need::Latin => &[("segoeui.ttf", 0), ("arial.ttf", 0)],
    }
}

#[cfg(windows)]
fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(win) = std::env::var_os("WINDIR") {
        dirs.push(PathBuf::from(win).join("Fonts"));
    }
    // Fonts installed for this user only.
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join(r"Microsoft\Windows\Fonts"));
    }
    dirs
}

#[cfg(target_os = "macos")]
fn candidates(need: Need) -> &'static [(&'static str, i32)] {
    match need {
        Need::Arabic => &[("GeezaPro.ttc", 0)],
        Need::Hebrew => &[("ArialHB.ttc", 0)],
        Need::Indic(_) => &[("KohinoorBangla.ttc", 0), ("Kohinoor.ttc", 0)],
        Need::Thai | Need::Lao | Need::Khmer | Need::Myanmar => &[("Thonburi.ttc", 0)],
        Need::ChineseSimplified | Need::ChineseTraditional => {
            &[("PingFang.ttc", 0), ("STHeiti Light.ttc", 0)]
        }
        Need::Japanese => &[("ヒラギノ角ゴシック W3.ttc", 0)],
        Need::Korean => &[("AppleSDGothicNeo.ttc", 0)],
        // Apple's Helvetica stops short of "ẞ" (see `load_fallback_font`).
        Need::Latin => &[("Helvetica.ttc", 0), ("Arial.ttf", 0), ("SFNS.ttf", 0)],
        _ => &[("Apple Symbols.ttf", 0), ("Helvetica.ttc", 0)],
    }
}

#[cfg(target_os = "macos")]
fn font_dirs() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/System/Library/Fonts"),
        PathBuf::from("/System/Library/Fonts/Supplemental"),
        PathBuf::from("/Library/Fonts"),
    ]
}

/// The files for a need that exist, the best first.
#[cfg(any(windows, target_os = "macos"))]
fn files_for(need: Need) -> impl Iterator<Item = (PathBuf, i32)> {
    let dirs = font_dirs();
    candidates(need).iter().filter_map(move |(name, index)| {
        dirs.iter()
            .map(|d| d.join(name))
            .find(|p| p.is_file())
            .map(|p| (p, *index))
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn files_for(need: Need) -> impl Iterator<Item = (PathBuf, i32)> {
    file_for(need).into_iter()
}

/// The file for a need: the first candidate that exists.
#[cfg(any(windows, target_os = "macos"))]
pub fn file_for(need: Need) -> Option<(PathBuf, i32)> {
    files_for(need).next()
}

/// The language fontconfig is asked for.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
fn fc_lang(need: Need) -> &'static str {
    match need {
        Need::Arabic => "ar",
        Need::Hebrew => "he",
        Need::Indic(lang) => lang,
        Need::Thai => "th",
        Need::Lao => "lo",
        Need::Khmer => "km",
        Need::Myanmar => "my",
        Need::Tibetan => "bo",
        Need::Mongolian => "mn",
        Need::Ethiopic => "am",
        Need::Armenian => "hy",
        Need::Georgian => "ka",
        Need::ChineseSimplified => "zh-cn",
        Need::ChineseTraditional => "zh-tw",
        Need::Japanese => "ja",
        Need::Korean => "ko",
        Need::General | Need::Latin => "en",
    }
}

/// Linux and the BSDs: ask fontconfig once for a language's best font.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn file_for(need: Need) -> Option<(PathBuf, i32)> {
    let lang = fc_lang(need);
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{file}\n%{index}", &format!(":lang={lang}")])
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let mut lines = text.lines();
    let file = PathBuf::from(lines.next()?);
    let index = lines
        .next()
        .and_then(|i| i.trim().parse().ok())
        .unwrap_or(0);
    file.is_file().then_some((file, index))
}

/// The most a fallback font file may be (the big CJK collections are ~20 MB).
const MAX_FONT_BYTES: u64 = 64 * 1024 * 1024;

fn load(path: &Path, index: i32) -> Option<Font> {
    let len = std::fs::metadata(path).ok()?.len();
    if len > MAX_FONT_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let name = path.file_stem()?.to_string_lossy().to_string();
    Font::from_bytes_with_index(&name, index, &bytes).ok()
}

/// Every font installed, by its names: read once, the first time a book is
/// set in a font of the reader's own (a worker thread's job, a fraction of a
/// second; most readers never need it).
fn installed() -> &'static fontdb::Database {
    static DB: std::sync::OnceLock<fontdb::Database> = std::sync::OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        db
    })
}

/// The family, as its files have it, that the system's font list calls
/// `name`. The list can leave a weight or width off ("Cooper" for "Cooper
/// Black", "Gill Sans" for "Gill Sans MT") or put one on ("Segoe UI Variable
/// Display"), so after the name itself it's the nearest longer one, then the
/// nearest shorter.
fn own_family<'a>(families: &[&'a str], name: &str) -> Option<&'a str> {
    let name = name.to_lowercase();
    let starts = |long: &str, short: &str| {
        long.strip_prefix(short)
            .is_some_and(|rest| rest.starts_with(' '))
    };
    let all = || families.iter().copied();
    all()
        .find(|f| f.to_lowercase() == name)
        .or_else(|| {
            all()
                .filter(|f| starts(&f.to_lowercase(), &name))
                .min_by_key(|f| f.len())
        })
        .or_else(|| {
            all()
                .filter(|f| starts(&name, &f.to_lowercase()))
                .max_by_key(|f| f.len())
        })
}

/// The installed face of the font called `name`, bold or italic as asked,
/// or the nearest it has (MuPDF then thickens or slants it).
fn own_face(name: &str, bold: bool, italic: bool) -> Option<fontdb::ID> {
    let db = installed();
    let families: Vec<&str> = db
        .faces()
        .flat_map(|f| &f.families)
        .map(|(n, _)| n.as_str())
        .collect();
    let family = own_family(&families, name)?;
    db.query(&fontdb::Query {
        families: &[fontdb::Family::Name(family)],
        weight: if bold {
            fontdb::Weight::BOLD
        } else {
            fontdb::Weight::NORMAL
        },
        stretch: fontdb::Stretch::Normal,
        style: if italic {
            fontdb::Style::Italic
        } else {
            fontdb::Style::Normal
        },
    })
}

/// Whether the font called `name` is here to set a book in.
pub fn has_own(name: &str) -> bool {
    own_face(name, false, false).is_some()
}

impl FontLoader for SystemFallback {
    /// Only the reader's own choice of font for books: any other name (one a
    /// book or PDF gives without the font) is substituted as MuPDF does.
    fn load_font(&self, name: &str, hints: FontHints) -> Option<Font> {
        let name = name.strip_prefix(kitab_core::OWN_FONT)?;
        let id = own_face(name, hints.bold, hints.italic)?;
        installed()
            .with_face_data(id, |bytes, index| {
                if bytes.len() as u64 > MAX_FONT_BYTES {
                    return None;
                }
                Font::from_bytes_with_index(name, i32::try_from(index).ok()?, bytes).ok()
            })
            .flatten()
    }

    fn load_cjk_font(&self, _name: &str, ordering: CjkFontOrdering, _serif: bool) -> Option<Font> {
        let (path, index) = file_for(need_for_ordering(ordering))?;
        load(&path, index)
    }

    fn load_fallback_font(&self, script: u32, language: u32, _hints: FontHints) -> Option<Font> {
        let need = need_for(script, language as fz_text_language);
        if need == Need::Latin {
            // Asked for a letter the book's font lacks, and not told which:
            // the first font with the rarer ones, as some lack them too.
            let has = |f: &Font| {
                "ẞẐ"
                    .chars()
                    .all(|c| f.encode_character(c as i32).is_ok_and(|g| g > 0))
            };
            let full = files_for(need)
                .filter_map(|(path, index)| load(&path, index))
                .find(has);
            if full.is_some() {
                return full;
            }
        }
        let (path, index) = file_for(need)?;
        load(&path, index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listed_font_is_found_by_its_files_name() {
        let all = [
            "Arial",
            "Arial Black",
            "Cooper Black",
            "Gill Sans Nova",
            "Gill Sans MT",
            "Segoe UI",
            "Segoe UI Variable",
        ];
        let find = |name: &str| own_family(&all, name);
        assert_eq!(find("arial"), Some("Arial"));
        assert_eq!(find("Cooper"), Some("Cooper Black"));
        assert_eq!(find("Gill Sans"), Some("Gill Sans MT"));
        assert_eq!(find("Segoe UI Variable Text"), Some("Segoe UI Variable"));
        assert_eq!(find("Ari"), None);
        assert_eq!(find("Georgia"), None);
    }

    #[test]
    fn scripts_map_to_needs() {
        assert_eq!(need_for(UCDN_SCRIPT_BENGALI, 0), Need::Indic("bn"));
        // Each Indic script asks for its own font on Linux.
        for (script, lang) in [
            (UCDN_SCRIPT_GUJARATI, "gu"),
            (UCDN_SCRIPT_TAMIL, "ta"),
            (UCDN_SCRIPT_GURMUKHI, "pa"),
            (UCDN_SCRIPT_DEVANAGARI, "hi"),
        ] {
            assert_eq!(fc_lang(need_for(script, 0)), lang);
        }
        assert_eq!(need_for(UCDN_SCRIPT_ARABIC, 0), Need::Arabic);
        assert_eq!(need_for(UCDN_SCRIPT_HAN, FZ_LANG_ja), Need::Japanese);
        assert_eq!(
            need_for(UCDN_SCRIPT_HAN, FZ_LANG_zh_Hant),
            Need::ChineseTraditional
        );
        assert_eq!(need_for(UCDN_SCRIPT_HAN, 0), Need::ChineseSimplified);
        assert_eq!(need_for(UCDN_SCRIPT_HANGUL, 0), Need::Korean);
    }

    /// On Windows every need the fixtures use has a font file that loads.
    #[cfg(windows)]
    #[test]
    fn windows_has_fonts_for_the_fixture_scripts() {
        for need in [
            Need::Arabic,
            Need::Hebrew,
            Need::Indic("bn"),
            Need::ChineseSimplified,
            Need::Japanese,
            Need::Korean,
        ] {
            let (path, index) = file_for(need).unwrap_or_else(|| panic!("{need:?}: no font file"));
            assert!(
                load(&path, index).is_some(),
                "{need:?}: {path:?} does not load"
            );
        }
    }
}
