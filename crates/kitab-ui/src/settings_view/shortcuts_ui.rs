// SPDX-License-Identifier: AGPL-3.0-or-later

//! Settings › Shortcuts (DESIGN.md § Shortcut editor): every command and its
//! keys, searchable, and a panel on the right that changes the chosen one's.
//! Changes go into keymap.json and apply at once.

use super::{Workspace, keycap};
use crate::keymap::UserBinding;
use crate::keys_edit::{self, Bound, DEFAULTS};
use crate::style::Style;
use crate::text_field::TextField;
use gpui::{
    AnyElement, App, ElementId, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, WeakEntity,
    Window, div, prelude::FluentBuilder, px,
};

/// The editor's state, kept by the workspace.
#[derive(Default)]
pub struct KeysEd {
    /// The chosen command's action.
    pub sel: Option<&'static str>,
    pub changed_only: bool,
    pub search: Option<(Entity<TextField>, Subscription)>,
    pub rec: Option<Rec>,
    pub scroll: ScrollHandle,
    /// The list's scroll bar.
    pub bar: crate::scroll_bar::BarState,
}

/// Recording a key for a command.
pub struct Rec {
    pub action: &'static str,
    /// The keys pressed, once they clash with another command's.
    pub keys: Option<String>,
    pub clash: Vec<Bound>,
    /// Takes key presses while recording.
    pub listen: std::rc::Rc<std::cell::Cell<bool>>,
    pub intercept: Option<Subscription>,
}

/// What the panel needs from the workspace.
pub struct KeysView<'a> {
    pub ed: &'a KeysEd,
    pub user: &'a Result<Vec<UserBinding>, String>,
    pub query: String,
}

type Click = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App)>;

fn on(
    ws: &WeakEntity<Workspace>,
    f: impl Fn(&mut Workspace, &mut gpui::Context<Workspace>) + 'static,
) -> Click {
    let ws = ws.clone();
    Box::new(move |_, _, cx| {
        let _ = ws.update(cx, |ws, cx| f(ws, cx));
    })
}

fn caps(keys: &str, st: &Style) -> gpui::Div {
    let mut row = div().flex().flex_none().items_center().gap(px(4.0));
    for (i, part) in keys_edit::pretty(keys).split(' ').enumerate() {
        if i > 0 {
            row = row.child(div().w(px(4.0)));
        }
        for cap in crate::shortcuts::caps(part) {
            row = row.child(keycap(cap, st));
        }
    }
    row
}

/// Translate a command label, falling back to its `"…"` form when
/// `keys_edit` trimmed a trailing ellipsis off a palette entry.
fn tr_cmd(label: &str) -> String {
    let t = crate::i18n::tr_any(label);
    if t != label {
        return t.to_string();
    }
    let with_dots = format!("{label}…");
    let t2 = crate::i18n::tr_any(&with_dots);
    if t2 != with_dots {
        return t2.trim_end_matches('…').to_string();
    }
    label.to_string()
}

fn ghost(id: impl Into<ElementId>, label: &str, st: &Style, click: Click) -> AnyElement {
    crate::kbd::stop(div().id(id.into()), st)
        .flex_none()
        .px(px(8.0))
        .h(px(24.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .text_size(px(12.0))
        .text_color(st.c(|c| c.faint))
        .cursor_pointer()
        .hover(|d| d.bg(st.hover_bg()).text_color(st.c(|c| c.text)))
        .on_click(click)
        .child(crate::i18n::tr_any(label).to_string())
        .into_any_element()
}

fn button(id: &'static str, label: &str, primary: bool, st: &Style, click: Click) -> AnyElement {
    crate::kbd::stop_solid(div().id(id), st)
        .flex_none()
        .h(px(28.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .rounded(px(7.0))
        .text_size(px(12.5))
        .cursor_pointer()
        .shadow(st.elev())
        .when(primary, |b| {
            b.bg(st.c(|c| c.text))
                .text_color(st.c(|c| c.bg))
                .font_weight(FontWeight::MEDIUM)
        })
        .when(!primary, |b| {
            b.bg(st.c(|c| c.raised))
                .text_color(st.c(|c| c.text))
                .hover(|b| b.bg(st.raised_hover()))
        })
        .on_click(click)
        .child(crate::i18n::tr_any(label).to_string())
        .into_any_element()
}

/// The whole section: the list, and the chosen command's panel.
pub(super) fn editor(ws: &WeakEntity<Workspace>, v: KeysView, st: &Style) -> AnyElement {
    let empty = Vec::new();
    let user = v.user.as_ref().unwrap_or(&empty);
    let now = keys_edit::effective(&DEFAULTS, user);
    let changed = |a: &str| keys_edit::is_changed(&DEFAULTS, &now, a);
    let n_changed = keys_edit::COMMANDS
        .iter()
        .filter(|c| changed(c.action))
        .count();

    // ── the list ──
    let q = v.query.trim().to_lowercase();
    let mut list = div().flex().flex_col().gap(px(1.0)).pb(px(16.0));
    let mut last_group = "";
    let mut shown = 0;
    for c in keys_edit::COMMANDS.iter() {
        let keys = keys_edit::keys_of(&now, c.action);
        let is_changed = changed(c.action);
        if v.ed.changed_only && !is_changed {
            continue;
        }
        if !q.is_empty() {
            let hay = format!(
                "{} {} {} {} {}",
                c.label,
                tr_cmd(c.label),
                c.group,
                crate::i18n::tr_any(c.group),
                keys.iter()
                    .map(|k| keys_edit::pretty(&k.keys))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
            .to_lowercase();
            if !q.split_whitespace().all(|w| hay.contains(w)) {
                continue;
            }
        }
        if c.group != last_group {
            last_group = c.group;
            list = list.child(
                div()
                    .pt(px(if shown == 0 { 4.0 } else { 12.0 }))
                    .pb(px(4.0))
                    .px(px(10.0))
                    .text_size(px(11.5))
                    .text_color(st.c(|c| c.faint))
                    .child(crate::i18n::tr_any(c.group).to_string()),
            );
        }
        shown += 1;
        let on_row = v.ed.sel == Some(c.action);
        let action = c.action;
        let mut right = div().flex().flex_none().items_center().gap(px(4.0));
        match keys.first() {
            Some(k) => right = right.child(caps(&k.keys, st)),
            None => {
                right = right.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(st.c(|c| c.faint))
                        .child(crate::i18n::tr("No key")),
                )
            }
        }
        if keys.len() > 1 {
            right = right.child(
                div()
                    .pl(px(2.0))
                    .text_size(px(11.5))
                    .text_color(st.c(|c| c.faint))
                    .child(format!("+{}", keys.len() - 1)),
            );
        }
        list = list.child(
            crate::kbd::stop_fill(
                div().id(ElementId::Name(format!("keys-row-{action}").into())),
                st,
                st.c(|c| c.raised),
            )
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_h(px(34.0))
            .px(px(10.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .when(on_row, |d| d.bg(st.c(|c| c.bg)).shadow(st.well()))
            .when(!on_row, |d| d.hover(|d| d.bg(st.hover_bg())))
            .on_click({
                let ws = ws.clone();
                move |_, _, cx| {
                    let _ = ws.update(cx, |ws, cx| ws.keys_select(action, cx));
                }
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(st.px(|m| m.ui_text))
                            .text_color(st.c(|c| c.text))
                            .child(tr_cmd(c.label)),
                    )
                    .when(!c.where_short().is_empty(), |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(px(11.5))
                                .text_color(st.c(|c| c.faint))
                                .child(crate::i18n::tr_any(c.where_short()).to_string()),
                        )
                    })
                    .when(is_changed, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .size(px(6.0))
                                .rounded_full()
                                .bg(st.c(|c| c.accent)),
                        )
                    }),
            )
            .child(right),
        );
    }
    if shown == 0 {
        list = list.child(
            div()
                .p(px(12.0))
                .text_size(px(12.5))
                .text_color(st.c(|c| c.faint))
                .child(if v.ed.changed_only && q.is_empty() {
                    crate::i18n::tr("You haven't changed any keys.")
                } else {
                    crate::i18n::tr("No command matches.")
                }),
        );
    }

    let filter = super::segmented(
        vec![
            (
                SharedString::from(crate::i18n::tr("All")),
                !v.ed.changed_only,
                Box::new({
                    let ws = ws.clone();
                    move |_: &mut Window, cx: &mut App| {
                        let _ = ws.update(cx, |ws, cx| ws.keys_changed_only(false, cx));
                    }
                }),
            ),
            (
                SharedString::from(crate::i18n::trf(
                    "Changed · {n}",
                    &[("n", &n_changed.to_string())],
                )),
                v.ed.changed_only,
                Box::new({
                    let ws = ws.clone();
                    move |_: &mut Window, cx: &mut App| {
                        let _ = ws.update(cx, |ws, cx| ws.keys_changed_only(true, cx));
                    }
                }),
            ),
        ],
        st,
    );
    let search = v.ed.search.as_ref().map(|(field, _)| {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(10.0))
            .h(st.px(|m| m.control_height))
            .overflow_hidden()
            .rounded(st.px(|m| m.control_radius))
            .bg(st.c(|c| c.hover))
            .shadow(st.well())
            .child(
                gpui::svg()
                    .path(crate::icons::icon("search"))
                    .size(px(14.0))
                    .flex_none()
                    .text_color(st.c(|c| c.faint)),
            )
            .child(div().flex_1().min_w_0().child(field.clone()))
    });
    let left = div()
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
                .gap(px(10.0))
                .px(px(16.0))
                .pt(px(14.0))
                .pb(px(8.0))
                .children(search)
                .child(filter),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .relative()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("keys-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&v.ed.scroll)
                        .px(px(10.0))
                        .child(list),
                )
                .child(crate::scroll_bar::bar(
                    "keys-bar",
                    &v.ed.scroll,
                    &v.ed.bar,
                    st,
                )),
        );

    div()
        .size_full()
        .flex()
        .child(left)
        .child(side(ws, &v, &now, st))
        .into_any_element()
}

/// The chosen command's keys, default and Reset.
fn side(ws: &WeakEntity<Workspace>, v: &KeysView, now: &[Bound], st: &Style) -> AnyElement {
    let panel = div()
        .w(px(280.0))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .p(px(18.0))
        .border_l_1()
        .border_color(st.c(|c| c.line))
        .bg(st.c(|c| c.panel));
    let label = |text: &'static str| {
        div()
            .text_size(px(12.0))
            .text_color(st.c(|c| c.muted))
            .child(crate::i18n::tr(text))
    };
    let footer = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .text_size(px(12.0))
        .text_color(st.c(|c| c.faint))
        .child(crate::i18n::tr("Saved to keymap.json and applied at once."))
        .child(
            div()
                .id("keys-edit-file")
                .text_color(st.c(|c| c.accent))
                .cursor_pointer()
                .hover(|d| d.underline())
                .on_click(on(ws, |ws, cx| ws.edit_keymap(cx)))
                .child(crate::i18n::tr("Edit keymap.json for key sequences")),
        );
    if let Err(e) = v.user {
        return panel
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.bad))
                    .child(crate::i18n::trf(
                        "keymap.json has a mistake ({error}). Fix it, or delete the file, to change keys here.",
                        &[("error", e)],
                    )),
            )
            .child(div().flex_1())
            .child(footer)
            .into_any_element();
    }
    let Some(cmd) = v.ed.sel.and_then(keys_edit::command) else {
        return panel
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.faint))
                    .child(crate::i18n::tr(
                        "Pick a command on the left to change its keys.",
                    )),
            )
            .child(div().flex_1())
            .child(footer)
            .into_any_element();
    };
    let action = cmd.action;
    let keys = keys_edit::keys_of(now, action);
    let defaults = keys_edit::keys_of(&DEFAULTS, action);
    let changed = keys_edit::is_changed(&DEFAULTS, now, action);
    let where_long = match cmd.where_short() {
        "Reading" => crate::i18n::tr("Works while reading a document."),
        "Find field" => crate::i18n::tr("Works in the find field."),
        _ => crate::i18n::tr("Works everywhere in Kitab."),
    };

    let mut key_rows = div().flex().flex_col().gap(px(6.0));
    for (i, k) in keys.iter().enumerate() {
        let (kk, kc) = (k.keys.clone(), k.context.clone());
        key_rows = key_rows.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(36.0))
                .pl(px(10.0))
                .pr(px(4.0))
                .rounded(px(8.0))
                .bg(st.c(|c| c.bg))
                .border_1()
                .border_color(st.c(|c| c.line))
                .child(caps(&k.keys, st))
                .child(div().flex_1())
                .child(ghost(
                    ElementId::NamedInteger("keys-remove".into(), i as u64),
                    "Remove",
                    st,
                    on(ws, move |ws, cx| ws.keys_remove(kk.clone(), kc.clone(), cx)),
                )),
        );
    }
    if keys.is_empty() {
        key_rows = key_rows.child(
            div()
                .text_size(px(12.5))
                .text_color(st.c(|c| c.faint))
                .child(crate::i18n::tr("No key yet.")),
        );
    }
    let rec = v.ed.rec.as_ref().filter(|r| r.action == action);
    match rec {
        Some(Rec { keys: None, .. }) => {
            key_rows = key_rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(36.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .bg(st.c(|c| c.hover))
                    .border_1()
                    .border_color(st.c(|c| c.accent))
                    .text_size(px(12.5))
                    .text_color(st.c(|c| c.text))
                    .child(crate::i18n::tr("Press the new keys"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(st.c(|c| c.faint))
                            .child(crate::i18n::tr("Esc cancels")),
                    ),
            )
        }
        Some(Rec {
            keys: Some(new),
            clash,
            ..
        }) => {
            let names: Vec<String> = clash
                .iter()
                .map(|b| {
                    let name = keys_edit::command(&b.action).map_or_else(
                        || crate::i18n::tr("another command").to_string(),
                        |c| tr_cmd(c.label),
                    );
                    match keys_edit::context_name(b.context.as_deref()) {
                        "Reading" => crate::i18n::trf("{name}, while reading", &[("name", &name)]),
                        "Find field" => {
                            crate::i18n::trf("{name}, in the find field", &[("name", &name)])
                        }
                        _ => name,
                    }
                })
                .collect();
            let joined = match names.as_slice() {
                [only] => only.clone(),
                [rest @ .., last] => crate::i18n::trf(
                    "{list} and {last}",
                    &[("list", &rest.join(crate::i18n::tr(", "))), ("last", last)],
                ),
                [] => String::new(),
            };
            key_rows = key_rows
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(36.0))
                        .px(px(10.0))
                        .rounded(px(8.0))
                        .bg(st.c(|c| c.hover))
                        .border_1()
                        .border_color(st.c(|c| c.accent))
                        .child(caps(new, st)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .p(px(10.0))
                        .rounded(px(8.0))
                        .bg(st.c(|c| c.warn).opacity(0.08))
                        .border_1()
                        .border_color(st.c(|c| c.warn).opacity(0.35))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(st.c(|c| c.text))
                                .child(crate::i18n::trf(
                                    "{key} is {names}. Swap moves it here; that command keeps its other keys.",
                                    &[("key", &keys_edit::pretty(new)), ("names", &joined)],
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .child(button("keys-swap", "Swap", true, st, on(ws, |ws, cx| ws.keys_swap(cx))))
                                .child(ghost("keys-cancel", "Cancel", st, on(ws, |ws, cx| ws.keys_cancel(cx)))),
                        ),
                );
        }
        None => {
            key_rows = key_rows.child(div().pt(px(2.0)).child(button(
                "keys-add",
                if keys.is_empty() {
                    crate::i18n::tr("Add a key")
                } else {
                    crate::i18n::tr("Add another key")
                },
                false,
                st,
                on(ws, move |ws, cx| ws.keys_record(action, cx)),
            )));
        }
    }

    let mut default_row = div().flex().items_center().gap(px(6.0)).min_h(px(26.0));
    if defaults.is_empty() {
        default_row = default_row.child(
            div()
                .text_size(px(12.5))
                .text_color(st.c(|c| c.faint))
                .child(crate::i18n::tr("No key")),
        );
    }
    for d in &defaults {
        default_row = default_row.child(caps(&d.keys, st));
    }
    default_row = default_row.child(div().flex_1());
    if changed {
        default_row = default_row.child(ghost(
            "keys-reset",
            crate::i18n::tr("Reset"),
            st,
            on(ws, move |ws, cx| ws.keys_reset(action, cx)),
        ));
    }

    panel
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(st.c(|c| c.faint))
                        .child(crate::i18n::tr_any(cmd.group).to_string()),
                )
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(st.c(|c| c.text))
                        .child(tr_cmd(cmd.label)),
                )
                .child(
                    div()
                        .pt(px(2.0))
                        .text_size(px(12.0))
                        .text_color(st.c(|c| c.faint))
                        .child(where_long),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(label(crate::i18n::tr("Keys")))
                .child(key_rows),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(label(crate::i18n::tr("Default")))
                .child(default_row),
        )
        .child(div().flex_1())
        .child(footer)
        .into_any_element()
}
