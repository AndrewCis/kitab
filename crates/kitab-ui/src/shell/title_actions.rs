// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reader buttons in the title bar, beside the window buttons, in the order
//! Settings › Appearance › Toolbar gives them (GitHub #25). They act on the
//! active tab; on Home only Open file and More show. They sit in a fixed
//! slot, so the tab strip shares what's left and scrolls as before.

use super::{Workspace, icon_button};
use crate::reader::Reader;
use crate::reader::tools::{Click, ToolButton};
use crate::style::Style;
use crate::toolbar::Tool;
use crate::tooltip::Tip;
use gpui::{
    AnyElement, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

/// The tools the title bar shows: all of its list, or, when the tabs would
/// be squeezed out, only Open file and More (the rest go to the dock).
pub(crate) fn shown_tools(toolbar: &crate::toolbar::Toolbar, crowded: bool) -> Vec<Tool> {
    toolbar
        .title
        .iter()
        .copied()
        .filter(|t| !crowded || matches!(t, Tool::Open | Tool::More))
        .collect()
}

/// On Home there's no tab to act on: only these make sense.
fn on_home(t: Tool) -> bool {
    matches!(t, Tool::Open | Tool::More)
}

/// The width `buttons` take together, with their margin.
fn buttons_width(buttons: &[(Tool, ToolButton)], st: &Style) -> f32 {
    let private = if st.private {
        st.m().icon_button + 2.0
    } else {
        0.0
    };
    if buttons.is_empty() && !st.private {
        return 0.0;
    }
    let w: f32 = private
            + buttons
            .iter()
            .map(|(_, b)| if b.icon.is_some() { st.m().icon_button } else { 46.0 } + 2.0)
            .sum::<f32>();
    w + 12.0
}

impl Workspace {
    /// The buttons each shown tool puts up, for the active tab (Home: Open
    /// file and More only).
    fn title_buttons(&self, st: &Style, crowded: bool, cx: &gpui::App) -> Vec<(Tool, ToolButton)> {
        self.title_buttons_for(self.active_reader(), st, crowded, cx)
    }

    /// [`Self::title_buttons`] as they are with `reader` in front.
    fn title_buttons_for(
        &self,
        reader: Option<&Entity<Reader>>,
        st: &Style,
        crowded: bool,
        cx: &gpui::App,
    ) -> Vec<(Tool, ToolButton)> {
        let mut out = Vec::new();
        for tool in shown_tools(&st.toolbar, crowded) {
            match reader {
                Some(r) => out.extend(
                    r.read(cx)
                        .tool_buttons(tool, cx)
                        .into_iter()
                        .map(|b| (tool, b)),
                ),
                None if on_home(tool) => out.push((
                    tool,
                    ToolButton {
                        id: format!("tool-{tool:?}-0").into(),
                        icon: Some(tool.icon()),
                        text: String::new(),
                        tip: if tool == Tool::Open {
                            crate::i18n::tr("Open file…  Ctrl+O").into()
                        } else {
                            crate::i18n::tr("More").into()
                        },
                        on: false,
                        enabled: true,
                        click: if tool == Tool::More {
                            Click::MoreMenu
                        } else {
                            Click::Act(Box::new(crate::actions::OpenFile))
                        },
                    },
                )),
                None => {}
            }
        }
        out
    }

    /// All that the actions show, for reusing the title bar while it's the same.
    pub(super) fn hash_title_buttons(
        &self,
        st: &Style,
        h: &mut impl std::hash::Hasher,
        cx: &gpui::App,
    ) {
        use std::hash::Hash;
        for (_, b) in self.title_buttons(st, false, cx) {
            (&b.id, b.icon, &b.text, &b.tip, b.on, b.enabled).hash(h);
        }
        self.title_actions_width(st, false, cx).to_bits().hash(h);
    }

    /// Width the actions take, for the tab strip's arithmetic. Home has fewer
    /// of them but keeps the room of the document it was opened from, so the
    /// tabs don't change width on the way there and back.
    pub(super) fn title_actions_width(&self, st: &Style, crowded: bool, cx: &gpui::App) -> f32 {
        let own = buttons_width(&self.title_buttons(st, crowded, cx), st);
        if self.active_reader().is_some() {
            return own;
        }
        let back = self
            .tabs
            .iter()
            .find(|t| Some(t.entity_id()) == self.last_read)
            .or(self.tabs.first());
        back.map_or(own, |r| {
            let buttons = self.title_buttons_for(Some(r), st, crowded, cx);
            own.max(buttons_width(&buttons, st))
        })
    }

    pub(super) fn title_actions(
        &self,
        st: &Style,
        crowded: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let buttons = self.title_buttons(st, crowded, cx);
        if buttons.is_empty() && !st.private {
            return None;
        }
        let reader = self.active_reader().cloned();
        let focus = reader.as_ref().map(|r| r.read(cx).focus_handle(cx));
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.0))
            // Home's few keep to the right of the room they have.
            .min_w(px(self.title_actions_width(st, crowded, cx) - 14.0))
            .justify_end()
            .mr(px(10.0));
        // Private reading is on: said where it's always seen, and a click
        // turns it off.
        if st.private {
            row = row.child(
                // Shown "on", in the accent colour: a mode that is on.
                icon_button("title-private", "eye-off", true, st)
                    .flex_none()
                    .tip(crate::i18n::tr(
                        "Private reading is on: Kitab doesn't remember what you open. Click to turn it off.",
                    ))
                    .on_click(cx.listener(|ws, _, window, cx| ws.toggle_private(window, cx))),
            );
        }
        for (tool, b) in buttons {
            let el = match b.icon {
                Some(name) => icon_button(b.id.clone(), name, b.on, st).flex_none(),
                // Zoom's percentage: a small text button (Actual size).
                None => crate::kbd::stop(div().id(b.id.clone()), st)
                    .h(st.px(|m| m.icon_button))
                    .min_w(px(46.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(st.px(|m| m.control_radius))
                    .text_size(px(12.0))
                    .text_color(st.c(|c| c.text))
                    .hover(|d| d.bg(st.c(|c| c.hover)))
                    .child(b.text.clone()),
            }
            .tip(b.tip.clone())
            .when(!b.enabled, |d| d.opacity(0.4))
            .when(tool == Tool::Sidebar && b.enabled, |d| {
                d.on_hover(cx.listener(|ws, on: &bool, _, cx| {
                    ws.peek_hover(super::side_peek::Spot::Button, *on, cx)
                }))
            });
            if !b.enabled {
                row = row.child(el);
                continue;
            }
            let el = match b.click {
                Click::SpeechMenu => {
                    let Some(r) = reader.clone() else { continue };
                    el.on_click(cx.listener(move |ws, e: &gpui::ClickEvent, window, cx| {
                        let at = e.position();
                        ws.speech_menu(r.clone(), gpui::point(at.x, at.y + px(14.0)), window, cx)
                    }))
                }
                Click::MoreMenu => {
                    el.on_click(cx.listener(|ws, e: &gpui::ClickEvent, window, cx| {
                        let at = e.position();
                        ws.more_menu(Some(gpui::point(at.x, at.y + px(14.0))), window, cx)
                    }))
                }
                // The workspace's own sheets and dialogs: called directly, as
                // an action dispatched just after the focus moves to the
                // reader doesn't reach the workspace.
                Click::Act(_) if matches!(tool, Tool::Print) => el.on_click(
                    cx.listener(|ws, _: &gpui::ClickEvent, window, cx| ws.open_print(window, cx)),
                ),
                Click::Act(_) if matches!(tool, Tool::Password) => {
                    el.on_click(cx.listener(|ws, _: &gpui::ClickEvent, window, cx| {
                        ws.open_password(window, cx)
                    }))
                }
                Click::Act(_) if matches!(tool, Tool::Open) => {
                    el.on_click(cx.listener(|ws, _: &gpui::ClickEvent, window, cx| {
                        ws.open_dialog(window, cx)
                    }))
                }
                Click::Act(_) if matches!(tool, Tool::Present) => {
                    el.on_click(cx.listener(|ws, _: &gpui::ClickEvent, window, cx| {
                        ws.toggle_present(window, cx)
                    }))
                }
                Click::Act(_) if matches!(tool, Tool::PageColour) => el.on_click(
                    cx.listener(|ws, _: &gpui::ClickEvent, _, cx| ws.toggle_page_colour(cx)),
                ),
                Click::Act(_) if matches!(tool, Tool::Export) => {
                    el.on_click(cx.listener(|ws, _: &gpui::ClickEvent, _, cx| {
                        if let Some(r) = ws.active_reader().cloned() {
                            ws.export_document(r, crate::ExportKind::Markdown, cx);
                        }
                    }))
                }
                // A reader action: focus the tab first, so it reaches it.
                Click::Act(action) => {
                    let focus = focus.clone();
                    el.on_click(move |_, window, cx| {
                        if let Some(f) = &focus {
                            window.focus(f);
                        }
                        window.dispatch_action(action.boxed_clone(), cx);
                    })
                }
            };
            row = row.child(el);
        }
        Some(row.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_squeezed_title_bar_keeps_open_and_more() {
        let t = crate::toolbar::Toolbar::default();
        assert_eq!(shown_tools(&t, true), [Tool::Open, Tool::More]);
        assert_eq!(shown_tools(&t, false), t.title);
    }
}
