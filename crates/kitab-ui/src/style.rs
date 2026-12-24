// SPDX-License-Identifier: AGPL-3.0-or-later

//! Theme tokens as GPUI values. Views take every colour, shadow and size from
//! here (AGENTS.md rule 16, DESIGN.md).

use crate::settings::{DockAt, MinimalHides, PageCorners, PageNav, Settings, TabsAt};
use gpui::{App, BoxShadow, Global, Hsla, Pixels, point, px};
use kitab_theme::{Accent, Density, DensityMetrics, Shadow, Theme};

/// The active look: theme, density, Ultra mode and the reading-view choices
/// from Settings.
#[derive(Clone)]
pub struct Style {
    /// The theme in use, with the chosen accent applied. Change it with
    /// [`Style::set_theme`] and [`Style::set_accent`].
    pub theme: Theme,
    /// The theme as its file defines it (the accent's "Theme" preset).
    base_theme: Theme,
    pub accent: Accent,
    pub density: Density,
    pub ultra: bool,
    pub page_nav: PageNav,
    pub page_corners: PageCorners,
    pub animations: bool,
    pub dock: DockAt,
    pub dock_idle: crate::settings::DockIdle,
    pub tabs: TabsAt,
    pub minimal_hides: MinimalHides,
    /// Minimal mode is on (F11). For this session only; not saved.
    pub minimal: bool,
    pub sidebar_open: bool,
    pub dock_compact: bool,
    pub code_theme: kitab_theme::CodeTheme,
    /// Text size of books in points.
    pub book_text: f32,
    pub book_style: kitab_core::BookStyle,
    pub book_font: String,
    /// Drawing and markup tools are on.
    pub markup: bool,
    /// The file info chip shows.
    pub file_info: bool,
    /// The dock is tucked into its handle.
    pub dock_hidden: bool,
    /// The file info chip is folded to its "i" button.
    pub file_info_folded: bool,
    /// The title bar's and the dock's buttons, in order.
    pub toolbar: crate::toolbar::Toolbar,
    pub toolbar_tip_seen: bool,
    /// Right-click tools in the file manager (None: Kitab's default).
    pub context_menu: Option<bool>,
    pub status_items: crate::settings::StatusItems,
    /// Check for updates automatically (on by default).
    pub update_check: bool,
    /// Download and install updates by themselves (on by default).
    pub auto_update: bool,
    /// The release put off with Later.
    pub skipped_update: String,
    /// The release an automatic install last tried (`Settings::auto_update_tried`).
    pub auto_update_tried: String,
    /// The scroll bar on the right of the pages.
    pub scroll_bar: bool,
    /// It shows only while the pages move, then fades out.
    pub scroll_bar_fade: bool,
    pub smooth_scroll: bool,
    pub scroll_60hz: bool,
    /// The open-tab count in the title bar.
    pub tab_count: bool,
    /// Arrows either side of the overflowing tab strip.
    pub tab_arrows: bool,
    /// The most tabs open at once, and brought back at the next start.
    pub tab_limit: Option<u16>,
    pub tab_memory: Option<u16>,
    pub menu_bar: bool,
    /// The menus behind a button in the title bar (with `menu_bar`).
    pub menu_button: bool,
    /// Settings › File types › Icon style.
    pub doc_icons: kitab_os::assoc::IconStyle,
    pub read_aloud: crate::settings::ReadAloud,
    /// Home's layout (Settings › Home).
    pub home_layout: crate::settings::HomeLayout,
    pub cover_size: crate::settings::CoverSize,
    pub home_stats: bool,
    pub home_continue: bool,
    /// Reading progress bars on Home (Settings › Home).
    pub home_progress: bool,
    /// Cards show file names, not titles (Settings › Home).
    pub home_file_names: bool,
    /// Each shelf's order; shared, so copying the style doesn't copy it.
    pub shelf_sort: std::sync::Arc<std::collections::BTreeMap<String, String>>,
    /// Interface size in percent (Settings › Appearance).
    pub ui_scale: u16,
    pub toast_at: crate::settings::ToastAt,
    pub md_face: crate::settings::MdFace,
    pub md_font: String,
    pub md_custom: bool,
    /// Settings › Reading › Private reading.
    pub private: bool,
    /// Settings › Reading › Link previews.
    pub link_preview: bool,
    /// Settings › Reading › Look up.
    pub lookup: bool,
    /// Shared, so copying the style (every page, every frame) doesn't copy it.
    pub lookup_sites: std::sync::Arc<Vec<String>>,
    /// Settings › Right-click menu: the page menu's items turned off.
    pub page_menu_hidden: std::sync::Arc<Vec<String>>,
    /// The locked PDFs whose password is in the system's password store.
    pub saved_passwords: std::sync::Arc<Vec<String>>,
    pub lookup_in_kitab: bool,
    pub lookup_lang: String,
    /// Markdown text size in percent (Settings › Reading).
    pub md_text: u16,
    pub open_zoom: crate::settings::OpenZoom,
    /// Pages across for a document opened for the first time (Settings ›
    /// Reading); one opened before comes back as it was read (GitHub #68).
    pub open_spread: crate::settings::OpenSpread,
    /// Settings › Reading › Mouse wheel turns whole pages (GitHub #72).
    pub wheel_turns_pages: bool,
    /// Settings › Reading › Fit page fills the window (GitHub #80).
    pub fit_page_fills: bool,
    /// Settings › Reading › Click the page edges (GitHub #72).
    pub page_zones: crate::settings::PageZones,
    /// Settings › Reading › A click in the middle shows or hides everything.
    pub middle_click_focus: bool,
    /// Settings › File types › Thumbnails: page previews in File Explorer.
    pub file_thumbnails: bool,
    pub new_tab: crate::settings::NewTab,
    pub startup: crate::settings::Startup,
    pub system_theme: bool,
    pub light_theme: String,
    pub dark_theme: String,
    pub code_font: String,
    /// The font for text and data files in the editor; empty for the code font.
    pub text_font: String,
    /// Their size in points.
    pub text_size: f32,
    /// The sidebar's width in px, as the reader dragged it.
    pub sidebar_width: f32,
    /// The interface's language setting ("system" or a code).
    pub language: String,
    pub comic_rtl: bool,
    pub next_book: bool,
    pub next_chapter: bool,
    pub page_labels: bool,
    pub page_colour: crate::settings::PageColour,
    pub page_colour_back: crate::settings::PageColour,
    pub wheel_step: crate::settings::WheelStep,
    pub comic_gap: u16,
    /// Pixels between two pages side by side (Two pages, Book view and
    /// presentation; GitHub #67). None by default: they meet at the spine.
    pub spread_gap: u16,
    pub book_edge: u16,
    pub sidebar_peek: bool,
    pub darker_text: bool,
    pub track_wheel_like_page: bool,
    pub wheel_speed_up: bool,
    pub page_colour_custom: String,
    /// The main window's last place, saved with the settings.
    pub window: Option<crate::settings::WindowPlace>,
}

impl Global for Style {}

/// The system's own monospace font: what code uses unless Settings picks one.
pub fn default_code_font() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(windows) {
        "Consolas"
    } else {
        "DejaVu Sans Mono"
    }
}

/// A font with mathematical symbols, for typeset math.
pub fn math_font() -> &'static str {
    if cfg!(target_os = "macos") {
        "STIX Two Math"
    } else if cfg!(windows) {
        "Cambria Math"
    } else {
        "DejaVu Serif"
    }
}

/// Upright words inside math (a `text` command).
pub fn math_text_font() -> &'static str {
    if cfg!(windows) { "Cambria" } else { "Georgia" }
}

impl Style {
    /// The font for code, the Markdown editor and keys: the one picked in
    /// Settings, else the system's monospace font.
    /// The font text and data files are edited in: their own, else the
    /// code font.
    pub fn text_font(&self) -> gpui::SharedString {
        if self.text_font.trim().is_empty() {
            self.code_font()
        } else {
            self.text_font.clone().into()
        }
    }

    pub fn code_font(&self) -> gpui::SharedString {
        if self.code_font.trim().is_empty() {
            default_code_font().into()
        } else {
            self.code_font.clone().into()
        }
    }

    /// The font Markdown is read in: the user's own font when one is
    /// chosen, else the preset. Mono is the code font, so the two match.
    /// A font that is no longer installed falls back to the system's.
    pub fn md_family(&self) -> gpui::SharedString {
        use crate::settings::MdFace;
        if self.md_custom && !self.md_font.trim().is_empty() {
            return self.md_font.clone().into();
        }
        match self.md_face {
            MdFace::Mono => self.code_font(),
            face => face.family().into(),
        }
    }

    /// Whether Markdown uses `face` (and not the user's own font).
    pub fn md_face_is(&self, face: crate::settings::MdFace) -> bool {
        self.md_face == face && !(self.md_custom && !self.md_font.trim().is_empty())
    }
}

impl Style {
    pub fn new(theme: Theme) -> Self {
        Self::from_settings(theme, &Settings::default())
    }

    /// `theme` is the loaded theme `settings.theme` names.
    pub fn from_settings(theme: Theme, s: &Settings) -> Self {
        let mut style = Self {
            theme: theme.clone(),
            base_theme: theme,
            accent: s.accent,
            density: s.density,
            ultra: s.flat,
            page_nav: s.page_nav,
            page_corners: s.page_corners,
            animations: s.animations,
            dock: s.dock,
            dock_idle: s.dock_idle,
            tabs: s.tabs,
            minimal_hides: s.minimal,
            minimal: false,
            sidebar_open: s.sidebar,
            dock_compact: s.dock_compact,
            code_theme: s.code_theme,
            book_text: s.book_text,
            book_style: s.book_style,
            book_font: s.book_font.clone(),
            markup: s.markup,
            file_info: s.file_info,
            dock_hidden: s.dock_hidden,
            file_info_folded: s.file_info_folded,
            toolbar: s.toolbar.clone(),
            toolbar_tip_seen: s.toolbar_tip_seen,
            context_menu: s.context_menu,
            status_items: s.status_items,
            update_check: s.update_check,
            auto_update: s.auto_update,
            skipped_update: s.skipped_update.clone(),
            auto_update_tried: s.auto_update_tried.clone(),
            scroll_bar: s.scroll_bar,
            scroll_bar_fade: s.scroll_bar_fade,
            smooth_scroll: s.smooth_scroll,
            scroll_60hz: s.scroll_60hz,
            tab_count: s.tab_count,
            tab_arrows: s.tab_arrows,
            tab_limit: s.tab_limit,
            tab_memory: s.tab_memory,
            menu_bar: s.menu_bar,
            menu_button: s.menu_button,
            doc_icons: s.doc_icons,
            read_aloud: s.read_aloud.clone(),
            home_layout: s.home_layout,
            cover_size: s.cover_size,
            home_stats: s.home_stats,
            home_continue: s.home_continue,
            home_progress: s.home_progress,
            home_file_names: s.home_file_names,
            shelf_sort: std::sync::Arc::new(s.shelf_sort.clone()),
            ui_scale: s.ui_scale,
            toast_at: s.toast_at,
            md_face: s.md_face,
            md_font: s.md_font.clone(),
            md_custom: s.md_custom,
            private: s.private,
            link_preview: s.link_preview,
            lookup: s.lookup,
            lookup_sites: std::sync::Arc::new(s.lookup_sites.clone()),
            page_menu_hidden: std::sync::Arc::new(s.page_menu_hidden.clone()),
            saved_passwords: std::sync::Arc::new(s.saved_passwords.clone()),
            lookup_in_kitab: s.lookup_in_kitab,
            lookup_lang: s.lookup_lang.clone(),
            md_text: s.md_text,
            open_zoom: s.open_zoom,
            open_spread: s.open_spread,
            wheel_turns_pages: s.wheel_turns_pages,
            fit_page_fills: s.fit_page_fills,
            page_zones: s.page_zones,
            middle_click_focus: s.middle_click_focus,
            file_thumbnails: s.file_thumbnails,
            new_tab: s.new_tab,
            startup: s.startup,
            system_theme: s.system_theme,
            light_theme: s.light_theme.clone(),
            dark_theme: s.dark_theme.clone(),
            code_font: s.code_font.clone(),
            text_font: s.text_font.clone(),
            text_size: s.text_size,
            sidebar_width: s.sidebar_width,
            language: s.language.clone(),
            comic_rtl: s.comic_rtl,
            next_book: s.next_book,
            next_chapter: s.next_chapter,
            page_labels: s.page_labels,
            page_colour: s.page_colour,
            page_colour_back: s.page_colour_back,
            wheel_step: s.wheel_step,
            comic_gap: s.comic_gap,
            spread_gap: s.spread_gap,
            book_edge: s.book_edge,
            sidebar_peek: s.sidebar_peek,
            darker_text: s.darker_text,
            track_wheel_like_page: s.track_wheel_like_page,
            wheel_speed_up: s.wheel_speed_up,
            page_colour_custom: s.page_colour_custom.clone(),
            window: s.window,
        };
        style.resolve_accent();
        style
    }

    /// What a control shows under the pointer: a veil of the text colour,
    /// visible on any surface (the `hover` token is a fill, too close to
    /// the background in dark themes to read as feedback).
    pub fn hover_bg(&self) -> Hsla {
        let light = self.theme.appearance == kitab_theme::Appearance::Light;
        self.ca(|c| c.text, if light { 0.06 } else { 0.08 })
    }

    /// A picked or keyboard-highlighted row or toggle: a step stronger than
    /// [`Style::hover_bg`], so it stands apart from the row under the mouse
    /// and reads in dark themes (the `hover` token is too close to them).
    pub fn selected_bg(&self) -> Hsla {
        let light = self.theme.appearance == kitab_theme::Appearance::Light;
        self.ca(|c| c.text, if light { 0.10 } else { 0.14 })
    }

    /// The hover on something raised that casts a shadow: solid, so the
    /// shadow beneath doesn't show through as a grey glow.
    pub fn raised_hover(&self) -> Hsla {
        self.c(|c| c.raised).blend(self.hover_bg())
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.base_theme = theme;
        self.resolve_accent();
    }

    pub fn set_accent(&mut self, accent: Accent) {
        self.accent = accent;
        self.resolve_accent();
    }

    /// The theme as its file defines it, before the accent.
    pub fn base_theme(&self) -> &Theme {
        &self.base_theme
    }

    fn resolve_accent(&mut self) {
        let mut theme = self.base_theme.clone();
        theme.colors.accent = self.accent.resolve(&self.base_theme);
        self.theme = theme;
    }

    /// The settings this look comes from (what `settings.json` should hold).
    pub fn settings(&self) -> Settings {
        Settings {
            theme: self.theme.id.clone(),
            density: self.density,
            accent: self.accent,
            page_nav: self.page_nav,
            page_corners: self.page_corners,
            animations: self.animations,
            dock: self.dock,
            dock_idle: self.dock_idle,
            tabs: self.tabs,
            minimal: self.minimal_hides,
            sidebar: self.sidebar_open,
            flat: self.ultra,
            dock_compact: self.dock_compact,
            code_theme: self.code_theme,
            book_text: self.book_text,
            book_style: self.book_style,
            book_font: self.book_font.clone(),
            markup: self.markup,
            file_info: self.file_info,
            dock_hidden: self.dock_hidden,
            file_info_folded: self.file_info_folded,
            toolbar: self.toolbar.clone(),
            toolbar_tip_seen: self.toolbar_tip_seen,
            context_menu: self.context_menu,
            status_items: self.status_items,
            update_check: self.update_check,
            auto_update: self.auto_update,
            skipped_update: self.skipped_update.clone(),
            auto_update_tried: self.auto_update_tried.clone(),
            scroll_bar: self.scroll_bar,
            scroll_bar_fade: self.scroll_bar_fade,
            smooth_scroll: self.smooth_scroll,
            scroll_60hz: self.scroll_60hz,
            tab_count: self.tab_count,
            tab_arrows: self.tab_arrows,
            tab_limit: self.tab_limit,
            tab_memory: self.tab_memory,
            menu_bar: self.menu_bar,
            menu_button: self.menu_button,
            doc_icons: self.doc_icons,
            read_aloud: self.read_aloud.clone(),
            home_layout: self.home_layout,
            cover_size: self.cover_size,
            home_stats: self.home_stats,
            home_continue: self.home_continue,
            home_progress: self.home_progress,
            home_file_names: self.home_file_names,
            shelf_sort: (*self.shelf_sort).clone(),
            ui_scale: self.ui_scale,
            toast_at: self.toast_at,
            md_face: self.md_face,
            md_font: self.md_font.clone(),
            md_custom: self.md_custom,
            private: self.private,
            link_preview: self.link_preview,
            lookup: self.lookup,
            lookup_sites: (*self.lookup_sites).clone(),
            page_menu_hidden: (*self.page_menu_hidden).clone(),
            saved_passwords: (*self.saved_passwords).clone(),
            lookup_in_kitab: self.lookup_in_kitab,
            lookup_lang: self.lookup_lang.clone(),
            md_text: self.md_text,
            open_zoom: self.open_zoom,
            open_spread: self.open_spread,
            wheel_turns_pages: self.wheel_turns_pages,
            fit_page_fills: self.fit_page_fills,
            page_zones: self.page_zones,
            middle_click_focus: self.middle_click_focus,
            file_thumbnails: self.file_thumbnails,
            new_tab: self.new_tab,
            startup: self.startup,
            system_theme: self.system_theme,
            light_theme: self.light_theme.clone(),
            dark_theme: self.dark_theme.clone(),
            code_font: self.code_font.clone(),
            text_font: self.text_font.clone(),
            text_size: self.text_size,
            sidebar_width: self.sidebar_width,
            language: self.language.clone(),
            comic_rtl: self.comic_rtl,
            next_book: self.next_book,
            next_chapter: self.next_chapter,
            page_labels: self.page_labels,
            page_colour: self.page_colour,
            page_colour_back: self.page_colour_back,
            wheel_step: self.wheel_step,
            comic_gap: self.comic_gap,
            spread_gap: self.spread_gap,
            book_edge: self.book_edge,
            sidebar_peek: self.sidebar_peek,
            darker_text: self.darker_text,
            track_wheel_like_page: self.track_wheel_like_page,
            wheel_speed_up: self.wheel_speed_up,
            page_colour_custom: self.page_colour_custom.clone(),
            window: self.window,
        }
    }

    /// Whether the tabs, sidebar, dock or page navigator show right now.
    pub fn shows_tabs(&self) -> bool {
        !(self.minimal && self.minimal_hides.tabs)
    }
    pub fn shows_sidebar(&self) -> bool {
        !(self.minimal && self.minimal_hides.sidebar)
    }
    pub fn shows_dock(&self) -> bool {
        !(self.minimal && self.minimal_hides.dock)
    }
    pub fn shows_page_nav(&self) -> bool {
        !(self.minimal && self.minimal_hides.page_navigator)
    }
    /// Room above the first page for the floating window buttons.
    pub fn top_inset(&self) -> f32 {
        if self.tabs == TabsAt::Sidebar && !self.minimal {
            crate::reader::TOP_INSET
        } else {
            0.0
        }
    }

    /// The code palette for this theme, or `None` to use the theme's tokens.
    pub fn code_palette(&self) -> Option<kitab_theme::CodePalette> {
        let dark = self.theme.appearance != kitab_theme::Appearance::Light;
        self.code_theme.palette(dark)
    }

    /// Apply a layout preset to everything it covers.
    pub fn apply_layout(&mut self, layout: crate::settings::Layout) {
        let mut s = self.settings();
        s.apply_layout(layout);
        self.animations = s.animations;
        self.ultra = s.flat;
        self.dock_compact = s.dock_compact;
        self.page_nav = s.page_nav;
        self.dock_idle = s.dock_idle;
        self.sidebar_open = s.sidebar;
    }

    pub fn get(cx: &App) -> &Style {
        cx.global::<Style>()
    }

    pub fn m(&self) -> DensityMetrics {
        self.density.metrics()
    }

    pub fn px(&self, f: impl Fn(&DensityMetrics) -> f32) -> Pixels {
        px(f(&self.m()))
    }

    /// A colour token by field.
    pub fn c(&self, f: impl Fn(&kitab_theme::Colors) -> kitab_theme::Rgba) -> Hsla {
        hsla(f(&self.theme.colors))
    }

    /// A colour token with its alpha multiplied (hover washes, scrims).
    pub fn ca(&self, f: impl Fn(&kitab_theme::Colors) -> kitab_theme::Rgba, alpha: f32) -> Hsla {
        let mut c = hsla(f(&self.theme.colors));
        c.a *= alpha;
        c
    }

    fn stack(&self, f: impl Fn(&kitab_theme::Depth) -> &Vec<Shadow>) -> Vec<BoxShadow> {
        let depth = if self.ultra {
            self.theme.depth.ultra()
        } else {
            self.theme.depth.clone()
        };
        // GPUI has no inset shadows; DESIGN.md's inset highlight layers are left out.
        f(&depth)
            .iter()
            .filter(|s| !s.inset)
            .map(|s| BoxShadow {
                color: hsla(s.color),
                offset: point(px(s.x), px(s.y)),
                blur_radius: px(s.blur),
                spread_radius: px(s.spread),
            })
            .collect()
    }

    pub fn elev(&self) -> Vec<BoxShadow> {
        self.stack(|d| &d.elev)
    }
    pub fn float(&self) -> Vec<BoxShadow> {
        self.stack(|d| &d.float)
    }
    pub fn modal(&self) -> Vec<BoxShadow> {
        self.stack(|d| &d.modal)
    }
    pub fn sheet(&self) -> Vec<BoxShadow> {
        self.stack(|d| &d.sheet)
    }
    pub fn well(&self) -> Vec<BoxShadow> {
        self.stack(|d| &d.well)
    }
}

pub fn hsla(c: kitab_theme::Rgba) -> Hsla {
    gpui::Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
    .into()
}

impl Style {
    /// How `kind` is ordered (GitHub #39).
    pub fn shelf_sort(&self, kind: crate::library::ShelfKind) -> crate::library::ShelfSort {
        kind.sort_key()
            .and_then(|k| self.shelf_sort.get(&k))
            .map_or_else(Default::default, |id| {
                crate::library::ShelfSort::from_id(id)
            })
    }

    /// A Home card's item as shown: with Settings › Home › Show file
    /// names, its file name is the title, and a line under it that was
    /// only the file name goes.
    pub fn as_shown(&self, mut item: crate::library::RecentItem) -> crate::library::RecentItem {
        if self.home_file_names
            && let Some(name) = item.path.file_name()
        {
            let name = name.to_string_lossy().into_owned();
            if item.author.as_deref() == Some(name.as_str()) {
                item.author = None;
            }
            item.title = name;
        }
        item
    }
}

#[cfg(test)]
mod tests {
    use super::Style;
    use crate::settings::MdFace;

    fn style() -> Style {
        Style::new(kitab_theme::builtin("dark").expect("a built-in theme"))
    }

    #[test]
    fn markdown_reads_in_the_chosen_font_or_the_preset() {
        let mut st = style();
        st.md_face = MdFace::Serif;
        assert_eq!(st.md_family(), MdFace::Serif.family());
        assert!(st.md_face_is(MdFace::Serif));
        // Mono is the code font, so Markdown text and code match.
        st.md_face = MdFace::Mono;
        st.code_font = "Fira Code".into();
        assert_eq!(st.md_family(), "Fira Code");
        // The user's own font wins while chosen; no preset shows as picked.
        st.md_font = "Literata".into();
        st.md_custom = true;
        assert_eq!(st.md_family(), "Literata");
        assert!(!st.md_face_is(MdFace::Mono));
        // Turned off, the preset is back and the name is kept for later.
        st.md_custom = false;
        assert_eq!(st.md_family(), "Fira Code");
        assert_eq!(st.md_font, "Literata");
        // On with no name (hand-edited file): the preset.
        st.md_font = "  ".into();
        st.md_custom = true;
        assert_eq!(st.md_family(), "Fira Code");
        assert!(st.md_face_is(MdFace::Mono));
    }
}
