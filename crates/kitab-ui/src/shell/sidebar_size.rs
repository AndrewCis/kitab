// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sidebar's width: drag its right edge (200 to 480 px, never more than
//! half the window), double-click the edge for the usual 260 px. The width
//! is kept in settings.json, saved once the drag ends. When the header's
//! pane buttons no longer fit, the title goes first, then the buttons fold
//! one at a time, from the right, into a ⋯ menu; the pane on show stays.

use super::{SidePane, Workspace};
use crate::menu::MenuItem;
use crate::settings::{SIDEBAR_WIDTH, SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN};
use crate::style::Style;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Styled, Window, div,
    prelude::FluentBuilder, px,
};

/// A drag of the sidebar's edge under way.
#[derive(Clone, Copy, Debug)]
pub(super) struct SideDrag {
    from_x: f32,
    from_w: f32,
    /// The width the drag has reached: shown at once, saved at the end.
    pub(super) width: f32,
}

/// The widest the sidebar may be in a window this wide: half of it, and
/// never under 180 px however small the window.
pub(super) fn cap(win_w: f32) -> f32 {
    (win_w * 0.5).clamp(180.0, SIDEBAR_WIDTH_MAX)
}

/// The width a drag gives, kept between the limits.
fn dragged(from_w: f32, dx: f32, win_w: f32) -> f32 {
    let hi = cap(win_w).max(SIDEBAR_WIDTH_MIN);
    (from_w + dx).clamp(SIDEBAR_WIDTH_MIN, hi).round()
}

/// What the sidebar's header shows: whether there's room for the pane's
/// title, the pane buttons that stay (in order), and those folded into ⋯.
/// `avail` is the room for the title and the buttons, `step` one button
/// with its gap, `active` the pane on show (never folded).
pub(super) fn header_fit(
    avail: f32,
    title_w: f32,
    step: f32,
    n: usize,
    active: Option<usize>,
) -> (bool, Vec<usize>, Vec<usize>) {
    let all = n as f32 * step;
    if title_w + all <= avail {
        return (true, (0..n).collect(), Vec::new());
    }
    if all <= avail {
        return (false, (0..n).collect(), Vec::new());
    }
    // Room for `keep` buttons beside the ⋯ one.
    let keep = (((avail - step) / step).floor().max(1.0) as usize).min(n);
    let mut shown: Vec<usize> = (0..keep).collect();
    if let Some(a) = active
        && a >= keep
        && let Some(last) = shown.last_mut()
    {
        *last = a;
    }
    let folded = (0..n).filter(|i| !shown.contains(i)).collect();
    (false, shown, folded)
}

impl Workspace {
    /// The grip on the sidebar's right edge: drag it to resize, double-click
    /// it for the usual width.
    pub(super) fn sidebar_edge(&self, st: &Style, cx: &mut Context<Self>) -> AnyElement {
        let accent = st.c(|c| c.accent);
        let held = self.side_drag.is_some();
        div()
            .id("sidebar-edge")
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-3.0))
            .w(px(6.0))
            .cursor(gpui::CursorStyle::ResizeColumn)
            .child(
                // The hairline lights while the edge is pointed at or held.
                div()
                    .mx_auto()
                    .h_full()
                    .w(px(2.0))
                    .when(held, |d| d.bg(accent))
                    .when(!held, |d| d.hover(|d| d.bg(accent.opacity(0.6)))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ws, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if e.click_count >= 2 {
                        ws.side_drag = None;
                        ws.change_style(&|s: &mut Style| s.sidebar_width = SIDEBAR_WIDTH, cx);
                    } else {
                        ws.side_drag = Some(SideDrag {
                            from_x: f32::from(e.position.x),
                            from_w: ws.sidebar_w,
                            width: ws.sidebar_w,
                        });
                    }
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// While the edge is held: a cover over the window that follows the
    /// pointer (wherever it goes, the page under it doesn't react) and shows
    /// the width beside the edge.
    pub(super) fn sidebar_drag_cover(
        &self,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let drag = self.side_drag?;
        Some(
            div()
                .id("sidebar-drag")
                .absolute()
                .inset_0()
                .cursor(gpui::CursorStyle::ResizeColumn)
                .on_mouse_move(cx.listener(|ws, e: &MouseMoveEvent, window, cx| {
                    let Some(d) = ws.side_drag.as_mut() else {
                        return;
                    };
                    if e.pressed_button != Some(MouseButton::Left) {
                        // Let go outside the window.
                        ws.end_side_drag(cx);
                        return;
                    }
                    let win_w = f32::from(window.viewport_size().width);
                    d.width = dragged(d.from_w, f32::from(e.position.x) - d.from_x, win_w);
                    cx.notify();
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|ws, _: &MouseUpEvent, _, cx| ws.end_side_drag(cx)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(120.0))
                        .left(px(drag.width + 10.0))
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .bg(st.c(|c| c.raised))
                        .border_1()
                        .border_color(st.c(|c| c.line))
                        .shadow(st.float())
                        .text_size(px(11.0))
                        .text_color(st.c(|c| c.text))
                        .child(format!("{:.0} px", drag.width)),
                )
                .into_any_element(),
        )
    }

    /// The drag is over: keep the width it reached.
    fn end_side_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.side_drag.take() {
            let w = d.width;
            self.change_style(&move |s: &mut Style| s.sidebar_width = w, cx);
            cx.notify();
        }
    }

    /// Show a pane in the sidebar (its button, or the ⋯ menu).
    pub(super) fn show_pane(&mut self, p: SidePane, cx: &mut Context<Self>) {
        self.side_pane = p;
        if p == SidePane::Pages
            && let Some(r) = self.active.and_then(|i| self.tabs.get(i)).cloned()
        {
            r.update(cx, |r, _| r.reveal_in_pages());
        }
        cx.notify();
    }

    /// The ⋯ menu: the panes whose buttons didn't fit.
    pub(super) fn folded_panes_menu(
        &mut self,
        at: Point<Pixels>,
        panes: Vec<(SidePane, &'static str, &'static str)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = panes
            .into_iter()
            .map(|(p, icon, tip)| {
                let label = tip.split("  ").next().unwrap_or(tip).to_string();
                let key: Option<&'static str> = tip.split("  ").nth(1);
                let item =
                    MenuItem::new(label, self.on_ws(cx, move |ws, _, cx| ws.show_pane(p, cx)))
                        .icon(icon);
                match key {
                    Some(k) => item.key(k),
                    None => item,
                }
            })
            .collect();
        self.open_menu(at, false, 220.0, items, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_stays_between_the_limits() {
        assert_eq!(dragged(260.0, 40.0, 1600.0), 300.0);
        assert_eq!(dragged(260.0, -500.0, 1600.0), SIDEBAR_WIDTH_MIN);
        assert_eq!(dragged(260.0, 900.0, 1600.0), SIDEBAR_WIDTH_MAX);
        // Never more than half the window.
        assert_eq!(dragged(260.0, 900.0, 700.0), 350.0);
    }

    #[test]
    fn the_title_goes_first_then_buttons_fold() {
        // Room for everything.
        assert_eq!(
            header_fit(300.0, 70.0, 30.0, 4, Some(0)),
            (true, vec![0, 1, 2, 3], vec![])
        );
        // No room for the title.
        assert_eq!(
            header_fit(150.0, 70.0, 30.0, 4, Some(0)),
            (false, vec![0, 1, 2, 3], vec![])
        );
        // Two buttons and ⋯.
        assert_eq!(
            header_fit(100.0, 70.0, 30.0, 5, Some(1)),
            (false, vec![0, 1], vec![2, 3, 4])
        );
        // The pane on show is never folded.
        assert_eq!(
            header_fit(100.0, 70.0, 30.0, 5, Some(4)),
            (false, vec![0, 4], vec![1, 2, 3])
        );
    }
}
