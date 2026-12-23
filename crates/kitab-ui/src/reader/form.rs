// SPDX-License-Identifier: AGPL-3.0-or-later

//! Filling in a PDF's form: a click ticks a checkbox, picks a radio button
//! or opens a list's choices; a text field opens a box to type in, right
//! over the field, at its size. Each value goes into the open document at
//! once, so the page draws it as every other reader will (the engine draws
//! the field's own appearance), and into the file on Save (Ctrl+S), after
//! the original bytes, so signatures stay valid.
//!
//! Fields are fetched per page once it has drawn, like links, and kept for
//! pages near the current one only (AGENTS.md rule 5).

use super::Reader;
use super::geom::rect_to_view;
use crate::style::Style;
use crate::text_field::{FieldEvent, TabOut, TextField};
use gpui::{
    AnyElement, AppContext, Context, CursorStyle, Entity, InteractiveElement, IntoElement,
    MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled, Subscription,
    Window, div, prelude::FluentBuilder, px,
};
use kitab_core::{ChoiceOption, FieldEdit, FieldKind, FieldValue, FormField};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Pages kept either side of the current one when the map is trimmed.
const KEEP: u32 = 12;
const TRIM_AT: usize = 40;

#[derive(Default)]
pub(super) struct FormState {
    pub fields: HashMap<u32, Rc<Vec<FormField>>>,
    pub pending: HashSet<u32>,
    /// Filled in since the last save, in order (the newest per widget wins).
    pub edits: Vec<FieldEdit>,
    /// The text field being typed in.
    pub typing: Option<Typing>,
    /// A list field showing its choices.
    pub choosing: Option<FormField>,
    /// Where that list opens: above its field or below, and its most height.
    side: (bool, f32),
    /// Any field seen yet: the document has a form.
    pub any: bool,
}

pub(super) struct Typing {
    pub field: FormField,
    pub input: Entity<TextField>,
    _subs: [Subscription; 2],
}

/// Text size for a field in points: its own, or one that fits its box.
fn text_size(f: &FormField) -> f32 {
    match f.kind {
        FieldKind::Text { font_size, .. } if font_size > 0.0 => font_size,
        FieldKind::Text {
            multiline: true, ..
        } => 10.0,
        _ => (f.rect.h * 0.62).clamp(6.0, 14.0),
    }
}

/// Fields in reading order: top to bottom, then left to right on a line.
fn reading_order(fields: &[FormField]) -> Vec<&FormField> {
    let mut v: Vec<&FormField> = fields.iter().collect();
    v.sort_by(|a, b| {
        let same_line = (a.rect.y - b.rect.y).abs() < a.rect.h.min(b.rect.h) * 0.5;
        if same_line {
            a.rect.x.total_cmp(&b.rect.x)
        } else {
            a.rect.y.total_cmp(&b.rect.y)
        }
    });
    v
}

impl Reader {
    /// Whether this document's form can be filled in here.
    fn can_fill(&self) -> bool {
        self.is_pdf() && self.info.as_ref().is_some_and(|i| i.permissions.fill_forms)
    }

    /// Fetch page `ix`'s fields once (after its bitmap is in).
    pub(super) fn ensure_fields(&mut self, ix: u32, cx: &mut Context<Self>) {
        let Some(doc) = self.doc else { return };
        if !self.can_fill() || self.form.fields.contains_key(&ix) || !self.form.pending.insert(ix) {
            return;
        }
        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let fields = cx
                .background_spawn(async move { engine.form_fields(doc, ix) })
                .await;
            let _ = this.update(cx, |r, cx| {
                r.form.pending.remove(&ix);
                r.form.any |= !fields.is_empty();
                r.form.fields.insert(ix, Rc::new(fields));
                if r.form.fields.len() > TRIM_AT {
                    let around = r.current_page() as u32;
                    r.form.fields.retain(|p, _| p.abs_diff(around) <= KEEP);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Unsaved fields, one per widget.
    pub fn unsaved_fields(&self) -> usize {
        kitab_core::latest_edits(&self.form.edits).len()
    }

    /// Whether a click should go to the form (not a markup tool or Sign…).
    fn form_takes_clicks(&self) -> bool {
        !self.placing && !(self.markup.open && self.markup.tool.is_some())
    }

    /// Fill in a field (a click or typing): recorded for undo (Ctrl+Z).
    fn set_field(&mut self, field: &FormField, value: FieldValue, cx: &mut Context<Self>) {
        let before = undo_of(field, &value, self.form.fields.get(&field.page));
        let after = FieldEdit {
            page: field.page,
            index: field.index,
            value: value.clone(),
        };
        if before != after {
            self.markup
                .undo
                .push(super::markup::Edit::Field { before, after });
            self.markup.redo.clear();
        }
        self.write_field(field.page, field.index, value, cx);
    }

    /// Undo or redo a field: its widget gets `value` back.
    pub(super) fn put_field(&mut self, e: FieldEdit, cx: &mut Context<Self>) {
        self.write_field(e.page, e.index, e.value, cx);
    }

    /// Fill in a field: into the open document now, the page drawn again.
    pub(super) fn write_field(
        &mut self,
        page: u32,
        index: u32,
        value: FieldValue,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc else { return };
        let edit = FieldEdit { page, index, value };
        if !edit.is_valid() {
            return;
        }
        // Counted at once (a save right after this includes it); taken back
        // if the document refuses it.
        self.form.edits.push(edit.clone());
        self.work_serial += 1;
        // The field's other boxes read the same at once, before the engine
        // answers: Tab goes to the next one straight away.
        mirror_value(&mut self.form.fields, page, index, &edit.value);
        // The open list of choices too.
        if let Some(c) = self.form.choosing.as_mut()
            && (c.page, c.index) == (page, index)
        {
            put_value(c, &edit.value);
        }
        let engine = self.engine.clone();
        let sent = edit.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { engine.set_field(doc, sent) })
                .await;
            let _ = this.update(cx, |r, cx| match result {
                Ok(pages) => {
                    // Its pages draw anew, and their fields are read again.
                    for p in &pages {
                        r.form.fields.remove(p);
                    }
                    r.redraw_pages(&pages, cx);
                }
                // Saved and opened again meanwhile: the file has it.
                Err(_) if r.doc != Some(doc) => {}
                Err(e) => {
                    log::warn!("filling in a field failed: {e}");
                    if let Some(i) = r.form.edits.iter().rposition(|x| *x == edit) {
                        r.form.edits.remove(i);
                        r.work_serial += 1;
                    }
                    // Refused: read the fields again.
                    r.form.fields.clear();
                    // An open list would show the answer that didn't go in.
                    r.form.choosing = None;
                    r.markup.note = Some(
                        crate::i18n::trf(
                            "Couldn't fill in the field: {error}",
                            &[("error", &e.to_string())],
                        )
                        .into(),
                    );
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Fill the fields in again after the document was opened anew (a save
    /// that failed reopens it): what was typed is still to be saved.
    pub(super) fn reapply_fields(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc else { return };
        let edits = kitab_core::latest_edits(&self.form.edits);
        if edits.is_empty() {
            return;
        }
        self.form.fields.clear();
        let engine = self.engine.clone();
        cx.spawn(async move |this, cx| {
            let pages = cx
                .background_spawn(async move {
                    let mut pages: Vec<u32> = Vec::new();
                    for e in edits {
                        if let Ok(p) = engine.set_field(doc, e) {
                            pages.extend(p);
                        }
                    }
                    pages.sort_unstable();
                    pages.dedup();
                    pages
                })
                .await;
            let _ = this.update(cx, |r, cx| {
                for p in &pages {
                    r.form.fields.remove(p);
                }
                r.redraw_pages(&pages, cx);
            });
        })
        .detach();
    }

    /// Draw these pages again (a field changed): the old picture stays up
    /// until the new one is in, so nothing flashes.
    pub(super) fn redraw_pages(&mut self, pages: &[u32], cx: &mut Context<Self>) {
        for &p in pages {
            self.cache.mark_stale(p);
        }
        self.generation += 1;
        if let Some(doc) = self.doc {
            let (engine, generation) = (self.engine.clone(), self.generation);
            cx.background_spawn(async move { engine.set_generation(doc, generation) })
                .detach();
        }
        self.pending.clear();
        cx.notify();
    }

    /// A click on a field.
    fn press_field(&mut self, field: FormField, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_typing(cx);
        self.form.choosing = None;
        match &field.kind {
            FieldKind::Check => self.set_field(&field, FieldValue::Checked(!field.on), cx),
            FieldKind::Radio if !field.on => self.set_field(&field, FieldValue::Checked(true), cx),
            FieldKind::Radio => {}
            FieldKind::Text { .. } => self.start_typing(field, window, cx),
            // One that takes typed answers is typed into, its list below.
            FieldKind::Choice { edit, .. } => {
                if *edit {
                    self.start_typing(field.clone(), window, cx);
                }
                self.form.side = self.list_side(&field);
                self.form.choosing = Some(field);
                cx.notify();
            }
            FieldKind::Signature | FieldKind::Button => {}
        }
    }

    /// Where `field`'s list opens, from where the field is in the window.
    /// Asked on the click, not while drawing (the page list is busy then).
    fn list_side(&self, field: &FormField) -> (bool, f32) {
        let ix = field.page as usize;
        let FieldKind::Choice { options, .. } = &field.kind else {
            return (false, LIST_HEIGHT);
        };
        let Some(sheet) = self.sheet_bounds(ix) else {
            return (false, LIST_HEIGHT);
        };
        let view = self.list.viewport_bounds();
        let size = self.raw_page_size(ix);
        let r = rect_to_view(field.rect, size, self.rotation, self.px_per_pt(ix));
        let top = sheet.top() + px(r.y);
        list_place(
            f32::from(top - view.top()),
            f32::from(view.bottom() - top) - r.h,
            options.len(),
        )
    }

    fn start_typing(&mut self, mut field: FormField, window: &mut Window, cx: &mut Context<Self>) {
        // `field` may be as last drawn: its value may have changed since.
        if let Some(now) = self
            .form
            .fields
            .get(&field.page)
            .and_then(|all| all.iter().find(|f| f.index == field.index))
        {
            field.value.clone_from(&now.value);
        }
        let (multiline, password, value) = match &field.kind {
            FieldKind::Text {
                multiline,
                password,
                ..
            } => (*multiline, *password, field.value.clone()),
            FieldKind::Choice {
                options,
                edit: true,
                ..
            } => (false, false, label_of(options, &field.value)),
            _ => return,
        };
        let size = text_size(&field) * self.px_per_pt(field.page as usize);
        let input = cx.new(|cx| {
            let mut t = TextField::new(&value, multiline, "", cx);
            t.set_font_size(size);
            t.set_tab_out(true);
            t.set_on_paper(true);
            t.set_secret(password);
            t
        });
        input.read(cx).focus(window);
        // The click that opened it is still being handled: focus it again
        // once it's drawn (the page would take focus back otherwise).
        let again = input.clone();
        cx.on_next_frame(window, move |_, window, cx| again.read(cx).focus(window));
        let events = cx.subscribe(&input, |r, _, ev: &FieldEvent, cx| match ev {
            FieldEvent::Submit => r.finish_typing(cx),
            FieldEvent::Cancel => {
                r.form.typing = None;
                r.form.choosing = None;
                cx.notify();
            }
            FieldEvent::Changed => cx.notify(),
        });
        let tabs = cx.subscribe_in(&input, window, |r, _, ev: &TabOut, window, cx| {
            r.tab_to_field(ev.back, window, cx)
        });
        self.form.typing = Some(Typing {
            field,
            input,
            _subs: [events, tabs],
        });
        cx.notify();
    }

    /// Keep what was typed (Enter, Tab, a click elsewhere).
    pub(super) fn finish_typing(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.form.typing.take() else {
            return;
        };
        let mut text = t.input.read(cx).text();
        if let FieldKind::Text {
            max_len: Some(n), ..
        } = t.field.kind
        {
            text = text.chars().take(n as usize).collect();
        }
        let value = match &t.field.kind {
            // Its list closes with it. An option's label typed out is that
            // option.
            FieldKind::Choice { options, .. } => {
                self.form.choosing = None;
                if text == label_of(options, &t.field.value) {
                    None
                } else {
                    let value = options
                        .iter()
                        .find(|o| o.label == text)
                        .map_or(text, |o| o.value.clone());
                    Some(FieldValue::Choice(value))
                }
            }
            _ => (text != t.field.value).then_some(FieldValue::Text(text)),
        };
        if let Some(value) = value {
            self.set_field(&t.field, value, cx);
        }
        cx.notify();
    }

    /// Tab: keep the value and type in the next text field on the page.
    fn tab_to_field(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.form.typing.as_ref().map(|t| t.field.clone()) else {
            return;
        };
        self.finish_typing(cx);
        let Some(fields) = self.form.fields.get(&current.page).cloned() else {
            return;
        };
        let texts: Vec<&FormField> = reading_order(&fields)
            .into_iter()
            .filter(|f| {
                f.fillable()
                    && matches!(
                        f.kind,
                        FieldKind::Text { .. } | FieldKind::Choice { edit: true, .. }
                    )
            })
            .collect();
        let at = texts.iter().position(|f| f.index == current.index);
        let next = match (at, back) {
            (Some(i), false) => texts.get(i + 1),
            (Some(i), true) => i.checked_sub(1).and_then(|i| texts.get(i)),
            (None, _) => texts.first(),
        };
        if let Some(f) = next {
            let f = (*f).clone();
            self.start_typing(f, window, cx);
        }
    }

    /// The fields on page `ix`: a light tint over each one that can be
    /// filled in, the box being typed in, and a list's choices.
    pub(super) fn form_layer(
        &self,
        ix: usize,
        ppt: f32,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let page = ix as u32;
        // None yet, or being read again after a change: an open list stays.
        let fields = self.form.fields.get(&page).cloned().unwrap_or_default();
        if !self.form_takes_clicks() {
            return Vec::new();
        }
        let size = self.raw_page_size(ix);
        let accent = st.c(|c| c.accent);
        let typing = self.form.typing.as_ref().filter(|t| t.field.page == page);
        let mut out: Vec<AnyElement> = fields
            .iter()
            .filter(|f| f.fillable())
            .filter(|f| typing.is_none_or(|t| t.field.index != f.index))
            .map(|f| {
                let r = rect_to_view(f.rect, size, self.rotation, ppt);
                let field = f.clone();
                let text = matches!(f.kind, FieldKind::Text { .. });
                div()
                    .id(("form-field", ix * 10_000 + f.index as usize))
                    .debug_selector({
                        let index = f.index;
                        move || format!("form-field-{index}")
                    })
                    .absolute()
                    .left(px(r.x))
                    .top(px(r.y))
                    .w(px(r.w))
                    .h(px(r.h))
                    .rounded(px(2.0))
                    // A faint outline as well as the tint: a form that
                    // draws no boxes of its own (plain white where its
                    // fields are) still shows where to fill in, and one
                    // that does barely changes.
                    .border_1()
                    .border_color(accent.opacity(0.28))
                    .bg(accent.opacity(0.06))
                    .hover(|d| d.bg(accent.opacity(0.14)).border_color(accent.opacity(0.5)))
                    .cursor(if text {
                        CursorStyle::IBeam
                    } else {
                        CursorStyle::PointingHand
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |r, _, window, cx| {
                            cx.stop_propagation();
                            r.press_field(field.clone(), window, cx)
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        if let Some(t) = typing {
            let r = rect_to_view(t.field.rect, size, self.rotation, ppt);
            let multiline = matches!(
                t.field.kind,
                FieldKind::Text {
                    multiline: true,
                    ..
                }
            );
            let line = text_size(&t.field) * ppt * 19.0 / 13.0;
            // One line sits in the middle of its box; several start at the top.
            let pad_y = if multiline {
                2.0
            } else {
                ((r.h - line) / 2.0).max(0.0)
            };
            out.push(
                div()
                    .id("form-typing")
                    .absolute()
                    .left(px(r.x - 1.0))
                    .top(px(r.y - 1.0))
                    .w(px(r.w + 2.0))
                    .min_h(px(r.h + 2.0))
                    .px(px(3.0))
                    .pt(px(pad_y))
                    .rounded(px(2.0))
                    .bg(gpui::white())
                    .border_1()
                    .border_color(accent)
                    .shadow(st.float())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(t.input.clone())
                    .into_any_element(),
            );
        }
        if let Some(c) = self.form.choosing.as_ref().filter(|c| c.page == page)
            && let FieldKind::Choice { options, multi, .. } = &c.kind
        {
            let r = rect_to_view(c.rect, size, self.rotation, ppt);
            // Over the window, not on the sheet, which would cut it off at
            // the paper's edge.
            let (up, height) = self.form.side;
            let list = self.choices(c, options, *multi, r.w, height, st, cx);
            let (y, corner) = if up {
                (r.y - 2.0, gpui::Corner::BottomLeft)
            } else {
                (r.y + r.h + 2.0, gpui::Corner::TopLeft)
            };
            let entering = crate::motion::enter(
                div().child(list),
                gpui::ElementId::NamedInteger(
                    "form-choices-in".into(),
                    u64::from(c.page) << 32 | u64::from(c.index),
                ),
                st.animations,
                crate::motion::From::Above(4.0),
                crate::motion::FAST,
                std::time::Duration::ZERO,
            );
            out.push(
                div()
                    .absolute()
                    .left(px(r.x))
                    .top(px(y))
                    .child(
                        gpui::deferred(
                            gpui::anchored()
                                .anchor(corner)
                                .snap_to_window_with_margin(px(LIST_MARGIN))
                                .child(entering),
                        )
                        .with_priority(1),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    /// A row of the open list clicked. One answer closes the list; a list
    /// that takes several adds or takes away that one and stays open.
    fn pick(&mut self, value: &str, cx: &mut Context<Self>) {
        let Some(field) = self.form.choosing.clone() else {
            return;
        };
        let FieldKind::Choice { options, multi, .. } = &field.kind else {
            return;
        };
        if *multi {
            let chosen = toggled(options, &field.selected, value);
            self.set_field(&field, FieldValue::Choices(chosen), cx);
        } else {
            self.form.choosing = None;
            // The row wins over what's in the box.
            self.form.typing = None;
            if value != field.value {
                self.set_field(&field, FieldValue::Choice(value.to_string()), cx);
            }
        }
        cx.notify();
    }

    /// A list field's choices, `height` at most.
    #[allow(clippy::too_many_arguments)]
    fn choices(
        &self,
        field: &FormField,
        options: &[ChoiceOption],
        multi: bool,
        width: f32,
        height: f32,
        st: &Style,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = options.iter().enumerate().map(|(i, o)| {
            let chosen = if multi {
                field.selected.contains(&o.value)
            } else {
                o.value == field.value
            };
            let value = o.value.clone();
            div()
                .id(("form-choice", i))
                .debug_selector(move || format!("form-choice-{i}"))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .text_size(px(13.0))
                .text_color(st.c(|c| c.text))
                .when(chosen, |d| d.bg(st.c(|c| c.accent).opacity(0.18)))
                .hover(|d| d.bg(st.hover_bg()))
                .cursor_pointer()
                .child(SharedString::from(o.label.clone()))
                .on_click(cx.listener(move |r, _, _, cx| r.pick(&value, cx)))
        });
        div()
            .id("form-choices")
            // The page under it takes no clicks or wheel.
            .occlude()
            .min_w(px(width.max(140.0)))
            .max_h(px(height))
            .overflow_y_scroll()
            .p(px(4.0))
            .flex()
            .flex_col()
            .rounded(px(10.0))
            .bg(st.c(|c| c.raised))
            .border_1()
            .border_color(st.c(|c| c.line))
            .shadow(st.float())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(options.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(10.0))
                        .py(px(5.0))
                        .text_size(px(12.0))
                        .text_color(st.c(|c| c.muted))
                        .child(crate::i18n::tr("This list has no choices")),
                )
            })
            .children(rows)
            .into_any_element()
    }
}

/// The edit that takes `field` back to what it holds, before it gets `value`.
/// `page` is what's known of the fields on its page.
fn undo_of(field: &FormField, value: &FieldValue, page: Option<&Rc<Vec<FormField>>>) -> FieldEdit {
    // A radio turned on: undo turns the one that was on before back on, on
    // this page or another.
    if field.kind == FieldKind::Radio && *value == FieldValue::Checked(true) {
        let here = page.and_then(|all| {
            all.iter()
                .find(|f| f.name == field.name && f.on && f.index != field.index)
        });
        if let Some((page, index)) = here.map(|f| (f.page, f.index)).or(field.on_elsewhere) {
            return FieldEdit {
                page,
                index,
                value: FieldValue::Checked(true),
            };
        }
    }
    FieldEdit {
        page: field.page,
        index: field.index,
        value: match &field.kind {
            FieldKind::Check | FieldKind::Radio => FieldValue::Checked(field.on),
            FieldKind::Choice { multi: true, .. } => FieldValue::Choices(field.selected.clone()),
            FieldKind::Choice { .. } => FieldValue::Choice(field.value.clone()),
            _ => FieldValue::Text(field.value.clone()),
        },
    }
}

/// `selected` with `value` added or taken away, in the options' order (ones
/// that aren't among them stay, after).
fn toggled(options: &[ChoiceOption], selected: &[String], value: &str) -> Vec<String> {
    let mut chosen = selected.to_vec();
    match chosen.iter().position(|v| v == value) {
        Some(i) => {
            chosen.remove(i);
        }
        None => chosen.push(value.to_string()),
    }
    chosen.sort_by_key(|v| {
        options
            .iter()
            .position(|o| o.value == *v)
            .unwrap_or(usize::MAX)
    });
    chosen
}

/// Field `f` as it reads once it has `value` (text and lists).
fn put_value(f: &mut FormField, value: &FieldValue) {
    match value {
        FieldValue::Text(v) | FieldValue::Choice(v) => {
            f.value.clone_from(v);
            if let FieldKind::Choice { multi: true, .. } = f.kind {
                f.selected = vec![v.clone()];
            }
        }
        FieldValue::Choices(all) => {
            f.value = all.first().cloned().unwrap_or_default();
            f.selected.clone_from(all);
        }
        FieldValue::Checked(_) => {}
    }
}

/// The list's tallest, and the room left around it in the window.
const LIST_HEIGHT: f32 = 260.0;
const LIST_MARGIN: f32 = 8.0;

/// Whether an open list of `rows` options goes above its field, and how tall
/// it may be, with `above` and `below` pixels of the reading area either side
/// of the field. Below unless it doesn't fit there and there is more above.
fn list_place(above: f32, below: f32, rows: usize) -> (bool, f32) {
    let wanted = (rows as f32 * 30.0 + 10.0).min(LIST_HEIGHT);
    let (above, below) = (above - LIST_MARGIN - 2.0, below - LIST_MARGIN - 2.0);
    let up = below < wanted && above > below;
    let room = if up { above } else { below };
    // Never too short to show a couple of rows.
    (up, room.clamp(64.0, LIST_HEIGHT))
}

/// What the list shows for `value`: its option's label, or itself.
fn label_of(options: &[ChoiceOption], value: &str) -> String {
    options
        .iter()
        .find(|o| o.value == value)
        .map_or_else(|| value.to_string(), |o| o.label.clone())
}

/// A text or list value typed into widget `index` of `page` shows in every
/// widget of the same name: they are one field (`FormField::name`).
fn mirror_value(
    fields: &mut HashMap<u32, Rc<Vec<FormField>>>,
    page: u32,
    index: u32,
    value: &FieldValue,
) {
    if matches!(value, FieldValue::Checked(_)) {
        return;
    }
    let Some(name) = fields
        .get(&page)
        .and_then(|all| all.iter().find(|f| f.index == index))
        .map(|f| f.name.clone())
    else {
        return;
    };
    for all in fields.values_mut() {
        if all.iter().any(|f| f.name == name) {
            for f in Rc::make_mut(all).iter_mut().filter(|f| f.name == name) {
                put_value(f, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kitab_core::RectPt;

    fn field(index: u32, x: f32, y: f32) -> FormField {
        FormField {
            page: 0,
            index,
            name: format!("f{index}"),
            kind: FieldKind::Text {
                multiline: false,
                max_len: None,
                password: false,
                font_size: 0.0,
            },
            rect: RectPt {
                x,
                y,
                w: 100.0,
                h: 20.0,
            },
            value: String::new(),
            selected: Vec::new(),
            on: false,
            on_elsewhere: None,
            read_only: false,
        }
    }

    #[test]
    fn undo_turns_the_radio_on_another_page_back_on() {
        let radio = FormField {
            page: 1,
            kind: FieldKind::Radio,
            on_elsewhere: Some((0, 3)),
            ..field(2, 0.0, 0.0)
        };
        let before = undo_of(&radio, &FieldValue::Checked(true), None);
        assert_eq!((before.page, before.index), (0, 3));
        assert_eq!(before.value, FieldValue::Checked(true));
    }

    #[test]
    fn every_box_of_a_field_takes_the_typed_value_at_once() {
        let named = |page, index, name: &str| FormField {
            page,
            name: name.into(),
            ..field(index, 0.0, 0.0)
        };
        let mut fields = std::collections::HashMap::new();
        fields.insert(0, Rc::new(vec![named(0, 0, "a"), named(0, 1, "b")]));
        fields.insert(1, Rc::new(vec![named(1, 0, "a")]));
        mirror_value(&mut fields, 0, 0, &FieldValue::Text("Mint".into()));
        assert_eq!(fields[&0][0].value, "Mint");
        assert_eq!(fields[&0][1].value, "");
        assert_eq!(fields[&1][0].value, "Mint");
    }

    #[test]
    fn a_click_adds_to_a_multiple_choice_list_or_takes_away() {
        let options: Vec<ChoiceOption> = ["Apple", "Pear", "Plum"]
            .map(|s| ChoiceOption {
                value: s.into(),
                label: s.into(),
            })
            .into();
        let two = vec!["Apple".to_string(), "Plum".to_string()];
        assert_eq!(toggled(&options, &two, "Pear"), ["Apple", "Pear", "Plum"]);
        assert_eq!(toggled(&options, &two, "Apple"), ["Plum"]);
    }

    #[test]
    fn a_list_opens_upward_only_when_it_has_more_room_there() {
        assert_eq!(list_place(600.0, 400.0, 4), (false, 260.0));
        assert!(list_place(600.0, 40.0, 4).0);
        // Little room below, less above: stays below, and scrolls.
        assert!(!list_place(30.0, 100.0, 20).0);
    }

    #[test]
    fn tab_goes_by_lines_then_left_to_right() {
        // File order is often not reading order.
        let fields = [
            field(0, 300.0, 100.0),
            field(1, 72.0, 200.0),
            field(2, 72.0, 102.0),
        ];
        let order: Vec<u32> = reading_order(&fields).iter().map(|f| f.index).collect();
        assert_eq!(order, [2, 0, 1]);
    }

    #[test]
    fn text_fits_the_box_unless_the_field_says() {
        let mut f = field(0, 0.0, 0.0);
        assert!((text_size(&f) - 12.4).abs() < 0.01);
        f.kind = FieldKind::Text {
            multiline: false,
            max_len: None,
            password: false,
            font_size: 9.0,
        };
        assert_eq!(text_size(&f), 9.0);
    }
}
