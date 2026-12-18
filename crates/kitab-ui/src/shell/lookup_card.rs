// SPDX-License-Identifier: AGPL-3.0-or-later

//! Look up's card (GitHub #35): a Wikipedia summary or a Wiktionary entry
//! for the selected text, next to where the page was right-clicked, when
//! Settings › Reading › Look up › Show inside Kitab is on. The request runs
//! off the UI thread; answers are kept for the session, so asking again is
//! instant. Escape, the close button or a click elsewhere closes it, and the
//! page stays usable underneath.

use super::Workspace;
use crate::actions::*;
use crate::icons::icon;
use crate::lookup::Site;
use crate::style::Style;
use crate::tooltip::Tip;
use gpui::prelude::FluentBuilder;
use gpui::{
    Animation, AnimationExt, AnyElement, AppContext, Context, ElementId, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Pixels, Point, StatefulInteractiveElement,
    Styled, Window, anchored, deferred, div, px, svg,
};
use kitab_os::wiki::Entry;
use std::collections::HashMap;
use std::rc::Rc;

/// Answers kept for the session, at most this many.
const KEEP: usize = 64;
const WIDTH: f32 = 400.0;

#[derive(Default)]
pub(super) struct Card {
    open: Option<Open>,
    serial: u64,
    /// (site, language, text) → the entry.
    cache: HashMap<(&'static str, &'static str, String), Rc<Entry>>,
    /// The card's text, which Up and Down scroll.
    scroll: gpui::ScrollHandle,
    /// Its scroll bar, as Settings › Reading › Scroll bar asks.
    bar: crate::scroll_bar::BarState,
}

impl Card {
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

struct Open {
    site: Site,
    query: String,
    lang: &'static str,
    at: Point<Pixels>,
    serial: u64,
    state: State,
    /// Opened from a list of a word's meanings: that list, for Back.
    back: Option<String>,
}

enum State {
    Loading,
    Ready(Rc<Entry>),
    Failed(String),
}

impl Workspace {
    /// Show `site`'s card for `text`: from the session's answers at once,
    /// else fetched in the background.
    pub(super) fn open_lookup(
        &mut self,
        site: Site,
        text: String,
        lang: &'static str,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let query: String = query.chars().take(200).collect();
        self.card.serial += 1;
        let serial = self.card.serial;
        let key = (site.id(), lang, query.clone());
        let state = match self.card.cache.get(&key) {
            Some(e) => State::Ready(e.clone()),
            None => State::Loading,
        };
        let loading = matches!(state, State::Loading);
        self.card.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        // One floating card at a time: a link's preview closes.
        if let Some(reader) = self.active_reader().cloned() {
            reader.update(cx, |r, cx| r.close_floating(cx));
        }
        self.card.open = Some(Open {
            site,
            query: query.clone(),
            lang,
            at,
            serial,
            state,
            back: None,
        });
        // Escape closes it.
        window.focus(&self.overlay_focus);
        cx.notify();
        if !loading {
            return;
        }
        cx.spawn(async move |this, cx| {
            let q = query.clone();
            let result = cx
                .background_spawn(async move {
                    match site {
                        Site::Wiktionary => kitab_os::wiki::wiktionary(lang, &q),
                        _ => kitab_os::wiki::wikipedia(lang, &q),
                    }
                })
                .await;
            let _ = this.update(cx, |ws, cx| {
                let result = result.map(Rc::new);
                if let Ok(e) = &result {
                    if ws.card.cache.len() >= KEEP {
                        ws.card.cache.clear();
                    }
                    ws.card.cache.insert(key, e.clone());
                }
                // Only if it's still the card that asked.
                if let Some(open) = ws.card.open.as_mut().filter(|o| o.serial == serial) {
                    open.state = match result {
                        Ok(e) => State::Ready(e),
                        Err(msg) => State::Failed(msg),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// One of a word's meanings, picked in its list: its article in the
    /// card, with Back to the list.
    fn open_meaning(&mut self, title: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.card.open.as_ref() else {
            return;
        };
        let (site, list, lang, at) = (o.site, o.query.clone(), o.lang, o.at);
        self.open_lookup(site, title, lang, at, window, cx);
        if let Some(o) = self.card.open.as_mut() {
            o.back = Some(list);
        }
    }

    /// Back from a meaning to the list it was picked in.
    fn lookup_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(o) = self.card.open.as_ref()
            && let Some(list) = o.back.clone()
        {
            let (site, lang, at) = (o.site, o.lang, o.at);
            self.open_lookup(site, list, lang, at, window, cx);
        }
    }

    /// The card's last answer failed: ask again.
    fn retry_lookup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(o) = self.card.open.as_ref() {
            let (site, query, lang, at) = (o.site, o.query.clone(), o.lang, o.at);
            self.open_lookup(site, query, lang, at, window, cx);
        }
    }

    pub(super) fn close_lookup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.card.open.take().is_some() {
            self.refocus(window, cx);
            cx.notify();
        }
    }

    /// The page in the browser: the article found, else the site's search.
    fn lookup_in_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.card.open.as_ref() else {
            return;
        };
        let url = match &open.state {
            State::Ready(e) if e.url.starts_with("https://") => e.url.clone(),
            _ => open.site.url(&open.query, open.lang),
        };
        cx.open_url(&url);
        self.close_lookup(window, cx);
    }

    pub(super) fn lookup_card(
        &mut self,
        st: &Style,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.card.open.as_ref()?;
        let site = open.site;
        let back = open.back.as_ref().map(|list| {
            crate::kbd::stop(div().id("lookup-back"), st)
                .size(px(26.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.0))
                .cursor_pointer()
                .hover(|d| d.bg(st.hover_bg()))
                .tip(crate::i18n::trf("Back to “{list}”", &[("list", list)]))
                .on_click(cx.listener(|ws, _, window, cx| ws.lookup_back(window, cx)))
                .child(
                    svg()
                        .path(icon("arrow-left"))
                        .size(px(14.0))
                        .text_color(st.c(|c| c.muted)),
                )
        });
        let max_h = (f32::from(window.viewport_size().height) - 32.0).clamp(160.0, 480.0);
        let title = match &open.state {
            State::Ready(e) => e.title.clone(),
            _ => open.query.clone(),
        };
        let header = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(16.0))
            .pt(px(14.0))
            .pb(px(10.0))
            .children(back)
            .child(crate::menu::logo(site.logo(), 20.0, st))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(st.c(|c| c.faint))
                            .child(match site {
                                Site::Wiktionary => crate::i18n::tr("Wiktionary"),
                                _ => crate::i18n::tr("Wikipedia"),
                            }),
                    )
                    .child({
                        let long = title.chars().count() > 34;
                        div()
                            .id("lookup-title")
                            .truncate()
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(st.c(|c| c.text))
                            .when(long, |d| d.tip(title.clone()))
                            .child(title)
                    }),
            )
            .child(
                crate::kbd::stop(div().id("lookup-close"), st)
                    .size(px(26.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .hover(|d| d.bg(st.hover_bg()))
                    .tip(crate::i18n::tr("Close  Esc"))
                    .on_click(cx.listener(|ws, _, window, cx| ws.close_lookup(window, cx)))
                    .child(
                        svg()
                            .path(icon("close"))
                            .size(px(14.0))
                            .text_color(st.c(|c| c.muted)),
                    ),
            );
        let note = |t: String| {
            div()
                .py(px(18.0))
                .text_size(px(13.0))
                .text_color(st.c(|c| c.muted))
                .child(t)
                .into_any_element()
        };
        let body: Vec<AnyElement> = match &open.state {
            State::Loading => vec![skeleton(site, open.serial, st)],
            State::Failed(msg) => vec![
                note(msg.clone()),
                div()
                    .flex()
                    .child(
                        card_button("lookup-retry", crate::i18n::tr("Try again"), "refresh", st)
                            .on_click(cx.listener(|ws, _, window, cx| ws.retry_lookup(window, cx))),
                    )
                    .into_any_element(),
            ],
            // The text eases in where the skeleton was.
            State::Ready(e) => {
                let text = div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .children(entry_body(e, site, st, cx));
                vec![if st.animations {
                    text.with_animation(
                        ElementId::NamedInteger("lookup-text".into(), open.serial),
                        Animation::new(crate::motion::BASE).with_easing(gpui::ease_out_quint()),
                        |el, v| el.opacity(v),
                    )
                    .into_any_element()
                } else {
                    text.into_any_element()
                }]
            }
        };
        let footer = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(st.c(|c| c.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.0))
                    .text_color(st.c(|c| c.faint))
                    .child(site.credit()),
            )
            .child(
                card_button(
                    "lookup-browser",
                    crate::i18n::tr("Open in browser"),
                    "external",
                    st,
                )
                .tip("Enter")
                .on_click(cx.listener(|ws, _, window, cx| ws.lookup_in_browser(window, cx))),
            );
        let panel = div()
            .id("lookup-card")
            .occlude()
            .w(px(WIDTH))
            .max_h(px(max_h))
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .bg(st.c(|c| c.raised))
            .border_1()
            .border_color(st.c(|c| c.line))
            .shadow(st.float())
            .key_context(OVERLAY)
            .track_focus(&self.overlay_focus)
            .on_action(cx.listener(|ws, _: &CloseOverlay, window, cx| ws.close_lookup(window, cx)))
            // Enter opens the page in the browser. The keys that move
            // through a document close the card and go to the page, so
            // reading carries on as if it weren't there.
            .on_key_down(cx.listener(|ws, e: &gpui::KeyDownEvent, window, cx| {
                let k = &e.keystroke;
                // On the card itself: a focused button (Tab) takes its own Enter.
                if k.key == "enter"
                    && !k.modifiers.modified()
                    && ws.overlay_focus.is_focused(window)
                {
                    cx.stop_propagation();
                    ws.lookup_in_browser(window, cx);
                } else if matches!(k.key.as_str(), "up" | "down") && !k.modifiers.modified() {
                    // Up and Down scroll the card's own text.
                    cx.stop_propagation();
                    let h = &ws.card.scroll;
                    let (at, max) = (h.offset(), h.max_offset());
                    let step = if k.key == "down" { -40.0 } else { 40.0 };
                    let y = (f32::from(at.y) + step).clamp(-f32::from(max.height), 0.0);
                    h.set_offset(gpui::point(at.x, px(y)));
                    cx.notify();
                } else if PAGE_KEYS.contains(&k.key.as_str()) {
                    cx.stop_propagation();
                    ws.close_lookup(window, cx);
                    let k = k.clone();
                    window.defer(cx, move |window, cx| {
                        window.dispatch_keystroke(k, cx);
                    });
                }
            }))
            // A click anywhere else closes it; the page still gets the click.
            .on_mouse_down_out(cx.listener(|ws, _, window, cx| ws.close_lookup(window, cx)))
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("lookup-body")
                            .track_scroll(&self.card.scroll)
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(16.0))
                            .pb(px(12.0))
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .children(body),
                    )
                    .children(crate::scroll_bar::bar_as_set(
                        "lookup-bar",
                        &self.card.scroll,
                        &self.card.bar,
                        st,
                    )),
            )
            .child(footer);
        let panel = crate::motion::enter(
            panel,
            ElementId::NamedInteger("lookup-in".into(), open.serial),
            st.animations,
            crate::motion::From::Above(4.0),
            crate::motion::FAST,
            std::time::Duration::ZERO,
        );
        Some(
            deferred(
                anchored()
                    .position(open.at + gpui::point(px(-12.0), px(22.0)))
                    .snap_to_window_with_margin(px(12.0))
                    .child(panel),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

/// Keys that move through a document: they pass from the card to the page
/// (Up and Down scroll the card itself).
const PAGE_KEYS: &[&str] = &[
    "left", "right", "pageup", "pagedown", "home", "end", "space",
];

/// A button on a floating card (Look up, link previews): outlined, so it
/// reads as a button on the card's own colour.
pub(crate) fn card_button(
    id: &'static str,
    label: &'static str,
    icon_name: &str,
    st: &Style,
) -> gpui::Stateful<gpui::Div> {
    // A Tab stop, ringed while the keyboard drives (`kbd`).
    crate::kbd::stop_solid(div().id(id), st)
        .h(px(28.0))
        .px(px(10.0))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .rounded(px(7.0))
        .cursor_pointer()
        .border_1()
        .border_color(st.c(|c| c.line))
        .bg(st.c(|c| c.raised))
        .hover(|d| d.bg(st.raised_hover()))
        .text_size(px(12.5))
        .text_color(st.c(|c| c.text))
        .child(
            svg()
                .path(icon(icon_name))
                .size(px(13.0))
                .text_color(st.c(|c| c.muted)),
        )
        .child(crate::i18n::tr_any(label))
}

/// While the answer is on its way: grey bars in the shape of the text to
/// come, at the same line pitch, so the card doesn't jump when it arrives:
/// Wikipedia's two paragraphs, or Wiktionary's language, part of speech,
/// headword line and numbered senses. They pulse gently, or stay still
/// with animations off.
fn skeleton(site: Site, serial: u64, st: &Style) -> AnyElement {
    let ink = st.c(|c| c.text).opacity(0.09);
    // A bar `w` wide (a share of the line, or pixels) on a line of the
    // body text's height.
    let bar = |w: gpui::DefiniteLength, h: f32, pitch: f32| {
        div()
            .h(px(pitch))
            .flex()
            .items_center()
            .child(div().w(w).h(px(h)).rounded(px(h / 2.0)).bg(ink))
    };
    let line = |share: f32| bar(gpui::relative(share), 10.0, 21.0);
    let mut col = div().flex().flex_col().gap(px(10.0));
    match site {
        Site::Wiktionary => {
            col =
                col.child(bar(px(64.0).into(), 9.0, 17.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(bar(px(44.0).into(), 9.0, 17.0))
                            .child(bar(px(150.0).into(), 10.0, 21.0))
                            .children([[0.94, 0.62], [0.86, 0.0], [0.9, 0.48]].into_iter().map(
                                |rows| {
                                    div()
                                        .flex()
                                        .gap(px(8.0))
                                        .child(div().w(px(16.0)).flex_none().child(bar(
                                            px(10.0).into(),
                                            10.0,
                                            21.0,
                                        )))
                                        .child(div().flex_1().min_w_0().children(
                                            rows.into_iter().filter(|w| *w > 0.0).map(line),
                                        ))
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(bar(px(88.0).into(), 9.0, 17.0))
                            .child(line(0.58)),
                    );
        }
        _ => {
            for para in [&[1.0, 0.96, 0.98, 0.93, 0.6][..], &[0.97, 0.94, 0.72][..]] {
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .children(para.iter().map(|w| line(*w))),
                );
            }
        }
    }
    let col = col.id(ElementId::NamedInteger("lookup-skeleton".into(), serial));
    if st.animations {
        col.with_animation(
            ElementId::NamedInteger("lookup-pulse".into(), serial),
            Animation::new(std::time::Duration::from_millis(1400))
                .repeat()
                .with_easing(gpui::pulsating_between(0.45, 1.0)),
            |el, v| el.opacity(v),
        )
        .into_any_element()
    } else {
        col.into_any_element()
    }
}

/// The entry's sections: Wikipedia's paragraphs; Wiktionary's language,
/// then each part with its heading, a part of speech's headword line
/// muted and its senses numbered.
fn entry_body(e: &Entry, site: Site, st: &Style, cx: &mut Context<Workspace>) -> Vec<AnyElement> {
    let text = |t: &str| {
        div()
            .text_size(px(13.5))
            .line_height(px(21.0))
            .text_color(st.c(|c| c.text))
            .child(t.to_string())
    };
    let mut out = Vec::new();
    let mut meaning = 0usize;
    for (i, s) in e.sections.iter().enumerate() {
        if site == Site::Wiktionary && i == 0 {
            // The language the entry is in.
            out.push(
                div()
                    .text_size(px(12.0))
                    .text_color(st.c(|c| c.accent))
                    .child(s.heading.clone())
                    .into_any_element(),
            );
            continue;
        }
        let mut col = div().flex().flex_col().gap(px(4.0));
        if !s.heading.is_empty() {
            col = col.child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(st.c(|c| c.muted))
                    .child(s.heading.clone()),
            );
        }
        let low = s.heading.to_lowercase();
        let senses = site == Site::Wiktionary
            && !low.starts_with("etymology")
            && !low.starts_with("pronunciation");
        for (j, line) in s.lines.iter().enumerate() {
            col = col.child(match (senses, j) {
                (true, 0) => text(line).text_color(st.c(|c| c.muted)).into_any_element(),
                (true, n) => div()
                    .flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(16.0))
                            .text_size(px(13.5))
                            .line_height(px(21.0))
                            .text_color(st.c(|c| c.faint))
                            .child(format!("{n}.")),
                    )
                    .child(text(line).flex_1().min_w_0())
                    .into_any_element(),
                // One of a word's meanings that names its article: opens it
                // here, in the card.
                _ => match s.links.get(j).cloned().flatten() {
                    Some(title) => {
                        meaning += 1;
                        crate::kbd::stop(div().id(("lookup-meaning", meaning)), st)
                            .flex()
                            .items_start()
                            .gap(px(6.0))
                            .mx(px(-6.0))
                            .px(px(6.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .hover(|d| d.bg(st.hover_bg()))
                            .tip(crate::i18n::trf("Look up “{title}”", &[("title", &title)]))
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.open_meaning(title.clone(), window, cx)
                            }))
                            .child(text(line).flex_1().min_w_0())
                            .child(
                                div().flex_none().h(px(21.0)).flex().items_center().child(
                                    svg()
                                        .path(icon("chevron-right"))
                                        .size(px(12.0))
                                        .text_color(st.c(|c| c.faint)),
                                ),
                            )
                            .into_any_element()
                    }
                    None => text(line).into_any_element(),
                },
            });
        }
        out.push(col.into_any_element());
    }
    out
}
