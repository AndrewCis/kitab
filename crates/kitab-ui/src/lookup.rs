// SPDX-License-Identifier: AGPL-3.0-or-later

//! Look up the selected text on the web (GitHub #35, #33): the page menu
//! lists the sites turned on in Settings › Reading › Look up, and each opens
//! the browser at that site with the text. Nothing is fetched by Kitab
//! itself and nothing is translated on the computer: the browser does it.

/// A site the selection can be looked up on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Site {
    Wikipedia,
    Wiktionary,
    Google,
    DuckDuckGo,
    Bing,
    GoogleTranslate,
    DeepL,
}

impl Site {
    /// In the order the menu and Settings list them.
    pub const ALL: [Site; 7] = [
        Site::Wikipedia,
        Site::Wiktionary,
        Site::Google,
        Site::DuckDuckGo,
        Site::Bing,
        Site::GoogleTranslate,
        Site::DeepL,
    ];

    /// The name in settings.json.
    pub fn id(self) -> &'static str {
        match self {
            Site::Wikipedia => "wikipedia",
            Site::Wiktionary => "wiktionary",
            Site::Google => "google",
            Site::DuckDuckGo => "duckduckgo",
            Site::Bing => "bing",
            Site::GoogleTranslate => "google-translate",
            Site::DeepL => "deepl",
        }
    }

    pub fn from_id(id: &str) -> Option<Site> {
        Site::ALL.into_iter().find(|s| s.id() == id)
    }

    /// The menu item's text.
    pub fn label(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Site::Wikipedia => tr("Wikipedia"),
            Site::Wiktionary => tr("Wiktionary (dictionary)"),
            Site::Google => "Google",
            Site::DuckDuckGo => "DuckDuckGo",
            Site::Bing => "Bing",
            Site::GoogleTranslate => tr("Translate with Google"),
            Site::DeepL => tr("Translate with DeepL"),
        }
    }

    /// The site's logo (`assets/icons/brand`).
    pub fn logo(self) -> crate::menu::Logo {
        use crate::menu::Logo;
        match self {
            Site::Google => Logo::Color("icons/brand/google.svg"),
            Site::Wikipedia => Logo::Mono("icons/brand/wikipedia.svg", None),
            Site::Wiktionary => Logo::Mono("icons/brand/wiktionary.svg", None),
            Site::DuckDuckGo => Logo::Mono("icons/brand/duckduckgo.svg", Some(0xDE5833)),
            Site::Bing => Logo::Mono("icons/brand/bing.svg", Some(0x258FFA)),
            Site::GoogleTranslate => Logo::Mono("icons/brand/google-translate.svg", Some(0x4285F4)),
            // Its navy wouldn't show on a dark theme.
            Site::DeepL => Logo::Mono("icons/brand/deepl.svg", None),
        }
    }

    /// Wikipedia and Wiktionary can show in a card inside Kitab (Settings ›
    /// Reading › Look up › Show inside Kitab); the rest open in the browser.
    pub fn in_kitab(self) -> bool {
        matches!(self, Site::Wikipedia | Site::Wiktionary)
    }

    /// The licence line under the card's text.
    pub fn credit(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Site::Wikipedia => tr("From Wikipedia · CC BY-SA 4.0"),
            Site::Wiktionary => tr("From Wiktionary · CC BY-SA 4.0"),
            _ => "",
        }
    }

    /// Translation sites take more text than searches do.
    fn translates(self) -> bool {
        matches!(self, Site::GoogleTranslate | Site::DeepL)
    }

    /// The page for `text`, with Wikipedia and Wiktionary in `lang` and
    /// translations into it (a code from [`LANGUAGES`]).
    pub fn url(self, text: &str, lang: &str) -> String {
        let q = encode(&query(text, if self.translates() { 1500 } else { 300 }));
        let wiki = lang.split('-').next().unwrap_or("en");
        match self {
            Site::Wikipedia => format!("https://{wiki}.wikipedia.org/w/index.php?search={q}"),
            Site::Wiktionary => format!("https://{wiki}.wiktionary.org/w/index.php?search={q}"),
            Site::Google => format!("https://www.google.com/search?q={q}"),
            Site::DuckDuckGo => format!("https://duckduckgo.com/?q={q}"),
            Site::Bing => format!("https://www.bing.com/search?q={q}"),
            Site::GoogleTranslate => {
                format!("https://translate.google.com/?sl=auto&tl={lang}&text={q}&op=translate")
            }
            Site::DeepL => format!(
                "https://www.deepl.com/translator#auto/{}/{q}",
                lang.to_ascii_lowercase()
            ),
        }
    }
}

/// The sites on until the user changes them.
pub fn default_sites() -> Vec<String> {
    [
        Site::Wikipedia,
        Site::Wiktionary,
        Site::Google,
        Site::GoogleTranslate,
    ]
    .into_iter()
    .map(|s| s.id().to_string())
    .collect()
}

/// The sites turned on, in menu order (unknown names in the file are
/// skipped).
pub fn enabled(ids: &[String]) -> Vec<Site> {
    Site::ALL
        .into_iter()
        .filter(|s| ids.iter().any(|id| id == s.id()))
        .collect()
}

/// Languages to look up in and translate into: the code Google Translate
/// takes (Wikipedia's is the part before a "-") and the name in itself.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("ar", "العربية"),
    ("bn", "বাংলা"),
    ("de", "Deutsch"),
    ("el", "Ελληνικά"),
    ("en", "English"),
    ("es", "Español"),
    ("fa", "فارسی"),
    ("fr", "Français"),
    ("he", "עברית"),
    ("hi", "हिन्दी"),
    ("id", "Bahasa Indonesia"),
    ("it", "Italiano"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("ms", "Bahasa Melayu"),
    ("nl", "Nederlands"),
    ("pl", "Polski"),
    ("pt", "Português"),
    ("ru", "Русский"),
    ("sv", "Svenska"),
    ("ta", "தமிழ்"),
    ("th", "ไทย"),
    ("tr", "Türkçe"),
    ("uk", "Українська"),
    ("ur", "اردو"),
    ("vi", "Tiếng Việt"),
    ("zh-CN", "中文（简体）"),
    ("zh-TW", "中文（繁體）"),
];

/// The language a setting means: one from [`LANGUAGES`], or for "" (the
/// default) the computer's own, else English.
pub fn language(setting: &str) -> &'static str {
    if let Some((code, _)) = LANGUAGES.iter().find(|(c, _)| *c == setting) {
        return code;
    }
    sys_locale::get_locales()
        .find_map(|tag| match_tag(&tag))
        .unwrap_or("en")
}

/// The language name for Settings: "System (English)" for the default.
pub fn language_label(setting: &str) -> String {
    let name = |code: &str| {
        LANGUAGES
            .iter()
            .find(|(c, _)| *c == code)
            .map_or("English", |(_, n)| n)
    };
    if setting.is_empty() {
        format!("{} ({})", crate::i18n::tr("System"), name(language("")))
    } else {
        name(language(setting)).to_string()
    }
}

/// [`LANGUAGES`]' code for a system language tag ("pt-BR", "zh_Hant_TW").
fn match_tag(tag: &str) -> Option<&'static str> {
    let tag = tag.replace('_', "-").to_ascii_lowercase();
    let mut parts = tag.split('-');
    let base = parts.next()?;
    if base == "zh" {
        let rest: Vec<&str> = parts.collect();
        let traditional = rest
            .iter()
            .any(|p| matches!(*p, "hant" | "tw" | "hk" | "mo"))
            && !rest.contains(&"hans");
        return Some(if traditional { "zh-TW" } else { "zh-CN" });
    }
    LANGUAGES
        .iter()
        .map(|(c, _)| *c)
        .find(|c| c.eq_ignore_ascii_case(base))
}

/// The selection as one line, at most `max` characters (cut at a word).
fn query(text: &str, max: usize) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max {
        return one;
    }
    let cut: String = one.chars().take(max).collect();
    match cut.rfind(' ') {
        Some(at) if at > 0 => cut[..at].to_string(),
        _ => cut,
    }
}

/// Percent-encoding for a URL's query or fragment: letters, digits and
/// `-._~` as they are, every other byte of the UTF-8 as %XX.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_site_gets_the_text_safely_encoded() {
        assert_eq!(
            Site::Wikipedia.url("Alan  Turing\n", "en"),
            "https://en.wikipedia.org/w/index.php?search=Alan%20Turing"
        );
        assert_eq!(
            Site::Wiktionary.url("café", "fr"),
            "https://fr.wiktionary.org/w/index.php?search=caf%C3%A9"
        );
        assert_eq!(
            Site::Google.url("a&b=c #d", "en"),
            "https://www.google.com/search?q=a%26b%3Dc%20%23d"
        );
        assert_eq!(
            Site::GoogleTranslate.url("hola", "bn"),
            "https://translate.google.com/?sl=auto&tl=bn&text=hola&op=translate"
        );
        assert_eq!(
            Site::DeepL.url("a/b", "zh-CN"),
            "https://www.deepl.com/translator#auto/zh-cn/a%2Fb"
        );
        // Wikipedia's subdomain is the language without its region.
        assert!(
            Site::Wikipedia
                .url("x", "zh-TW")
                .starts_with("https://zh.wikipedia.org/")
        );
    }

    #[test]
    fn long_selections_are_cut_at_a_word() {
        let long = "word ".repeat(200);
        let q = query(&long, 300);
        assert!(q.len() <= 300);
        assert!(q.ends_with("word"));
        assert_eq!(query("one two", 300), "one two");
    }

    #[test]
    fn sites_and_languages_come_from_their_names() {
        for s in Site::ALL {
            assert_eq!(Site::from_id(s.id()), Some(s));
        }
        assert_eq!(
            enabled(&["bing".into(), "nonsense".into(), "wikipedia".into()]),
            vec![Site::Wikipedia, Site::Bing]
        );
        assert_eq!(enabled(&default_sites()).len(), 4);
        assert_eq!(language("ja"), "ja");
        assert_eq!(match_tag("pt-BR"), Some("pt"));
        assert_eq!(match_tag("zh_Hant_TW"), Some("zh-TW"));
        assert_eq!(match_tag("zh-CN"), Some("zh-CN"));
        assert_eq!(match_tag("xx"), None);
    }
}
