// SPDX-License-Identifier: AGPL-3.0-or-later

//! Settings › Right-click menu: a switch for each item on the page's
//! right-click menu, grouped as the menu is, with the file types each shows
//! for. File-type buttons narrow the list; everything starts on.

use super::{change, group, segmented, switch, well_row};
use crate::menu_prefs::{ENTRIES, KINDS};
use crate::shell::Workspace;
use crate::style::Style;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, WeakEntity, div, px,
};
use std::cell::Cell;

thread_local! {
    /// The file type the list is narrowed to (a `menu_prefs` bit), 0 for all.
    /// Only how the list is shown, so not saved.
    static ONLY: Cell<u8> = const { Cell::new(0) };
}

/// "PDF, books and comics": the file types in `kinds`, for a row's note.
fn kinds_text(kinds: u8) -> String {
    if kinds == crate::menu_prefs::ALL {
        return crate::i18n::tr("Every file").into();
    }
    let names: Vec<&str> = KINDS
        .iter()
        .filter(|(_, bit)| kinds & bit != 0)
        .map(|(name, _)| crate::i18n::tr_any(name))
        .collect();
    match names.as_slice() {
        [one] => crate::i18n::trf("{kind} only", &[("kind", one)]),
        [rest @ .., last] => crate::i18n::trf(
            "{list} and {last}",
            &[("list", &rest.join(crate::i18n::tr(", "))), ("last", last)],
        ),
        [] => String::new(),
    }
}

pub(super) fn section(ws: &WeakEntity<Workspace>, st: &Style) -> AnyElement {
    let only = ONLY.with(Cell::get);
    let hidden = st.page_menu_hidden.clone();
    let off = hidden.len();
    let notify = |ws: &WeakEntity<Workspace>| {
        let ws = ws.clone();
        move |bit: u8| -> super::Click {
            let ws = ws.clone();
            Box::new(move |_, cx| {
                ONLY.with(|c| c.set(bit));
                let _ = ws.update(cx, |_, cx| cx.notify());
            })
        }
    };
    let pick = notify(ws);
    let filter = segmented(
        std::iter::once((crate::i18n::tr("All"), 0u8))
            .chain(KINDS.iter().copied())
            .map(|(name, bit)| (SharedString::from(name), only == bit, pick(bit)))
            .collect(),
        st,
    );
    let reset = div()
        .id("menu-reset")
        .px(px(12.0))
        .py(px(6.0))
        .rounded(st.px(|m| m.control_radius))
        .bg(st.c(|c| c.raised))
        .border_1()
        .border_color(st.c(|c| c.line))
        .cursor_pointer()
        .text_size(st.px(|m| m.ui_text))
        .text_color(if off == 0 {
            st.c(|c| c.faint)
        } else {
            st.c(|c| c.text)
        })
        .hover(|d| d.bg(st.raised_hover()))
        .child(crate::i18n::tr("Turn all back on"))
        .on_click({
            let f = change(ws, |s: &mut Style| {
                std::sync::Arc::make_mut(&mut s.page_menu_hidden).clear()
            });
            move |_, window, cx| f(window, cx)
        });
    // The section's own title says what it is: the note and the controls
    // lead, with no heading of their own.
    let note = crate::i18n::tr(
        "Pick what shows when you right-click a page or the text of a file. Everything is on to start with. Look up has its own setting under Reading.",
    );
    let mut col = div().flex().flex_col().gap(px(22.0)).child(
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(st.c(|c| c.muted))
                    .child(note),
            )
            .child(div().id("menu-only").flex().child(filter))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(st.c(|c| c.muted))
                            .child(match off {
                                0 => crate::i18n::tr("Everything shows").to_string(),
                                1 => crate::i18n::tr("1 item hidden").to_string(),
                                n => crate::i18n::trf("{n} items hidden", &[("n", &n.to_string())]),
                            }),
                    )
                    .child(reset),
            ),
    );
    let mut groups: Vec<&str> = Vec::new();
    for e in ENTRIES {
        if !groups.contains(&e.group) {
            groups.push(e.group);
        }
    }
    for g in groups {
        let rows: Vec<AnyElement> = ENTRIES
            .iter()
            .enumerate()
            .filter(|(_, e)| e.group == g && (only == 0 || e.kinds & only != 0))
            .map(|(ix, e)| {
                let id = e.id;
                let on = crate::menu_prefs::shows(&hidden, id);
                well_row(
                    e.title,
                    &kinds_text(e.kinds),
                    switch(
                        ("menu-item", ix),
                        on,
                        st,
                        change(ws, move |s: &mut Style| {
                            let list = std::sync::Arc::make_mut(&mut s.page_menu_hidden);
                            if list.iter().any(|h| h == id) {
                                list.retain(|h| h != id);
                            } else {
                                list.push(id.to_string());
                            }
                        }),
                    ),
                    st,
                )
            })
            .collect();
        if rows.is_empty() {
            continue;
        }
        col = col.child(group(
            g,
            None,
            div().flex().flex_col().gap(px(8.0)).children(rows),
            st,
        ));
    }
    col.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::kinds_text;
    use crate::menu_prefs::{ALL, BOOK, COMIC, MD, PDF};

    #[test]
    fn says_which_files_an_item_shows_for() {
        assert_eq!(kinds_text(ALL), "Every file");
        assert_eq!(kinds_text(PDF), "PDF only");
        assert_eq!(kinds_text(PDF | BOOK | COMIC), "PDF, Books and Comics");
        assert_eq!(kinds_text(PDF | MD), "PDF and Markdown");
    }
}
