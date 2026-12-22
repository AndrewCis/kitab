// SPDX-License-Identifier: AGPL-3.0-or-later

//! The form fields that come with copied pages: the field tree, its fonts and
//! the calculation order.
//!
//! Left out, as every field was before: signed signature fields (a signature
//! can't stay valid in a new file, and its picture would claim it was).
//!
//! Fields of one name share one value, so a top-level field whose name the
//! file being written already has is renamed (`name`, then `name_2`): both
//! files' answers stay.

use super::{array_in, dict_in, entries, get, items, name_is, num};
use mupdf::Error;
use mupdf::pdf::{PdfDocument, PdfGraftMap, PdfObject};
use std::collections::HashSet;

/// The deepest field tree followed.
const MAX_DEPTH: usize = 32;

/// What of one source's form is coming.
pub(super) struct Forms {
    /// Object numbers of the fields and widgets that are coming. A widget not
    /// among them is left out, so its /Parent chain is never followed.
    pub(super) kept: HashSet<i32>,
    /// Top-level fields to list in the copy.
    fields: Vec<PdfObject>,
    /// The calculation order.
    order: Vec<PdfObject>,
    /// Default fonts to add, by the name they get in the copy.
    fonts: Vec<(String, PdfObject)>,
    need_appearances: bool,
}

fn text(dict: &PdfObject, key: &str) -> Option<String> {
    get(dict, key).and_then(|v| v.as_string().ok())
}

/// The top-level field `node` belongs to.
fn top_of(node: PdfObject) -> PdfObject {
    let mut node = node;
    for _ in 0..MAX_DEPTH {
        match get(&node, "Parent") {
            Some(parent) => node = parent,
            None => break,
        }
    }
    node
}

/// Walking one field tree.
struct Walk<'a> {
    src: &'a PdfDocument,
    /// Annotations on the copied pages.
    annots: &'a HashSet<i32>,
    /// Only some of the source's pages are coming.
    partial: bool,
    seen: HashSet<i32>,
    /// Object numbers and nodes kept and left out in this tree.
    kept: Vec<PdfObject>,
    left: Vec<i32>,
    /// Full names of the fields kept.
    names: Vec<String>,
}

impl Walk<'_> {
    /// Cut `node` down to what's coming. False when nothing of it is.
    fn field(
        &mut self,
        node: &mut PdfObject,
        prefix: &str,
        signature: bool,
        signed: bool,
        depth: usize,
    ) -> Result<bool, Error> {
        let Some(n) = num(node) else {
            return Ok(false);
        };
        if depth > MAX_DEPTH || !node.is_dict()? || !self.seen.insert(n) {
            return Ok(false);
        }
        let name = match text(node, "T") {
            Some(t) if prefix.is_empty() => t,
            Some(t) => format!("{prefix}.{t}"),
            None => prefix.to_string(),
        };
        let signature = match get(node, "FT") {
            Some(_) => name_is(node, "FT", "Sig"),
            None => signature,
        };
        let signed = signed || get(node, "V").is_some();
        let kids = get(node, "Kids").map(|k| items(&k)).unwrap_or_default();
        let terminal = !kids.iter().any(|k| get(k, "T").is_some());
        let mut keep = self.src.new_array()?;
        let mut widgets = 0;
        for mut kid in kids {
            let Some(k) = num(&kid) else {
                continue;
            };
            let coming = if get(&kid, "T").is_some() {
                self.field(&mut kid, &name, signature, signed, depth + 1)?
            } else if self.annots.contains(&k) && !(signature && signed) {
                widgets += 1;
                self.kept.push(kid.clone());
                true
            } else {
                self.left.push(k);
                false
            };
            if coming {
                keep.array_push(kid)?;
            }
        }
        let had_kids = get(node, "Kids").is_some();
        let fields_below = keep.len()? - widgets;
        // A field that is its own widget.
        let own = name_is(node, "Subtype", "Widget") && self.annots.contains(&n);
        let coming = if terminal {
            !(signature && signed) && (!self.partial || own || widgets > 0)
        } else {
            fields_below > 0
        };
        if !coming {
            self.left.push(n);
            return Ok(false);
        }
        if had_kids {
            node.dict_put("Kids", keep)?;
        }
        if terminal {
            self.names.push(name);
        }
        self.kept.push(node.clone());
        Ok(true)
    }
}

/// The full names of the fields under `fields`.
fn names_in(fields: &[PdfObject], prefix: &str, depth: usize, out: &mut Vec<String>) {
    for field in fields {
        let Some(t) = text(field, "T") else {
            continue;
        };
        let name = if prefix.is_empty() {
            t
        } else {
            format!("{prefix}.{t}")
        };
        let kids = get(field, "Kids").map(|k| items(&k)).unwrap_or_default();
        if depth < MAX_DEPTH && kids.iter().any(|k| get(k, "T").is_some()) {
            names_in(&kids, &name, depth + 1, out);
        } else {
            out.push(name);
        }
    }
}

/// Whether two field names are one field, or one holds the other.
fn clash(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
    long.strip_prefix(short)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// Give the top-level field `root` a name nothing in `taken` has or holds.
/// False when it has no name to change.
fn rename(src: &PdfDocument, root: &mut PdfObject, taken: &[String]) -> Result<bool, Error> {
    let Some(old) = text(root, "T") else {
        return Ok(false);
    };
    // Every name already taken rules out one number at most.
    let free = (2..taken.len() + 3)
        .map(|i| format!("{old}_{i}"))
        .find(|new| !taken.iter().any(|b| clash(new, b)));
    let Some(new) = free else {
        return Ok(false);
    };
    root.dict_put("T", src.new_string(&new)?)?;
    Ok(true)
}

/// Whether two default fonts are the same built-in font, so one name serves.
fn same_font(a: &PdfObject, b: &PdfObject) -> bool {
    let plain = |f: &PdfObject| {
        let embedded = get(f, "FontDescriptor").is_some() || get(f, "DescendantFonts").is_some();
        let name = |key| get(f, key).and_then(|v| v.as_name().ok());
        let encoding = get(f, "Encoding");
        let named = encoding
            .as_ref()
            .is_none_or(|e| e.is_name().unwrap_or(false));
        (!embedded && named).then(|| (name("Subtype"), name("BaseFont"), name("Encoding")))
    };
    matches!((plain(a), plain(b)), (Some(x), Some(y)) if x == y)
}

/// The default fonts (`/DR /Font`) of a document's form, by name.
fn fonts_of(form: Option<&PdfObject>) -> Vec<(String, PdfObject)> {
    form.and_then(|f| get(f, "DR"))
        .and_then(|dr| get(&dr, "Font"))
        .map(|fonts| {
            entries(&fonts)
                .into_iter()
                .filter_map(|(k, v)| Some((String::from_utf8(k).ok()?, v)))
                .collect()
        })
        .unwrap_or_default()
}

/// Rename fonts in a default appearance string (`/Helv 12 Tf 0 g`).
fn rename_fonts(da: &str, renames: &[(String, String)]) -> String {
    da.split_ascii_whitespace()
        .map(|word| {
            renames
                .iter()
                .find(|(old, _)| word.strip_prefix('/') == Some(old.as_str()))
                .map_or_else(|| word.to_string(), |(_, new)| format!("/{new}"))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Decide what of the source's form is coming, and change the source to suit:
/// this must run before anything of it is grafted.
pub(super) fn plan_forms(
    dst: &PdfDocument,
    src: &PdfDocument,
    annots: &HashSet<i32>,
    partial: bool,
) -> Result<Forms, Error> {
    let form = get(&src.catalog()?, "AcroForm");
    let listed = form
        .as_ref()
        .and_then(|f| get(f, "Fields"))
        .map(|f| items(&f))
        .unwrap_or_default();
    let listed_nums: HashSet<i32> = listed.iter().filter_map(num).collect();
    // Widgets the form doesn't list still go through the same checks.
    let mut roots = listed;
    let mut known = listed_nums.clone();
    for &n in annots {
        let annot = src.new_indirect(n, 0)?;
        if name_is(&annot, "Subtype", "Widget") {
            let top = top_of(annot);
            if num(&top).is_some_and(|n| known.insert(n)) {
                roots.push(top);
            }
        }
    }

    let out_form = get(&dst.catalog()?, "AcroForm");
    let mut taken = Vec::new();
    if let Some(fields) = out_form.as_ref().and_then(|f| get(f, "Fields")) {
        names_in(&items(&fields), "", 0, &mut taken);
    }

    let mut dropped = HashSet::new();
    let mut fields = Vec::new();
    let mut nodes = Vec::new();
    let mut seen = HashSet::new();
    for mut root in roots {
        let mut walk = Walk {
            src,
            annots,
            partial,
            seen: std::mem::take(&mut seen),
            kept: Vec::new(),
            left: Vec::new(),
            names: Vec::new(),
        };
        let coming = walk.field(&mut root, "", false, false, 0)?;
        seen = walk.seen;
        dropped.extend(walk.left);
        if walk.names.iter().any(|a| taken.iter().any(|b| clash(a, b)))
            && !rename(src, &mut root, &taken)?
        {
            dropped.extend(walk.kept.iter().filter_map(num));
            continue;
        }
        if coming && num(&root).is_some_and(|n| listed_nums.contains(&n)) {
            fields.push(root);
        }
        nodes.extend(walk.kept);
    }
    for &n in &dropped {
        // Whatever still points at it (an action, a popup) finds nothing.
        src.new_indirect(n, 0)?
            .write_object(&PdfObject::new_null())?;
    }

    // The source form's defaults move onto its fields.
    if let Some(form) = &form {
        for field in &mut fields {
            for key in ["DA", "Q"] {
                if get(field, key).is_none()
                    && let Some(value) = get(form, key)
                {
                    field.dict_put(key, value)?;
                }
            }
        }
    }

    // Default fonts keep their names unless the copy has another font by one.
    let ours = fonts_of(out_form.as_ref());
    let theirs = fonts_of(form.as_ref());
    let mut fonts = Vec::new();
    let mut renames = Vec::new();
    for (name, font) in &theirs {
        match ours.iter().find(|(n, _)| n == name) {
            None => fonts.push((name.clone(), font.clone())),
            Some((_, other)) if same_font(other, font) => {}
            Some(_) => {
                let used = |new: &str| ours.iter().chain(&theirs).any(|(n, _)| n == new);
                let new = (2..)
                    .map(|i| format!("{name}_{i}"))
                    .find(|new| !used(new))
                    .unwrap_or_else(|| name.clone());
                renames.push((name.clone(), new.clone()));
                fonts.push((new, font.clone()));
            }
        }
    }
    if !renames.is_empty() {
        for node in &mut nodes {
            if let Some(da) = text(node, "DA") {
                node.dict_put("DA", src.new_string(&rename_fonts(&da, &renames))?)?;
            }
        }
    }

    let order = form
        .as_ref()
        .and_then(|f| get(f, "CO"))
        .map(|co| items(&co))
        .unwrap_or_default()
        .into_iter()
        .filter(|f| num(f).is_some_and(|n| !dropped.contains(&n)))
        .collect();
    let need_appearances = form
        .as_ref()
        .and_then(|f| get(f, "NeedAppearances"))
        .and_then(|v| v.as_bool().ok())
        .unwrap_or(false);
    Ok(Forms {
        kept: nodes.iter().filter_map(num).collect(),
        fields,
        order,
        fonts,
        need_appearances,
    })
}

/// List the grafted fields in the copy's form, making one if it has none.
pub(super) fn add_forms(
    dst: &PdfDocument,
    map: &mut PdfGraftMap,
    forms: Forms,
) -> Result<(), Error> {
    if forms.fields.is_empty() {
        return Ok(());
    }
    let mut catalog = dst.catalog()?;
    let mut form = dict_in(dst, &mut catalog, "AcroForm")?;
    let mut fields = array_in(dst, &mut form, "Fields")?;
    for field in &forms.fields {
        fields.array_push(map.graft_object(field)?)?;
    }
    if !forms.order.is_empty() {
        let mut order = array_in(dst, &mut form, "CO")?;
        for field in &forms.order {
            order.array_push(map.graft_object(field)?)?;
        }
    }
    if !forms.fonts.is_empty() {
        let mut resources = dict_in(dst, &mut form, "DR")?;
        let mut fonts = dict_in(dst, &mut resources, "Font")?;
        for (name, font) in &forms.fonts {
            fonts.dict_put(name.as_str(), map.graft_object(font)?)?;
        }
    }
    if forms.need_appearances {
        form.dict_put("NeedAppearances", PdfObject::new_bool(true))?;
    }
    Ok(())
}
