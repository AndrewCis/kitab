// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the page's right-click menu shows (Settings › Appearance ›
//! Right-click menu). Every item is on until it's turned off; settings.json
//! keeps the ids turned off (`page_menu_hidden`), so an item added in a later
//! release shows until someone hides it.

use crate::menu::MenuItem;

/// The file types an item shows for, as bits.
pub const PDF: u8 = 1;
pub const BOOK: u8 = 2;
pub const COMIC: u8 = 4;
pub const MD: u8 = 8;
/// Text and data files (JSON, CSV, logs, config, subtitles), in the editor.
pub const TEXT: u8 = 16;
pub const ALL: u8 = PDF | BOOK | COMIC | MD | TEXT;

/// The file-type buttons over the list: (label, bit).
pub const KINDS: [(&str, u8); 5] = [
    ("PDF", PDF),
    ("Books", BOOK),
    ("Comics", COMIC),
    ("Markdown", MD),
    ("Text files", TEXT),
];

/// One switch: its id (what the menu's rows carry), its group, its title and
/// the file types it shows for.
pub struct Entry {
    pub id: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    pub kinds: u8,
}

const fn e(id: &'static str, group: &'static str, title: &'static str, kinds: u8) -> Entry {
    Entry {
        id,
        group,
        title,
        kinds,
    }
}

/// Every item, in the menu's order.
pub const ENTRIES: &[Entry] = &[
    e(
        "tools",
        "View",
        "Toolbar row: back, zoom, rotate",
        PDF | BOOK | COMIC | MD,
    ),
    e(
        "zoom",
        "View",
        "Fit width, Fit page, Actual size, Custom zoom",
        PDF | BOOK | COMIC,
    ),
    e(
        "spread",
        "View",
        "Single page, Two pages, Book view",
        PDF | BOOK | COMIC,
    ),
    e("go-to-page", "View", "Go to page", PDF | BOOK | COMIC),
    e("next-chapter", "View", "Next chapter", COMIC),
    e("chapters", "View", "Chapters", COMIC),
    e("edit", "View", "Edit, Done editing", MD),
    e("bookmark", "Page", "Bookmark this page", PDF | COMIC | MD),
    e("note-here", "Page", "Add a note here", PDF | COMIC),
    e(
        "read-aloud",
        "Page",
        "Read aloud from here",
        PDF | BOOK | COMIC | MD,
    ),
    e("copy", "Selection", "Copy", PDF | BOOK | MD),
    e(
        "copy-cited",
        "Selection",
        "Copy with title and page",
        PDF | BOOK | MD,
    ),
    e("copy-markdown", "Selection", "Copy as Markdown", PDF | BOOK),
    e("find", "Selection", "Find the selection", PDF | BOOK | MD),
    e(
        "read-selection",
        "Selection",
        "Read the selection aloud",
        PDF | BOOK | MD,
    ),
    e(
        "markup",
        "Selection",
        "Highlight, Underline, Strike through",
        PDF,
    ),
    e(
        "note-selection",
        "Selection",
        "Add a note to the selection",
        PDF,
    ),
    e(
        "picture-view",
        "Pictures and links",
        "View picture",
        PDF | BOOK,
    ),
    e(
        "picture-copy",
        "Pictures and links",
        "Copy picture",
        PDF | BOOK,
    ),
    e(
        "picture-save",
        "Pictures and links",
        "Save picture as",
        PDF | BOOK,
    ),
    e(
        "diagram",
        "Pictures and links",
        "Diagrams: open larger, expand, copy, save",
        MD,
    ),
    e(
        "image",
        "Pictures and links",
        "Images: copy, save, open, copy path",
        MD,
    ),
    e(
        "link",
        "Pictures and links",
        "Links: open, copy",
        PDF | BOOK | MD,
    ),
    e(
        "page-text",
        "Export and tools",
        "Copy text of page",
        PDF | BOOK | COMIC,
    ),
    e(
        "page-image",
        "Export and tools",
        "Copy page as image",
        PDF | BOOK | COMIC,
    ),
    e(
        "save-page",
        "Export and tools",
        "Save page as",
        PDF | BOOK | COMIC,
    ),
    e(
        "save-page-image",
        "Export and tools",
        "Save page as image",
        PDF | BOOK | COMIC,
    ),
    e("page-tools", "Export and tools", "Page tools", PDF),
    e(
        "extract",
        "Export and tools",
        "Save pages as a new PDF",
        PDF,
    ),
    e(
        "export-md",
        "Export and tools",
        "Export as Markdown",
        PDF | BOOK | COMIC,
    ),
    e("export-images", "Export and tools", "Export as images", PDF),
    e("merge", "Export and tools", "Merge with other PDFs", PDF),
    e(
        "pictures-pdf",
        "Export and tools",
        "Make a PDF from pictures",
        PDF | BOOK | COMIC,
    ),
    e("sign", "Export and tools", "Sign", PDF),
    e("password", "Export and tools", "Password", PDF),
    e("print-md", "Export and tools", "Print, Save as PDF", MD),
    e(
        "side",
        "Export and tools",
        "Open to the side",
        PDF | BOOK | COMIC,
    ),
    e("ed-find", "Text files", "Find", TEXT | MD),
    e("go-to-line", "Text files", "Go to line", TEXT | MD),
    e("json-format", "Text files", "JSON: Format, Minify", TEXT),
    e("json-path", "Text files", "JSON: Copy path to here", TEXT),
    e("json-error", "Text files", "JSON: Go to the error", TEXT),
    e(
        "csv-table",
        "Text files",
        "CSV and TSV: Copy as Markdown table",
        TEXT,
    ),
    e("log-follow", "Text files", "Logs: Follow the end", TEXT),
    e(
        "log-next",
        "Text files",
        "Logs: Next error, Next warning",
        TEXT,
    ),
    e(
        "comment",
        "Text files",
        "Config and .env: Comment or uncomment lines",
        TEXT,
    ),
    e("env-keys", "Text files", ".env: Copy keys only", TEXT),
    e(
        "subtitle-text",
        "Text files",
        "Subtitles: Copy text without timings",
        TEXT,
    ),
    e("reload", "Text files", "Reload from disk", TEXT),
    e("open-default", "Text files", "Open with default app", TEXT),
    e("doc-info", "File", "Document info", ALL),
    e("copy-path", "File", "Copy file path", ALL),
    e("reveal", "File", "Show in folder", ALL),
    e("customize", "File", "Customize this menu", ALL),
];

/// Whether `id` is one of the items (settings.json keeps only these).
pub fn known(id: &str) -> bool {
    ENTRIES.iter().any(|e| e.id == id)
}

/// Whether `id` shows, given the ids turned off.
pub fn shows(hidden: &[String], id: &str) -> bool {
    !hidden.iter().any(|h| h == id)
}

/// Gives `id` to the rows that have no switch of their own.
pub fn tag(items: Vec<MenuItem>, id: &'static str) -> Vec<MenuItem> {
    items
        .into_iter()
        .map(|i| match i {
            MenuItem::Row { pref: None, .. } => i.pref(id),
            other => other,
        })
        .collect()
}

/// Drops the rows turned off, then the separators and headings left with
/// nothing between them: none first or last, never two in a row.
pub fn prune(items: Vec<MenuItem>, hidden: &[String]) -> Vec<MenuItem> {
    let kept: Vec<MenuItem> = items
        .into_iter()
        .filter(|i| match i {
            MenuItem::Row { pref: Some(id), .. } => shows(hidden, id),
            _ => true,
        })
        .collect();
    tidy(kept)
}

/// Separators and headings only where they part something.
pub fn tidy(items: Vec<MenuItem>) -> Vec<MenuItem> {
    let is_rule = |i: &MenuItem| matches!(i, MenuItem::Separator | MenuItem::Heading(_));
    let mut out: Vec<MenuItem> = Vec::with_capacity(items.len());
    for item in items {
        match item {
            MenuItem::Separator => {
                // A heading with nothing under it goes with the separator.
                while matches!(out.last(), Some(MenuItem::Heading(_))) {
                    out.pop();
                }
                if !out.is_empty() && !matches!(out.last(), Some(MenuItem::Separator)) {
                    out.push(MenuItem::Separator);
                }
            }
            MenuItem::Heading(t) => {
                while matches!(out.last(), Some(MenuItem::Heading(_))) {
                    out.pop();
                }
                out.push(MenuItem::Heading(t));
            }
            other => out.push(other),
        }
    }
    while out.last().is_some_and(is_rule) {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &'static str) -> MenuItem {
        MenuItem::new(id, |_, _| {}).pref(id)
    }

    fn shape(items: &[MenuItem]) -> String {
        items
            .iter()
            .map(|i| match i {
                MenuItem::Row { label, .. } => label.to_string(),
                MenuItem::Separator => "|".into(),
                MenuItem::Heading(t) => format!("#{t}"),
                MenuItem::Custom(_) => "custom".into(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn ids_are_unique_and_every_one_the_menus_use_is_listed() {
        for (i, a) in ENTRIES.iter().enumerate() {
            assert!(
                ENTRIES[i + 1..].iter().all(|b| b.id != a.id),
                "{} twice",
                a.id
            );
            assert!(a.kinds != 0, "{} shows nowhere", a.id);
        }
        // Every `.pref("…")` in the menu code names an item here.
        for src in [include_str!("shell.rs"), include_str!("shell/tools_ui.rs")] {
            for part in src.split(".pref(\"").skip(1) {
                let id = &part[..part.find('"').expect("closing quote")];
                assert!(known(id), "the menu uses an unlisted id {id:?}");
            }
        }
    }

    #[test]
    fn hidden_rows_go_and_take_their_rules_with_them() {
        let items = vec![
            row("a"),
            MenuItem::Separator,
            row("b"),
            MenuItem::Separator,
            MenuItem::Heading("Look up".into()),
            row("c"),
            MenuItem::Separator,
            row("d"),
        ];
        let hidden = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(shape(&prune(items, &hidden(&[]))), "a | b | #Look up c | d");
        let items = vec![
            row("a"),
            MenuItem::Separator,
            row("b"),
            MenuItem::Separator,
            MenuItem::Heading("Look up".into()),
            row("c"),
            MenuItem::Separator,
            row("d"),
        ];
        assert_eq!(shape(&prune(items, &hidden(&["a", "c"]))), "b | d");
        let items = vec![row("a"), MenuItem::Separator, row("b")];
        assert_eq!(shape(&prune(items, &hidden(&["a", "b"]))), "");
        // Rows without an id always stay.
        let items = vec![
            MenuItem::new("plain", |_, _| {}),
            MenuItem::Separator,
            row("x"),
        ];
        assert_eq!(shape(&prune(items, &hidden(&["x"]))), "plain");
    }
}
