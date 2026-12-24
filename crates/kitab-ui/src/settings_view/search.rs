// SPDX-License-Identifier: AGPL-3.0-or-later

//! Search in Settings: every setting by its title, with a few other words
//! people might type for it. Typing in the rail's field lists the matches in
//! place of the section; picking one opens its section.

use super::Section;
use crate::icons::icon;
use crate::shell::Workspace;
use crate::style::Style;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    WeakEntity, div, px, svg,
};

/// (section, title, other words to match).
const INDEX: &[(Section, &str, &str)] = &[
    (
        Section::Appearance,
        "Layout",
        "tabs side top sidebar arrangement",
    ),
    (
        Section::Appearance,
        "Theme",
        "dark light sepia colour color mode night",
    ),
    (
        Section::Appearance,
        "Accent",
        "colour color highlight custom hex",
    ),
    (
        Section::Appearance,
        "Density",
        "compact dense standard spacing size",
    ),
    (
        Section::Appearance,
        "Interface size",
        "scale zoom bigger smaller dpi 125 150 200 text size ui",
    ),
    (
        Section::Appearance,
        "Messages",
        "toast notification popup position top bottom left right centre center",
    ),
    (Section::Appearance, "Tabs", "tab bar"),
    (
        Section::Appearance,
        "The + button",
        "new tab plus open file home",
    ),
    (
        Section::Appearance,
        "Show arrows when tabs don\u{2019}t fit",
        "tab scroll arrows chevron overflow left right buttons",
    ),
    (
        Section::Appearance,
        "Show how many tabs are open",
        "tab count number badge",
    ),
    (
        Section::Appearance,
        "Limit open tabs",
        "maximum max number of tabs too many close oldest",
    ),
    (
        Section::Appearance,
        "Limit remembered tabs",
        "maximum max number of tabs session restore startup reopen",
    ),
    (Section::Appearance, "Sidebar", "side panel contents"),
    (
        Section::Appearance,
        "Show the sidebar when you point at it",
        "sidebar hover peek slide auto hide autohide overlay pointer edge reveal",
    ),
    (
        Section::RightClick,
        "Right-click menu",
        "context menu right click page menu items hide show customize remove json csv log env editor",
    ),
    (
        Section::Appearance,
        "Menu bar",
        "menubar file edit view go tools help classic alt menus",
    ),
    (
        Section::Appearance,
        "Quick dock",
        "dock toolbar bottom top left right position",
    ),
    (Section::Appearance, "Compact dock", "dock small"),
    (
        Section::Appearance,
        "The dock while reading",
        "dock fade hide transparent see-through dim auto-hide idle",
    ),
    (
        Section::Appearance,
        "Toolbar",
        "title bar buttons dock print password rotate bookmark zoom find more",
    ),
    (
        Section::Appearance,
        "Animations",
        "motion reduce transitions",
    ),
    (Section::Appearance, "Flat surfaces", "shadows depth"),
    (
        Section::Reading,
        "Page navigator",
        "scrubber stepper counter hidden slider page number go to",
    ),
    (Section::Reading, "Page corners", "rounded square pages"),
    (
        Section::Reading,
        "Show the scroll bar",
        "scrollbar scrolling",
    ),
    (
        Section::Reading,
        "Smooth scrolling",
        "glide wheel mouse animation scroll inertia fluid refresh rate hz 120 144 165 fps frames distance speed step notch far accelerate acceleration faster speed up long page track dock dial direction reverse invert",
    ),
    (
        Section::Reading,
        "New documents open at",
        "zoom fit width fit page actual size default open maximized whole page size",
    ),
    (
        Section::Reading,
        "Read aloud",
        "speech speak voice narrator text to speech tts listen speed rate tone pitch dictation audio",
    ),
    (
        Section::Reading,
        "Markdown typeface",
        "font face serif sans mono system markdown text other own custom installed typeface family",
    ),
    (
        Section::Reading,
        "Markdown text size",
        "font size bigger larger smaller zoom scale markdown md text readable vision",
    ),
    (
        Section::Reading,
        "Code colours",
        "markdown syntax highlighting",
    ),
    (
        Section::Reading,
        "Code font",
        "monospace mono typeface consolas menlo cascadia fira editor markdown",
    ),
    (
        Section::Reading,
        "Text file font",
        "text txt json log ini env editor typeface size monospace",
    ),
    (
        Section::Reading,
        "Page colour",
        "dark mode night invert colours colors pdf comic djvu sepia theme paper eye strain shift+i toggle shortcut custom own colour color background hex cream",
    ),
    (
        Section::Reading,
        "Comics",
        "manga right to left rtl japanese page order gap webtoon manhwa manhua strip seam space between pages chapter next chapter series season volume go straight on continue",
    ),
    (
        Section::Reading,
        "Turning pages",
        "mouse wheel whole page flip turn next previous notch click tap touch zones edges left right middle comics full page focus mode double click accidental",
    ),
    (
        Section::Reading,
        "Pages side by side",
        "two pages book view spread double facing single page gap spine new documents open in side-by-side",
    ),
    (
        Section::Home,
        "When Kitab starts",
        "startup start up launch open restore session tabs last file reopen",
    ),
    (
        Section::Appearance,
        "Your own themes",
        "custom theme user own json file folder colours colors import reload obsidian",
    ),
    (
        Section::Appearance,
        "Match the system's light or dark mode",
        "theme automatic follow system dark light mode os appearance night",
    ),
    (
        Section::Reading,
        "Books",
        "epub typeface font line spacing margins ebook",
    ),
    (
        Section::Reading,
        "Typeface",
        "font serif sans books epub other own custom installed family",
    ),
    (Section::Reading, "Line spacing", "books leading"),
    (Section::Reading, "Margins", "books width"),
    (
        Section::Reading,
        "Space around the pages",
        "books epub mobi gap edge border padding wasted space margins outside window fill",
    ),
    (
        Section::Reading,
        "Status bar",
        "file size pages word count reading time paper size position zoom path folder location",
    ),
    (
        Section::Reading,
        "File path",
        "status bar path folder location where file",
    ),
    (
        Section::Reading,
        "Show the markup tools",
        "drawing annotate highlight pen ink",
    ),
    (
        Section::Reading,
        "Private reading",
        "private incognito clean slate history remember forget recent tabs session privacy",
    ),
    (
        Section::Reading,
        "Link previews",
        "link preview citation reference figure table right click card peek hover go there pdf",
    ),
    (
        Section::Reading,
        "Look up",
        "look up lookup search web google duckduckgo bing wikipedia wiktionary dictionary define definition translate translation deepl selection right click menu language",
    ),
    (
        Section::Reading,
        "Sharper text",
        "sharper darker bolder text blurry sharp crisp thin light faint letters contrast pdf xps adobe edge",
    ),
    (
        Section::Reading,
        "Focus mode",
        "minimal distraction free hide tabs sidebar dock navigator full screen fullscreen taskbar whole screen corner buttons exit",
    ),
    (
        Section::Home,
        "Layout",
        "home covers list grid view books shelf",
    ),
    (
        Section::Home,
        "Cover size",
        "home small medium large thumbnails covers",
    ),
    (
        Section::Home,
        "Reading stats",
        "home streak today week time",
    ),
    (Section::Home, "Continue reading", "home in progress resume"),
    (
        Section::Home,
        "Reading progress",
        "home progress bar percent read hide covers list",
    ),
    (
        Section::Home,
        "Show file names",
        "home file name filename title display card label",
    ),
    (
        Section::Library,
        "Watched folders",
        "folder scan library add",
    ),
    (
        Section::FileTypes,
        "Default app",
        "file types associations open with pdf epub default",
    ),
    (
        Section::FileTypes,
        "File icons",
        "icon style document icons modern dark outline classic tile glyph symbol file manager explorer finder",
    ),
    (Section::FileTypes, "Thumbnails", "explorer preview icons"),
    (
        Section::FileTypes,
        "Remove Kitab's file types",
        "unregister",
    ),
    (
        Section::Shortcuts,
        "Keyboard shortcuts",
        "keys keymap hotkeys bindings change customise customize rebind remap conflict",
    ),
    (Section::Shortcuts, "Your own keys", "keymap custom json"),
    (
        Section::Signing,
        "Trusted certificates",
        "signatures sign certificate trust",
    ),
    (Section::Advanced, "Clear cached pages", "memory cache ram"),
    (Section::Advanced, "Welcome guide", "help tutorial sample"),
    (
        Section::Advanced,
        "Restore default settings",
        "reset defaults",
    ),
    (
        Section::Advanced,
        "Clear reading history",
        "history recent privacy",
    ),
    (
        Section::Advanced,
        "Saved passwords",
        "password remember locked keychain credential keyring forget privacy",
    ),
    (
        Section::Advanced,
        "Optimize the database",
        "library database vacuum",
    ),
    (Section::Advanced, "Data folder", "location storage files"),
    (Section::Advanced, "Back up Kitab", "backup restore"),
    (Section::Advanced, "Restore from a backup", "backup restore"),
    (
        Section::Advanced,
        "Command line",
        "terminal cli agent ai path kitab command shell console",
    ),
    (Section::About, "Check for updates", "update version new"),
    (Section::About, "Check on start-up", "automatic updates"),
    (Section::About, "Source code", "github"),
    (Section::About, "What's new", "changelog release notes"),
    (Section::About, "Report a problem", "bug issue feedback"),
    (
        Section::About,
        "Support Kitab",
        "patreon donate sponsor fund",
    ),
    (Section::About, "Privacy policy", "telemetry privacy"),
    (Section::About, "Licence", "license agpl"),
    (
        Section::About,
        "Third-party notices",
        "mupdf gpui open source",
    ),
];

/// The settings that match `query`: every word must appear in the title,
/// the other words or the section's name.
pub(super) fn matches(query: &str) -> Vec<(Section, &'static str)> {
    let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
    if words.is_empty() {
        return Vec::new();
    }
    INDEX
        .iter()
        // Interface size is hidden where it doesn't work, so it isn't found.
        .filter(|(_, title, _)| crate::settings::UI_SCALE_WORKS || *title != "Interface size")
        .filter(|(s, title, extra)| {
            let hay = format!(
                "{} {} {} {}",
                title,
                crate::i18n::tr_any(title),
                extra,
                s.label()
            )
            .to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .map(|(s, t, _)| (*s, *t))
        .collect()
}

/// The results, in place of a section.
pub(super) fn results(ws: &WeakEntity<Workspace>, query: &str, st: &Style) -> AnyElement {
    let found = matches(query);
    if found.is_empty() {
        return div()
            .pt(px(24.0))
            .text_size(px(13.0))
            .text_color(st.c(|c| c.muted))
            .child(crate::i18n::trf(
                "No setting matches \u{201c}{query}\u{201d}.",
                &[("query", query.trim())],
            ))
            .into_any_element();
    }
    let mut list = div().flex().flex_col().gap(px(6.0));
    for (i, (section, title)) in found.into_iter().enumerate() {
        let ws = ws.clone();
        list = list.child(
            crate::kbd::stop_fill(div().id(("settings-hit", i)), st, st.c(|c| c.raised))
                .flex()
                .items_center()
                .gap(px(12.0))
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(10.0))
                .bg(st.c(|c| c.raised))
                .cursor_pointer()
                .hover(|d| d.bg(st.raised_hover()))
                .on_click(move |_, window, cx| {
                    let _ = ws.update(cx, |ws, cx| ws.pick_setting(section, title, window, cx));
                })
                .child(
                    svg()
                        .path(icon(section.icon()))
                        .size(px(16.0))
                        .text_color(st.c(|c| c.muted)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.5))
                        .text_color(st.c(|c| c.text))
                        .child(crate::i18n::tr_any(title).to_string()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(st.c(|c| c.muted))
                        .child(section.label()),
                ),
        );
    }
    list.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_by_title_extra_words_and_section() {
        assert!(matches("theme").iter().any(|(_, t)| *t == "Theme"));
        assert!(matches("dark").iter().any(|(_, t)| *t == "Theme"));
        assert!(
            matches("tab count")
                .iter()
                .any(|(_, t)| t.contains("tabs are open"))
        );
        assert!(
            matches("about licence")
                .iter()
                .any(|(_, t)| *t == "Licence")
        );
        for w in ["command line", "terminal", "CLI", "agent", "PATH"] {
            assert!(matches(w).iter().any(|(_, t)| *t == "Command line"), "{w}");
        }
        // GitHub #218.
        for q in ["backup", "Back up Kitab"] {
            assert!(matches(q).iter().any(|(_, t)| *t == "Back up Kitab"), "{q}");
        }
        for q in ["backup", "Restore from a backup"] {
            assert!(
                matches(q)
                    .iter()
                    .any(|(_, t)| *t == "Restore from a backup"),
                "{q}"
            );
        }
        assert!(matches("next chapter").iter().any(|(_, t)| *t == "Comics"));
        assert!(
            matches("two pages")
                .iter()
                .any(|(_, t)| *t == "Pages side by side")
        );
        assert!(
            matches("tap zones")
                .iter()
                .any(|(_, t)| *t == "Turning pages")
        );
        assert!(matches("   ").is_empty());
        assert!(matches("zzzz").is_empty());
    }
}
