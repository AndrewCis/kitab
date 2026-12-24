// SPDX-License-Identifier: AGPL-3.0-or-later

//! Filling in a PDF's form (AcroForm): read each page's fields, and set a
//! field's value the way MuPDF's own viewer does, which also draws its new
//! appearance (the text in the field's font, the check mark in the PDF's own
//! style), so every other reader shows what Kitab shows.
//!
//! Field scripts (format, validate, calculate) are not run: Kitab runs no
//! JavaScript (AGENTS.md rule 11), so values go in as typed.

use kitab_core::{ChoiceOption, FieldEdit, FieldKind, FieldValue, FormField, RectPt};
use mupdf::pdf::{FieldFlags, PdfDocument, PdfObject, PdfPage, PdfWidget, WidgetType};
use std::collections::HashSet;

/// The most widgets read from one page (a hostile file could have millions).
const MAX_WIDGETS: usize = 2_000;
/// Pages searched by field name for other widgets of an edited field. A
/// field's own widgets ([`widgets_of`]) are found however long the file is.
const MAX_LINKED_PAGES: u32 = 400;

fn page(pdf: &PdfDocument, index: u32) -> Result<PdfPage, String> {
    let i = i32::try_from(index).map_err(|e| e.to_string())?;
    pdf.load_pdf_page(i).map_err(|e| e.to_string())
}

fn rect_of(w: &PdfWidget) -> RectPt {
    w.annotation()
        .bounds()
        .map(|r| RectPt {
            x: r.x0,
            y: r.y0,
            w: r.x1 - r.x0,
            h: r.y1 - r.y0,
        })
        .unwrap_or_default()
}

pub(crate) fn inheritable(obj: &PdfObject, key: &str) -> Option<PdfObject> {
    obj.get_dict_inheritable(key).ok().flatten()
}

fn name_of(obj: &PdfObject) -> Option<String> {
    obj.as_name()
        .ok()
        .map(|n| String::from_utf8_lossy(&n).into_owned())
}

/// The name of a checkbox's or radio button's "on" appearance ("Yes", "On",
/// "1", a radio's own choice…): what its value is set to when it's ticked.
fn on_state(w: &PdfWidget) -> Option<String> {
    let ap = w.annotation().object().get_dict("AP").ok()??;
    for key in ["N", "D"] {
        let Some(states) = ap.get_dict(key).ok().flatten() else {
            continue;
        };
        let n = states.dict_len().unwrap_or(0).min(16);
        for i in 0..n {
            let Ok(Some(k)) = states.get_dict_key(i as i32) else {
                continue;
            };
            if let Some(name) = name_of(&k).filter(|s| s != "Off") {
                return Some(name);
            }
        }
    }
    None
}

/// Whether a checkbox or radio button shows its "on" appearance.
fn is_on(w: &PdfWidget) -> bool {
    w.annotation()
        .object()
        .get_dict("AS")
        .ok()
        .flatten()
        .and_then(|a| name_of(&a))
        .is_some_and(|s| s != "Off")
}

/// The text size in the field's default appearance ("/Helv 9 Tf 0 g").
pub(crate) fn font_size(obj: &PdfObject) -> f32 {
    let Some(da) = inheritable(obj, "DA").and_then(|d| d.as_string().ok()) else {
        return 0.0;
    };
    let words: Vec<&str> = da.split_whitespace().collect();
    words
        .windows(2)
        .find(|w| w[1] == "Tf")
        .and_then(|w| w[0].parse::<f32>().ok())
        .filter(|s| s.is_finite() && (0.0..=200.0).contains(s))
        .unwrap_or(0.0)
}

/// A list's options: the value each one sets and what it shows (the two
/// halves of an [export, shown] pair).
fn options(obj: &PdfObject) -> Vec<ChoiceOption> {
    let Some(opt) = inheritable(obj, "Opt") else {
        return Vec::new();
    };
    let n = opt.len().unwrap_or(0).min(kitab_core::MAX_CHOICES);
    (0..n)
        .filter_map(|i| {
            let item = opt.get_array(i as i32).ok()??;
            if !item.is_array().unwrap_or(false) {
                let value = item.as_string().ok()?;
                let label = value.clone();
                return Some(ChoiceOption { value, label });
            }
            let value = item.get_array(0).ok()??.as_string().ok()?;
            let label = item
                .get_array(1)
                .ok()
                .flatten()
                .and_then(|l| l.as_string().ok())
                .unwrap_or_else(|| value.clone());
            Some(ChoiceOption { value, label })
        })
        .collect()
}

fn describe(page_ix: u32, index: u32, w: &PdfWidget) -> Option<FormField> {
    let kind = w.r#type().ok()?;
    let flags = w.field_flags().unwrap_or(FieldFlags::empty());
    let obj = w.annotation().object();
    let kind = match kind {
        WidgetType::Text => FieldKind::Text {
            multiline: flags.contains(FieldFlags::MULTILINE),
            max_len: inheritable(&obj, "MaxLen")
                .and_then(|m| m.as_int().ok())
                .and_then(|m| u32::try_from(m).ok())
                .filter(|&m| m > 0),
            password: flags.contains(FieldFlags::PASSWORD),
            font_size: font_size(&obj),
        },
        WidgetType::Checkbox => FieldKind::Check,
        WidgetType::RadioButton => FieldKind::Radio,
        WidgetType::Combobox | WidgetType::Listbox => FieldKind::Choice {
            options: options(&obj),
            edit: flags.contains(FieldFlags::EDIT),
            multi: kind == WidgetType::Listbox && flags.contains(FieldFlags::MULTI_SELECT),
        },
        WidgetType::Signature => FieldKind::Signature,
        WidgetType::Button => FieldKind::Button,
        WidgetType::Unknown => return None,
    };
    let on = matches!(kind, FieldKind::Check | FieldKind::Radio) && is_on(w);
    let selected = match kind {
        FieldKind::Choice { multi: true, .. } => selected(&obj),
        _ => Vec::new(),
    };
    // MuPDF reads an array of answers as no value at all.
    let value = match selected.first() {
        Some(first) => first.clone(),
        None => w.value().ok().flatten().unwrap_or_default(),
    };
    Some(FormField {
        page: page_ix,
        index,
        name: w.name().ok().flatten().unwrap_or_default(),
        kind,
        rect: rect_of(w),
        value,
        selected,
        on,
        on_elsewhere: None,
        read_only: w.is_readonly().unwrap_or(false) || flags.contains(FieldFlags::READ_ONLY),
    })
}

/// The answers a multiple-choice list holds: its /V, an array or one string.
fn selected(obj: &PdfObject) -> Vec<String> {
    let Some(v) = inheritable(obj, "V") else {
        return Vec::new();
    };
    if !v.is_array().unwrap_or(false) {
        return v
            .as_string()
            .ok()
            .filter(|s| !s.is_empty())
            .into_iter()
            .collect();
    }
    let n = v.len().unwrap_or(0).min(kitab_core::MAX_CHOICES);
    (0..n)
        .filter_map(|i| v.get_array(i as i32).ok().flatten()?.as_string().ok())
        .collect()
}

/// Give a multiple-choice list its answers: /V (MuPDF only writes one
/// string) on the field, and /I, their places among the options, which the
/// PDF standard asks for beside it.
fn set_choices(pdf: &PdfDocument, widget: &PdfObject, chosen: &[String]) -> Result<(), String> {
    let err = |e: mupdf::Error| e.to_string();
    let mut field = field_of(widget);
    // No old value nearer the widget may hide the field's.
    let mut at = Some(widget.clone());
    for _ in 0..32 {
        let Some(mut obj) = at.take() else { break };
        obj.dict_delete("I").map_err(err)?;
        if obj.as_indirect().ok() == field.as_indirect().ok() {
            break;
        }
        obj.dict_delete("V").map_err(err)?;
        at = obj.get_dict("Parent").map_err(err)?;
    }
    let text = |s: &str| crate::page_labels::text(pdf, s).map_err(err);
    let value = match chosen {
        [one] => text(one)?,
        all => {
            let mut array = pdf.new_array().map_err(err)?;
            for s in all {
                array.array_push(text(s)?).map_err(err)?;
            }
            array
        }
    };
    field.dict_put("V", value).map_err(err)?;
    let mut places = pdf.new_array().map_err(err)?;
    for (i, o) in options(widget).iter().enumerate() {
        if chosen.contains(&o.value) {
            places
                .array_push(pdf.new_int(i as i32).map_err(err)?)
                .map_err(err)?;
        }
    }
    field.dict_put("I", places).map_err(err)
}

/// Set the list box `widget`'s field to `chosen` and draw it, on every page
/// it's on, when MuPDF can't draw its options' script: it would leave blanks
/// (script_ap.rs). False, with nothing changed, for a list MuPDF draws.
fn draw_list(
    pdf: &mut PdfDocument,
    page_count: u32,
    widget: &PdfObject,
    chosen: &[String],
) -> Result<bool, String> {
    let all = options(widget);
    if all.iter().all(|o| crate::script_ap::mupdf_draws(&o.label)) {
        return Ok(false);
    }
    set_choices(pdf, widget, chosen)?;
    crate::script_ap::settle_form(pdf, page_count, MAX_LINKED_PAGES);
    let marked: Vec<bool> = all.iter().map(|o| chosen.contains(&o.value)).collect();
    let labels: Vec<String> = all.into_iter().map(|o| o.label).collect();
    for (_, mut obj) in widgets_of(&field_of(widget)) {
        crate::script_ap::draw_list(pdf, &mut obj, &labels, marked.clone())?;
    }
    Ok(true)
}

/// The form fields on one page (0-based), in file order. Runs on a worker.
pub(crate) fn fields(pdf: &PdfDocument, page_ix: u32) -> Result<Vec<FormField>, String> {
    let p = page(pdf, page_ix)?;
    let mut out: Vec<FormField> = p
        .widgets()
        .take(MAX_WIDGETS)
        .enumerate()
        .filter_map(|(i, w)| describe(page_ix, u32::try_from(i).ok()?, &w))
        .collect();
    on_elsewhere(pdf, &p, &mut out);
    Ok(out)
}

/// Note on each radio button whose group has none on here where the one that
/// is on sits (undo turns it back on, and its page may not have been read).
fn on_elsewhere(pdf: &PdfDocument, p: &PdfPage, fields: &mut [FormField]) {
    let radio_on: HashSet<&str> = fields
        .iter()
        .filter(|f| f.kind == FieldKind::Radio && f.on)
        .map(|f| f.name.as_str())
        .collect();
    // The object number of the button that is on, by group name.
    let mut wanted: Vec<(String, i32)> = Vec::new();
    for (i, w) in p.widgets().take(MAX_WIDGETS).enumerate() {
        let Some(f) = fields.iter().find(|f| f.index as usize == i) else {
            continue;
        };
        if f.kind != FieldKind::Radio
            || radio_on.contains(f.name.as_str())
            || wanted.iter().any(|(name, _)| *name == f.name)
        {
            continue;
        }
        let on = widgets_of(&field_of(&w.annotation().object()))
            .into_iter()
            .find(|(_, o)| {
                o.get_dict("AS")
                    .ok()
                    .flatten()
                    .and_then(|a| name_of(&a))
                    .is_some_and(|s| s != "Off")
            });
        if let Some((number, _)) = on {
            wanted.push((f.name.clone(), number));
        }
    }
    if wanted.is_empty() {
        return;
    }
    let mut at: Vec<(&str, (u32, u32))> = Vec::new();
    for n in pages_listing(pdf, wanted.iter().map(|(_, n)| *n).collect()) {
        let Ok(other) = page(pdf, n) else { continue };
        for (i, w) in other.widgets().take(MAX_WIDGETS).enumerate() {
            let number = w.annotation().object().as_indirect().ok();
            if let Some((name, _)) = wanted.iter().find(|(_, n)| Some(*n) == number) {
                at.push((name, (n, i as u32)));
            }
        }
    }
    for f in fields.iter_mut().filter(|f| f.kind == FieldKind::Radio) {
        f.on_elsewhere = at
            .iter()
            .find(|(name, _)| *name == f.name)
            .map(|(_, place)| *place);
    }
}

/// The object widget `obj` takes its field from: itself, or the first
/// parent with a name of its own.
fn field_of(obj: &PdfObject) -> PdfObject {
    let mut at = obj.clone();
    // A hostile file could link parents in a circle.
    for _ in 0..32 {
        if at.get_dict("T").ok().flatten().is_some() {
            break;
        }
        match at.get_dict("Parent").ok().flatten() {
            Some(parent) => at = parent,
            None => break,
        }
    }
    at
}

/// The object numbers of every widget under `field`.
fn widgets_of(field: &PdfObject) -> Vec<(i32, PdfObject)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut queue = vec![field.clone()];
    while let Some(obj) = queue.pop() {
        if seen.len() >= MAX_WIDGETS {
            break;
        }
        let Some(number) = obj.as_indirect().ok().filter(|&n| n > 0) else {
            continue;
        };
        if !seen.insert(number) {
            continue;
        }
        match obj.get_dict("Kids").ok().flatten() {
            Some(kids) => {
                let len = kids.len().unwrap_or(0).min(MAX_WIDGETS);
                queue.extend((0..len).filter_map(|i| kids.get_array(i as i32).ok().flatten()));
            }
            None => out.push((number, obj)),
        }
    }
    out
}

/// The pages listing any of the annotations `wanted`. Only each page's
/// /Annots is read (no page is loaded), and only until all are found, so
/// this works on a file of any length, with or without the widgets' /P.
fn pages_listing(pdf: &PdfDocument, mut wanted: HashSet<i32>) -> Vec<u32> {
    let mut out = Vec::new();
    let count = pdf.page_count().unwrap_or(0);
    for i in 0..count {
        if wanted.is_empty() {
            break;
        }
        let Some(annots) = pdf
            .find_page(i)
            .ok()
            .and_then(|p| p.get_dict("Annots").ok().flatten())
        else {
            continue;
        };
        let mut here = false;
        for j in 0..annots.len().unwrap_or(0) {
            let number = annots
                .get_array(j as i32)
                .ok()
                .flatten()
                .and_then(|a| a.as_indirect().ok());
            here |= number.is_some_and(|n| wanted.remove(&n));
        }
        if here {
            out.push(i as u32);
        }
    }
    out
}

/// Finish what MuPDF's `set_value` leaves wrong for other readers, on the
/// widget and on the parents it takes the field from: a button's `/V` is a
/// name (MuPDF writes a string, so Poppler reads it as unticked), and a
/// list's old `/I` (selected indexes) goes, or it wins over the new value.
fn tidy_value(widget: &PdfObject, button: Option<&str>) -> Result<(), String> {
    let err = |e: mupdf::Error| e.to_string();
    let mut at = Some(widget.get_dict("Parent").map_err(err)?);
    let mut obj = widget.clone();
    // A hostile file could link parents in a circle.
    for _ in 0..32 {
        let head = obj.get_dict("T").map_err(err)?.is_some();
        match button {
            // The value sits on the first object with a name of its own.
            Some(state) if head => {
                let name = PdfObject::new_name(state).map_err(err)?;
                return obj.dict_put("V", name).map_err(err);
            }
            Some(_) => {}
            None => {
                obj.dict_delete("I").map_err(err)?;
                if head {
                    return Ok(());
                }
            }
        }
        let Some(parent) = at.take().flatten() else {
            break;
        };
        at = Some(parent.get_dict("Parent").map_err(err)?);
        obj = parent;
    }
    Ok(())
}

/// Set a field's value in the open document and draw it anew, on its page
/// and on every other page showing the same field. Returns the pages whose
/// look changed. Nothing changes if the widget isn't there or is read-only.
pub(crate) fn apply(
    pdf: &mut PdfDocument,
    page_count: u32,
    edit: &FieldEdit,
) -> Result<Vec<u32>, String> {
    if !edit.is_valid() {
        return Err("that value is too long for a form field".into());
    }
    let mut p = page(pdf, edit.page)?;
    let mut w = p
        .widgets()
        .nth(edit.index as usize)
        .ok_or("that form field isn't in the PDF any more")?;
    if w.is_readonly().unwrap_or(false) {
        return Err("this field can't be changed".into());
    }
    let kind = w.r#type().map_err(|e| e.to_string())?;
    let button = matches!(kind, WidgetType::Checkbox | WidgetType::RadioButton);
    if let FieldValue::Choices(chosen) = &edit.value {
        let flags = w.field_flags().unwrap_or(FieldFlags::empty());
        if kind != WidgetType::Listbox || !flags.contains(FieldFlags::MULTI_SELECT) {
            return Err("that value doesn't fit this kind of field".into());
        }
        let obj = w.annotation().object();
        let boxes = widgets_of(&field_of(&obj));
        let mut others = if boxes.len() > 1 {
            pages_listing(pdf, boxes.into_iter().map(|(n, _)| n).collect())
        } else {
            Vec::new()
        };
        others.retain(|&n| n != edit.page);
        // Drawn anew with the chosen options marked.
        if !draw_list(pdf, page_count, &obj, chosen)? {
            // MuPDF redraws a field's widgets on the pages open as it's set,
            // and only when its text changes. It reads several answers as
            // none, so it gets one no list holds; set_choices replaces it.
            let mut open: Vec<PdfPage> = others.iter().filter_map(|&n| page(pdf, n).ok()).collect();
            w.set_value(pdf, "\u{1}", true)
                .map_err(|e| format!("could not fill in the field: {e}"))?;
            set_choices(pdf, &obj, chosen)?;
            w.update().map_err(|e| e.to_string())?;
            p.update().map_err(|e| e.to_string())?;
            for other in &mut open {
                let _ = other.update();
            }
        }
        others.push(edit.page);
        others.sort_unstable();
        return Ok(others);
    }
    let value = match (&edit.value, kind) {
        (FieldValue::Checked(on), WidgetType::Checkbox | WidgetType::RadioButton) => {
            if *on {
                on_state(&w).ok_or("this box has no ticked look to show")?
            } else {
                "Off".to_string()
            }
        }
        (FieldValue::Text(t), WidgetType::Text) => t.clone(),
        (FieldValue::Choice(t), WidgetType::Combobox | WidgetType::Listbox) => t.clone(),
        _ => return Err("that value doesn't fit this kind of field".into()),
    };
    if kind == WidgetType::Listbox {
        let obj = w.annotation().object();
        if draw_list(pdf, page_count, &obj, std::slice::from_ref(&value))? {
            let boxes = widgets_of(&field_of(&obj));
            let mut pages = pages_listing(pdf, boxes.into_iter().map(|(n, _)| n).collect());
            pages.push(edit.page);
            pages.sort_unstable();
            pages.dedup();
            return Ok(pages);
        }
    }
    let name = w.name().ok().flatten().filter(|n| !n.is_empty());
    // Other widgets of the same field (a name repeated in every page's
    // header, a radio group) take the value too. MuPDF redraws them only on
    // pages open when it updates, so open those pages first.
    let mut linked: Vec<(u32, PdfPage)> = Vec::new();
    // The field's own widgets, wherever they are.
    let boxes = widgets_of(&field_of(&w.annotation().object()));
    let own = if boxes.len() > 1 {
        pages_listing(pdf, boxes.into_iter().map(|(n, _)| n).collect())
    } else {
        Vec::new()
    };
    for other in own.iter().copied().filter(|&i| i != edit.page) {
        if let Ok(op) = page(pdf, other) {
            linked.push((other, op));
        }
    }
    // And, in a file not too long to load, any other field of the same name.
    if let Some(name) = name.as_deref()
        && page_count <= MAX_LINKED_PAGES
    {
        for other in (0..page_count).filter(|&i| i != edit.page && !own.contains(&i)) {
            let Ok(op) = page(pdf, other) else {
                continue;
            };
            let shares = op
                .widgets()
                .take(MAX_WIDGETS)
                .any(|ow| ow.name().ok().flatten().as_deref() == Some(name));
            if shares {
                linked.push((other, op));
            }
        }
        linked.sort_by_key(|(n, _)| *n);
    }
    // No scripts run (ignore trigger events): the value goes in as given.
    w.set_value(pdf, &value, true)
        .map_err(|e| format!("could not fill in the field: {e}"))?;
    tidy_value(&w.annotation().object(), button.then_some(value.as_str()))?;
    // A ticked box or radio shows the state it was set to; every other
    // button of the group shows Off (MuPDF sets the field's value, but only
    // the clicked widget's look).
    if button && let Some(name) = name.as_deref() {
        for pg in std::iter::once(&p).chain(linked.iter().map(|(_, lp)| lp)) {
            for ow in pg.widgets().take(MAX_WIDGETS) {
                if ow.name().ok().flatten().as_deref() != Some(name) {
                    continue;
                }
                let state = if value != "Off" && on_state(&ow).as_deref() == Some(value.as_str()) {
                    value.as_str()
                } else {
                    "Off"
                };
                let mut obj = ow.annotation().object();
                let name = PdfObject::new_name(state).map_err(|e| e.to_string())?;
                obj.dict_put("AS", name).map_err(|e| e.to_string())?;
            }
        }
    }
    w.update().map_err(|e| e.to_string())?;
    p.update().map_err(|e| e.to_string())?;
    // A drop-down draws what its option shows, not the value it stores.
    let drawn = match kind {
        WidgetType::Combobox => options(&w.annotation().object())
            .into_iter()
            .find(|o| o.value == value)
            .map_or_else(|| value.clone(), |o| o.label),
        _ => value.clone(),
    };
    // Bangla, Hindi, Arabic, Thai…: MuPDF drew "?", so Kitab draws the
    // text itself, on this widget and the field's others (script_ap.rs).
    if matches!(kind, WidgetType::Text | WidgetType::Combobox)
        && !crate::script_ap::mupdf_draws(&drawn)
    {
        crate::script_ap::settle_form(pdf, page_count, MAX_LINKED_PAGES);
        match name.as_deref() {
            Some(name) => {
                for pg in std::iter::once(&p).chain(linked.iter().map(|(_, lp)| lp)) {
                    for ow in pg.widgets().take(MAX_WIDGETS) {
                        if ow.name().ok().flatten().as_deref() == Some(name) {
                            let mut obj = ow.annotation().object();
                            crate::script_ap::draw_widget(pdf, &mut obj, &drawn)?;
                        }
                    }
                }
            }
            None => {
                let mut obj = w.annotation().object();
                crate::script_ap::draw_widget(pdf, &mut obj, &drawn)?;
            }
        }
    }
    let mut changed = vec![edit.page];
    for (n, mut lp) in linked {
        let _ = lp.update();
        changed.push(n);
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn open(name: &str) -> PdfDocument {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/pdf")
            .join(name);
        PdfDocument::open(path.to_str().expect("utf-8")).expect("opens the form fixture")
    }

    fn find(pdf: &PdfDocument, page: u32, name: &str) -> FormField {
        fields(pdf, page)
            .expect("fields")
            .into_iter()
            .find(|f| f.name == name)
            .expect(name)
    }

    fn edit(f: &FormField, value: FieldValue) -> FieldEdit {
        FieldEdit {
            page: f.page,
            index: f.index,
            value,
        }
    }

    #[test]
    fn reads_every_kind_of_field() {
        let pdf = open("03-forms.pdf");
        let f = fields(&pdf, 0).expect("fields");
        let kind = |name: &str| f.iter().find(|f| f.name == name).expect(name).clone();
        assert!(matches!(
            kind("full_name").kind,
            FieldKind::Text {
                multiline: false,
                ..
            }
        ));
        assert_eq!(kind("city").value, "Dhaka");
        assert_eq!(kind("newsletter").kind, FieldKind::Check);
        assert!(kind("newsletter").on);
        let radios: Vec<_> = f.iter().filter(|f| f.name == "card_size").collect();
        assert_eq!(radios.len(), 2);
        assert!(radios.iter().all(|r| r.kind == FieldKind::Radio));
        assert_eq!(
            radios.iter().map(|r| r.on).collect::<Vec<_>>(),
            [true, false]
        );
        assert!(matches!(&kind("branch").kind,
            FieldKind::Choice { options, .. }
                if options.iter().map(|o| o.label.as_str()).eq(["Central", "North", "South"])));
        assert!(
            matches!(&kind("interests").kind, FieldKind::Choice { options, .. } if options.len() == 4)
        );
        assert!(
            f.iter()
                .all(|f| f.rect.w > 0.0 && f.rect.h > 0.0 && f.fillable())
        );

        let two = open("11-form-two-pages.pdf");
        assert!(
            matches!(find(&two, 0, "notes").kind, FieldKind::Text { multiline: true, font_size, .. } if font_size == 10.0)
        );
        let locked = find(&two, 0, "locked");
        assert!(locked.read_only && !locked.fillable());
        assert_eq!(locked.value, "Fixed");
    }

    #[test]
    fn text_checkboxes_radios_and_lists_take_values() {
        let mut pdf = open("03-forms.pdf");
        let name = find(&pdf, 0, "full_name");
        apply(
            &mut pdf,
            1,
            &edit(&name, FieldValue::Text("Ada Lovelace".into())),
        )
        .expect("text");
        assert_eq!(find(&pdf, 0, "full_name").value, "Ada Lovelace");

        let box_ = find(&pdf, 0, "newsletter");
        apply(&mut pdf, 1, &edit(&box_, FieldValue::Checked(false))).expect("untick");
        assert!(!find(&pdf, 0, "newsletter").on);
        apply(&mut pdf, 1, &edit(&box_, FieldValue::Checked(true))).expect("tick");
        assert!(find(&pdf, 0, "newsletter").on);

        // Radios: choosing one turns the other in its group off.
        let radios = |pdf: &PdfDocument| -> Vec<FormField> {
            fields(pdf, 0)
                .expect("fields")
                .into_iter()
                .filter(|f| f.name == "card_size")
                .collect()
        };
        let large = radios(&pdf)[1].clone();
        apply(&mut pdf, 1, &edit(&large, FieldValue::Checked(true))).expect("radio");
        assert_eq!(
            radios(&pdf).iter().map(|r| r.on).collect::<Vec<_>>(),
            [false, true]
        );
        assert_eq!(radios(&pdf)[0].value, "large");

        let branch = find(&pdf, 0, "branch");
        apply(
            &mut pdf,
            1,
            &edit(&branch, FieldValue::Choice("North".into())),
        )
        .expect("choice");
        assert_eq!(find(&pdf, 0, "branch").value, "North");
    }

    /// The saved file, reopened, and the field object named `name` in it.
    fn saved_field(pdf: &PdfDocument, name: &str) -> (PdfDocument, PdfObject) {
        let out = std::env::temp_dir().join(format!("kitab-{name}-{}.pdf", std::process::id()));
        crate::tools::save_pdf(pdf, &out).expect("saves");
        let again = PdfDocument::open(out.to_str().expect("utf-8")).expect("reopens");
        let _ = std::fs::remove_file(&out);
        let list = again
            .trailer()
            .expect("trailer")
            .get_dict("Root")
            .expect("root")
            .expect("root")
            .get_dict("AcroForm")
            .expect("form")
            .expect("form")
            .get_dict("Fields")
            .expect("fields")
            .expect("fields");
        let field = (0..list.len().expect("len"))
            .filter_map(|i| list.get_array(i as i32).expect("field"))
            .find(|f| {
                f.get_dict("T")
                    .expect("T")
                    .is_some_and(|t| t.as_string().expect("name") == name)
            })
            .expect(name);
        // The object reads through its document, so that goes along.
        (again, field)
    }

    #[test]
    fn saved_buttons_hold_a_name_and_lists_no_old_index() {
        let mut pdf = open("03-forms.pdf");
        let newsletter = find(&pdf, 0, "newsletter");
        apply(&mut pdf, 1, &edit(&newsletter, FieldValue::Checked(true))).expect("tick");
        let large = fields(&pdf, 0)
            .expect("fields")
            .into_iter()
            .filter(|f| f.name == "card_size")
            .nth(1)
            .expect("second radio");
        apply(&mut pdf, 1, &edit(&large, FieldValue::Checked(true))).expect("radio");
        // A list with the old choice's index, as other editors write it.
        let branch = find(&pdf, 0, "branch");
        {
            let p = page(&pdf, 0).expect("page");
            let w = p.widgets().nth(branch.index as usize).expect("widget");
            let mut obj = w.annotation().object();
            let mut old = pdf.new_array().expect("array");
            old.array_push(PdfObject::new_int(0).expect("int"))
                .expect("push");
            obj.dict_put("I", old).expect("I");
        }
        apply(
            &mut pdf,
            1,
            &edit(&branch, FieldValue::Choice("North".into())),
        )
        .expect("choice");

        for (name, state) in [("newsletter", "Yes"), ("card_size", "large")] {
            let (_doc, f) = saved_field(&pdf, name);
            let v = f.get_dict("V").expect("V").expect(name);
            assert!(v.is_name().expect("kind"), "{name}'s value is a name");
            assert_eq!(name_of(&v).as_deref(), Some(state), "{name}");
        }
        let (_doc, saved) = saved_field(&pdf, "branch");
        assert!(saved.get_dict("I").expect("I").is_none(), "no old index");
        assert_eq!(
            saved
                .get_dict("V")
                .expect("V")
                .expect("V")
                .as_string()
                .expect("text"),
            "North"
        );
    }

    /// Page `n` as drawn, annotations and fields included.
    /// Bangla (issue #13): drawn by Kitab, not as MuPDF's "?", joined into
    /// its conjuncts, kept through a save and a reopen, and read back as
    /// the same letters (search and copy in other readers).
    #[cfg(windows)]
    #[test]
    fn bangla_is_drawn_kept_and_read_back() {
        let ours = |pdf: &PdfDocument| -> bool {
            page(pdf, 0).expect("page").widgets().any(|w| {
                w.annotation()
                    .object()
                    .get_dict("AP")
                    .ok()
                    .flatten()
                    .and_then(|ap| ap.get_dict("N").ok().flatten())
                    .and_then(|n| n.read_stream().ok())
                    .is_some_and(|s| String::from_utf8_lossy(&s).contains("/KitabF"))
            })
        };
        let page_text = |pdf: &PdfDocument| -> String {
            // Through a display list with the fields in it (the page's
            // own text leaves them out).
            let stext = pdf
                .load_page(0)
                .expect("page")
                .to_display_list(true)
                .expect("list")
                .to_text_page(mupdf::TextPageFlags::empty())
                .expect("text");
            let mut s = String::new();
            for block in stext.blocks() {
                for line in block.lines() {
                    s.extend(line.chars().filter_map(|c| c.char()));
                    s.push('\n');
                }
            }
            s
        };
        let text = "আমার সোনার বাংলা, ক্ষমা";
        let mut pdf = open("03-forms.pdf");
        let name = find(&pdf, 0, "full_name");
        apply(&mut pdf, 1, &edit(&name, FieldValue::Text(text.into()))).expect("fills");
        assert!(ours(&pdf), "Kitab draws the field");
        let out = std::env::temp_dir().join(format!("kitab-bangla-{}.pdf", std::process::id()));
        crate::tools::save_pdf(&pdf, &out).expect("saves");
        let again = PdfDocument::open(out.to_str().expect("utf-8")).expect("reopens");
        assert!(ours(&again), "the look is still Kitab's after a reopen");
        assert_eq!(find(&again, 0, "full_name").value, text);
        let read = page_text(&again);
        assert!(read.contains("সোনার") && read.contains("ক্ষমা"), "{read}");
        assert!(!read.contains('?'), "{read}");
        // For a look at it: KITAB_SHOT=dir writes the page as a picture.
        if let Ok(dir) = std::env::var("KITAB_SHOT") {
            let pix = again
                .load_page(0)
                .expect("page")
                .to_pixmap(
                    &mupdf::Matrix::new_scale(3.0, 3.0),
                    &mupdf::Colorspace::device_rgb(),
                    false,
                    true,
                )
                .expect("draws");
            pix.save_as(&format!("{dir}/bangla-field.png"), mupdf::ImageFormat::PNG)
                .expect("png");
        }
        let _ = std::fs::remove_file(out);
    }

    fn pixels(pdf: &PdfDocument, n: i32) -> Vec<u8> {
        pdf.load_page(n)
            .expect("page")
            .to_pixmap(
                &mupdf::Matrix::IDENTITY,
                &mupdf::Colorspace::device_rgb(),
                false,
                true,
            )
            .expect("draws")
            .samples()
            .to_vec()
    }

    #[test]
    fn a_field_shown_on_two_pages_changes_on_both() {
        let mut pdf = open("11-form-two-pages.pdf");
        let before = pixels(&pdf, 1);
        let a = find(&pdf, 0, "address");
        let changed =
            apply(&mut pdf, 2, &edit(&a, FieldValue::Text("1 Main St".into()))).expect("fills");
        assert_eq!(changed, vec![0, 1]);
        assert_eq!(find(&pdf, 1, "address").value, "1 Main St");
        // The second page draws the new value, not only stores it.
        assert_ne!(pixels(&pdf, 1), before, "page two shows the address");
    }

    /// A PDF of `pages` pages with `widgets` (the page, and the object's
    /// text) numbered from `3 + pages` on, then `others`. `fields` is the
    /// form's /Fields.
    fn form_pdf(pages: usize, fields: &str, widgets: &[(usize, &str)], others: &[&str]) -> Vec<u8> {
        let first = 3 + pages;
        let kids: String = (0..pages).map(|i| format!("{} 0 R ", 3 + i)).collect();
        let mut objects = vec![
            format!(
                "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{fields}] \
                 /DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv << /Type /Font /Subtype /Type1 \
                 /BaseFont /Helvetica >> >> >> >> >>"
            ),
            format!("<< /Type /Pages /Count {pages} /Kids [{kids}] >>"),
        ];
        for p in 0..pages {
            let annots: String = widgets
                .iter()
                .enumerate()
                .filter(|(_, (on, _))| *on == p)
                .map(|(i, _)| format!("{} 0 R ", first + i))
                .collect();
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Annots [{annots}] >>"
            ));
        }
        objects.extend(widgets.iter().map(|(_, o)| (*o).to_string()));
        objects.extend(others.iter().map(|o| (*o).to_string()));
        let refs: Vec<&str> = objects.iter().map(String::as_str).collect();
        crate::test_pdf::build(&refs)
    }

    /// Fill `edits` into the PDF `bytes` as Save does, and reopen the file.
    fn saved(name: &str, bytes: &[u8], edits: &[FieldEdit]) -> PdfDocument {
        let dir = std::env::temp_dir().join(format!("kitab-forms-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let (src, out) = (
            dir.join(format!("{name}.pdf")),
            dir.join(format!("{name}-out.pdf")),
        );
        std::fs::write(&src, bytes).expect("writes");
        let edits: Vec<_> = edits
            .iter()
            .map(|e| kitab_core::AnnotEdit::Field(e.clone()))
            .collect();
        crate::marks::write_marks(&src, None, &[], &edits, &out).expect("saves");
        let again = std::fs::read(&out).expect("reads");
        assert_eq!(&again[..bytes.len()], bytes, "the original bytes are kept");
        PdfDocument::from_bytes(&again).expect("reopens")
    }

    /// Widget `index` of page `n`'s normal appearance, as text.
    fn look(pdf: &PdfDocument, n: i32, index: usize) -> String {
        let annot = pdf
            .find_page(n)
            .expect("page")
            .get_dict("Annots")
            .expect("annots")
            .expect("annots")
            .get_array(index as i32)
            .expect("annot")
            .expect("annot");
        let ap = annot
            .get_dict("AP")
            .expect("AP")
            .expect("AP")
            .get_dict("N")
            .expect("N")
            .expect("N");
        String::from_utf8_lossy(&ap.read_stream().expect("stream")).into_owned()
    }

    #[test]
    fn a_repeated_field_in_a_long_file_is_redrawn_on_every_page() {
        const PAGES: usize = 401;
        let parent = 3 + PAGES + 2;
        let ap = parent + 1;
        let widget = format!(
            "<< /Type /Annot /Subtype /Widget /Parent {parent} 0 R /Rect [20 200 220 230] \
             /AP << /N {ap} 0 R >> >>"
        );
        let field = format!(
            "<< /T (reference) /FT /Tx /V (Seed) /Kids [{} 0 R {} 0 R] >>",
            3 + PAGES,
            4 + PAGES
        );
        let stream = crate::test_pdf::stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 200 30] /Resources << >>",
            "/Tx BMC BT (Seed) Tj ET EMC",
        );
        let bytes = form_pdf(
            PAGES,
            &format!("{parent} 0 R"),
            &[(0, &widget), (1, &widget)],
            &[&field, &stream],
        );
        let edit = FieldEdit {
            page: 0,
            index: 0,
            value: FieldValue::Text("Mint".into()),
        };
        let pdf = saved("long-repeated", &bytes, &[edit]);
        for n in [0, 1] {
            let drawn = look(&pdf, n, 0);
            assert!(drawn.contains("(Mint)"), "page {n}: {drawn}");
        }
    }

    #[test]
    fn a_radio_group_says_which_button_is_on_on_another_page() {
        const PAGES: usize = 3;
        let parent = 3 + PAGES + 2;
        let widget = |state: &str, now: &str| {
            format!(
                "<< /Type /Annot /Subtype /Widget /Parent {parent} 0 R /Rect [20 200 40 220] \
                 /AS /{now} /AP << /N << /{state} {0} 0 R /Off {0} 0 R >> >> >>",
                parent + 1
            )
        };
        let (apple, pear) = (widget("Apple", "Apple"), widget("Pear", "Off"));
        let field = format!(
            "<< /T (choice) /FT /Btn /Ff 49152 /V /Apple /Kids [{} 0 R {} 0 R] >>",
            3 + PAGES,
            4 + PAGES
        );
        let stream = crate::test_pdf::stream("/Type /XObject /BBox [0 0 20 20]", "");
        let stream = stream.replace("/XObject", "/XObject /Subtype /Form");
        let bytes = form_pdf(
            PAGES,
            &format!("{parent} 0 R"),
            &[(0, &apple), (2, &pear)],
            &[&field, &stream],
        );
        let pdf = PdfDocument::from_bytes(&bytes).expect("opens");
        let second = find(&pdf, 2, "choice");
        assert!(!second.on);
        assert_eq!(second.on_elsewhere, Some((0, 0)));
        assert_eq!(find(&pdf, 0, "choice").on_elsewhere, None);
        // Choose Pear, then put back what was on: what undo does.
        let (page, index) = second.on_elsewhere.expect("on elsewhere");
        let edits = [
            edit(&second, FieldValue::Checked(true)),
            FieldEdit {
                page,
                index,
                value: FieldValue::Checked(true),
            },
        ];
        let again = saved("split-radio", &bytes, &edits);
        assert!(find(&again, 0, "choice").on);
        assert!(!find(&again, 2, "choice").on);
        assert_eq!(find(&again, 0, "choice").value, "Apple");
    }

    #[test]
    fn a_drop_down_shows_its_labels_and_stores_their_values() {
        let widget = |extra: &str| {
            format!(
                "<< /Type /Annot /Subtype /Widget /Rect [20 200 220 230] /FT /Ch /Ff 131072 \
                 /Opt [[(ALPHA) (Breakfast)] [(BETA) (Lunch)]] /V (ALPHA) {extra} >>"
            )
        };
        let meal = widget("/T (meal)");
        let bytes = form_pdf(1, "4 0 R", &[(0, &meal)], &[]);
        let pdf = PdfDocument::from_bytes(&bytes).expect("opens");
        let f = find(&pdf, 0, "meal");
        let FieldKind::Choice { options, .. } = &f.kind else {
            panic!("a list")
        };
        assert_eq!(
            options
                .iter()
                .map(|o| (o.value.as_str(), o.label.as_str()))
                .collect::<Vec<_>>(),
            [("ALPHA", "Breakfast"), ("BETA", "Lunch")]
        );
        let again = saved(
            "meal",
            &bytes,
            &[edit(&f, FieldValue::Choice("BETA".into()))],
        );
        assert_eq!(find(&again, 0, "meal").value, "BETA");
        let drawn = look(&again, 0, 0);
        assert!(
            drawn.contains("(Lunch)") && !drawn.contains("BETA"),
            "{drawn}"
        );
    }

    #[test]
    fn a_multiple_choice_list_keeps_all_its_answers() {
        let list = "<< /Type /Annot /Subtype /Widget /Rect [20 100 220 200] /FT /Ch /Ff 2097152 \
                    /T (fruit) /Opt [(Apple) (Pear) (Plum)] /V [(Apple) (Pear)] /I [0 1] >>";
        let bytes = form_pdf(1, "4 0 R", &[(0, list)], &[]);
        let pdf = PdfDocument::from_bytes(&bytes).expect("opens");
        let f = find(&pdf, 0, "fruit");
        assert!(matches!(f.kind, FieldKind::Choice { multi: true, .. }));
        assert_eq!(f.selected, ["Apple", "Pear"]);
        let all: Vec<String> = ["Apple", "Pear", "Plum"].map(String::from).into();
        let again = saved(
            "fruit",
            &bytes,
            &[edit(&f, FieldValue::Choices(all.clone()))],
        );
        assert_eq!(find(&again, 0, "fruit").selected, all);
        let none = saved(
            "fruit-none",
            &bytes,
            &[edit(&f, FieldValue::Choices(Vec::new()))],
        );
        assert!(find(&none, 0, "fruit").selected.is_empty());
        let one = saved(
            "fruit-one",
            &bytes,
            &[edit(&f, FieldValue::Choices(vec!["বরই".into()]))],
        );
        assert_eq!(find(&one, 0, "fruit").selected, ["বরই"]);
    }

    /// The bars behind a list's chosen options: each one's bottom and height.
    fn bars(drawn: &str) -> Vec<(f32, f32)> {
        let from = drawn.find("0.6 0.757 0.855 rg").expect("the bars' colour");
        drawn[from..]
            .lines()
            .skip(1)
            .take_while(|l| *l != "Q")
            .filter_map(|l| l.strip_suffix(" re"))
            .map(|l| {
                let n: Vec<f32> = l.split(' ').map(|n| n.parse().expect("number")).collect();
                (n[1], n[3])
            })
            .collect()
    }

    #[test]
    fn a_list_marks_its_chosen_options() {
        // Two widgets of one field, on two pages, the options on the field.
        let widget = "<< /Type /Annot /Subtype /Widget /Parent 7 0 R /Rect [20 100 220 200] >>";
        let long = "An option too long for one line of this list box, so it wraps";
        let field = format!(
            "<< /T (fruit) /FT /Ch /Ff 2097152 /DA (/Helv 10 Tf 0 g) /Kids [5 0 R 6 0 R] \
             /Opt [(Apple) ({long}) [(p) (Plum)]] /V (Apple) >>"
        );
        let bytes = form_pdf(2, "7 0 R", &[(0, widget), (1, widget)], &[&field]);
        let pdf = PdfDocument::from_bytes(&bytes).expect("opens");
        let f = find(&pdf, 0, "fruit");
        let pick = |name: &str, all: &[&str]| {
            let all = all.iter().map(|s| (*s).to_string()).collect();
            saved(name, &bytes, &[edit(&f, FieldValue::Choices(all))])
        };
        let two = pick("marks-two", &["Apple", "p"]);
        for n in [0, 1] {
            let drawn = look(&two, n, 0);
            assert!(drawn.contains("(Plum)"), "page {n}: {drawn}");
            let marked = bars(&drawn);
            assert_eq!(marked.len(), 2, "page {n}: {drawn}");
            // The long option between them takes two lines.
            let gap = marked[0].0 - (marked[1].0 + marked[1].1);
            assert!((gap - 2.0 * marked[0].1).abs() < 0.1, "{marked:?}");
        }
        assert!(bars(&look(&pick("marks-none", &[]), 0, 0)).is_empty());
        // One after the other in the open document, as clicks in the list do.
        let mut live = PdfDocument::from_bytes(&bytes).expect("opens");
        for (all, marked) in [(vec!["Apple", "p"], 2), (vec!["Apple"], 1), (vec![], 0)] {
            let all = all.into_iter().map(String::from).collect();
            let pages = apply(&mut live, 2, &edit(&f, FieldValue::Choices(all))).expect("set");
            assert_eq!(pages, [0, 1]);
            for n in [0, 1] {
                assert_eq!(bars(&look(&live, n, 0)).len(), marked, "page {n}");
            }
        }
    }

    #[test]
    fn a_long_list_shows_its_chosen_option() {
        let all: String = (0..30).map(|i| format!("(Row {i}) ")).collect();
        let list = format!(
            "<< /Type /Annot /Subtype /Widget /Rect [20 100 220 160] /FT /Ch /T (row) \
             /DA (/Helv 10 Tf 0 g) /Opt [{all}] >>"
        );
        let bytes = form_pdf(1, "4 0 R", &[(0, &list)], &[]);
        let pdf = PdfDocument::from_bytes(&bytes).expect("opens");
        let f = find(&pdf, 0, "row");
        for (value, first) in [("Row 2", "(Row 0)"), ("Row 20", "(Row 20)")] {
            let again = saved(
                &value.replace(' ', "-"),
                &bytes,
                &[edit(&f, FieldValue::Choice(value.into()))],
            );
            let drawn = look(&again, 0, 0);
            assert_eq!(drawn.find("(Row"), drawn.find(first), "{drawn}");
            assert_eq!(bars(&drawn).len(), 1, "{drawn}");
        }
    }

    /// A list box form, `flags` its /Ff, with a look of its own.
    fn list_with_a_look(opt: &str, flags: u32) -> Vec<u8> {
        let list = format!(
            "<< /Type /Annot /Subtype /Widget /Rect [20 100 220 200] /FT /Ch /Ff {flags} \
             /DA (/Helv 12 Tf 0 g) /T (fruit) /Opt [{opt}] /AP << /N 5 0 R >> >>"
        );
        let stream = crate::test_pdf::stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 200 100] /Resources << >>",
            "/Tx BMC BT (as it was) Tj ET EMC",
        );
        form_pdf(1, "4 0 R", &[(0, &list)], &[&stream])
    }

    /// Lists of one answer came out blank, as MuPDF has no letters for
    /// these scripts, and those of several kept a look without the marks.
    #[cfg(windows)]
    #[test]
    fn a_list_mupdf_cant_draw_is_drawn_with_its_marks() {
        // Three rows each, the second in Latin letters.
        let scripts = [
            (
                "bangla",
                "<FEFF09AC09B009BE09AC09B0> (Plum) <FEFF09AC09C709B2>",
            ),
            ("hindi", "<FEFF092C09470930> (Plum) <FEFF0906092E>"),
            ("arabic", "<FEFF062E0648062E> (Plum) <FEFF063906460628>"),
        ];
        for (name, opt) in scripts {
            for flags in [0, 1 << 21] {
                let bytes = list_with_a_look(opt, flags);
                let pdf = PdfDocument::from_bytes(&bytes).expect("opens");
                let f = find(&pdf, 0, "fruit");
                let FieldKind::Choice { options, .. } = &f.kind else {
                    panic!("{f:?}");
                };
                let picked = options[0].value.clone();
                let value = if flags == 0 {
                    FieldValue::Choice(picked.clone())
                } else {
                    FieldValue::Choices(vec![picked.clone(), "Plum".into()])
                };
                let again = saved(&format!("{name}-{flags}"), &bytes, &[edit(&f, value)]);
                let f = find(&again, 0, "fruit");
                if flags == 0 {
                    assert_eq!(f.value, picked);
                } else {
                    assert_eq!(f.selected, [picked, "Plum".to_string()]);
                }
                let drawn = look(&again, 0, 0);
                assert!(drawn.contains("/KitabF"), "{name}: {drawn}");
                let marks = bars(&drawn);
                assert_eq!(marks.len(), if flags == 0 { 1 } else { 2 }, "{name}");
                // The first row, at the top; the second right under it.
                let (bottom, tall) = marks[0];
                assert!((bottom + tall - 98.0).abs() < 0.1, "{name}: {marks:?}");
                if let Some(second) = marks.get(1) {
                    assert!((second.0 + second.1 - bottom).abs() < 0.1, "{marks:?}");
                }
            }
        }
    }

    /// Letters in no font Kitab has for the list (two scripts at once): the
    /// answer is kept, and so is the look the file came with.
    #[test]
    fn a_list_no_font_can_draw_keeps_its_look() {
        // Bangla and Thai.
        let bytes = list_with_a_look("<FEFF09AC09B009BE> <FEFF0E010E02> (Plum)", 1 << 21);
        let pdf = PdfDocument::from_bytes(&bytes).expect("opens");
        let f = find(&pdf, 0, "fruit");
        let edits = [edit(&f, FieldValue::Choices(vec!["Plum".into()]))];
        let again = saved("fruit-two-scripts", &bytes, &edits);
        assert_eq!(find(&again, 0, "fruit").selected, ["Plum"]);
        assert!(look(&again, 0, 0).contains("(as it was)"));
    }

    #[test]
    fn signature_fields_are_listed_but_not_filled_in() {
        let mut pdf = open("08a-signed-valid.pdf");
        let f = fields(&pdf, 0).expect("fields");
        assert_eq!(f.len(), 2, "Landlord and Tenant");
        assert!(
            f.iter()
                .all(|f| f.kind == FieldKind::Signature && !f.fillable())
        );
        for v in [FieldValue::Text("forged".into()), FieldValue::Checked(true)] {
            assert!(apply(&mut pdf, 1, &edit(&f[0], v)).is_err());
        }
    }

    #[test]
    fn wrong_values_and_locked_fields_change_nothing() {
        let mut pdf = open("11-form-two-pages.pdf");
        let a = find(&pdf, 0, "address");
        let locked = find(&pdf, 0, "locked");
        let bad = [
            edit(&a, FieldValue::Checked(true)),
            edit(&locked, FieldValue::Text("x".into())),
            FieldEdit {
                page: 0,
                index: 9_999,
                value: FieldValue::Text("x".into()),
            },
            edit(&a, FieldValue::Text("a\0b".into())),
        ];
        for e in &bad {
            assert!(apply(&mut pdf, 2, e).is_err(), "{e:?}");
        }
        assert_eq!(find(&pdf, 0, "address").value, "");
        assert_eq!(find(&pdf, 0, "locked").value, "Fixed");
    }
}
