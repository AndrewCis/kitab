// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Settings modal (DESIGN.md § Settings modal): a left rail of sections and a
//! scrolling body of choice cards. Every choice shows a small live preview drawn
//! with the real tokens, and applies the moment it is picked.

use crate::icons::icon;
use crate::settings::{DockAt, Layout, PageCorners, PageNav, TabsAt};
use crate::shell::Workspace;
use crate::style::{Style, hsla};
use crate::tooltip::Tip;
use gpui::{
    AnimationExt, AnyElement, App, BoxShadow, ElementId, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, WeakEntity, Window, div, img, point,
    prelude::FluentBuilder, px, relative, svg,
};
use kitab_theme::{Accent, AccentPreset, Appearance, Density, Theme, hue_swatch};

mod right_click;
mod search;
mod shortcuts_ui;
mod system;
mod toolbar_editor;
pub use shortcuts_ui::{KeysEd, KeysView, Rec as KeysRec};
pub use system::{CliStatus, SystemInfo, UpdateState};

/// The hex fields (the custom accent, Page colour › Custom): one is typed
/// in at a time.
pub struct HexState {
    /// The digits being typed (without '#'), while editing.
    pub edit: Option<String>,
    /// Which colour the typing sets.
    pub target: HexTarget,
    pub focus: FocusHandle,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum HexTarget {
    #[default]
    Accent,
    PageColour,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Section {
    #[default]
    Appearance,
    Reading,
    RightClick,
    Home,
    Library,
    FileTypes,
    Shortcuts,
    Signing,
    Advanced,
    About,
}

impl Section {
    const ALL: [Section; 10] = [
        Section::Appearance,
        Section::Reading,
        Section::RightClick,
        Section::Home,
        Section::Library,
        Section::FileTypes,
        Section::Shortcuts,
        Section::Signing,
        Section::Advanced,
        Section::About,
    ];

    /// The section's name, in the interface's language.
    pub(crate) fn label(self) -> &'static str {
        crate::i18n::tr(self.english())
    }

    fn english(self) -> &'static str {
        match self {
            Section::Appearance => "Appearance",
            Section::Reading => "Reading",
            Section::RightClick => "Right-click menu",
            Section::Home => "Home",
            Section::Library => "Library",
            Section::FileTypes => "File types",
            Section::Shortcuts => "Shortcuts",
            Section::Signing => "Signing",
            Section::Advanced => "Advanced",
            Section::About => "About",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::Appearance => "sun",
            Section::Reading => "book",
            Section::RightClick => "menu",
            Section::Home => "home",
            Section::Library => "folder-open",
            Section::FileTypes => "file",
            Section::Shortcuts => "keyboard",
            Section::Signing => "shield",
            Section::Advanced => "settings",
            Section::About => "info",
        }
    }
}

/// A setting picked from search: its title, and the panel's scroll handle.
/// The row with that title scrolls into view once it's laid out, and glows
/// briefly so the eye finds it.
#[derive(Clone)]
pub struct Found {
    pub title: &'static str,
    /// Bumped per pick, so the glow plays again.
    pub serial: u64,
    pub scroll: gpui::ScrollHandle,
    /// Still to scroll to it (set by the pick, cleared once there).
    pub pending: std::rc::Rc<std::cell::Cell<bool>>,
}

thread_local! {
    /// The setting being found, while the panel draws (see [`Found`]).
    static FOUND: std::cell::RefCell<Option<Found>> = const { std::cell::RefCell::new(None) };
}

/// How long a found setting glows.
const GLOW: std::time::Duration = std::time::Duration::from_millis(1600);

/// If `title` is the setting being found: a glow over the row (inset by
/// `outset` pixels around it) that also scrolls the panel to it.
fn found_marker(title: &str, outset: f32, radius: f32, st: &Style) -> Option<AnyElement> {
    let f = FOUND.with(|f| f.borrow().clone())?;
    if f.title != title {
        return None;
    }
    use gpui::{Animation, AnimationExt};
    let accent = st.c(|c| c.accent);
    let animate = st.animations;
    let scroll = f.scroll.clone();
    let pending = f.pending.clone();
    // Puts the row near the top of the panel, once, after layout.
    let mover = gpui::canvas(
        |_, _, _| (),
        move |b: gpui::Bounds<gpui::Pixels>, _, window, _| {
            if !pending.get() {
                return;
            }
            pending.set(false);
            let view = scroll.bounds();
            let off = scroll.offset();
            let max = scroll.max_offset();
            let delta = b.origin.y - (view.origin.y + px(20.0));
            let y = (off.y - delta).clamp(-max.height, px(0.0));
            scroll.set_offset(point(off.x, y));
            window.refresh();
        },
    )
    .absolute()
    .inset_0();
    Some(
        div()
            .absolute()
            .top(px(-outset))
            .left(px(-outset))
            .right(px(-outset))
            .bottom(px(-outset))
            .rounded(px(radius))
            .border_1()
            .border_color(accent)
            .bg(accent.opacity(0.10))
            .child(mover)
            .with_animation(
                ElementId::NamedInteger("found-glow".into(), f.serial),
                Animation::new(GLOW),
                // Holds, then fades out slowly; with animations off it
                // holds, then goes, without fading.
                move |el, t| {
                    let v = if !animate {
                        if t < 1.0 { 1.0 } else { 0.0 }
                    } else if t < 0.45 {
                        1.0
                    } else {
                        let u = (t - 0.45) / 0.55;
                        1.0 - u * u * (3.0 - 2.0 * u)
                    };
                    el.opacity(v)
                },
            )
            .into_any_element(),
    )
}

/// The first setting matching a search (Enter in the search field).
pub fn first_match(query: &str) -> Option<(Section, &'static str)> {
    search::matches(query).into_iter().next()
}

/// Every setting matching `query`, as Settings' own search finds them (for
/// the command palette).
pub fn find(query: &str) -> Vec<(Section, &'static str)> {
    search::matches(query)
}

/// The panel (without the scrim; the shell positions and animates both).
#[allow(clippy::too_many_arguments)] // the shell's state, passed as it is
pub fn panel(
    ws: WeakEntity<Workspace>,
    section: Section,
    st: &Style,
    themes: &[Theme],
    theme_problems: &[String],
    hex: &HexState,
    sys: &SystemInfo,
    search: Option<&gpui::Entity<crate::text_field::TextField>>,
    query: &str,
    scroll: &gpui::ScrollHandle,
    bar: &crate::scroll_bar::BarState,
    found: Option<Found>,
    toolbar_sel: Option<crate::toolbar::Tool>,
    keys: KeysView,
    window: &Window,
) -> AnyElement {
    let searching = !query.trim().is_empty();
    let key_editor = section == Section::Shortcuts && !searching;
    FOUND.with(|f| *f.borrow_mut() = found.filter(|_| !searching));
    let rail = {
        let mut rail = div()
            .w(px(208.0))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(10.0))
            .bg(st.c(|c| c.panel))
            // The modal clips to its box, not its rounded corners: round the
            // rail's own left corners to match (16 px less the 1 px border).
            .rounded_tl(px(15.0))
            .rounded_bl(px(15.0))
            .border_r_1()
            .border_color(st.c(|c| c.line))
            .child(
                div()
                    .px(px(10.0))
                    .pt(px(8.0))
                    .pb(px(12.0))
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(st.c(|c| c.text))
                    .child(crate::i18n::tr("Settings")),
            )
            // Search: type to list the matching settings.
            .children(search.map(|field| {
                div().pb(px(10.0)).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(10.0))
                        .h(st.px(|m| m.control_height))
                        .overflow_hidden()
                        .rounded(st.px(|m| m.control_radius))
                        .bg(st.c(|c| c.raised))
                        .shadow(st.well())
                        .border_1()
                        .border_color(st.c(|c| c.line))
                        .child(
                            svg()
                                .path(icon("search"))
                                .size(px(14.0))
                                .flex_none()
                                .text_color(st.c(|c| c.faint)),
                        )
                        .child(div().flex_1().min_w_0().child(field.clone())),
                )
            }));
        for s in Section::ALL {
            let on = s == section && !searching;
            let ws = ws.clone();
            rail = rail.child(
                crate::kbd::stop_fill(
                    div().id(("settings-section", s as usize)),
                    st,
                    if on {
                        st.c(|c| c.raised)
                    } else {
                        st.c(|c| c.panel)
                    },
                )
                .flex()
                .items_center()
                .gap(px(10.0))
                .h(st.px(|m| m.list_row))
                .px(px(10.0))
                .rounded(st.px(|m| m.control_radius))
                .text_size(st.px(|m| m.ui_text))
                .text_color(if on {
                    st.c(|c| c.text)
                } else {
                    st.c(|c| c.muted)
                })
                .when(on, |d| d.bg(st.c(|c| c.raised)).shadow(st.elev()))
                .when(!on, |d| {
                    d.hover(|d| d.bg(st.hover_bg()).text_color(st.c(|c| c.text)))
                })
                .on_click(move |_, _, cx| {
                    let _ = ws.update(cx, |ws, cx| ws.set_settings_section(s, cx));
                })
                .child(svg().path(icon(s.icon())).size(px(16.0)).text_color(if on {
                    st.c(|c| c.accent)
                } else {
                    st.c(|c| c.muted)
                }))
                .child(s.label()),
            );
        }
        rail
    };

    let body = match section {
        _ if searching => search::results(&ws, query, st),
        Section::Appearance => {
            appearance(&ws, st, themes, theme_problems, hex, toolbar_sel, window)
        }
        Section::Reading => reading(&ws, st, hex, window),
        Section::RightClick => right_click::section(&ws, st),
        Section::Home => home_section(&ws, st),
        Section::Library => system::library(&ws, sys, st),
        Section::FileTypes => system::file_types(&ws, sys, st),
        Section::Shortcuts => div().into_any_element(),
        Section::Signing => system::signing(&ws, sys, st),
        Section::Advanced => system::advanced(&ws, sys, st),
        Section::About => system::about(&ws, sys, st),
    };
    let close_ws = ws.clone();
    let main = div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(56.0))
                .px(px(24.0))
                .border_b_1()
                .border_color(st.c(|c| c.line))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(st.c(|c| c.text))
                        .child(if searching {
                            crate::i18n::tr("Search")
                        } else {
                            section.label()
                        }),
                )
                .child(
                    div()
                        .id("settings-close")
                        .size(st.px(|m| m.icon_button))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(st.px(|m| m.control_radius))
                        .hover(|d| d.bg(st.hover_bg()))
                        .tip(crate::i18n::tr("Close  Esc"))
                        .on_click(move |_, window, cx| {
                            let _ = close_ws.update(cx, |ws, cx| ws.close_settings(window, cx));
                        })
                        .child(
                            svg()
                                .path(icon("close"))
                                .size(px(14.0))
                                .text_color(st.c(|c| c.muted)),
                        ),
                ),
        )
        .when(key_editor, |d| {
            d.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(shortcuts_ui::editor(&ws, keys, st)),
            )
        })
        .when(!key_editor, |d| {
            d.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("settings-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(scroll)
                            // Each section (and the search results) rises in when shown.
                            .child(crate::motion::enter(
                                div()
                                    .relative()
                                    .flex()
                                    .flex_col()
                                    .gap(px(28.0))
                                    .px(px(24.0))
                                    .py(px(22.0))
                                    .child(body),
                                ElementId::NamedInteger(
                                    "settings-section".into(),
                                    section as u64 + if searching { 100 } else { 0 },
                                ),
                                st.animations,
                                crate::motion::From::Below(6.0),
                                crate::motion::BASE,
                                std::time::Duration::ZERO,
                            )),
                    )
                    .child(crate::scroll_bar::bar("settings-bar", scroll, bar, st)),
            )
        });

    // Sized from the window: the panel sits in auto-sized wrappers (motion),
    // so a relative max width would resolve against its own content.
    let vp = window.viewport_size();
    div()
        .id("settings")
        .w(px(900.0).min(vp.width * 0.94))
        .h(px(600.0).min(vp.height * 0.9))
        .flex()
        .rounded(px(16.0))
        .overflow_hidden()
        .bg(st.c(|c| c.raised))
        .shadow(st.modal())
        .border_1()
        .border_color(st.c(|c| c.line))
        // Clicks inside don't reach the scrim.
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(rail)
        .child(main)
        .into_any_element()
}

// ── sections ─────────────────────────────────────────────────────────────

/// One kind of theme (light or dark): a small heading over its cards.
fn theme_kind(label: &'static str, cards: gpui::Div, st: &Style) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(st.c(|c| c.muted))
                .child(crate::i18n::tr_any(label).to_string()),
        )
        .child(cards)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn appearance(
    ws: &WeakEntity<Workspace>,
    st: &Style,
    themes: &[Theme],
    theme_problems: &[String],
    hex: &HexState,
    toolbar_sel: Option<crate::toolbar::Tool>,
    window: &Window,
) -> AnyElement {
    // Light themes, then dark ones, each under its own small heading.
    let mut light_cards = div().flex().flex_wrap().gap(px(12.0));
    let mut dark_cards = div().flex().flex_wrap().gap(px(12.0));
    for t in themes {
        let cards = match t.appearance {
            kitab_theme::Appearance::Light => &mut light_cards,
            kitab_theme::Appearance::Dark => &mut dark_cards,
        };
        let selected = t.id == st.theme.id;
        let theme = t.clone();
        *cards = std::mem::replace(cards, div()).child(choice_card(
            ElementId::Name(format!("theme-{}", t.id).into()),
            selected,
            t.name.clone().into(),
            None,
            theme_preview(t),
            160.0,
            st,
            change(ws, move |s| {
                // Matching the system: the card fills the slot of its kind.
                if s.system_theme {
                    match theme.appearance {
                        kitab_theme::Appearance::Dark => s.dark_theme = theme.id.clone(),
                        kitab_theme::Appearance::Light => s.light_theme = theme.id.clone(),
                    }
                }
                s.set_theme(theme.clone())
            }),
        ));
    }
    let theme_group = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(theme_kind(crate::i18n::tr("Light"), light_cards, st))
        .child(theme_kind(crate::i18n::tr("Dark"), dark_cards, st))
        .child(system_theme_rows(ws, st, themes))
        .child(own_themes_row(ws, st, theme_problems));
    let mut density_cards = div().flex().flex_wrap().gap(px(12.0));
    for (ix, (d, label, hint)) in [
        (
            Density::Dense,
            crate::i18n::tr("Dense"),
            crate::i18n::tr("Most on screen"),
        ),
        (
            Density::Compact,
            crate::i18n::tr("Compact"),
            crate::i18n::tr("The default"),
        ),
        (
            Density::Standard,
            crate::i18n::tr("Standard"),
            crate::i18n::tr("Roomier controls"),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        density_cards = density_cards.child(choice_card(
            ("density", ix).into(),
            st.density == d,
            label.into(),
            Some(hint),
            density_preview(d, st),
            160.0,
            st,
            change(ws, move |s| s.density = d),
        ));
    }
    let on = st.animations;
    let mut tab_cards = div().flex().flex_wrap().gap(px(12.0));
    for (ix, t) in TabsAt::ALL.into_iter().enumerate() {
        tab_cards = tab_cards.child(choice_card(
            ("tabs-at", ix).into(),
            st.tabs == t,
            t.label().into(),
            Some(t.hint()),
            layout_preview(t, st.dock, st),
            196.0,
            st,
            change(ws, move |s| s.tabs = t),
        ));
    }
    let mut dock_cards = div().flex().flex_wrap().gap(px(12.0));
    for (ix, d) in DockAt::ALL.into_iter().enumerate() {
        dock_cards = dock_cards.child(choice_card(
            ("dock-at", ix).into(),
            st.dock == d,
            d.label().into(),
            Some(d.hint()),
            layout_preview(st.tabs, d, st),
            150.0,
            st,
            change(ws, move |s| s.dock = d),
        ));
    }
    let idle = st.dock_idle;
    let current = st.settings().layout();
    let mut layout_cards = div().flex().flex_wrap().gap(px(12.0));
    // Custom isn't a choice but where changes land: it shows only while
    // the settings are custom. Previews keep the tabs where they are (the
    // presets don't move them).
    for (ix, l) in [Layout::Full, Layout::Minimal, Layout::Custom]
        .into_iter()
        .enumerate()
        .filter(|(_, l)| *l != Layout::Custom || current == Layout::Custom)
    {
        let preview = match l {
            Layout::Full | Layout::Minimal => layout_preview(st.tabs, DockAt::Bottom, st),
            Layout::Custom => layout_preview(st.tabs, st.dock, st),
        };
        layout_cards = layout_cards.child(choice_card(
            ("layout", ix).into(),
            current == l,
            l.label().into(),
            Some(l.hint()),
            preview,
            180.0,
            st,
            change(ws, move |s| s.apply_layout(l)),
        ));
    }
    let (flat, compact) = (st.ultra, st.dock_compact);
    div()
        .flex()
        .flex_col()
        .gap(px(28.0))
        .child(group(
            "Language",
            Some("Kitab's menus and settings. System follows your computer's language."),
            language_picker(ws, st),
            st,
        ))
        .child(group(
            "Layout",
            Some("A preset sets motion, depth, the dock and the page navigator. Change any of them and the layout becomes Custom."),
            layout_cards,
            st,
        ))
        .child(group("Theme", None, theme_group, st))
        .child(group(
            "Accent",
            Some("Kitab adjusts the lightness so the accent stays visible on every theme."),
            accent_group(ws, st, hex, window),
            st,
        ))
        .child(group("Density", None, density_cards, st))
        // Only where it works (Windows); elsewhere it would do nothing.
        .when(crate::settings::UI_SCALE_WORKS, |el| el.child(group(
            "Interface size",
            Some("Text, buttons, icons and pages together. 100 % follows your system's own scaling."),
            div()
                .id("ui-scale")
                .flex()
                .child(segmented(
                    crate::settings::UI_SCALES
                        .into_iter()
                        .map(|v| {
                            (
                                SharedString::from(format!("{v} %")),
                                st.ui_scale == v,
                                change(ws, move |s: &mut Style| s.ui_scale = v),
                            )
                        })
                        .collect(),
                    st,
                ))
                .into_any_element(),
            st,
        )))
        .child(group(
            "Messages",
            Some("Where notes like \u{201c}Saved\u{201d} or \u{201c}Couldn\u{2019}t print\u{201d} appear."),
            {
                use crate::settings::ToastAt;
                let at = st.toast_at;
                div()
                    .id("toast-at")
                    .flex()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(segmented(
                        [(crate::i18n::tr("Top"), true), (crate::i18n::tr("Bottom"), false)]
                            .into_iter()
                            .map(|(label, top)| {
                                (
                                    SharedString::from(label),
                                    at.top() == top,
                                    change(ws, move |s: &mut Style| {
                                        s.toast_at = ToastAt::at(top, s.toast_at.side())
                                    }),
                                )
                            })
                            .collect(),
                        st,
                    ))
                    .child(segmented(
                        [
                            (crate::i18n::tr("Left"), 0u8),
                            (crate::i18n::tr("Centre"), 1),
                            (crate::i18n::tr("Right"), 2),
                        ]
                            .into_iter()
                            .map(|(label, side)| {
                                (
                                    SharedString::from(label),
                                    at.side() == side,
                                    change(ws, move |s: &mut Style| {
                                        s.toast_at = ToastAt::at(s.toast_at.top(), side)
                                    }),
                                )
                            })
                            .collect(),
                        st,
                    ))
                    .into_any_element()
            },
            st,
        ))
        .child(group(
            "Tabs",
            None,
            div().flex().flex_col().gap(px(12.0)).child(tab_cards).child(well_row(
                "The + button",
                "What a new tab opens.",
                div()
                    .id("new-tab-choice")
                    .child(segmented(
                        [
                            (crate::i18n::tr("Home"), crate::settings::NewTab::Home),
                            (
                                crate::i18n::tr("Open a file"),
                                crate::settings::NewTab::OpenFile,
                            ),
                        ]
                        .into_iter()
                            .map(|(name, v)| {
                                (
                                    SharedString::from(name),
                                    st.new_tab == v,
                                    change(ws, move |s: &mut Style| s.new_tab = v),
                                )
                            })
                            .collect(),
                        st,
                    ))
                    .into_any_element(),
                st,
            )).child(well_row(
                "Show arrows when tabs don\u{2019}t fit",
                "Arrows either side of the tabs that page the hidden ones into view.",
                switch(
                    "tab-arrows",
                    st.tab_arrows,
                    st,
                    change(ws, |s: &mut Style| s.tab_arrows = !s.tab_arrows),
                ),
                st,
            )).child(well_row(
                "Show how many tabs are open",
                "A small number at the right of the title bar.",
                switch(
                    "tab-count",
                    st.tab_count,
                    st,
                    change(ws, |s: &mut Style| s.tab_count = !s.tab_count),
                ),
                st,
            )).child(well_row(
                "Limit open tabs",
                "One more closes the tab you used longest ago. Pinned tabs and tabs with unsaved changes stay.",
                limit_control("tab-limit", st.tab_limit, |s| &mut s.tab_limit, ws, st),
                st,
            )).child(well_row(
                "Limit remembered tabs",
                "How many come back when Kitab starts: pinned tabs and the ones you used last.",
                limit_control("tab-memory", st.tab_memory, |s| &mut s.tab_memory, ws, st),
                st,
            )),
            st,
        ))
        .child(group(
            "Sidebar",
            None,
            well_row(
                "Show the sidebar when you point at it",
                "With the sidebar closed, rest the pointer on its button or the window\u{2019}s left edge and it slides over the page until you move away. Click the button to keep it open.",
                switch(
                    "sidebar-peek",
                    st.sidebar_peek,
                    st,
                    change(ws, |s: &mut Style| s.sidebar_peek = !s.sidebar_peek),
                ),
                st,
            ),
            st,
        ))
        .child(group(
            "Menu bar",
            Some("File, Edit, View, Go, Tools and Help: in a row under the title bar, or behind a button at its left that unfolds them. Alt and a menu\u{2019}s first letter opens it."),
            div()
                .id("menu-bar")
                .flex()
                .child(segmented(
                    [
                        (crate::i18n::tr("Off"), false, false),
                        (crate::i18n::tr("Row"), true, false),
                        (crate::i18n::tr("Button"), true, true),
                    ]
                    .into_iter()
                        .map(|(label, bar, button)| {
                            (
                                SharedString::from(label),
                                st.menu_bar == bar && (!bar || st.menu_button == button),
                                change(ws, move |s: &mut Style| {
                                    s.menu_bar = bar;
                                    if bar {
                                        s.menu_button = button;
                                    }
                                }),
                            )
                        })
                        .collect(),
                    st,
                ))
                .into_any_element(),
            st,
        ))
        .child(group(
            "Quick dock",
            Some("Zoom, fit, find, rotate and more, floating over the page. At the bottom it also holds the page navigator."),
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(dock_cards)
                .child(well_row(
                    "Compact dock",
                    "Only zoom, find and the ⋯ menu.",
                    switch(
                        "dock-compact",
                        compact,
                        st,
                        change(ws, move |s| s.dock_compact = !compact),
                    ),
                    st,
                ))
                .child(well_row(
                    "The dock while reading",
                    "After a short pause it fades to see-through or hides. It comes back when you move the pointer or press a key.",
                    ided(
                        "dock-idle",
                        segmented(
                            crate::settings::DockIdle::ALL
                                .into_iter()
                                .map(|v| {
                                    (
                                        SharedString::from(v.label()),
                                        idle == v,
                                        change(ws, move |s: &mut Style| s.dock_idle = v),
                                    )
                                })
                                .collect(),
                            st,
                        ),
                    ),
                    st,
                )),
            st,
        ))
        .child(group(
            "Toolbar",
            Some("Your title bar and dock, as they look: change them right here. Title bar buttons act on the open tab; anything on neither is in More (⋯). The compact dock trims the dock further."),
            toolbar_editor::editor(ws, st, toolbar_sel),
            st,
        ))
        .child(group(
            "Motion",
            None,
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(well_row(
                    "Animations",
                    "Menus, dialogs, panels and lists fade and slide in and out.",
                    switch(
                        "animations",
                        on,
                        st,
                        change(ws, move |s| s.animations = !on),
                    ),
                    st,
                ))
                .child(well_row(
                    "Flat surfaces",
                    "Shadows become hairlines: less to draw, a quieter look.",
                    switch("flat", flat, st, change(ws, move |s| s.ultra = !flat)),
                    st,
                )),
            st,
        ))
        .into_any_element()
}

fn reading(ws: &WeakEntity<Workspace>, st: &Style, hex: &HexState, window: &Window) -> AnyElement {
    let mut nav_cards = div().flex().flex_wrap().gap(px(12.0));
    for (ix, nav) in PageNav::ALL.into_iter().enumerate() {
        nav_cards = nav_cards.child(choice_card(
            ("page-nav", ix).into(),
            st.page_nav == nav,
            nav.label().into(),
            Some(nav.hint()),
            nav_preview(nav, st),
            196.0,
            st,
            change(ws, move |s| s.page_nav = nav),
        ));
    }
    let mut corner_cards = div().flex().flex_wrap().gap(px(12.0));
    for (ix, c) in PageCorners::ALL.into_iter().enumerate() {
        corner_cards = corner_cards.child(choice_card(
            ("corners", ix).into(),
            st.page_corners == c,
            c.label().into(),
            None,
            corners_preview(c, st),
            160.0,
            st,
            change(ws, move |s| s.page_corners = c),
        ));
    }
    let mut code_cards = div().flex().flex_wrap().gap(px(12.0));
    for (ix, t) in kitab_theme::CodeTheme::ALL.into_iter().enumerate() {
        code_cards = code_cards.child(choice_card(
            ("code-theme", ix).into(),
            st.code_theme == t,
            t.label().into(),
            Some(t.hint()),
            code_preview(t, st),
            150.0,
            st,
            change(ws, move |s| s.code_theme = t),
        ));
    }
    div()
        .flex()
        .flex_col()
        .gap(px(28.0))
        .child(group(
            "Private reading",
            Some("Read without Kitab remembering: no tabs reopened, nothing added to Recent or the library, no reading positions or time saved. Off until you turn it on; Kitab explains it first."),
            well_row(
                "Don't remember what I open",
                if st.private {
                    crate::i18n::tr(
                        "On: Kitab starts on Home and keeps no history of the files you open.",
                    )
                } else {
                    ""
                },
                {
                    let ws = ws.clone();
                    switch(
                        "private-reading",
                        st.private,
                        st,
                        Box::new(move |window, cx| {
                            let _ = ws.update(cx, |ws, cx| ws.toggle_private(window, cx));
                        }),
                    )
                },
                st,
            ),
            st,
        ))
        .child(group(
            "Page navigator",
            Some("Click the page number in any style, or press Ctrl+G, to type a page."),
            nav_cards,
            st,
        ))
        .child(group("Page corners", None, corner_cards, st))
        .child(group(
            "Scroll bar",
            Some("Along the right edge of the pages: drag it, or click beside the thumb to jump there."),
            well_row(
                "Show the scroll bar",
                "While scrolling: it appears as the pages move and fades out when they stop.",
                div()
                    .id("scroll-bar")
                    .child(segmented(
                        [
                            (crate::i18n::tr("Always"), true, false),
                            (crate::i18n::tr("While scrolling"), true, true),
                            (crate::i18n::tr("Off"), false, false),
                        ]
                        .into_iter()
                        .map(|(name, on, fade)| {
                            (
                                SharedString::from(name),
                                st.scroll_bar == on && (!on || st.scroll_bar_fade == fade),
                                change(ws, move |s: &mut Style| {
                                    s.scroll_bar = on;
                                    s.scroll_bar_fade = fade;
                                }),
                            )
                        })
                        .collect(),
                        st,
                    ))
                    .into_any_element(),
                st,
            ),
            st,
        ))
        .child(group(
            "Smooth scrolling",
            Some("The mouse wheel and the arrow, Page Up and Page Down keys glide to where they scroll. A touchpad scrolls as it always does."),
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(well_row(
                    "Glide when scrolling",
                    "",
                    switch(
                        "smooth-scroll",
                        st.smooth_scroll,
                        st,
                        change(ws, |s: &mut Style| s.smooth_scroll = !s.smooth_scroll),
                    ),
                    st,
                ))
                .child(well_row(
                    "Scroll distance",
                    "How far a notch of the mouse wheel moves the pages.",
                    div()
                        .id("wheel-step")
                        .child(segmented(
                            crate::settings::WheelStep::ALL
                                .into_iter()
                                .map(|v| {
                                    (
                                        SharedString::from(v.label()),
                                        st.wheel_step == v,
                                        change(ws, move |s: &mut Style| s.wheel_step = v),
                                    )
                                })
                                .collect(),
                            st,
                        ))
                        .into_any_element(),
                    st,
                ))
                .child(well_row(
                    "Speed up on long scrolls",
                    "Keep the wheel turning for a few seconds and each notch moves further, up to three times as far. Stopping for a moment goes back to normal.",
                    switch(
                        "wheel-speed-up",
                        st.wheel_speed_up,
                        st,
                        change(ws, |s: &mut Style| s.wheel_speed_up = !s.wheel_speed_up),
                    ),
                    st,
                ))
                .child(well_row(
                    "Wheel over the page track",
                    "The track in the dock. As a dial, turning the wheel up moves on to the next page. Like the page, up goes back, the way the pages scroll.",
                    div()
                        .id("track-wheel")
                        .child(segmented(
                            [
                                (crate::i18n::tr("As a dial"), false),
                                (crate::i18n::tr("Like the page"), true),
                            ]
                                .into_iter()
                                .map(|(label, v)| {
                                    (
                                        SharedString::from(label),
                                        st.track_wheel_like_page == v,
                                        change(ws, move |s: &mut Style| s.track_wheel_like_page = v),
                                    )
                                })
                                .collect(),
                            st,
                        ))
                        .into_any_element(),
                    st,
                ))
                .child(well_row(
                    "Glide at 60 frames a second",
                    "Uses about a third of the CPU while scrolling on 120 to 165 Hz screens, a little less smooth. Off, the glide follows the screen's refresh rate.",
                    switch(
                        "scroll-60hz",
                        st.scroll_60hz,
                        st,
                        change(ws, |s: &mut Style| s.scroll_60hz = !s.scroll_60hz),
                    ),
                    st,
                )),
            st,
        ))
        .child(group(
            "New documents open at",
            Some("How a PDF, comic or XPS file is sized the first time you open it. With Fit width, comics open whole, except webtoon strips. One you\u{2019}ve read before comes back the way you left it."),
            div()
                .id("open-zoom")
                .flex()
                .child(segmented(
                    crate::settings::OpenZoom::ALL
                        .into_iter()
                        .map(|v| {
                            (
                                SharedString::from(v.label()),
                                st.open_zoom == v,
                                change(ws, move |s: &mut Style| s.open_zoom = v),
                            )
                        })
                        .collect(),
                    st,
                ))
                .into_any_element(),
            st,
        ))
        .child(group(
            "Pages side by side",
            Some("For PDFs, books, comics, DjVu and XPS. Ctrl+6, Ctrl+7 and Ctrl+8 switch a document between single page, two pages and book view, and each document opens again the way you last read it."),
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(well_row(
                    "New documents open in",
                    "The first time you open a document.",
                    div()
                        .id("open-spread")
                        .child(segmented(
                            crate::settings::OpenSpread::ALL
                                .into_iter()
                                .map(|v| {
                                    (
                                        SharedString::from(v.label()),
                                        st.open_spread == v,
                                        change(ws, move |s: &mut Style| s.open_spread = v),
                                    )
                                })
                                .collect(),
                            st,
                        ))
                        .into_any_element(),
                    st,
                ))
                .child(well_row(
                    "Gap between side-by-side pages",
                    "In two pages, book view and presentation mode. At None the pages meet at the spine like an open book.",
                    div()
                        .id("spread-gap")
                        .child(segmented(
                            [
                                (crate::i18n::tr("None"), 0u16),
                                (crate::i18n::tr("Hairline"), 4),
                                (crate::i18n::tr("Small"), 10),
                                (crate::i18n::tr("Normal"), crate::settings::COMIC_GAP_DEFAULT),
                                (crate::i18n::tr("Wide"), crate::settings::COMIC_GAP_MAX),
                            ]
                            .into_iter()
                            .map(|(name, gap)| {
                                (
                                    SharedString::from(name),
                                    st.spread_gap == gap,
                                    change(ws, move |s: &mut Style| s.spread_gap = gap),
                                )
                            })
                            .collect(),
                            st,
                        ))
                        .into_any_element(),
                    st,
                )),
            st,
        ))
        .child(group(
            "Turning pages",
            Some("For PDFs, books, comics, DjVu and XPS. Presentation mode always turns whole pages."),
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(well_row(
                    "Mouse wheel turns whole pages",
                    "A notch of the wheel goes to the next or previous page (a pair side by side), as the arrow keys do. A page taller than the window shows its rest first. A touchpad still scrolls.",
                    switch(
                        "wheel-turns-pages",
                        st.wheel_turns_pages,
                        st,
                        change(ws, |s: &mut Style| s.wheel_turns_pages = !s.wheel_turns_pages),
                    ),
                    st,
                ))
                .child(well_row(
                    "Fit page fills the window",
                    "At Fit page, a page fills the window's height with no space round it and nothing of the next page showing: one page per screen. Turning a page shows the next one whole.",
                    switch(
                        "fit-page-fills",
                        st.fit_page_fills,
                        st,
                        change(ws, |s: &mut Style| s.fit_page_fills = !s.fit_page_fills),
                    ),
                    st,
                ))
                .child(well_row(
                    "Click the page edges",
                    "A click on the left or right third of the pages turns the page (the other way in manga); a click in the middle shows or hides everything around the page, as Focus mode does. A double click there no longer selects a word.",
                    div()
                        .id("page-zones")
                        .child(segmented(
                            crate::settings::PageZones::ALL
                                .into_iter()
                                .map(|v| {
                                    (
                                        SharedString::from(v.label()),
                                        st.page_zones == v,
                                        change(ws, move |s: &mut Style| s.page_zones = v),
                                    )
                                })
                                .collect(),
                            st,
                        ))
                        .into_any_element(),
                    st,
                ))
                .when(st.page_zones != crate::settings::PageZones::Off, |d| {
                    d.child(well_row(
                        "A click in the middle shows or hides everything",
                        "With the page edges on, a click in the middle third shows or hides everything around the page, as Focus mode does. Turn it off if a light tap keeps doing that; F11 still does.",
                        switch(
                            "middle-click-focus",
                            st.middle_click_focus,
                            st,
                            change(ws, |s: &mut Style| {
                                s.middle_click_focus = !s.middle_click_focus
                            }),
                        ),
                        st,
                    ))
                }),
            st,
        ))
        .child(group(
            "Page colour",
            Some("For PDFs, comics, DjVu and XPS. Soft grey dims white paper to a light grey, for less glare; Dark turns white paper dark and keeps pictures' colours; Theme colours use your theme's page and text colours; Custom uses a colour you pick. Shift+I switches between the file's own colours and the one chosen here. Books and Markdown follow the theme already."),
            div()
                .id("page-colour")
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(div().flex().child(segmented(
                    crate::settings::PageColour::ALL
                        .into_iter()
                        .map(|v| {
                            (
                                SharedString::from(v.label()),
                                st.page_colour == v,
                                change(ws, move |s: &mut Style| {
                                    s.page_colour = v;
                                    // Shift+I comes back to this one.
                                    if v != crate::settings::PageColour::Original {
                                        s.page_colour_back = v;
                                    }
                                }),
                            )
                        })
                        .collect(),
                    st,
                )))
                .when(st.page_colour == crate::settings::PageColour::Custom, |d| {
                    d.child(page_colour_picker(ws, st, hex, window))
                })
                .into_any_element(),
            st,
        ))
        .child(group(
            "Sharper text",
            Some("For PDFs and XPS. Darkens the soft edges of letters so thin or light text reads crisper, much as Adobe's and Edge's PDF views draw it. Pictures on the page come out a little darker too. Off: pages exactly as the document draws them."),
            well_row(
                "Sharper text",
                "",
                switch(
                    "darker-text",
                    st.darker_text,
                    st,
                    change(ws, |s: &mut Style| s.darker_text = !s.darker_text),
                ),
                st,
            ),
            st,
        ))
        .child(group(
            "Comics",
            Some("For manga and other comics read from right to left: the left arrow key goes to the next page, and two pages side by side start from the right."),
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(well_row(
                    "Read comics right to left",
                    "",
                    switch(
                        "comic-rtl",
                        st.comic_rtl,
                        st,
                        change(ws, |s: &mut Style| s.comic_rtl = !s.comic_rtl),
                    ),
                    st,
                ))
                .child(well_row(
                    "Go straight on to the next chapter",
                    "For a comic that's one chapter of a series in its folder: going on past the last page opens the next chapter in the same tab, from one season's folder into the next. Other files keep the offer of the next book.",
                    switch(
                        "next-chapter",
                        st.next_chapter,
                        st,
                        change(ws, |s: &mut Style| s.next_chapter = !s.next_chapter),
                    ),
                    st,
                ))
                .child(well_row(
                    "Gap between pages",
                    "Comics only (CBZ, CBR, CB7, zips of pictures). At None and Hairline the pages lose their shadow and rounded corners.",
                    div()
                        .id("comic-gap")
                        .child(segmented(
                            [
                                (crate::i18n::tr("None"), 0u16),
                                (crate::i18n::tr("Hairline"), 4),
                                (crate::i18n::tr("Small"), 10),
                                (crate::i18n::tr("Normal"), crate::settings::COMIC_GAP_DEFAULT),
                                (crate::i18n::tr("Wide"), crate::settings::COMIC_GAP_MAX),
                            ]
                            .into_iter()
                            .map(|(name, gap)| {
                                (
                                    SharedString::from(name),
                                    st.comic_gap == gap,
                                    change(ws, move |s: &mut Style| s.comic_gap = gap),
                                )
                            })
                            .collect(),
                            st,
                        ))
                        .into_any_element(),
                    st,
                )),
            st,
        ))
        .child(group(
            "At the end of a book",
            Some("Going on past the last page (N, the arrow keys, Space or Page Down) offers the next file in the same folder, in name order. Go on once more to open it in the same tab."),
            well_row(
                "Go on to the next book",
                "",
                switch(
                    "next-book",
                    st.next_book,
                    st,
                    change(ws, |s: &mut Style| s.next_book = !s.next_book),
                ),
                st,
            ),
            st,
        ))
        .child(group(
            "Page numbers",
            Some("Many books number their front matter i, ii, iii and start 1 at the first chapter. With this on, Kitab shows those labels in the page box, the status bar and the contents list, and Go to page takes them (\"iv\" or a plain number)."),
            well_row(
                "Use the document's own page labels",
                "",
                switch(
                    "page-labels",
                    st.page_labels,
                    st,
                    change(ws, |s: &mut Style| s.page_labels = !s.page_labels),
                ),
                st,
            ),
            st,
        ))
        .child(group(
            "Read aloud",
            Some("Ctrl+Shift+U, or the speaker in the dock, reads from the selection or from the top of the page in view, and the pages follow along. The voices are your system's own: add more in its speech or language settings."),
            read_aloud_rows(ws, st),
            st,
        ))
        .child(group(
            "Markdown typeface",
            Some("The font Markdown is read in: System, Serif or Mono (the code font below), or any font on your computer under Other font. The Aa button in the dock switches it too."),
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .id("md-face")
                        .flex()
                        .child(segmented(
                            crate::settings::MdFace::ALL
                                .into_iter()
                                .map(|v| {
                                    (
                                        SharedString::from(v.label()),
                                        st.md_face_is(v),
                                        change(ws, move |s: &mut Style| {
                                            s.md_face = v;
                                            s.md_custom = false;
                                        }),
                                    )
                                })
                                .collect(),
                            st,
                        )),
                )
                .child(md_font_row(ws, st))
                .into_any_element(),
            st,
        ))
        .child(group(
            "Markdown text size",
            Some("The size Markdown files open at. Ctrl+= and Ctrl+- (or the Aa button in the dock) change it for one file; Default size comes back here."),
            div()
                .id("md-text")
                .flex()
                .child(segmented(
                    crate::settings::MD_TEXT_SIZES
                        .into_iter()
                        .map(|v| {
                            (
                                SharedString::from(format!("{v} %")),
                                st.md_text == v,
                                change(ws, move |s: &mut Style| s.md_text = v),
                            )
                        })
                        .collect(),
                    st,
                ))
                .into_any_element(),
            st,
        ))
        .child(group(
            "Code colours",
            Some("Syntax colours in Markdown code blocks."),
            code_cards,
            st,
        ))
        .child(group(
            "Code font",
            Some("For code in Markdown, the Markdown editor and keyboard keys. Your system's monospace fonts are listed."),
            code_font_row(ws, st),
            st,
        ))
        .child(group(
            "Text file font",
            Some("For text, JSON, log, INI and .env files while you edit them. Their typography button in the dock changes the size too."),
            text_font_row(ws, st),
            st,
        ))
        .child(group(
            "Books",
            Some("Typeface, line spacing and margins for EPUB, MOBI, FB2 and text files. Book's own keeps what the book sets. Zoom in a book changes its text size."),
            book_rows(ws, st),
            st,
        ))
        .child(group(
            "Status bar",
            Some("A slim bar along the bottom of the page: facts about the file on the left (point at them for the file's location), where you are on the right. Ctrl+I shows or hides it."),
            status_rows(ws, st),
            st,
        ))
        .child(group(
            "Drawing and markup",
            Some("Pen, highlighter, lines, arrows and shapes on PDFs, comics and XPS (Ctrl+Shift+D). In a PDF, Ctrl+S saves them into the file."),
            well_row(
                "Show the markup tools",
                "",
                switch("markup-tools", st.markup, st, change(ws, |s: &mut Style| s.markup = !s.markup)),
                st,
            ),
            st,
        ))
        .child(group(
            "Link previews",
            Some("Hold Ctrl (Cmd on a Mac) and point at a link to another place in a PDF, or Ctrl+click or right-click it, such as a reference, a figure or a table, to see that part of the page in a small card, with Go there. Off: a click always follows the link, and right-click shows the page menu."),
            well_row(
                "Preview where links go",
                "",
                switch(
                    "link-preview",
                    st.link_preview,
                    st,
                    change(ws, |s: &mut Style| s.link_preview = !s.link_preview),
                ),
                st,
            ),
            st,
        ))
        .child(group(
            "Look up",
            Some("Select text, then right-click it to look it up on these sites, in your browser, or Wikipedia and Wiktionary in a card inside Kitab when that is on. Nothing is sent until you choose one."),
            lookup_rows(ws, st),
            st,
        ))
        .child(group(
            "Focus mode",
            Some("F11 hides these for distraction-free reading. Point at the top edge for the window buttons and a way back."),
            minimal_rows(ws, st),
            st,
        ))
        .into_any_element()
}

/// Settings › Reading › Look up: on or off, the sites, and the language.
fn lookup_rows(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    use crate::lookup::Site;
    let mut col = div().flex().flex_col().gap(px(8.0)).child(well_row(
        "Look up in the right-click menu",
        "",
        switch(
            "lookup-on",
            st.lookup,
            st,
            change(ws, |s: &mut Style| s.lookup = !s.lookup),
        ),
        st,
    ));
    if !st.lookup {
        return col.into_any_element();
    }
    col = col.child(well_row(
        "Show Wikipedia and Wiktionary inside Kitab",
        "A card beside the page, without opening the browser. Kitab asks Wikipedia or Wiktionary for the selected text when you choose it. Off: they open in the browser like the others.",
        switch(
            "lookup-in-kitab",
            st.lookup_in_kitab,
            st,
            change(ws, |s: &mut Style| s.lookup_in_kitab = !s.lookup_in_kitab),
        ),
        st,
    ));
    for (ix, site) in Site::ALL.into_iter().enumerate() {
        let on = st.lookup_sites.iter().any(|id| id == site.id());
        col = col.child(logo_row(
            site.logo(),
            site.label(),
            switch(
                ("lookup-site", ix),
                on,
                st,
                change(ws, move |s: &mut Style| {
                    let sites = std::sync::Arc::make_mut(&mut s.lookup_sites);
                    if sites.iter().any(|id| id == site.id()) {
                        sites.retain(|id| id != site.id());
                    } else {
                        sites.push(site.id().to_string());
                    }
                }),
            ),
            st,
        ));
    }
    let ws2 = ws.clone();
    let spot = DropAnchor::default();
    let picker = crate::kbd::stop_solid(div().id("lookup-lang"), st)
        .relative()
        .h(st.px(|m| m.control_height))
        .max_w(px(260.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .rounded(st.px(|m| m.control_radius))
        .bg(st.c(|c| c.raised))
        .shadow(st.well())
        .border_1()
        .border_color(st.c(|c| c.line))
        .cursor_pointer()
        .text_size(st.px(|m| m.ui_text))
        .text_color(st.c(|c| c.text))
        .hover(|d| d.bg(st.raised_hover()))
        .child(
            div()
                .truncate()
                .child(crate::lookup::language_label(&st.lookup_lang)),
        )
        .child(
            svg()
                .path(icon("chevron-down"))
                .size(px(12.0))
                .flex_none()
                .text_color(st.c(|c| c.muted)),
        )
        .child(spot.probe())
        .on_click(move |e: &gpui::ClickEvent, window, cx| {
            let at = spot.at(e);
            let _ = ws2.update(cx, |ws, cx| ws.lookup_language_menu(at, window, cx));
        })
        .into_any_element();
    col.child(well_row(
        "Language",
        "Wikipedia and Wiktionary in this language, and translations into it.",
        picker,
        st,
    ))
    .into_any_element()
}

/// Focus mode's full-screen switch, named for what it covers here.
fn fill_screen_label() -> &'static str {
    if cfg!(target_os = "macos") {
        crate::i18n::tr("Fill the whole screen, over the menu bar and Dock")
    } else {
        crate::i18n::tr("Fill the whole screen, over the taskbar")
    }
}

fn minimal_rows(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    let h = st.minimal_hides;
    let row = |id: &'static str, label: &'static str, on: bool, f: fn(&mut Style)| {
        well_row(label, "", switch(id, on, st, change(ws, f)), st)
    };
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(row(
            "min-tabs",
            crate::i18n::tr("Hide the tabs"),
            h.tabs,
            |s| s.minimal_hides.tabs = !s.minimal_hides.tabs,
        ))
        .child(row(
            "min-sidebar",
            crate::i18n::tr("Hide the sidebar"),
            h.sidebar,
            |s| s.minimal_hides.sidebar = !s.minimal_hides.sidebar,
        ))
        .child(row(
            "min-dock",
            crate::i18n::tr("Hide the quick dock"),
            h.dock,
            |s| s.minimal_hides.dock = !s.minimal_hides.dock,
        ))
        .child(row(
            "min-nav",
            crate::i18n::tr("Hide the page navigator"),
            h.page_navigator,
            |s| s.minimal_hides.page_navigator = !s.minimal_hides.page_navigator,
        ))
        .child(row(
            "min-full-screen",
            fill_screen_label(),
            h.full_screen,
            |s| s.minimal_hides.full_screen = !s.minimal_hides.full_screen,
        ))
        .child(well_row(
            "Hide the corner buttons",
            "Contents and Exit focus mode, bottom right. F11, Ctrl+B and the top edge still work.",
            switch(
                "min-corner",
                h.corner,
                st,
                change(ws, |s: &mut Style| {
                    s.minimal_hides.corner = !s.minimal_hides.corner
                }),
            ),
            st,
        ))
        .into_any_element()
}

/// A few lines of Rust in a code palette.
fn code_preview(t: kitab_theme::CodeTheme, st: &Style) -> AnyElement {
    let mut preview = st.clone();
    preview.code_theme = t;
    let k = |kind| crate::reader::code_color(&preview, kind);
    use kitab_md::TokenKind as K;
    let line = |parts: Vec<(&'static str, K)>| {
        let mut row = div().flex().whitespace_nowrap();
        for (text, kind) in parts {
            row = row.child(div().text_color(k(kind)).child(text));
        }
        row
    };
    let bg = preview
        .code_palette()
        .map_or(st.c(|c| c.panel), |p| crate::style::hsla(p.background));
    div()
        .size_full()
        .px(px(10.0))
        .py(px(8.0))
        .bg(bg)
        .flex()
        .flex_col()
        .font_family("Consolas")
        .text_size(px(10.5))
        .line_height(px(15.0))
        .child(line(vec![("// cache", K::Comment)]))
        .child(line(vec![
            ("fn ", K::Keyword),
            ("evict", K::Function),
            ("(n: ", K::Plain),
            ("u32", K::Type),
            (") {", K::Punctuation),
        ]))
        .child(line(vec![
            ("  let s = ", K::Plain),
            ("\"kitab\"", K::String),
            (";", K::Punctuation),
        ]))
        .child(line(vec![("  n + ", K::Plain), ("42", K::Number)]))
        .child(line(vec![("}", K::Punctuation)]))
        .into_any_element()
}

// ── pieces ───────────────────────────────────────────────────────────────

pub(crate) type Click = Box<dyn Fn(&mut Window, &mut App)>;

/// Where a drop-down button is, so its menu opens under the button's left
/// edge rather than at the click (the chevron sits at the far right). Put
/// `probe()` in the button (made `.relative()`), then open at `at(e)`.
#[derive(Clone, Default)]
pub(crate) struct DropAnchor(std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>);

impl DropAnchor {
    pub(crate) fn probe(&self) -> impl IntoElement {
        let cell = self.0.clone();
        gpui::canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }

    pub(crate) fn at(&self, e: &gpui::ClickEvent) -> gpui::Point<gpui::Pixels> {
        self.0
            .get()
            .map_or(e.position(), |b| point(b.left(), b.bottom() + px(4.0)))
    }
}

/// A click handler that changes the look and saves settings.json.
/// Settings › Appearance › Language: a dropdown, as twelve languages and
/// System don't fit a row of buttons. It names the language System picked.
fn language_picker(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    let name = language_label(&st.language);
    let ws = ws.clone();
    let spot = DropAnchor::default();
    crate::kbd::stop_solid(div().id("language"), st)
        .relative()
        .h(st.px(|m| m.control_height))
        .max_w(px(300.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .rounded(st.px(|m| m.control_radius))
        .bg(st.c(|c| c.raised))
        .shadow(st.well())
        .border_1()
        .border_color(st.c(|c| c.line))
        .cursor_pointer()
        .text_size(st.px(|m| m.ui_text))
        .text_color(st.c(|c| c.text))
        .hover(|d| d.bg(st.raised_hover()))
        .child(div().truncate().child(name))
        .child(
            svg()
                .path(icon("chevron-down"))
                .size(px(12.0))
                .flex_none()
                .text_color(st.c(|c| c.muted)),
        )
        .child(spot.probe())
        .on_click(move |e: &gpui::ClickEvent, window, cx| {
            let at = spot.at(e);
            let _ = ws.update(cx, |ws, cx| ws.language_menu(at, window, cx));
        })
        .into_any_element()
}

/// The language setting as the dropdown shows it: a language's own name, or
/// System with the language it follows ("System (English)").
pub(crate) fn language_label(setting: &str) -> String {
    if setting == crate::i18n::SYSTEM {
        format!(
            "{} ({})",
            crate::i18n::tr("System"),
            crate::i18n::resolve(crate::i18n::SYSTEM).name
        )
    } else {
        crate::i18n::resolve(setting).name.to_string()
    }
}

/// Settings › Reading › Code font: a button that lists the monospace fonts.
fn code_font_row(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    let name = if st.code_font.trim().is_empty() {
        crate::i18n::trf(
            "System default ({font})",
            &[("font", crate::style::default_code_font())],
        )
    } else {
        st.code_font.clone()
    };
    let ws = ws.clone();
    let pick = font_button(
        "code-font",
        name,
        st.code_font(),
        st,
        move |at, window, cx| {
            let _ = ws.update(cx, |ws, cx| ws.code_font_menu(at, window, cx));
        },
    );
    well_row("Font", "", pick, st)
}

/// The font text and data files are edited in: the code font until chosen.
fn text_font_row(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    let name = if st.text_font.trim().is_empty() {
        crate::i18n::trf("Same as code ({font})", &[("font", &st.code_font())])
    } else {
        st.text_font.clone()
    };
    let ws = ws.clone();
    let pick = font_button(
        "text-font",
        name,
        st.text_font(),
        st,
        move |at, window, cx| {
            let _ = ws.update(cx, |ws, cx| ws.text_font_menu(at, window, cx));
        },
    );
    well_row("Font", "", pick, st)
}

/// Markdown typeface › Other font: any font on the computer.
fn md_font_row(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    let ws = ws.clone();
    other_font_row(
        "md-font",
        &st.md_font,
        st.md_custom,
        st,
        move |at, window, cx| {
            let _ = ws.update(cx, |ws, cx| ws.md_font_menu(at, window, cx));
        },
    )
}

/// Books › Other font, the same (GitHub #220).
fn book_font_row(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    let ws = ws.clone();
    let on = matches!(st.book_style.face, kitab_core::BookFace::Other(_));
    other_font_row("book-font", &st.book_font, on, st, move |at, window, cx| {
        let _ = ws.update(cx, |ws, cx| ws.book_font_menu(at, window, cx));
    })
}

/// A font of the reader's own: shown in that font once chosen; "Choose a
/// font" before.
fn other_font_row(
    id: &'static str,
    font: &str,
    on: bool,
    st: &Style,
    open: impl Fn(gpui::Point<gpui::Pixels>, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let own = font.trim();
    let (name, family) = if own.is_empty() {
        (
            crate::i18n::tr("Choose a font").to_string(),
            crate::settings::MdFace::System.family().into(),
        )
    } else {
        (own.to_string(), SharedString::from(own.to_string()))
    };
    let pick = font_button(id, name, family, st, open);
    let on = if on && !own.is_empty() {
        crate::i18n::tr("In use")
    } else {
        ""
    };
    well_row("Other font", on, pick, st)
}

/// A button showing a font's name in that font, opening a list of fonts.
fn font_button(
    id: &'static str,
    name: String,
    family: SharedString,
    st: &Style,
    open: impl Fn(gpui::Point<gpui::Pixels>, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let spot = DropAnchor::default();
    crate::kbd::stop_solid(div().id(id), st)
        .relative()
        .h(st.px(|m| m.control_height))
        .max_w(px(300.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .rounded(st.px(|m| m.control_radius))
        .bg(st.c(|c| c.raised))
        .shadow(st.well())
        .border_1()
        .border_color(st.c(|c| c.line))
        .cursor_pointer()
        .text_size(st.px(|m| m.ui_text))
        .text_color(st.c(|c| c.text))
        .hover(|d| d.bg(st.raised_hover()))
        .child(div().truncate().font_family(family).child(name))
        .child(
            svg()
                .path(icon("chevron-down"))
                .size(px(12.0))
                .flex_none()
                .text_color(st.c(|c| c.muted)),
        )
        .child(spot.probe())
        .on_click(move |e: &gpui::ClickEvent, window, cx| open(spot.at(e), window, cx))
        .into_any_element()
}

/// "Match the system": a switch, and (when on) which light and which dark
/// theme the system's modes bring.
/// Your own themes: open the folder, read it again, and what's wrong with
/// any file that couldn't be used.
fn own_themes_row(ws: &WeakEntity<Workspace>, st: &Style, problems: &[String]) -> AnyElement {
    let buttons = div()
        .flex()
        .gap(px(8.0))
        .child(system::button(
            "themes-folder",
            "Open folder",
            false,
            st,
            system::act(ws, |ws, cx| ws.open_themes_folder(cx)),
        ))
        .child(system::button(
            "themes-reload",
            "Reload",
            false,
            st,
            system::act(ws, |ws, cx| ws.reload_themes_now(cx)),
        ))
        .into_any_element();
    let mut col = div().flex().flex_col().gap(px(6.0)).child(well_row(
        "Your own themes",
        "JSON files in the themes folder show here after the built-in ones. Any colour a file leaves out comes from a built-in theme.",
        buttons,
        st,
    ));
    for p in problems.iter().take(8) {
        col = col.child(
            div()
                .px(px(14.0))
                .text_size(px(12.0))
                .text_color(st.c(|c| c.bad))
                .child(p.clone()),
        );
    }
    col.into_any_element()
}

fn system_theme_rows(ws: &WeakEntity<Workspace>, st: &Style, themes: &[Theme]) -> AnyElement {
    let toggle: Click = {
        let ws = ws.clone();
        Box::new(move |window, cx| {
            let _ = ws.update(cx, |ws, cx| {
                ws.change_style(&|s: &mut Style| s.system_theme = !s.system_theme, cx);
                ws.follow_system_theme(window, cx);
            });
        })
    };
    let mut col = div().flex().flex_col().gap(px(8.0)).child(well_row(
        "Match the system's light or dark mode",
        "",
        switch("system-theme", st.system_theme, st, toggle),
        st,
    ));
    if st.system_theme {
        for (dark, id, label) in [
            (false, "In light mode", crate::i18n::tr("In light mode")),
            (true, "In dark mode", crate::i18n::tr("In dark mode")),
        ] {
            let kind = if dark {
                kitab_theme::Appearance::Dark
            } else {
                kitab_theme::Appearance::Light
            };
            let now = if dark {
                &st.dark_theme
            } else {
                &st.light_theme
            };
            let choices = themes
                .iter()
                .filter(|t| t.appearance == kind)
                .map(|t| {
                    let id = t.id.clone();
                    let ws = ws.clone();
                    let click: Click = Box::new(move |window, cx| {
                        let id = id.clone();
                        let _ = ws.update(cx, |ws, cx| {
                            ws.change_style(
                                &|s: &mut Style| {
                                    if dark {
                                        s.dark_theme = id.clone();
                                    } else {
                                        s.light_theme = id.clone();
                                    }
                                },
                                cx,
                            );
                            ws.follow_system_theme(window, cx);
                        });
                    });
                    (SharedString::from(t.name.clone()), *now == t.id, click)
                })
                .collect();
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .w(px(110.0))
                            .text_size(st.px(|m| m.ui_text))
                            .text_color(st.c(|c| c.muted))
                            .child(label),
                    )
                    .child(div().id(id).flex().child(segmented(choices, st))),
            );
        }
    }
    col.into_any_element()
}

fn change(ws: &WeakEntity<Workspace>, f: impl Fn(&mut Style) + 'static) -> Click {
    let ws = ws.clone();
    Box::new(move |_, cx| {
        let _ = ws.update(cx, |ws, cx| ws.change_style(&f, cx));
    })
}

/// A document icon style's icons in a row on the page colour (Settings ›
/// File types › Icon style, DESIGN.md § Document icons): PDF, EPUB, JSON and
/// Markdown at 16 or 24 px, or seven formats at 48.
pub(crate) fn doc_icon_strip(
    style: kitab_os::assoc::IconStyle,
    size: u32,
    st: &Style,
) -> AnyElement {
    let exts: &[&str] = if size >= 48 {
        &["pdf", "epub", "md", "json", "csv", "txt", "cbz"]
    } else {
        &["pdf", "epub", "json", "md"]
    };
    let (gap, pad, radius) = match size {
        48.. => (10.0, 10.0, 8.0),
        24.. => (4.0, 4.0, 6.0),
        _ => (2.0, 3.0, 5.0),
    };
    div()
        .flex()
        .flex_none()
        .items_end()
        .gap(px(gap))
        .p(px(pad))
        .rounded(px(radius))
        .bg(st.c(|c| c.bg))
        .children(exts.iter().map(|e| {
            img(gpui::ImageSource::Resource(gpui::Resource::Embedded(
                format!("doc-icons/{}/{e}-{size}.png", style.id()).into(),
            )))
            .size(px(size as f32))
            .flex_none()
        }))
        .into_any_element()
}

fn group(title: &str, note: Option<&str>, content: impl IntoElement, st: &Style) -> AnyElement {
    div()
        .relative()
        .children(found_marker(title, 8.0, 14.0, st))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(st.c(|c| c.text))
                // Found by its English title (search), shown translated.
                .child(crate::i18n::tr_any(title).to_string()),
        )
        .children(note.map(|n| {
            div()
                .mt(px(-4.0))
                .text_size(px(12.0))
                .text_color(st.c(|c| c.muted))
                // Shortcuts as the Mac writes them there (Cmd+G).
                .child(crate::shortcuts::for_os(crate::i18n::tr_any(n)).into_owned())
        }))
        .child(content)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn choice_card(
    id: ElementId,
    selected: bool,
    label: SharedString,
    hint: Option<&str>,
    preview: AnyElement,
    width: f32,
    st: &Style,
    on_click: Click,
) -> AnyElement {
    let ring = BoxShadow {
        color: st.c(|c| c.accent),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(1.0),
    };
    let mut shadow = st.elev();
    shadow.push(ring);
    crate::kbd::stop_solid(div().id(id), st)
        .w(px(width))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(8.0))
        .rounded(px(12.0))
        .border_1()
        .cursor_pointer()
        .when(selected, |d| {
            d.border_color(st.c(|c| c.accent))
                .bg(st.c(|c| c.raised))
                .shadow(shadow)
        })
        .when(!selected, |d| {
            d.border_color(st.c(|c| c.line))
                .hover(|d| d.bg(st.hover_bg()))
        })
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(
            div()
                .h(px(96.0))
                .rounded(px(8.0))
                .overflow_hidden()
                .child(preview),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(2.0))
                .text_size(st.px(|m| m.ui_text))
                .text_color(st.c(|c| c.text))
                .child(
                    div()
                        .flex_1()
                        .child(crate::i18n::tr_any(label.as_ref()).to_string()),
                )
                .when(selected, |d| {
                    d.child(
                        svg()
                            .path(icon("check"))
                            .size(px(14.0))
                            .text_color(st.c(|c| c.accent)),
                    )
                }),
        )
        .children(hint.map(|h| {
            div()
                .mt(px(-4.0))
                .px(px(2.0))
                .text_size(px(11.5))
                .text_color(st.c(|c| c.faint))
                .child(crate::shortcuts::for_os(crate::i18n::tr_any(h)).into_owned())
        }))
        .into_any_element()
}

fn well_row(title: &str, body: &str, control: AnyElement, st: &Style) -> AnyElement {
    icon_row(None, title, body, control, st)
}

/// A well row with a site's logo before its title (Look up).
fn logo_row(l: crate::menu::Logo, title: &str, control: AnyElement, st: &Style) -> AnyElement {
    div()
        .relative()
        .children(found_marker(title, 0.0, 12.0, st))
        .flex()
        .items_center()
        .gap(px(12.0))
        .px(px(14.0))
        .py(px(12.0))
        .rounded(px(12.0))
        .bg(st.c(|c| c.panel))
        .shadow(st.well())
        .child(crate::menu::logo(l, 18.0, st))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(st.px(|m| m.ui_text))
                .text_color(st.c(|c| c.text))
                .child(crate::i18n::tr_any(title).to_string()),
        )
        .child(control)
        .into_any_element()
}

/// A well row with a muted 18 px icon before its title.
fn icon_row(
    name: Option<&str>,
    title: &str,
    body: &str,
    control: AnyElement,
    st: &Style,
) -> AnyElement {
    div()
        .relative()
        .children(found_marker(title, 0.0, 12.0, st))
        .flex()
        .items_center()
        .gap(px(16.0))
        .px(px(14.0))
        .py(px(12.0))
        .rounded(px(12.0))
        .bg(st.c(|c| c.panel))
        .shadow(st.well())
        .children(name.map(|n| {
            svg()
                .path(icon(n))
                .flex_none()
                .size(px(18.0))
                .mr(px(-4.0))
                .text_color(st.c(|c| c.muted))
        }))
        .child(
            div()
                .flex_1()
                // Long notes wrap instead of pushing the control out.
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(st.px(|m| m.ui_text))
                        .text_color(st.c(|c| c.text))
                        .child(crate::i18n::tr_any(title).to_string()),
                )
                .when(!body.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(st.c(|c| c.muted))
                            .child(
                                crate::shortcuts::for_os(crate::i18n::tr_any(body)).into_owned(),
                            ),
                    )
                }),
        )
        .child(div().flex_none().child(control))
        .into_any_element()
}

/// `control` inside a div with its own id, so the ids of its children are
/// scoped to it.
fn ided(id: &'static str, control: AnyElement) -> AnyElement {
    div().id(id).flex().child(control).into_any_element()
}

/// A row of choices, one of them on (Settings › Reading › Books).
///
/// Each choice's id is its label and position, so two rows that share a label
/// at the same position (Book's own, say) need a parent with its own id:
/// without one they share click and focus state, and only the first works.
pub(crate) fn segmented(choices: Vec<(SharedString, bool, Click)>, st: &Style) -> AnyElement {
    segmented_row(choices, false, st)
}

/// The same row, stretched across its parent, choices sharing the width
/// (a menu's typeface row).
pub(crate) fn segmented_fill(choices: Vec<(SharedString, bool, Click)>, st: &Style) -> AnyElement {
    segmented_row(choices, true, st)
}

fn segmented_row(choices: Vec<(SharedString, bool, Click)>, fill: bool, st: &Style) -> AnyElement {
    let mut row = div()
        .flex()
        .when(fill, |d| d.flex_1())
        .when(!fill, |d| d.flex_none())
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(px(8.0))
        .bg(st.c(|c| c.hover))
        .shadow(st.well());
    for (i, (label, on, click)) in choices.into_iter().enumerate() {
        row = row.child(
            crate::kbd::stop_fill(
                div().id(ElementId::NamedInteger(label.clone(), i as u64)),
                st,
                if on {
                    st.c(|c| c.raised)
                } else {
                    st.c(|c| c.hover)
                },
            )
            .h(px(26.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .when(fill, |d| d.flex_1().justify_center())
            .rounded(px(6.0))
            .text_size(px(12.5))
            .cursor_pointer()
            .when(on, |d| {
                d.bg(st.c(|c| c.raised))
                    .shadow(st.elev())
                    .text_color(st.c(|c| c.text))
            })
            .when(!on, |d| {
                d.text_color(st.c(|c| c.muted))
                    .hover(|d| d.text_color(st.c(|c| c.text)))
            })
            .on_click(move |_, window, cx| click(window, cx))
            .child(crate::i18n::tr_any(label.as_ref()).to_string()),
        );
    }
    row.into_any_element()
}

/// Settings › Home: covers or a list, the covers' size, and what sits above
/// the books; a small Home at the top follows every choice.
fn home_section(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    use crate::settings::{CoverSize, HomeLayout};
    let mut layout_cards = div().flex().flex_wrap().gap(px(12.0));
    for (ix, l) in HomeLayout::ALL.into_iter().enumerate() {
        layout_cards = layout_cards.child(choice_card(
            ("home-layout", ix).into(),
            st.home_layout == l,
            l.label().into(),
            Some(l.hint()),
            home_preview(l, st.cover_size, true, true, 0.6, st),
            220.0,
            st,
            change(ws, move |s| s.home_layout = l),
        ));
    }
    let sizes = CoverSize::ALL
        .into_iter()
        .map(|c| {
            (
                SharedString::from(c.label()),
                st.cover_size == c,
                change(ws, move |s: &mut Style| s.cover_size = c),
            )
        })
        .collect();
    let size_row = div()
        .id("home-cover-size")
        .child(segmented(sizes, st))
        .into_any_element();
    let shows = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(well_row(
            "Reading stats",
            "Time read today and this week, and your streak.",
            switch(
                "home-stats",
                st.home_stats,
                st,
                change(ws, |s: &mut Style| s.home_stats = !s.home_stats),
            ),
            st,
        ))
        .child(well_row(
            "Continue reading",
            "Up to three books you're partway through, on Recent.",
            switch(
                "home-continue",
                st.home_continue,
                st,
                change(ws, |s: &mut Style| s.home_continue = !s.home_continue),
            ),
            st,
        ));
    div()
        .flex()
        .flex_col()
        .gap(px(28.0))
        .child(
            div()
                .w(px(440.0))
                .h(px(220.0))
                .rounded(px(10.0))
                .overflow_hidden()
                .border_1()
                .border_color(st.c(|c| c.line))
                .child(home_preview(
                    st.home_layout,
                    st.cover_size,
                    st.home_stats,
                    st.home_continue,
                    1.0,
                    st,
                )),
        )
        .child(group(
            "When Kitab starts",
            Some("Opening a file from your folders adds it as a tab: the tabs you had stay."),
            div()
                .id("startup")
                .flex()
                .child(segmented(
                    crate::settings::Startup::ALL
                        .into_iter()
                        .map(|v| {
                            (
                                SharedString::from(v.label()),
                                st.startup == v,
                                change(ws, move |s: &mut Style| s.startup = v),
                            )
                        })
                        .collect(),
                    st,
                ))
                .into_any_element(),
            st,
        ))
        .child(group("Layout", None, layout_cards, st))
        .child(group(
            "Covers",
            None,
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(well_row(
                    "Cover size",
                    "How big the books are in the Covers layout.",
                    size_row,
                    st,
                ))
                .child(well_row(
                    "Reading progress",
                    "A bar under each book showing how far you've read, in Covers and List. Continue reading keeps its own.",
                    switch(
                        "home-progress",
                        st.home_progress,
                        st,
                        change(ws, |s: &mut Style| s.home_progress = !s.home_progress),
                    ),
                    st,
                ))
                .child(well_row(
                    "Show file names",
                    "Name each book by its file name instead of the title inside it, in Covers and List.",
                    switch(
                        "home-file-names",
                        st.home_file_names,
                        st,
                        change(ws, |s: &mut Style| s.home_file_names = !s.home_file_names),
                    ),
                    st,
                )),
            st,
        ))
        .child(group("Above the books", None, shows, st))
        .into_any_element()
}

/// A tiny Home: the header, the stats and Continue reading if shown, then
/// covers (at the chosen size) or list rows. `scale` shrinks it for a card.
fn home_preview(
    layout: crate::settings::HomeLayout,
    size: crate::settings::CoverSize,
    stats: bool,
    continuing: bool,
    scale: f32,
    st: &Style,
) -> AnyElement {
    let k = |v: f32| px(v * scale);
    let bar = |w: f32, c: gpui::Hsla| div().w(k(w)).h(k(5.0)).rounded_full().bg(c);
    let muted = st.c(|c| c.line);
    // Covers in the theme's own colours, at a few strengths.
    let alphas = [0.55, 0.3, 0.75, 0.4, 0.62, 0.25, 0.5, 0.68];
    let tint = |i: usize| st.ca(|c| c.accent, alphas[i % alphas.len()]);
    let mut body = div().flex().flex_col().gap(k(10.0)).p(k(14.0));
    body = body.child(
        div()
            .flex()
            .items_center()
            .gap(k(8.0))
            .child(bar(40.0, st.c(|c| c.text)))
            .child(div().flex_1())
            .child(
                div()
                    .w(k(70.0))
                    .h(k(12.0))
                    .rounded(k(4.0))
                    .bg(st.c(|c| c.raised)),
            ),
    );
    if stats {
        body = body.child(div().flex().gap(k(6.0)).children((0..3).map(|_| {
            div()
                .w(k(46.0))
                .h(k(14.0))
                .rounded(k(4.0))
                .bg(st.c(|c| c.raised))
        })));
    }
    if continuing {
        body = body.child(div().flex().gap(k(8.0)).children((0..2).map(|i| {
            div()
                .flex()
                .gap(k(6.0))
                .p(k(5.0))
                .w(k(110.0))
                .rounded(k(5.0))
                .bg(st.c(|c| c.raised))
                .child(div().w(k(14.0)).h(k(20.0)).rounded(k(2.0)).bg(tint(i + 4)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(k(4.0))
                        .child(bar(56.0, muted))
                        .child(bar(36.0, st.c(|c| c.accent))),
                )
        })));
    }
    match layout {
        crate::settings::HomeLayout::Covers => {
            let w = size.width() * 0.26;
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(k(8.0))
                    .children((0..8).map(|i| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(k(4.0))
                            .child(div().w(k(w)).h(k(w * 1.5)).rounded(k(2.0)).bg(tint(i)))
                            .child(bar(w * 0.8, muted))
                    })),
            );
        }
        crate::settings::HomeLayout::List => {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(k(6.0))
                    .children((0..5).map(|i| {
                        div()
                            .flex()
                            .items_center()
                            .gap(k(8.0))
                            .child(div().w(k(10.0)).h(k(15.0)).rounded(k(2.0)).bg(tint(i)))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(k(3.0))
                                    .child(bar(90.0 - i as f32 * 8.0, st.c(|c| c.muted)))
                                    .child(bar(50.0, muted)),
                            )
                            .child(
                                div()
                                    .w(k(40.0))
                                    .h(k(3.0))
                                    .rounded_full()
                                    .bg(st.c(|c| c.accent)),
                            )
                    })),
            );
        }
    }
    div()
        .size_full()
        .bg(st.c(|c| c.bg))
        .overflow_hidden()
        .child(body)
        .into_any_element()
}

/// The status bar's switch and its items.
fn status_rows(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    let i = st.status_items;
    let row =
        |id: &'static str, label: &'static str, note: &'static str, on: bool, f: fn(&mut Style)| {
            well_row(label, note, switch(id, on, st, change(ws, f)), st)
        };
    let mut col = div().flex().flex_col().gap(px(8.0)).child(row(
        "status-bar",
        crate::i18n::tr("Show the status bar"),
        "",
        st.file_info,
        |s| s.file_info = !s.file_info,
    ));
    if st.file_info {
        col = col
            .child(row(
                "status-format",
                crate::i18n::tr("Format"),
                crate::i18n::tr("PDF, EPUB, Markdown…"),
                i.format,
                |s| s.status_items.format = !s.status_items.format,
            ))
            .child(row(
                "status-size",
                crate::i18n::tr("File size"),
                "",
                i.size,
                |s| s.status_items.size = !s.status_items.size,
            ))
            .child(row(
                "status-pages",
                crate::i18n::tr("Pages"),
                crate::i18n::tr("Lines in Markdown."),
                i.pages,
                |s| s.status_items.pages = !s.status_items.pages,
            ))
            .child(row(
                "status-words",
                crate::i18n::tr("Word count"),
                crate::i18n::tr("Markdown."),
                i.words,
                |s| s.status_items.words = !s.status_items.words,
            ))
            .child(row(
                "status-time",
                crate::i18n::tr("Reading time"),
                crate::i18n::tr("Markdown, at 230 words a minute."),
                i.reading_time,
                |s| s.status_items.reading_time = !s.status_items.reading_time,
            ))
            .child(row(
                "status-paper",
                crate::i18n::tr("Paper size"),
                crate::i18n::tr("The current page's, or a book's text size."),
                i.paper,
                |s| s.status_items.paper = !s.status_items.paper,
            ))
            .child(row(
                "status-position",
                crate::i18n::tr("Position"),
                crate::i18n::tr("On the right: page 3 of 40, or how far through."),
                i.position,
                |s| s.status_items.position = !s.status_items.position,
            ))
            .child(row(
                "status-path",
                crate::i18n::tr("File path"),
                crate::i18n::tr(
                    "Where the file is, after the other facts. Your home folder shows as ~.",
                ),
                i.path,
                |s| s.status_items.path = !s.status_items.path,
            ))
            .child(row(
                "status-zoom",
                crate::i18n::tr("Zoom"),
                crate::i18n::tr("On the right."),
                i.zoom,
                |s| s.status_items.zoom = !s.status_items.zoom,
            ));
    }
    col.into_any_element()
}

/// Typeface, line spacing and margins for flowing books.
fn book_rows(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    use kitab_core::BookFace;
    let b = st.book_style;
    let faces = [
        (crate::i18n::tr("Book's own"), BookFace::Book),
        (crate::i18n::tr("Serif"), BookFace::Serif),
        (crate::i18n::tr("Sans"), BookFace::Sans),
        (crate::i18n::tr("Mono"), BookFace::Mono),
    ]
    .into_iter()
    .map(|(label, f)| {
        (
            SharedString::from(label),
            b.face == f,
            change(ws, move |s: &mut Style| s.book_style.face = f),
        )
    })
    .collect();
    let lines = [
        (crate::i18n::tr("Book's own"), None),
        ("1.2", Some(1.2)),
        ("1.5", Some(1.5)),
        ("1.8", Some(1.8)),
        ("2.2", Some(2.2)),
    ]
    .into_iter()
    .map(|(label, v): (&str, Option<f32>)| {
        (
            SharedString::from(label),
            b.line_spacing == v,
            change(ws, move |s: &mut Style| s.book_style.line_spacing = v),
        )
    })
    .collect();
    let margins = [
        (crate::i18n::tr("Book's own"), None),
        (crate::i18n::tr("Narrow"), Some(1.0)),
        (crate::i18n::tr("Medium"), Some(2.5)),
        (crate::i18n::tr("Wide"), Some(4.0)),
    ]
    .into_iter()
    .map(|(label, v): (&str, Option<f32>)| {
        (
            SharedString::from(label),
            b.margin == v,
            change(ws, move |s: &mut Style| s.book_style.margin = v),
        )
    })
    .collect();
    let edges = [
        (crate::i18n::tr("None"), 0u16),
        (crate::i18n::tr("Hairline"), 4),
        (crate::i18n::tr("Small"), 10),
        (
            crate::i18n::tr("Normal"),
            crate::settings::BOOK_EDGE_DEFAULT,
        ),
    ]
    .into_iter()
    .map(|(label, v)| {
        (
            SharedString::from(label),
            st.book_edge == v,
            change(ws, move |s: &mut Style| s.book_edge = v),
        )
    })
    .collect();
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(well_row(
            "Typeface",
            "",
            ided("book-face", segmented(faces, st)),
            st,
        ))
        .child(book_font_row(ws, st))
        .child(well_row(
            "Line spacing",
            "",
            ided("book-line", segmented(lines, st)),
            st,
        ))
        .child(well_row(
            "Margins",
            "",
            ided("book-margin", segmented(margins, st)),
            st,
        ))
        .child(well_row(
            "Space around the pages",
            "Between the pages and the window, outside the margins above. At None the pages fill the window.",
            ided("book-edge", segmented(edges, st)),
            st,
        ))
        .into_any_element()
}

fn read_aloud_rows(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    use crate::settings::ReadAloud;
    let ra = &st.read_aloud;
    let speeds = ReadAloud::SPEEDS
        .into_iter()
        .map(|v| {
            (
                SharedString::from(format!("{v}×")),
                (ra.rate - v).abs() < 0.01,
                change(ws, move |s: &mut Style| s.read_aloud.rate = v),
            )
        })
        .collect();
    let tones = ReadAloud::TONES
        .into_iter()
        .map(|(label, v)| {
            (
                SharedString::from(label),
                (ra.pitch - v).abs() < 0.01,
                change(ws, move |s: &mut Style| s.read_aloud.pitch = v),
            )
        })
        .collect();
    let name = if ra.voice.is_empty() {
        crate::i18n::tr("System default").to_string()
    } else if ra.voice_name.is_empty() {
        crate::i18n::tr("Chosen voice").to_string()
    } else {
        ra.voice_name.clone()
    };
    let button = |id: &'static str, label: SharedString| {
        crate::kbd::stop_solid(div().id(id), st)
            .h(st.px(|m| m.control_height))
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(st.px(|m| m.control_radius))
            .bg(st.c(|c| c.raised))
            .shadow(st.well())
            .border_1()
            .border_color(st.c(|c| c.line))
            .cursor_pointer()
            .text_size(st.px(|m| m.ui_text))
            .text_color(st.c(|c| c.text))
            .hover(|d| d.bg(st.raised_hover()))
            .child(div().truncate().child(label))
    };
    let pick = {
        let ws = ws.clone();
        let spot = DropAnchor::default();
        button("read-aloud-voice", name.into())
            .relative()
            .max_w(px(300.0))
            .justify_between()
            .child(
                svg()
                    .path(icon("chevron-down"))
                    .size(px(12.0))
                    .flex_none()
                    .text_color(st.c(|c| c.muted)),
            )
            .child(spot.probe())
            .on_click(move |e: &gpui::ClickEvent, window, cx| {
                let at = spot.at(e);
                let _ = ws.update(cx, |ws, cx| ws.voice_menu(at, window, cx));
            })
    };
    let preview = {
        let settings = ra.clone();
        button("read-aloud-preview", crate::i18n::tr("Preview").into())
            .on_click(move |_, _, _| crate::reader::preview_voice(&settings))
    };
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(well_row(
            "Voice",
            "",
            div()
                .flex()
                .gap(px(8.0))
                .child(pick)
                .child(preview)
                .into_any_element(),
            st,
        ))
        .child(well_row(
            "Speed",
            "",
            div()
                .id("read-aloud-speed")
                .child(segmented(speeds, st))
                .into_any_element(),
            st,
        ))
        .child(well_row(
            "Tone",
            "",
            div()
                .id("read-aloud-tone")
                .child(segmented(tones, st))
                .into_any_element(),
            st,
        ))
        .into_any_element()
}

/// A limit's switch, with the numbers to pick from before it while it's on.
fn limit_control(
    id: &'static str,
    limit: Option<u16>,
    field: fn(&mut Style) -> &mut Option<u16>,
    ws: &WeakEntity<Workspace>,
    st: &Style,
) -> AnyElement {
    use crate::settings::{TAB_LIMIT, TAB_LIMITS};
    let numbers = limit.map(|now| {
        // The rows' choices are named by their numbers, so each has its own id.
        div()
            .id(SharedString::from(format!("{id}-numbers")))
            .child(segmented(
                TAB_LIMITS
                    .into_iter()
                    .map(|n| {
                        (
                            SharedString::from(n.to_string()),
                            now == n,
                            change(ws, move |s: &mut Style| *field(s) = Some(n)),
                        )
                    })
                    .collect(),
                st,
            ))
    });
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.0))
        .children(numbers)
        .child(switch(
            id,
            limit.is_some(),
            st,
            change(ws, move |s: &mut Style| {
                let f = field(s);
                *f = if f.is_some() { None } else { Some(TAB_LIMIT) };
            }),
        ))
        .into_any_element()
}

/// The switch clicked last, what it was, and when: its knob slides over, and
/// no other switch moves (they'd all slide as Settings opens).
static SWITCHED: std::sync::Mutex<Option<(ElementId, bool, std::time::Instant)>> =
    std::sync::Mutex::new(None);

fn switch(id: impl Into<gpui::ElementId>, on: bool, st: &Style, on_click: Click) -> AnyElement {
    let id: ElementId = id.into();
    let sliding = st.animations
        && SWITCHED.lock().is_ok_and(|s| {
            s.as_ref().is_some_and(|(i, was, at)| {
                *i == id && *was != on && at.elapsed() < crate::motion::BASE * 2
            })
        });
    let knob = div()
        .relative()
        .size(px(16.0))
        .rounded_full()
        .bg(st.c(|c| c.text))
        .shadow(st.elev());
    let slide = |name: &'static str| {
        (
            ElementId::NamedInteger(name.into(), u64::from(on)),
            gpui::Animation::new(crate::motion::FAST).with_easing(gpui::ease_out_quint()),
        )
    };
    let clicked = id.clone();
    crate::kbd::stop_solid(div().id(id), st)
        .relative()
        .w(px(36.0))
        .h(px(20.0))
        .p(px(2.0))
        .flex()
        .when(on, |d| d.justify_end())
        .rounded_full()
        .cursor_pointer()
        .bg(if on && !sliding {
            st.c(|c| c.accent)
        } else {
            st.c(|c| c.hover)
        })
        .shadow(st.well())
        .on_click(move |_, window, cx| {
            if let Ok(mut s) = SWITCHED.lock() {
                *s = Some((clicked.clone(), on, std::time::Instant::now()));
            }
            on_click(window, cx)
        })
        .map(|d| {
            if !sliding {
                return d.child(knob);
            }
            // The accent fades in or out under the knob on its way across.
            let (tint_id, tint) = slide("switch-tint");
            let (knob_id, across) = slide("switch-knob");
            let from = if on { -16.0 } else { 16.0 };
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .bg(st.c(|c| c.accent))
                    .with_animation(tint_id, tint, move |el, v| {
                        el.opacity(if on { v } else { 1.0 - v })
                    }),
            )
            .child(knob.with_animation(knob_id, across, move |el, v| el.left(px(from * (1.0 - v)))))
        })
        .into_any_element()
}

// ── previews ─────────────────────────────────────────────────────────────

/// A page sheet with a few text lines, `w`×`h` px.
fn mini_page(w: f32, h: f32, radius: f32) -> gpui::Div {
    let line = |len: f32| {
        div()
            .h(px(2.0))
            .w(relative(len))
            .rounded_full()
            .bg(gpui::black().opacity(0.18))
    };
    div()
        .w(px(w))
        .h(px(h))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .p(px(w * 0.12))
        .rounded(px(radius))
        .bg(gpui::white())
        .child(
            div()
                .h(px(3.0))
                .w(relative(0.5))
                .rounded_full()
                .bg(gpui::black().opacity(0.4)),
        )
        .child(line(1.0))
        .child(line(0.9))
        .child(line(0.95))
        .child(line(0.7))
}

fn theme_preview(t: &Theme) -> AnyElement {
    let c = &t.colors;
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(hsla(c.bg))
        .child(
            div()
                .h(px(14.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .px(px(6.0))
                .border_b_1()
                .border_color(hsla(c.line))
                .child(
                    div()
                        .w(px(26.0))
                        .h(px(7.0))
                        .rounded(px(2.0))
                        .bg(hsla(c.raised)),
                )
                .child(div().size(px(4.0)).rounded_full().bg(hsla(c.accent))),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .child(
                    div()
                        .w(px(36.0))
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .p(px(5.0))
                        .bg(hsla(c.panel))
                        .child(
                            div()
                                .h(px(3.0))
                                .w(relative(0.9))
                                .rounded_full()
                                .bg(hsla(c.accent)),
                        )
                        .child(
                            div()
                                .h(px(3.0))
                                .w(relative(0.7))
                                .rounded_full()
                                .bg(hsla(c.muted)),
                        )
                        .child(
                            div()
                                .h(px(3.0))
                                .w(relative(0.8))
                                .rounded_full()
                                .bg(hsla(c.faint)),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .justify_center()
                        .pt(px(8.0))
                        .bg(hsla(c.desk))
                        .child(mini_page(54.0, 70.0, 1.5)),
                ),
        )
        .into_any_element()
}

fn density_preview(d: Density, st: &Style) -> AnyElement {
    let (row, gap) = match d {
        Density::Dense => (8.0, 3.0),
        Density::Compact => (10.0, 5.0),
        Density::Standard => (12.0, 8.0),
    };
    let mut col = div()
        .size_full()
        .flex()
        .flex_col()
        .gap(px(gap))
        .p(px(12.0))
        .bg(st.c(|c| c.panel));
    for (i, w) in [0.8, 0.6, 0.7, 0.5, 0.65, 0.55].into_iter().enumerate() {
        col = col.child(
            div()
                .h(px(row))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(4.0))
                .rounded(px(3.0))
                .when(i == 0, |d| d.bg(st.c(|c| c.raised)))
                .child(div().size(px(4.0)).rounded_full().bg(if i == 0 {
                    st.c(|c| c.accent)
                } else {
                    st.c(|c| c.ring)
                }))
                .child(
                    div()
                        .h(px(2.0))
                        .w(relative(w))
                        .rounded_full()
                        .bg(st.c(|c| c.muted)),
                ),
        );
    }
    col.into_any_element()
}

/// The desk with a page, and the navigator drawn small at its real place.
fn nav_preview(nav: PageNav, st: &Style) -> AnyElement {
    let pill = || {
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(14.0))
            .px(px(5.0))
            .rounded_full()
            .bg(st.c(|c| c.raised))
            .shadow(st.float())
            .text_size(px(7.0))
            .text_color(st.c(|c| c.muted))
    };
    let num = |s: &str| div().text_color(st.c(|c| c.text)).child(s.to_string());
    let widget: Option<(gpui::Div, bool)> = match nav {
        PageNav::Scrubber => Some((
            pill()
                .child(num("12"))
                .child(
                    div()
                        .relative()
                        .w(px(64.0))
                        .h(px(3.0))
                        .rounded_full()
                        .bg(st.c(|c| c.hover))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(20.0))
                                .rounded_full()
                                .bg(st.c(|c| c.accent)),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(-2.0))
                                .left(px(17.0))
                                .size(px(7.0))
                                .rounded_full()
                                .bg(st.c(|c| c.text)),
                        ),
                )
                .child("40"),
            false,
        )),
        PageNav::Stepper => Some((
            pill()
                .gap(px(5.0))
                .child(
                    svg()
                        .path(icon("chevron-left"))
                        .size(px(8.0))
                        .text_color(st.c(|c| c.muted)),
                )
                .child(num("12"))
                .child(crate::i18n::trf("of {total}", &[("total", "40")]))
                .child(
                    svg()
                        .path(icon("chevron-right"))
                        .size(px(8.0))
                        .text_color(st.c(|c| c.muted)),
                ),
            false,
        )),
        PageNav::Counter => Some((pill().child(num("12")).child("/ 40"), true)),
        PageNav::Hidden => None,
    };
    let mut desk = div()
        .relative()
        .size_full()
        .flex()
        .justify_center()
        .pt(px(10.0))
        .bg(st.c(|c| c.desk))
        .child(mini_page(92.0, 120.0, 1.5));
    desk = match widget {
        Some((w, true)) => desk.child(div().absolute().bottom(px(8.0)).right(px(8.0)).child(w)),
        Some((w, false)) => desk.child(
            div()
                .absolute()
                .bottom(px(8.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(w),
        ),
        None => desk.child(
            div()
                .absolute()
                .bottom(px(8.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(st.c(|c| c.line))
                        .bg(st.c(|c| c.panel))
                        .text_size(px(7.0))
                        .text_color(st.c(|c| c.faint))
                        .child("Ctrl+G"),
                ),
        ),
    };
    desk.into_any_element()
}

fn corners_preview(c: PageCorners, st: &Style) -> AnyElement {
    // The preview pages are about half size; halve the radius with them.
    let r = c.radius() * 0.5;
    let sheet = |w: f32, h: f32| mini_page(w, h, r).shadow(st.sheet());
    div()
        .size_full()
        .flex()
        .items_start()
        .justify_center()
        .gap(px(10.0))
        .pt(px(12.0))
        .bg(st.c(|c| c.desk))
        .child(sheet(54.0, 72.0))
        .child(sheet(54.0, 72.0))
        .into_any_element()
}

/// A tiny window: tabs on top or in a sidebar, and the dock where it sits.
fn layout_preview(tabs: TabsAt, dock: DockAt, st: &Style) -> AnyElement {
    let bar = |w: f32, h: f32| {
        div()
            .w(px(w))
            .h(px(h))
            .rounded(px(2.0))
            .bg(st.c(|c| c.ring))
    };
    let dock_el = {
        let upright = dock.upright();
        let mut d = div()
            .flex()
            .when(upright, |d| d.flex_col())
            .gap(px(2.0))
            .p(px(3.0))
            .rounded(px(5.0))
            .bg(st.c(|c| c.raised))
            .shadow(st.float())
            .border_1()
            .border_color(st.c(|c| c.line));
        for i in 0..4 {
            d = d.child(div().size(px(5.0)).rounded(px(1.5)).bg(if i == 0 {
                st.c(|c| c.accent)
            } else {
                st.c(|c| c.muted)
            }));
        }
        d
    };
    let placed = match dock {
        DockAt::Top => div()
            .absolute()
            .top(px(5.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center(),
        DockAt::Bottom => div()
            .absolute()
            .bottom(px(5.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center(),
        DockAt::Left => div()
            .absolute()
            .left(px(5.0))
            .top_0()
            .bottom_0()
            .flex()
            .items_center(),
        DockAt::Right => div()
            .absolute()
            .right(px(5.0))
            .top_0()
            .bottom_0()
            .flex()
            .items_center(),
    }
    .child(dock_el);
    let desk = div()
        .relative()
        .flex_1()
        .h_full()
        .bg(st.c(|c| c.desk))
        .flex()
        .justify_center()
        .pt(px(8.0))
        .child(mini_page(40.0, 56.0, 1.0).shadow(st.sheet()))
        .child(placed);
    let side = div()
        .w(px(34.0))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .p(px(4.0))
        .bg(st.c(|c| c.panel))
        .border_r_1()
        .border_color(st.c(|c| c.line));
    let body = match tabs {
        TabsAt::Top => div().flex().flex_1().child(desk),
        TabsAt::Sidebar => div()
            .flex()
            .flex_1()
            .child(
                side.child(bar(24.0, 4.0).bg(st.c(|c| c.accent)))
                    .child(bar(20.0, 4.0))
                    .child(bar(22.0, 4.0)),
            )
            .child(desk),
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(st.c(|c| c.bg))
        .when(tabs == TabsAt::Top, |d| {
            d.child(
                div()
                    .h(px(10.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .px(px(4.0))
                    .border_b_1()
                    .border_color(st.c(|c| c.line))
                    .child(bar(18.0, 4.0).bg(st.c(|c| c.accent)))
                    .child(bar(14.0, 4.0))
                    .child(bar(16.0, 4.0)),
            )
        })
        .child(body)
        .into_any_element()
}

// ── accent ───────────────────────────────────────────────────────────────

fn accent_group(
    ws: &WeakEntity<Workspace>,
    st: &Style,
    hex: &HexState,
    window: &Window,
) -> AnyElement {
    let base = st.base_theme();
    let mut row = div().flex().flex_wrap().gap(px(14.0));
    for (ix, p) in AccentPreset::ALL.into_iter().enumerate() {
        let selected = st.accent == Accent::Preset(p);
        row = row.child(swatch(
            ("accent", ix).into(),
            Accent::Preset(p).resolve(base),
            p.name(),
            selected,
            st,
            change(ws, move |s| s.set_accent(Accent::Preset(p))),
        ));
    }
    let custom = match st.accent {
        Accent::Custom(c) => Some(c),
        Accent::Preset(_) => None,
    };
    // Custom starts from a teal on the hue strip, or keeps the colour already chosen.
    let start = custom.unwrap_or_else(|| hue_swatch(0.45));
    row = row.child(swatch(
        "accent-custom".into(),
        Accent::Custom(start).resolve(base),
        crate::i18n::tr("Custom"),
        custom.is_some(),
        st,
        change(ws, move |s| s.set_accent(Accent::Custom(start))),
    ));
    let mut col = div().flex().flex_col().gap(px(14.0)).child(row);
    if let Some(c) = custom {
        col = col.child(custom_picker(ws, st, c, hex, window));
    }
    col.into_any_element()
}

fn swatch(
    id: ElementId,
    color: kitab_theme::Rgba,
    label: &str,
    selected: bool,
    st: &Style,
    on_click: Click,
) -> AnyElement {
    crate::kbd::stop(div().id(id), st)
        .w(px(52.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .cursor_pointer()
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(
            div()
                .size(px(34.0))
                .p(px(3.0))
                .rounded_full()
                .border_2()
                .border_color(if selected {
                    st.c(|c| c.text)
                } else {
                    st.ca(|c| c.line, 0.0)
                })
                .hover(|d| d.border_color(st.c(|c| c.ring)))
                .child(
                    div()
                        .size_full()
                        .rounded_full()
                        .bg(hsla(color))
                        .shadow(st.elev()),
                ),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(if selected {
                    st.c(|c| c.text)
                } else {
                    st.c(|c| c.muted)
                })
                .child(crate::i18n::tr_any(label).to_string()),
        )
        .into_any_element()
}

/// A hex colour field: click and type; it applies at six digits. `value` is
/// what it shows while not typed in.
fn hex_field(
    ws: &WeakEntity<Workspace>,
    st: &Style,
    hex: &HexState,
    target: HexTarget,
    value: String,
    window: &Window,
) -> AnyElement {
    let edit = hex.edit.as_ref().filter(|_| hex.target == target);
    let editing = edit.is_some();
    let focused = hex.focus.is_focused(window);
    let shown = match edit {
        Some(t) => format!("#{t}"),
        None => value,
    };
    let (edit_ws, key_ws) = (ws.clone(), ws.clone());
    let id = match target {
        HexTarget::Accent => "hex-field",
        HexTarget::PageColour => "page-hex-field",
    };
    div()
        .id(id)
        .key_context("HexField")
        .when(editing, |d| d.track_focus(&hex.focus))
        .on_key_down(move |e: &KeyDownEvent, window, cx| {
            let _ = key_ws.update(cx, |ws, cx| ws.hex_key(e, window, cx));
        })
        .on_click(move |_, window, cx| {
            let _ = edit_ws.update(cx, |ws, cx| ws.edit_hex(target, window, cx));
        })
        .w(px(120.0))
        .h(st.px(|m| m.control_height))
        .px(px(10.0))
        .flex()
        .items_center()
        .rounded(st.px(|m| m.control_radius))
        .bg(st.c(|c| c.hover))
        .shadow(st.well())
        .border_1()
        .border_color(if editing && focused {
            st.c(|c| c.accent)
        } else {
            st.c(|c| c.line)
        })
        .cursor_text()
        .text_size(st.px(|m| m.ui_text))
        .text_color(st.c(|c| c.text))
        .tip(crate::i18n::tr("Type a hex colour"))
        .child(shown)
        .when(editing, |d| {
            d.child(
                div()
                    .ml(px(1.0))
                    .w(px(1.0))
                    .h(px(14.0))
                    .bg(st.c(|c| c.accent)),
            )
        })
        .into_any_element()
}

/// Page colour › Custom: a few paper colours to start from, a hex field, and
/// how the text will read on it.
fn page_colour_picker(
    ws: &WeakEntity<Workspace>,
    st: &Style,
    hex: &HexState,
    window: &Window,
) -> AnyElement {
    let current = kitab_theme::markup::parse_hex(&st.page_colour_custom)
        .or_else(|| kitab_theme::markup::parse_hex(kitab_theme::paper::DEFAULT))
        .unwrap_or((255, 255, 255));
    let rgba = |(r, g, b): (u8, u8, u8)| kitab_theme::Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    };
    let mut row = div().flex().flex_wrap().gap(px(14.0));
    for (ix, (name, value)) in kitab_theme::paper::PRESETS.into_iter().enumerate() {
        let Some(c) = kitab_theme::markup::parse_hex(value) else {
            continue;
        };
        row = row.child(swatch(
            ("page-paper", ix).into(),
            rgba(c),
            name,
            c == current,
            st,
            change(ws, move |s| s.page_colour_custom = value.to_string()),
        ));
    }
    let paper = [current.0, current.1, current.2];
    let ink = crate::reader::tint::custom_ink(paper);
    let ratio = kitab_theme::contrast_ratio(rgba((ink[0], ink[1], ink[2])), rgba(current));
    let r_str = format!("{ratio:.1}");
    let note = if ratio >= 7.0 {
        crate::i18n::trf(
            "Text {ratio}:1 on this paper. Reads well.",
            &[("ratio", &r_str)],
        )
    } else if ratio >= 4.5 {
        crate::i18n::trf(
            "Text {ratio}:1 on this paper. Fine for most reading; a lighter or darker colour reads better.",
            &[("ratio", &r_str)],
        )
    } else {
        crate::i18n::trf(
            "Text {ratio}:1 on this paper. Hard to read: pick a lighter or darker colour.",
            &[("ratio", &r_str)],
        )
    };
    let value = format!("#{:02X}{:02X}{:02X}", current.0, current.1, current.2);
    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .p(px(14.0))
        .rounded(px(12.0))
        .bg(st.c(|c| c.panel))
        .shadow(st.well())
        .child(row)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(14.0))
                .child(
                    div()
                        .size(px(38.0))
                        .rounded(px(10.0))
                        .bg(hsla(rgba(current)))
                        .shadow(st.elev()),
                )
                .child(hex_field(ws, st, hex, HexTarget::PageColour, value, window))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.0))
                        .text_color(st.c(|c| c.muted))
                        .child(note),
                ),
        )
        .into_any_element()
}

/// The custom accent: a hex field (click and type; it applies at six digits),
/// a hue strip to pick from, and the measured contrast on this theme.
fn custom_picker(
    ws: &WeakEntity<Workspace>,
    st: &Style,
    base: kitab_theme::Rgba,
    hex: &HexState,
    window: &Window,
) -> AnyElement {
    let theme = st.base_theme();
    let (ratio, adjusted) = Accent::Custom(base).measure(theme);
    let resolved = st.c(|c| c.accent);
    let r_str = format!("{ratio:.1}");
    let theme_name = crate::i18n::tr_any(&theme.name);
    let note = if adjusted {
        if theme.appearance == Appearance::Light {
            crate::i18n::trf(
                "{ratio}:1 on {theme}. Kitab darkened it to 3:1 so marks stay visible.",
                &[("ratio", &r_str), ("theme", theme_name)],
            )
        } else {
            crate::i18n::trf(
                "{ratio}:1 on {theme}. Kitab lightened it to 3:1 so marks stay visible.",
                &[("ratio", &r_str), ("theme", theme_name)],
            )
        }
    } else {
        crate::i18n::trf(
            "{ratio}:1 on {theme}. Passes as it is.",
            &[("ratio", &r_str), ("theme", theme_name)],
        )
    };
    let field = hex_field(ws, st, hex, HexTarget::Accent, base.to_string(), window);
    let mut strip = div()
        .flex()
        .w_full()
        .h(px(22.0))
        .rounded(px(7.0))
        .overflow_hidden()
        .shadow(st.well());
    const STEPS: usize = 36;
    for i in 0..STEPS {
        let color = hue_swatch(i as f32 / STEPS as f32);
        strip = strip.child(
            div()
                .id(("hue", i))
                .flex_1()
                .h_full()
                .cursor_pointer()
                .bg(hsla(color))
                .hover(|d| d.opacity(0.8))
                .on_click({
                    let pick = change(ws, move |s| s.set_accent(Accent::Custom(color)));
                    move |_, window, cx| pick(window, cx)
                }),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .p(px(14.0))
        .rounded(px(12.0))
        .bg(st.c(|c| c.panel))
        .shadow(st.well())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(14.0))
                .child(
                    div()
                        .size(px(38.0))
                        .rounded(px(10.0))
                        .bg(resolved)
                        .shadow(st.elev()),
                )
                .child(field)
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.0))
                        .text_color(st.c(|c| c.muted))
                        .child(note),
                ),
        )
        .child(strip)
        .into_any_element()
}

// ── shortcuts ────────────────────────────────────────────────────────────

fn keycap(text: &str, st: &Style) -> AnyElement {
    div()
        .min_w(px(22.0))
        .h(px(22.0))
        .px(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .bg(st.c(|c| c.raised))
        .shadow(st.elev())
        .text_size(px(11.0))
        .text_color(st.c(|c| c.muted))
        .child(text.to_string())
        .into_any_element()
}
