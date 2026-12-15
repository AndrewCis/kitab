// SPDX-License-Identifier: AGPL-3.0-or-later

//! Theme files (`assets/themes/<id>.json`) and the built-in themes.

use crate::color::Rgba;
use serde::Deserialize;
use std::fmt;

/// Ids of the built-in themes, in the order Settings shows them.
pub const BUILTIN_IDS: [&str; 10] = [
    "dark", "gray", "light", "paper", "sand", "linen", "nord", "noctua", "vampire", "ink",
];

const BUILTIN_JSON: [(&str, &str); 10] = [
    ("dark", include_str!("../../../assets/themes/dark.json")),
    ("gray", include_str!("../../../assets/themes/gray.json")),
    ("light", include_str!("../../../assets/themes/light.json")),
    ("paper", include_str!("../../../assets/themes/paper.json")),
    ("sand", include_str!("../../../assets/themes/sand.json")),
    ("linen", include_str!("../../../assets/themes/linen.json")),
    ("nord", include_str!("../../../assets/themes/nord.json")),
    ("noctua", include_str!("../../../assets/themes/noctua.json")),
    (
        "vampire",
        include_str!("../../../assets/themes/vampire.json"),
    ),
    ("ink", include_str!("../../../assets/themes/ink.json")),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Dark,
    Light,
}

/// Every colour token in DESIGN.md § Colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Colors {
    pub bg: Rgba,
    /// The reflowed reading surface (books, Markdown): `bg` unless the
    /// theme gives its own.
    pub page: Rgba,
    pub panel: Rgba,
    pub desk: Rgba,
    pub raised: Rgba,
    pub hover: Rgba,
    pub line: Rgba,
    pub text: Rgba,
    pub read: Rgba,
    pub muted: Rgba,
    pub faint: Rgba,
    pub ring: Rgba,
    pub accent: Rgba,
    pub highlight: Rgba,
    pub ok: Rgba,
    pub warn: Rgba,
    pub bad: Rgba,
    pub scrim: Rgba,
}

impl Colors {
    /// Look a token up by its DESIGN.md name.
    pub fn get(&self, token: &str) -> Option<Rgba> {
        Some(match token {
            "bg" => self.bg,
            "page" => self.page,
            "panel" => self.panel,
            "desk" => self.desk,
            "raised" => self.raised,
            "hover" => self.hover,
            "line" => self.line,
            "text" => self.text,
            "read" => self.read,
            "muted" => self.muted,
            "faint" => self.faint,
            "ring" => self.ring,
            "accent" => self.accent,
            "highlight" => self.highlight,
            "ok" => self.ok,
            "warn" => self.warn,
            "bad" => self.bad,
            "scrim" => self.scrim,
            _ => return None,
        })
    }
}

/// One shadow layer, with CSS `box-shadow` semantics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub inset: bool,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Rgba,
}

impl Shadow {
    /// The `0 0 0 1px` ring layer, the only layer Ultra mode keeps.
    pub fn is_ring(&self) -> bool {
        !self.inset && self.x == 0.0 && self.y == 0.0 && self.blur == 0.0 && self.spread > 0.0
    }
}

/// Depth tokens (DESIGN.md § Depth tokens). Each is a stack of layers.
#[derive(Debug, Clone, PartialEq)]
pub struct Depth {
    pub elev: Vec<Shadow>,
    pub well: Vec<Shadow>,
    pub float: Vec<Shadow>,
    pub modal: Vec<Shadow>,
    pub sheet: Vec<Shadow>,
}

impl Depth {
    /// Ultra mode: every stack reduced to its 1px ring layer.
    pub fn ultra(&self) -> Depth {
        let ring = |v: &[Shadow]| v.iter().copied().filter(Shadow::is_ring).collect();
        Depth {
            elev: ring(&self.elev),
            well: ring(&self.well),
            float: ring(&self.float),
            modal: ring(&self.modal),
            sheet: ring(&self.sheet),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub appearance: Appearance,
    pub colors: Colors,
    pub depth: Depth,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ThemeError {
    Json(String),
    Color {
        token: String,
        value: String,
    },
    UnknownBuiltin(String),
    /// A user theme that parses but can't be used (a shadow too large).
    Invalid(String),
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ThemeError::Json(e) => write!(f, "theme file is not valid: {e}"),
            ThemeError::Color { token, value } => {
                write!(f, "token `{token}` has an invalid colour `{value}`")
            }
            ThemeError::UnknownBuiltin(id) => write!(f, "no built-in theme `{id}`"),
            ThemeError::Invalid(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for ThemeError {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTheme {
    id: String,
    name: String,
    appearance: Appearance,
    colors: RawColors,
    depth: RawDepth,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawColors {
    bg: String,
    #[serde(default)]
    page: Option<String>,
    panel: String,
    desk: String,
    raised: String,
    hover: String,
    line: String,
    text: String,
    read: String,
    muted: String,
    faint: String,
    ring: String,
    accent: String,
    highlight: String,
    ok: String,
    warn: String,
    bad: String,
    scrim: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawShadow {
    inset: bool,
    x: f32,
    y: f32,
    blur: f32,
    spread: f32,
    color: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDepth {
    elev: Vec<RawShadow>,
    well: Vec<RawShadow>,
    float: Vec<RawShadow>,
    modal: Vec<RawShadow>,
    sheet: Vec<RawShadow>,
}

fn color(token: &str, value: &str) -> Result<Rgba, ThemeError> {
    Rgba::parse(value).ok_or_else(|| ThemeError::Color {
        token: token.to_string(),
        value: value.to_string(),
    })
}

fn shadows(token: &str, raw: Vec<RawShadow>) -> Result<Vec<Shadow>, ThemeError> {
    raw.into_iter()
        .map(|s| {
            Ok(Shadow {
                inset: s.inset,
                x: s.x,
                y: s.y,
                blur: s.blur,
                spread: s.spread,
                color: color(token, &s.color)?,
            })
        })
        .collect()
}

impl Theme {
    /// Parse a theme file. User themes go through the same path, so bad input
    /// is an error, never a panic.
    pub fn from_json(json: &str) -> Result<Theme, ThemeError> {
        let raw: RawTheme =
            serde_json::from_str(json).map_err(|e| ThemeError::Json(e.to_string()))?;
        let c = raw.colors;
        let bg = color("bg", &c.bg)?;
        let colors = Colors {
            bg,
            page: match &c.page {
                Some(v) => color("page", v)?,
                None => bg,
            },
            panel: color("panel", &c.panel)?,
            desk: color("desk", &c.desk)?,
            raised: color("raised", &c.raised)?,
            hover: color("hover", &c.hover)?,
            line: color("line", &c.line)?,
            text: color("text", &c.text)?,
            read: color("read", &c.read)?,
            muted: color("muted", &c.muted)?,
            faint: color("faint", &c.faint)?,
            ring: color("ring", &c.ring)?,
            accent: color("accent", &c.accent)?,
            highlight: color("highlight", &c.highlight)?,
            ok: color("ok", &c.ok)?,
            warn: color("warn", &c.warn)?,
            bad: color("bad", &c.bad)?,
            scrim: color("scrim", &c.scrim)?,
        };
        let d = raw.depth;
        let depth = Depth {
            elev: shadows("elev", d.elev)?,
            well: shadows("well", d.well)?,
            float: shadows("float", d.float)?,
            modal: shadows("modal", d.modal)?,
            sheet: shadows("sheet", d.sheet)?,
        };
        Ok(Theme {
            id: raw.id,
            name: raw.name,
            appearance: raw.appearance,
            colors,
            depth,
        })
    }
}

/// Put in the themes folder when it is made: a theme to copy from. Saved as
/// `.txt`, so it isn't a theme itself until copied to a `.json` name.
pub const USER_THEME_SAMPLE: &str = r##"{
  "name": "My theme",
  "appearance": "dark",
  "base": "nord",
  "colors": {
    "accent": "#E0A86B",
    "bg": "#2B2A33"
  }
}

Copy this file to a name of your own ending in .json (letters, digits, - and _),
change it, then press Reload in Settings > Appearance.

"appearance" is "dark" or "light". "base" is the built-in theme any colour you
leave out comes from: dark, gray, light, paper, sand, linen, nord, noctua,
vampire or ink. Without it, Dark or Light.

Colours: bg, page, panel, desk, raised, hover, line, text, read, muted, faint, ring,
accent, highlight, ok, warn, bad, scrim. Write "#RRGGBB", "#RGB",
"#RRGGBBAA" or "rgba(r,g,b,a)". What each one colours:
https://github.com/t21dev/kitab/blob/main/docs/THEMES.md
"##;

/// A theme file of the user's own (`themes/*.json` in the data folder).
/// Unlike a built-in it may leave things out: any colour it doesn't give,
/// and its depth, come from `base` (a built-in id; `dark` or `light` by its
/// appearance when it names none). `id` is the caller's (from the file
/// name); the file's own `id`, if any, is ignored. Bad input is an error,
/// never a panic, and shadows are kept within reason so a file can't make
/// drawing slow.
pub fn user_theme(json: &str, id: &str, fallback_name: &str) -> Result<Theme, ThemeError> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RawUser {
        #[serde(default)]
        #[allow(dead_code)]
        id: Option<String>,
        name: Option<String>,
        appearance: Appearance,
        base: Option<String>,
        #[serde(default)]
        colors: RawUserColors,
        depth: Option<RawDepth>,
    }
    #[derive(Deserialize, Default)]
    #[serde(deny_unknown_fields)]
    struct RawUserColors {
        bg: Option<String>,
        page: Option<String>,
        panel: Option<String>,
        desk: Option<String>,
        raised: Option<String>,
        hover: Option<String>,
        line: Option<String>,
        text: Option<String>,
        read: Option<String>,
        muted: Option<String>,
        faint: Option<String>,
        ring: Option<String>,
        accent: Option<String>,
        highlight: Option<String>,
        ok: Option<String>,
        warn: Option<String>,
        bad: Option<String>,
        scrim: Option<String>,
    }
    const MAX_SHADOWS: usize = 8;
    const MAX_OFFSET: f32 = 200.0;

    let raw: RawUser = serde_json::from_str(json).map_err(|e| ThemeError::Json(e.to_string()))?;
    let base_id = raw.base.as_deref().unwrap_or(match raw.appearance {
        Appearance::Dark => "dark",
        Appearance::Light => "light",
    });
    let base = builtin(base_id)?;
    let b = &base.colors;
    let c = raw.colors;
    let pick = |token: &str, v: Option<String>, dflt: Rgba| match v {
        Some(v) => color(token, &v),
        None => Ok(dflt),
    };
    // A theme that gives `bg` but no `page` reads on its own `bg`, as
    // before `page` existed; one that gives neither keeps its base's.
    let bg = pick("bg", c.bg.clone(), b.bg)?;
    let page_dflt = if c.bg.is_some() { bg } else { b.page };
    let colors = Colors {
        bg,
        page: pick("page", c.page, page_dflt)?,
        panel: pick("panel", c.panel, b.panel)?,
        desk: pick("desk", c.desk, b.desk)?,
        raised: pick("raised", c.raised, b.raised)?,
        hover: pick("hover", c.hover, b.hover)?,
        line: pick("line", c.line, b.line)?,
        text: pick("text", c.text, b.text)?,
        read: pick("read", c.read, b.read)?,
        muted: pick("muted", c.muted, b.muted)?,
        faint: pick("faint", c.faint, b.faint)?,
        ring: pick("ring", c.ring, b.ring)?,
        accent: pick("accent", c.accent, b.accent)?,
        highlight: pick("highlight", c.highlight, b.highlight)?,
        ok: pick("ok", c.ok, b.ok)?,
        warn: pick("warn", c.warn, b.warn)?,
        bad: pick("bad", c.bad, b.bad)?,
        scrim: pick("scrim", c.scrim, b.scrim)?,
    };
    let depth = match raw.depth {
        None => base.depth.clone(),
        Some(d) => {
            let depth = Depth {
                elev: shadows("elev", d.elev)?,
                well: shadows("well", d.well)?,
                float: shadows("float", d.float)?,
                modal: shadows("modal", d.modal)?,
                sheet: shadows("sheet", d.sheet)?,
            };
            for (token, list) in [
                ("elev", &depth.elev),
                ("well", &depth.well),
                ("float", &depth.float),
                ("modal", &depth.modal),
                ("sheet", &depth.sheet),
            ] {
                if list.len() > MAX_SHADOWS {
                    return Err(ThemeError::Invalid(format!(
                        "`{token}` has {} shadows; at most {MAX_SHADOWS}",
                        list.len()
                    )));
                }
                let sane = |v: f32| v.is_finite() && v.abs() <= MAX_OFFSET;
                if list.iter().any(|s| {
                    !(sane(s.x) && sane(s.y) && sane(s.blur) && sane(s.spread)) || s.blur < 0.0
                }) {
                    return Err(ThemeError::Invalid(format!(
                        "a `{token}` shadow is out of range (each value within ±{MAX_OFFSET}, blur not negative)"
                    )));
                }
            }
            depth
        }
    };
    let name: String = raw
        .name
        .map(|n| {
            n.trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(40)
                .collect()
        })
        .filter(|n: &String| !n.is_empty())
        .unwrap_or_else(|| fallback_name.chars().take(40).collect());
    Ok(Theme {
        id: id.to_string(),
        name,
        appearance: raw.appearance,
        colors,
        depth,
    })
}

/// Load one built-in theme by id.
pub fn builtin(id: &str) -> Result<Theme, ThemeError> {
    let json = BUILTIN_JSON
        .iter()
        .find(|(k, _)| *k == id)
        .map(|(_, j)| *j)
        .ok_or_else(|| ThemeError::UnknownBuiltin(id.to_string()))?;
    Theme::from_json(json)
}

/// Load all built-in themes, in Settings order.
pub fn builtin_all() -> Result<Vec<Theme>, ThemeError> {
    BUILTIN_IDS.iter().map(|id| builtin(id)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{accent_for_contrast, contrast_ratio};

    fn themes() -> Vec<Theme> {
        builtin_all().expect("built-in themes must parse")
    }

    #[test]
    fn all_builtins_parse_with_matching_ids() {
        for (id, t) in BUILTIN_IDS.iter().zip(themes()) {
            assert_eq!(*id, t.id);
        }
    }

    // DESIGN.md § Colour: text and read ≥ 7:1 on bg, muted ≥ 4.5:1, faint
    // ≥ 4.5:1 on bg and panel, accent ≥ 3:1 as a mark.
    #[test]
    fn contrast_rules_hold_for_every_theme() {
        let mut failures = Vec::new();
        for t in themes() {
            let c = &t.colors;
            let checks = [
                ("text on bg", c.text, c.bg, 7.0),
                ("read on bg", c.read, c.bg, 7.0),
                ("muted on bg", c.muted, c.bg, 4.5),
                ("faint on bg", c.faint, c.bg, 4.5),
                ("faint on panel", c.faint, c.panel, 4.5),
                ("accent mark on bg", c.accent, c.bg, 3.0),
            ];
            for (what, fg, bg, need) in checks {
                let got = contrast_ratio(fg, bg);
                if got < need {
                    failures.push(format!("{}: {what} is {got:.2}:1, needs {need}:1", t.id));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    // Accent used as text goes through the accent maths and must reach 4.5:1.
    #[test]
    fn accent_as_text_reaches_four_point_five() {
        for t in themes() {
            let text = accent_for_contrast(t.colors.accent, t.colors.bg, 4.5);
            assert!(contrast_ratio(text, t.colors.bg) >= 4.5, "{}: {text}", t.id);
        }
    }

    #[test]
    fn ultra_keeps_only_rings() {
        for t in themes() {
            let u = t.depth.ultra();
            for stack in [&u.elev, &u.float, &u.modal, &u.sheet] {
                assert_eq!(stack.len(), 1, "{}", t.id);
                assert!(stack[0].is_ring());
            }
        }
    }

    #[test]
    fn a_user_theme_fills_what_it_leaves_out_from_its_base() {
        let t = user_theme(
            r##"{"name": "Mine", "appearance": "dark", "base": "nord",
                "colors": {"accent": "#ff8800", "bg": "rgba(10,20,30,1)"}}"##,
            "user:mine",
            "mine",
        )
        .unwrap();
        let nord = builtin("nord").unwrap();
        assert_eq!(t.id, "user:mine");
        assert_eq!(t.name, "Mine");
        assert_eq!(t.colors.accent, Rgba::parse("#ff8800").unwrap());
        assert_eq!(t.colors.text, nord.colors.text);
        assert_eq!(t.depth, nord.depth);
        // No base: the built-in of its appearance; no name: the file's.
        let t = user_theme(r#"{"appearance": "light"}"#, "user:x", "x").unwrap();
        assert_eq!(t.colors, builtin("light").unwrap().colors);
        assert_eq!(t.name, "x");
        // Every built-in still parses as a user theme.
        assert!(themes().iter().all(|t| t.colors.page == t.colors.bg));
        for id in BUILTIN_IDS {
            let json = BUILTIN_JSON.iter().find(|(k, _)| *k == id).unwrap().1;
            assert!(user_theme(json, "user:copy", id).is_ok(), "{id}");
        }
    }

    #[test]
    fn page_is_bg_unless_a_theme_gives_its_own() {
        let user = |colors: &str| {
            let json = format!(r#"{{"appearance": "dark", "colors": {colors}}}"#);
            user_theme(&json, "user:p", "p").unwrap().colors
        };
        let bg = Rgba::parse("#101010").unwrap();
        let page = Rgba::parse("#F4ECD8").unwrap();
        // Only bg: the page follows it, as before `page` existed.
        let c = user(r##"{"bg": "#101010"}"##);
        assert_eq!((c.bg, c.page), (bg, bg));
        // Only page: the chrome keeps the base's bg.
        let c = user(r##"{"page": "#F4ECD8"}"##);
        assert_eq!((c.bg, c.page), (builtin("dark").unwrap().colors.bg, page));
        let c = user(r##"{"bg": "#101010", "page": "#F4ECD8"}"##);
        assert_eq!((c.bg, c.page), (bg, page));
        assert_eq!(c.get("page"), Some(page));
        // A built-in-style file may give it too.
        let mut v: serde_json::Value = serde_json::from_str(BUILTIN_JSON[0].1).unwrap();
        v["colors"]["page"] = "#F4ECD8".into();
        let t = Theme::from_json(&v.to_string()).unwrap();
        assert_eq!(t.colors.page, page);
        assert_ne!(t.colors.bg, page);
        // A bad page colour is an error, never a panic.
        assert!(
            user_theme(
                r#"{"appearance": "dark", "colors": {"page": "nope"}}"#,
                "user:b",
                "b"
            )
            .is_err()
        );
    }

    #[test]
    fn the_sample_theme_loads() {
        let json = &USER_THEME_SAMPLE[..USER_THEME_SAMPLE
            .find(
                "}

",
            )
            .unwrap()
            + 1];
        let t = user_theme(json, "user:sample", "sample").unwrap();
        assert_eq!(t.name, "My theme");
    }

    #[test]
    fn a_bad_user_theme_is_an_error_not_a_panic() {
        for bad in [
            "",
            "{",
            "[]",
            r#"{"appearance": "dim"}"#,
            r#"{"name": "No appearance"}"#,
            r#"{"appearance": "dark", "base": "nope"}"#,
            r#"{"appearance": "dark", "colors": {"bg": "blue-ish"}}"#,
            r##"{"appearance": "dark", "colors": {"bgg": "#000"}}"##,
            r#"{"appearance": "dark", "colors": {"bg": 5}}"#,
            r#"{"appearance": "dark", "depth": {"elev": [], "well": [], "float": [], "modal": []}}"#,
            r##"{"appearance": "dark", "depth": {"elev": [{"inset": false, "x": 0, "y": 0, "blur": 1e30, "spread": 0, "color": "#000"}], "well": [], "float": [], "modal": [], "sheet": []}}"##,
            r##"{"appearance": "dark", "depth": {"elev": [{"inset": false, "x": 0, "y": 0, "blur": -4, "spread": 0, "color": "#000"}], "well": [], "float": [], "modal": [], "sheet": []}}"##,
        ] {
            assert!(user_theme(bad, "user:bad", "bad").is_err(), "{bad}");
        }
        // The shadow checks themselves (the colour is fine).
        let shadow = |blur: &str| {
            format!(
                r##"{{"appearance": "dark", "depth": {{"elev": [{{"inset": false, "x": 0, "y": 0, "blur": {blur}, "spread": 0, "color": "#000"}}], "well": [], "float": [], "modal": [], "sheet": []}}}}"##
            )
        };
        assert!(user_theme(&shadow("4"), "user:ok", "ok").is_ok());
        for bad in ["1e30", "-4", "201"] {
            assert!(
                matches!(
                    user_theme(&shadow(bad), "user:b", "b"),
                    Err(ThemeError::Invalid(_))
                ),
                "{bad}"
            );
        }
        let many = format!(
            r#"{{"appearance": "dark", "depth": {{"elev": [{}], "well": [], "float": [], "modal": [], "sheet": []}}}}"#,
            [r##"{"inset": false, "x": 0, "y": 0, "blur": 1, "spread": 0, "color": "#000"}"##; 9]
                .join(",")
        );
        assert!(matches!(
            user_theme(&many, "user:b", "b"),
            Err(ThemeError::Invalid(_))
        ));
    }

    #[test]
    fn bad_input_is_an_error_not_a_panic() {
        assert!(matches!(Theme::from_json("{"), Err(ThemeError::Json(_))));
        let dark = include_str!("../../../assets/themes/dark.json").replace("#141415", "#nothex");
        assert!(matches!(
            Theme::from_json(&dark),
            Err(ThemeError::Color { .. })
        ));
        assert!(builtin("solarized").is_err());
    }

    /// DESIGN.md and the theme files must agree (AGENTS.md: docs and code never
    /// disagree). Change both in the same commit.
    #[test]
    fn design_md_table_matches_theme_files() {
        let design = include_str!("../../../DESIGN.md");
        let section = design
            .split("### Surface and text tokens")
            .nth(1)
            .and_then(|s| s.split("### Accent").next())
            .expect("DESIGN.md has the colour table");
        let themes = themes();
        let mut rows = 0;
        for line in section.lines() {
            let Some(rest) = line.strip_prefix("| `") else {
                continue;
            };
            let cells: Vec<&str> = rest
                .split('|')
                .map(|c| c.trim().trim_matches('`'))
                .collect();
            let token = cells[0];
            for (i, t) in themes.iter().enumerate() {
                let want = Rgba::parse(cells[i + 1]).expect("DESIGN.md colour parses");
                let got = t.colors.get(token).expect("DESIGN.md token is known");
                assert_eq!(got.to_string(), want.to_string(), "{}.{token}", t.id);
            }
            rows += 1;
        }
        assert_eq!(rows, 17, "DESIGN.md lists 17 colour tokens");
    }
}
