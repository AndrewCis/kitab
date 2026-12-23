// SPDX-License-Identifier: AGPL-3.0-or-later

//! Pages copied from one PDF into another with what's on them, for merge and
//! page insert. MuPDF's own page graft copies a fixed list of page keys, so
//! notes, highlights and links were left behind.
//!
//! One graft map serves a whole source, so what pages share (fonts, images) is
//! copied once. Each source page is first cut down, in memory only, to what's
//! wanted of it: then anything that points at a page (a link, a note's /P)
//! follows the map to the copy, and can't pull in the rest of the source. The
//! source is never saved.

use mupdf::Error;
mod forms;

use forms::{Forms, add_forms, plan_forms};
use mupdf::pdf::{PdfDocument, PdfGraftMap, PdfObject};
use std::collections::{HashMap, HashSet};

/// The page keys MuPDF's own graft copies.
const PAGE_KEYS: [&str; 9] = [
    "Contents",
    "Resources",
    "MediaBox",
    "CropBox",
    "BleedBox",
    "TrimBox",
    "ArtBox",
    "Rotate",
    "UserUnit",
];
/// The longest chain of replies or follow-on actions kept. The graft follows
/// each by recursion, so a hostile file's endless chain would end the program.
const MAX_CHAIN: usize = 64;
/// The most Contents entries carried from one file, and how deep they go.
const MAX_OUTLINE: usize = 100_000;

/// The number of an indirect reference.
fn num(obj: &PdfObject) -> Option<i32> {
    if obj.is_indirect().ok()? {
        obj.as_indirect().ok()
    } else {
        None
    }
}

fn get(dict: &PdfObject, key: &str) -> Option<PdfObject> {
    dict.get_dict(key)
        .ok()
        .flatten()
        .filter(|v| !v.is_null().unwrap_or(true))
}

fn name_is(dict: &PdfObject, key: &str, want: &str) -> bool {
    get(dict, key)
        .and_then(|v| v.as_name().ok())
        .is_some_and(|n| n == want.as_bytes())
}

fn items(array: &PdfObject) -> Vec<PdfObject> {
    let len = array.len().unwrap_or(0);
    (0..len)
        .filter_map(|i| array.get_array(i as i32).ok().flatten())
        .collect()
}

/// The keys and values of a dictionary.
fn entries(dict: &PdfObject) -> Vec<(Vec<u8>, PdfObject)> {
    let len = dict.dict_len().unwrap_or(0);
    (0..len as i32)
        .filter_map(|i| {
            let key = dict.get_dict_key(i).ok().flatten()?.as_name().ok()?;
            Some((key, dict.get_dict_val(i).ok().flatten()?))
        })
        .collect()
}

/// The source's named destinations, read the first time one is needed.
struct Names<'a> {
    src: &'a PdfDocument,
    map: Option<HashMap<Vec<u8>, PdfObject>>,
}

impl Names<'_> {
    fn get(&mut self, name: &[u8]) -> Option<PdfObject> {
        let src = self.src;
        let map = self.map.get_or_insert_with(|| {
            let mut map = HashMap::new();
            let Ok(catalog) = src.catalog() else {
                return map;
            };
            // PDF 1.1's dictionary, then the name tree that replaced it.
            if let Some(dests) = get(&catalog, "Dests") {
                map.extend(entries(&dests));
            }
            // MuPDF takes the tree's name under /Names, not the tree itself.
            let all = src.new_name("Dests").and_then(|n| src.load_name_tree(n));
            if let Ok(all) = all {
                map.extend(entries(&all));
            }
            map
        });
        map.get(name).cloned()
    }
}

/// What the copy of one source needs to know about it.
struct Source<'a> {
    names: Names<'a>,
    /// Object numbers of the pages being copied.
    pages: HashSet<i32>,
    /// Object numbers of the annotations on those pages.
    annots: HashSet<i32>,
}

impl Source<'_> {
    /// `dest` as an explicit destination on a page being copied; `None` when it
    /// leads anywhere else. Names are looked up, since the copy has none.
    fn dest(&mut self, dest: &PdfObject) -> Option<PdfObject> {
        let (page, found) = self.target(dest)?;
        self.pages.contains(&page).then_some(found)
    }

    /// The page `dest` leads to (its object number), and `dest` spelled out.
    fn target(&mut self, dest: &PdfObject) -> Option<(i32, PdfObject)> {
        let mut found = if dest.is_name().ok()? {
            self.names.get(&dest.as_name().ok()?)?
        } else if dest.is_string().ok()? {
            self.names.get(dest.as_bytes().ok()?.as_slice())?
        } else {
            dest.clone()
        };
        if found.is_dict().ok()? {
            found = get(&found, "D")?;
        }
        if !found.is_array().ok()? {
            return None;
        }
        let page = num(&found.get_array(0).ok().flatten()?)?;
        Some((page, found))
    }

    /// Whether what `item` (a Contents entry or a link) jumps to is one of
    /// these pages.
    fn leads_to(&mut self, item: &PdfObject, pages: &HashSet<i32>) -> bool {
        let dest = get(item, "Dest").or_else(|| {
            let action = get(item, "A").filter(|a| name_is(a, "S", "GoTo"))?;
            get(&action, "D")
        });
        dest.and_then(|d| self.target(&d))
            .is_some_and(|(page, _)| pages.contains(&page))
    }

    /// Point the destination under `key` at the copy, or take it out.
    fn fix_dest(&mut self, dict: &mut PdfObject, key: &str) -> Result<(), Error> {
        let Some(old) = get(dict, key) else {
            return Ok(());
        };
        match self.dest(&old) {
            Some(new) => dict.dict_put(key, new),
            None => dict.dict_delete(key),
        }
    }

    /// Fix the jumps in an action and the ones after it. False when the action
    /// only led to a page that isn't copied.
    fn fix_action(&mut self, action: &mut PdfObject) -> Result<bool, Error> {
        self.fix_chain(action, &mut HashSet::new(), 0)
    }

    fn fix_chain(
        &mut self,
        action: &mut PdfObject,
        seen: &mut HashSet<i32>,
        depth: usize,
    ) -> Result<bool, Error> {
        // An action met again was seen to already; following it again could
        // go on for ever.
        if !action.is_dict()? || num(action).is_some_and(|n| !seen.insert(n)) {
            return Ok(true);
        }
        if name_is(action, "S", "GoTo") {
            action.dict_delete("SD")?;
            self.fix_dest(action, "D")?;
            if get(action, "D").is_none() {
                return Ok(false);
            }
        }
        let Some(mut next) = get(action, "Next") else {
            return Ok(true);
        };
        let keep = depth < MAX_CHAIN
            && if next.is_array()? {
                let mut all = true;
                for mut one in items(&next) {
                    all &= self.fix_chain(&mut one, seen, depth + 1)?;
                }
                all
            } else {
                self.fix_chain(&mut next, seen, depth + 1)?
            };
        if !keep {
            action.dict_delete("Next")?;
        }
        Ok(true)
    }

    /// Get one annotation of a copied page ready to graft. False to leave it out.
    fn prepare_annot(
        &mut self,
        annot: &mut PdfObject,
        page: &PdfObject,
        forms: Option<&Forms>,
    ) -> Result<bool, Error> {
        if !annot.is_dict()? {
            return Ok(false);
        }
        if name_is(annot, "Subtype", "Widget")
            && !forms.is_some_and(|f| num(annot).is_some_and(|n| f.kept.contains(&n)))
        {
            return Ok(false);
        }
        // The structure tree isn't copied, so neither is the place in it.
        annot.dict_delete("StructParent")?;
        if get(annot, "P").is_some() {
            annot.dict_put("P", page.clone())?;
        }
        let jumped = get(annot, "Dest").is_some() || get(annot, "A").is_some();
        self.fix_dest(annot, "Dest")?;
        if let Some(mut action) = get(annot, "A")
            && !self.fix_action(&mut action)?
        {
            annot.dict_delete("A")?;
        }
        if let Some(extra) = get(annot, "AA") {
            for (_, mut action) in entries(&extra) {
                if !self.fix_action(&mut action)? {
                    annot.dict_delete("AA")?;
                    break;
                }
            }
        }
        // A reply to something that isn't coming stands on its own.
        if get(annot, "IRT").is_some_and(|to| num(&to).is_some_and(|n| !self.annots.contains(&n))) {
            annot.dict_delete("IRT")?;
        }
        let mut parent = get(annot, "IRT");
        for _ in 0..MAX_CHAIN {
            parent = parent.and_then(|p| get(&p, "IRT"));
        }
        if parent.is_some() {
            annot.dict_delete("IRT")?;
        }
        // A link that now leads nowhere would only be a dead spot.
        let dead = jumped
            && name_is(annot, "Subtype", "Link")
            && get(annot, "Dest").is_none()
            && get(annot, "A").is_none();
        Ok(!dead)
    }
}

/// One source page on its way over.
struct Page {
    /// The source page object (an indirect reference in any sound file).
    from: PdfObject,
    annots: Option<PdfObject>,
}

/// Copy pages `pages` (0-based, in this order) of `src` into `dst` before its
/// page `at`. `merging` says `dst` is a new file being built: pages go at its
/// end and the source's Contents entries after its own. `src` is changed in memory and must not be saved afterwards.
pub(crate) fn add_pages(
    dst: &mut PdfDocument,
    src: &PdfDocument,
    pages: &[usize],
    at: usize,
    merging: bool,
) -> Result<(), Error> {
    let total = src.page_count()?.max(0) as usize;
    if let Some(bad) = pages.iter().find(|p| **p >= total) {
        return Err(Error::InvalidArgument(format!(
            "page {} is outside 1–{total}",
            bad + 1
        )));
    }
    let wanted: HashSet<usize> = pages.iter().copied().collect();
    let mut source = Source {
        names: Names { src, map: None },
        pages: HashSet::new(),
        annots: HashSet::new(),
    };
    let mut chosen = Vec::with_capacity(pages.len());
    for &index in pages {
        let from = src.find_page(index as i32)?;
        source.pages.extend(num(&from));
        let annots = get(&from, "Annots").filter(|a| a.is_array().unwrap_or(false));
        if let Some(annots) = &annots {
            source.annots.extend(items(annots).iter().filter_map(num));
        }
        chosen.push(Page { from, annots });
    }

    // Cut every page down before any is grafted: the copied ones to what
    // MuPDF would take, the others to nothing.
    let mut clean = Vec::with_capacity(chosen.len());
    for page in &chosen {
        let mut dict = src.new_dict()?;
        dict.dict_put("Type", src.new_name("Page")?)?;
        for key in PAGE_KEYS {
            if let Some(value) = page.from.get_dict_inheritable(key)? {
                dict.dict_put(key, value)?;
            }
        }
        clean.push(dict);
    }
    for index in (0..total).filter(|i| !wanted.contains(i)) {
        let mut other = src.find_page(index as i32)?;
        if num(&other).is_some_and(|n| !source.pages.contains(&n)) {
            other.write_object(&PdfObject::new_null())?;
        }
    }
    for (page, dict) in chosen.iter_mut().zip(&clean) {
        if page.from.is_indirect()? {
            page.from.write_object(dict)?;
        }
    }

    // A form that can't be read is left behind, as they all were before.
    let forms = plan_forms(dst, src, &source.annots, wanted.len() < total).ok();

    // Every annotation is made ready before any is grafted: grafting one can
    // take others with it (a popup, a reply's parent, a field's widgets). One
    // that can't be read is left out rather than failing the whole file.
    let mut kept = Vec::with_capacity(chosen.len());
    for page in &chosen {
        let mut list = Vec::new();
        for mut annot in page.annots.as_ref().map(items).unwrap_or_default() {
            if source
                .prepare_annot(&mut annot, &page.from, forms.as_ref())
                .unwrap_or(false)
            {
                list.push(annot);
            }
        }
        kept.push(list);
    }

    let mut map = dst.new_graft_map()?;
    let mut copies = Vec::with_capacity(chosen.len());
    let mut used = HashSet::new();
    for (k, (page, dict)) in chosen.iter().zip(&clean).enumerate() {
        let copy = match num(&page.from) {
            Some(n) if used.insert(n) => map.graft_object(&page.from)?,
            // The same page asked for twice needs its own page object.
            _ => {
                let grafted = map.graft_object(dict)?;
                dst.add_object(&grafted)?
            }
        };
        if merging {
            append_page(dst, &copy)?;
        } else {
            dst.insert_page((at + k) as i32, &copy)?;
        }
        copies.push(copy);
    }

    for (annots, mut copy) in kept.iter().zip(copies) {
        let mut list = dst.new_array()?;
        for annot in annots {
            if let Ok(graft) = map.graft_object(annot) {
                list.array_push(graft)?;
            }
        }
        if list.len()? > 0 {
            copy.dict_put("Annots", list)?;
        }
    }
    if let Some(forms) = forms {
        let _ = add_forms(dst, &mut map, forms);
    }
    // A damaged layer list or outline is left behind, as it always was.
    let _ = add_layers(dst, &mut map, src);
    if merging {
        let _ = add_outline(dst, &mut map, &mut source, src);
    }
    Ok(())
}

/// Add `page` to the end of a new file's flat page tree. MuPDF's own append
/// finds the last page first, which made a long merge slower with every page.
fn append_page(dst: &PdfDocument, page: &PdfObject) -> Result<(), Error> {
    let mut tree = get(&dst.catalog()?, "Pages").ok_or(Error::UnexpectedNullPtr)?;
    let mut kids = array_in(dst, &mut tree, "Kids")?;
    kids.array_push(page.clone())?;
    // Cloning a reference gives another reference to the same object.
    page.clone().dict_put(
        "Parent",
        get(&dst.catalog()?, "Pages").ok_or(Error::UnexpectedNullPtr)?,
    )?;
    let count = dst.new_int(kids.len()? as i32)?;
    tree.dict_put("Count", count)
}

/// One Contents entry read from a source.
struct Entry {
    from: PdfObject,
    children: Vec<Entry>,
}

/// The entries from `first` on, with their children.
fn read_outline(first: Option<PdfObject>, depth: usize, seen: &mut HashSet<i32>) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut next = first;
    while let Some(from) = next {
        // Every entry is an object of its own; one met again is a loop.
        if seen.len() >= MAX_OUTLINE || !num(&from).is_some_and(|n| seen.insert(n)) {
            break;
        }
        next = get(&from, "Next");
        let children = if depth < MAX_CHAIN {
            read_outline(get(&from, "First"), depth + 1, seen)
        } else {
            Vec::new()
        };
        entries.push(Entry { from, children });
    }
    entries
}

/// Write `entries` under `parent`, after any it already has. Returns how many
/// of them show when `parent` is open.
fn write_outline(
    dst: &mut PdfDocument,
    map: &mut PdfGraftMap,
    source: &mut Source<'_>,
    parent: &mut PdfObject,
    entries: Vec<Entry>,
) -> Result<i32, Error> {
    let mut last = get(parent, "Last");
    let mut visible = 0;
    for mut entry in entries {
        source.fix_dest(&mut entry.from, "Dest")?;
        if let Some(mut action) = get(&entry.from, "A")
            && !source.fix_action(&mut action)?
        {
            entry.from.dict_delete("A")?;
        }
        let mut dict = dst.new_dict()?;
        for key in ["Title", "Dest", "A", "C", "F"] {
            if let Some(value) = get(&entry.from, key) {
                dict.dict_put(key, map.graft_object(&value)?)?;
            }
        }
        dict.dict_put("Parent", parent.clone())?;
        let mut item = dst.add_object(&dict)?;
        match last.take() {
            Some(mut before) => {
                item.dict_put("Prev", before.clone())?;
                before.dict_put("Next", item.clone())?;
            }
            None => parent.dict_put("First", item.clone())?,
        }
        parent.dict_put("Last", item.clone())?;
        visible += 1;
        if !entry.children.is_empty() {
            let below = write_outline(dst, map, source, &mut item, entry.children)?;
            // A negative count is a closed entry, as in the source.
            let open = get(&entry.from, "Count")
                .and_then(|c| c.as_int().ok())
                .is_some_and(|c| c > 0);
            item.dict_put("Count", dst.new_int(if open { below } else { -below })?)?;
            if open {
                visible += below;
            }
        }
        last = Some(item);
    }
    Ok(visible)
}

/// Before the pages `gone` (object numbers) are dropped from `doc`, take out
/// what leads to them: Contents entries (one with entries under it that stay
/// is kept as a heading that goes nowhere), links, named destinations and the
/// opening action. Left in, they kept the removed pages in the file, and were
/// read as page 1.
pub(crate) fn unlink_pages(
    doc: &PdfDocument,
    kept: &[PdfObject],
    gone: &HashSet<i32>,
) -> Result<(), Error> {
    let mut source = Source {
        names: Names {
            src: doc,
            map: None,
        },
        pages: HashSet::new(),
        annots: HashSet::new(),
    };
    let mut catalog = doc.catalog()?;
    if let Some(mut root) = get(&catalog, "Outlines") {
        let entries = read_outline(get(&root, "First"), 0, &mut HashSet::new());
        if !entries.is_empty() {
            prune_outline(doc, &mut source, &mut root, entries, gone)?;
            if get(&root, "First").is_none() {
                catalog.dict_delete("Outlines")?;
            }
        }
    }
    for page in kept {
        let Some(mut annots) = get(page, "Annots") else {
            continue;
        };
        for i in (0..annots.len()?).rev() {
            let link = annots
                .get_array(i as i32)?
                .filter(|a| name_is(a, "Subtype", "Link"));
            if link.is_some_and(|a| source.leads_to(&a, gone)) {
                annots.array_delete(i as i32)?;
            }
        }
    }
    if let Some(open) = get(&catalog, "OpenAction") {
        let leads = if open.is_dict()? {
            name_is(&open, "S", "GoTo")
                && get(&open, "D")
                    .and_then(|d| source.target(&d))
                    .is_some_and(|(p, _)| gone.contains(&p))
        } else {
            source
                .target(&open)
                .is_some_and(|(p, _)| gone.contains(&p))
        };
        if leads {
            catalog.dict_delete("OpenAction")?;
        }
    }
    // Named destinations last: the ones above are looked up by name.
    if let Some(mut dests) = get(&catalog, "Dests") {
        for (name, dest) in entries(&dests) {
            if source.target(&dest).is_some_and(|(p, _)| gone.contains(&p)) {
                dests.dict_delete(String::from_utf8_lossy(&name).as_ref())?;
            }
        }
    }
    if let Some(tree) = get(&catalog, "Names").and_then(|n| get(&n, "Dests")) {
        prune_names(&mut source, tree, gone, &mut HashSet::new(), 0)?;
    }
    Ok(())
}

/// Take out of a destinations name tree the names leading to `gone`.
fn prune_names(
    source: &mut Source<'_>,
    node: PdfObject,
    gone: &HashSet<i32>,
    seen: &mut HashSet<i32>,
    depth: usize,
) -> Result<(), Error> {
    if depth > MAX_CHAIN || num(&node).is_some_and(|n| !seen.insert(n)) {
        return Ok(());
    }
    if let Some(mut names) = get(&node, "Names") {
        for i in (0..names.len()? / 2).rev() {
            let at = 2 * i as i32;
            let leads = names
                .get_array(at + 1)?
                .and_then(|d| source.target(&d))
                .is_some_and(|(p, _)| gone.contains(&p));
            if leads {
                names.array_delete(at + 1)?;
                names.array_delete(at)?;
            }
        }
    }
    if let Some(kids) = get(&node, "Kids") {
        for kid in items(&kids) {
            prune_names(source, kid, gone, seen, depth + 1)?;
        }
    }
    Ok(())
}

/// Rewrite the entries under `parent`, without those leading to `gone`.
/// Returns how many stay and how many of them show when `parent` is open.
fn prune_outline(
    doc: &PdfDocument,
    source: &mut Source<'_>,
    parent: &mut PdfObject,
    entries: Vec<Entry>,
    gone: &HashSet<i32>,
) -> Result<(usize, i32), Error> {
    let mut stay: Vec<PdfObject> = Vec::new();
    let mut visible = 0;
    for entry in entries {
        let mut item = entry.from;
        let leads = source.leads_to(&item, gone);
        let open = get(&item, "Count")
            .and_then(|c| c.as_int().ok())
            .is_some_and(|c| c > 0);
        let (kids, below) = if entry.children.is_empty() {
            (0, 0)
        } else {
            prune_outline(doc, source, &mut item, entry.children, gone)?
        };
        if leads && kids == 0 {
            continue;
        }
        if leads {
            item.dict_delete("Dest")?;
            item.dict_delete("A")?;
        }
        if kids == 0 {
            item.dict_delete("Count")?;
        } else {
            item.dict_put("Count", doc.new_int(if open { below } else { -below })?)?;
        }
        visible += 1 + if open { below } else { 0 };
        stay.push(item);
    }
    for i in 0..stay.len() {
        let mut item = stay[i].clone();
        match i.checked_sub(1) {
            Some(before) => item.dict_put("Prev", stay[before].clone())?,
            None => item.dict_delete("Prev")?,
        }
        match stay.get(i + 1) {
            Some(after) => item.dict_put("Next", after.clone())?,
            None => item.dict_delete("Next")?,
        }
    }
    match (stay.first(), stay.last()) {
        (Some(first), Some(last)) => {
            parent.dict_put("First", first.clone())?;
            parent.dict_put("Last", last.clone())?;
            // The outline's root counts what shows; an entry's count is
            // set by its own parent's pass.
            if name_is(parent, "Type", "Outlines") || get(parent, "Parent").is_none() {
                parent.dict_put("Count", doc.new_int(visible)?)?;
            }
        }
        _ => {
            parent.dict_delete("First")?;
            parent.dict_delete("Last")?;
        }
    }
    Ok((stay.len(), visible))
}

/// Add the source's Contents entries after the copy's. Nothing is added for a
/// file that has none.
fn add_outline(
    dst: &mut PdfDocument,
    map: &mut PdfGraftMap,
    source: &mut Source<'_>,
    src: &PdfDocument,
) -> Result<(), Error> {
    let first = get(&src.catalog()?, "Outlines").and_then(|o| get(&o, "First"));
    let entries = read_outline(first, 0, &mut HashSet::new());
    if entries.is_empty() {
        return Ok(());
    }
    let mut catalog = dst.catalog()?;
    let mut root = match get(&catalog, "Outlines") {
        Some(root) => root,
        None => {
            let mut dict = dst.new_dict()?;
            dict.dict_put("Type", dst.new_name("Outlines")?)?;
            let root = dst.add_object(&dict)?;
            catalog.dict_put("Outlines", root.clone())?;
            root
        }
    };
    let shown = get(&root, "Count")
        .and_then(|c| c.as_int().ok())
        .unwrap_or(0)
        .max(0);
    let added = write_outline(dst, map, source, &mut root, entries)?;
    root.dict_put("Count", dst.new_int(shown.saturating_add(added))?)
}

/// The dictionary's array under `key`, made empty if it has none.
fn array_in(dst: &PdfDocument, dict: &mut PdfObject, key: &str) -> Result<PdfObject, Error> {
    if let Some(array) = get(dict, key).filter(|a| a.is_array().unwrap_or(false)) {
        return Ok(array);
    }
    dict.dict_put(key, dst.new_array()?)?;
    // Read it back: cloning would give a copy, not the one in `dict`.
    get(dict, key).ok_or(Error::UnexpectedNullPtr)
}

/// The same for a dictionary.
fn dict_in(dst: &PdfDocument, dict: &mut PdfObject, key: &str) -> Result<PdfObject, Error> {
    if let Some(inner) = get(dict, key).filter(|d| d.is_dict().unwrap_or(false)) {
        return Ok(inner);
    }
    dict.dict_put(key, dst.new_dict()?)?;
    // Read it back: cloning would give a copy, not the one in `dict`.
    get(dict, key).ok_or(Error::UnexpectedNullPtr)
}

/// Add the source's layers to the copy's, each one on or off as it was. They
/// stay separate layers, so two files' settings never meet.
fn add_layers(dst: &PdfDocument, map: &mut PdfGraftMap, src: &PdfDocument) -> Result<(), Error> {
    let Some(props) = get(&src.catalog()?, "OCProperties") else {
        return Ok(());
    };
    let layers = get(&props, "OCGs").map(|a| items(&a)).unwrap_or_default();
    if layers.is_empty() {
        return Ok(());
    }
    let config = get(&props, "D");
    let listed = |key: &str| -> HashSet<i32> {
        config
            .as_ref()
            .and_then(|d| get(d, key))
            .map(|a| items(&a).iter().filter_map(num).collect())
            .unwrap_or_default()
    };
    let (on, off) = (listed("ON"), listed("OFF"));
    let off_by_default = config
        .as_ref()
        .is_some_and(|d| name_is(d, "BaseState", "OFF"));

    let mut catalog = dst.catalog()?;
    let mut out = dict_in(dst, &mut catalog, "OCProperties")?;
    let mut out_layers = array_in(dst, &mut out, "OCGs")?;
    let mut out_config = dict_in(dst, &mut out, "D")?;
    let out_off_by_default = name_is(&out_config, "BaseState", "OFF");
    for layer in layers {
        let Some(n) = num(&layer) else {
            continue;
        };
        let hidden = if off_by_default {
            !on.contains(&n)
        } else {
            off.contains(&n)
        };
        let copy = map.graft_object(&layer)?;
        out_layers.array_push(copy.clone())?;
        if hidden {
            array_in(dst, &mut out_config, "OFF")?.array_push(copy)?;
        } else if out_off_by_default {
            array_in(dst, &mut out_config, "ON")?.array_push(copy)?;
        }
    }
    let Some(config) = config else {
        return Ok(());
    };
    // How the layers are listed, and which are locked, exclusive or automatic.
    for key in ["Order", "Locked", "RBGroups", "AS"] {
        let Some(from) = get(&config, key).filter(|a| a.is_array().unwrap_or(false)) else {
            continue;
        };
        let mut to = array_in(dst, &mut out_config, key)?;
        for item in items(&from) {
            to.array_push(map.graft_object(&item)?)?;
        }
    }
    Ok(())
}
