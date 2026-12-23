// SPDX-License-Identifier: AGPL-3.0-or-later

//! The status bar: a slim strip pinned to the bottom of the reader. Facts
//! about the file on the left (format, size, pages or lines, words and
//! reading time for Markdown, paper or text size), where you are on the
//! right (position, zoom). Each item is a switch in Settings › Reading ›
//! Status bar; Ctrl+I shows or hides the bar. The left side's tooltip is the
//! file's full path.

use super::*;
use crate::settings::StatusItems;
use kitab_core::Format;

/// The bar's height; the dock and the page navigator float above it.
pub const BAR_H: f32 = 26.0;
/// Reading speed for "N min read".
const WORDS_PER_MINUTE: usize = 230;

/// "58.9 KB", "1.2 MB", "312 B".
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64 / 1024.0;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[unit])
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

/// A file's path for the status bar, the home folder shown as ~.
pub(super) fn short_path(path: &std::path::Path) -> String {
    let full = path.to_string_lossy().to_string();
    let full = full.strip_prefix(r"\\?\").unwrap_or(&full).to_string();
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    if !home.is_empty() && full.to_lowercase().starts_with(&home.to_lowercase()) {
        let rest = &full[home.len()..];
        if rest.is_empty() || rest.starts_with(['\\', '/']) {
            return format!("~{rest}");
        }
    }
    full
}

/// The paper a page size is, either way round, within 2 pt.
pub(super) fn paper_name(w: f32, h: f32) -> Option<&'static str> {
    const PAPERS: [(&str, f32, f32); 7] = [
        ("A3", 842.0, 1191.0),
        ("A4", 595.0, 842.0),
        ("A5", 420.0, 595.0),
        ("Letter", 612.0, 792.0),
        ("Legal", 612.0, 1008.0),
        ("Tabloid", 792.0, 1224.0),
        ("B5", 499.0, 709.0),
    ];
    let (a, b) = (w.min(h), w.max(h));
    PAPERS
        .iter()
        .find(|(_, pw, ph)| (a - pw).abs() <= 2.0 && (b - ph).abs() <= 2.0)
        .map(|(n, ..)| *n)
}

fn format_label(f: Format) -> &'static str {
    use crate::i18n::tr;
    match f {
        Format::Pdf => "PDF",
        Format::Xps => "XPS",
        Format::Epub => "EPUB",
        Format::Mobi => "MOBI",
        Format::Fb2 => "FB2",
        Format::Cbz | Format::Cbr | Format::Cb7 => tr("Comic"),
        Format::Djvu => "DjVu",
        Format::Image => tr("Image"),
        Format::Txt => tr("Text"),
        Format::Markdown => "Markdown",
        Format::AsciiDoc => "AsciiDoc",
        Format::Code => tr("Text"),
    }
}

/// "1 234 567": a number in groups of three, as file managers show sizes.
fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Every entry in the contents, nested ones too.
fn count_outline(items: &[kitab_core::OutlineItem]) -> usize {
    items.iter().map(|i| 1 + count_outline(&i.children)).sum()
}

impl Reader {
    /// Read the file's size off the UI thread (once, after opening).
    pub(super) fn load_file_size(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        cx.spawn(async move |this, cx| {
            let size = cx
                .background_spawn(async move { std::fs::metadata(&path).ok().map(|m| m.len()) })
                .await;
            let _ = this.update(cx, |r, cx| {
                r.file_size = size;
                cx.notify();
            });
        })
        .detach();
    }

    /// Document info's rows, as (label, value), from what's known now. The
    /// file's own details and its dates come from [`Self::details_job`].
    pub fn info_rows(&self) -> Vec<(String, String)> {
        let Some(info) = self.info.as_ref() else {
            return Vec::new();
        };
        let mut rows: Vec<(String, String)> = Vec::new();
        let mut row = |label: &str, value: String| rows.push((label.to_string(), value));
        row(
            "Title",
            self.doc_title().unwrap_or_else(|| self.title().to_string()),
        );
        if let Some(author) = self.author() {
            row("Author", author);
        }
        let lang = self
            .md
            .as_ref()
            .and_then(|m| m.edit.as_ref())
            .and_then(|e| e.lang);
        row(
            "Format",
            match lang {
                Some(lang) => crate::i18n::tr_any(
                    super::kinds::file_kind(&self.path).map_or(lang.label(), |k| k.label),
                )
                .to_string(),
                None => format_label(info.format).to_string(),
            },
        );
        if let Some(md) = self.md.as_ref() {
            row("Lines", md.source.lines().count().to_string());
            row("Words", md.source.split_whitespace().count().to_string());
        } else {
            row("Pages", info.page_count.to_string());
            if let Some(pt) = self.book_text() {
                row("Text size", format!("{pt:.0} pt"));
            } else if let Some(first) = info.page_sizes.first() {
                let paper = |w: f32, h: f32| {
                    let inches = format!("{:.1} × {:.1} in", w / 72.0, h / 72.0);
                    let mm = format!("{:.0} × {:.0} mm", w / 72.0 * 25.4, h / 72.0 * 25.4);
                    match paper_name(w, h) {
                        Some(name) => format!("{name}, {mm} ({inches})"),
                        None => format!("{mm} ({inches})"),
                    }
                };
                let mixed = info
                    .page_sizes
                    .iter()
                    .any(|s| (s.w - first.w).abs() > 2.0 || (s.h - first.h).abs() > 2.0);
                row(
                    "Page size",
                    if mixed {
                        let here = info
                            .page_sizes
                            .get(self.current_page())
                            .copied()
                            .unwrap_or(*first);
                        crate::i18n::trf(
                            "{paper} on this page; sizes vary",
                            &[("paper", &paper(here.w, here.h))],
                        )
                    } else {
                        paper(first.w, first.h)
                    },
                );
            }
            if !info.outline.is_empty() {
                let n = count_outline(&info.outline);
                row(
                    "Contents",
                    if n == 1 {
                        crate::i18n::tr("1 entry").to_string()
                    } else {
                        crate::i18n::trf("{n} entries", &[("n", &n.to_string())])
                    },
                );
            }
            if info.right_to_left {
                row(
                    "Direction",
                    crate::i18n::tr("Pages run right to left").into(),
                );
            }
        }
        if let Some(bytes) = self.file_size {
            row(
                "File size",
                if bytes < 1024 {
                    human_size(bytes)
                } else {
                    crate::i18n::trf(
                        "{size} ({bytes} bytes)",
                        &[
                            ("size", &human_size(bytes)),
                            ("bytes", &group_digits(bytes)),
                        ],
                    )
                },
            );
        }
        // Only a PDF can be locked; a book or a Markdown file says nothing.
        match &info.encryption {
            Some(e) => row(
                "Security",
                crate::i18n::trf("Encrypted ({enc})", &[("enc", e.as_str())]),
            ),
            None if self.md.is_none() && info.format == Format::Pdf => {
                row("Security", crate::i18n::tr("Not encrypted").into())
            }
            None => {}
        }
        let p = &info.permissions;
        let barred: Vec<&str> = [
            (!p.print, crate::i18n::tr("printing")),
            (!p.copy, crate::i18n::tr("copying text")),
            (!p.annotate, crate::i18n::tr("markup")),
            (!p.modify, crate::i18n::tr("changes")),
        ]
        .into_iter()
        .filter_map(|(no, what)| no.then_some(what))
        .collect();
        if !barred.is_empty() {
            row("Not allowed", barred.join(crate::i18n::tr(", ")));
        }
        if info.repaired {
            row(
                "Repaired",
                crate::i18n::tr("The file was damaged; Kitab repaired it to open it").into(),
            );
        }
        row(
            "Location",
            self.path
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_string(),
        );
        rows
    }

    /// Work for a background thread: the file's own details (subject,
    /// keywords, the apps that made it, its dates; PDFs) and when the file
    /// was last changed on disk, as Document info rows.
    pub fn details_job(&self) -> impl FnOnce() -> Vec<(String, String)> + Send + 'static {
        let (engine, doc, path) = (self.engine.clone(), self.doc, self.path.clone());
        move || {
            let mut rows = doc.map(|d| engine.details(d)).unwrap_or_default();
            if let Ok(modified) = std::fs::metadata(&path).and_then(|m| m.modified()) {
                let when = kitab_os::local_time(modified);
                if !when.is_empty() {
                    rows.push(("Saved on disk".to_string(), when));
                }
            }
            rows
        }
    }

    /// The left side: facts about the file.
    pub(super) fn status_left(&self, items: StatusItems) -> Vec<String> {
        let Some(info) = self.info.as_ref() else {
            return Vec::new();
        };
        let mut parts = Vec::new();
        // A data or text file in the editor: its language, then its size and
        // lines as they are now (no words or reading time for JSON or a log).
        let code = self
            .md
            .as_ref()
            .and_then(|m| m.edit.as_ref())
            .and_then(|e| e.lang.map(|l| (l, e.buf.line_count())));
        if items.format {
            parts.push(match code {
                Some((lang, _)) => crate::i18n::tr_any(
                    super::kinds::file_kind(&self.path).map_or(lang.label(), |k| k.label),
                )
                .to_string(),
                // MDX reads as Markdown but is named as itself.
                None if self
                    .path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("mdx")) =>
                {
                    "MDX".to_string()
                }
                None => format_label(info.format).to_string(),
            });
        }
        if items.size
            && let Some(bytes) = self.file_size
        {
            parts.push(human_size(bytes));
        }
        let lines_text = |n: usize| {
            if n == 1 {
                crate::i18n::tr("1 line").to_string()
            } else {
                crate::i18n::trf("{n} lines", &[("n", &n.to_string())])
            }
        };
        let words_text = |n: usize| {
            if n == 1 {
                crate::i18n::tr("1 word").to_string()
            } else {
                crate::i18n::trf("{n} words", &[("n", &n.to_string())])
            }
        };
        if let Some((lang, lines)) = code {
            if items.pages {
                parts.push(lines_text(lines));
            }
            if lang == kitab_md::code::Lang::Plain
                && let Some(md) = self.md.as_ref()
                && items.words
            {
                parts.push(words_text(md.source.split_whitespace().count()));
            }
        } else if let Some(md) = self.md.as_ref() {
            let words = md.source.split_whitespace().count();
            if items.pages {
                parts.push(lines_text(md.source.lines().count()));
            }
            if items.words {
                parts.push(words_text(words));
            }
            if items.reading_time && words > 0 {
                let mins = words.div_ceil(WORDS_PER_MINUTE);
                parts.push(crate::i18n::trf(
                    "{n} min read",
                    &[("n", &mins.to_string())],
                ));
            }
        } else {
            if items.pages {
                let n = info.page_count as usize;
                parts.push(if n == 1 {
                    crate::i18n::tr("1 page").to_string()
                } else {
                    crate::i18n::trf("{n} pages", &[("n", &n.to_string())])
                });
            }
            if items.paper {
                if let Some(pt) = self.book_text() {
                    parts.push(crate::i18n::trf(
                        "{pt} pt text",
                        &[("pt", &format!("{pt:.0}"))],
                    ));
                } else if let Some(size) = info.page_sizes.get(self.current_page()) {
                    let paper = paper_name(size.w, size.h)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("{:.0} × {:.0} pt", size.w, size.h));
                    parts.push(paper);
                }
            }
        }
        if info.encryption.is_some() {
            parts.push(crate::i18n::tr("Encrypted").into());
        }
        // Last, so a long path is what gets cut short, not the facts.
        if items.path {
            parts.push(short_path(&self.path));
        }
        parts
    }

    /// The right side: where you are.
    pub(crate) fn status_right(&self, items: StatusItems, st: &Style) -> Vec<String> {
        let mut parts = Vec::new();
        let count = self.page_count().max(1);
        // A data or text file: where the caret is, not a percentage.
        let caret = self
            .md
            .as_ref()
            .and_then(|m| m.edit.as_ref())
            .filter(|e| e.lang.is_some())
            .map(|e| {
                let line = e.buf.line_of(e.buf.head);
                let start = e.buf.line_range(line).start;
                let col = e.buf.text()[start..e.buf.head].chars().count();
                (line + 1, col + 1)
            });
        if items.position {
            if let Some((line, col)) = caret {
                parts.push(crate::i18n::trf(
                    "Ln {line}, Col {col}",
                    &[("line", &line.to_string()), ("col", &col.to_string())],
                ));
            } else if self.md.is_none() {
                let at = self.current_page();
                let label = self.page_label(at, st);
                if label == (at + 1).to_string() {
                    parts.push(crate::i18n::trf(
                        "Page {label} of {count}",
                        &[("label", &label), ("count", &count.to_string())],
                    ));
                } else {
                    // The label, and where it is: "Page iv (4 of 312)".
                    parts.push(crate::i18n::trf(
                        "Page {label} ({at} of {count})",
                        &[
                            ("label", &label),
                            ("at", &(at + 1).to_string()),
                            ("count", &count.to_string()),
                        ],
                    ));
                }
            }
            // How far through, worded so it can't be taken for the zoom.
            if caret.is_none() {
                let percent = (self.read_fraction() * 100.0).round() as u32;
                parts.push(crate::i18n::trf(
                    "{percent} % read",
                    &[("percent", &percent.to_string())],
                ));
            }
        }
        // A book's zoom is its text size, shown on the left.
        if items.zoom && self.md.is_none() && self.book_text().is_none() {
            parts.push(format!("{} %", self.zoom_percent()));
        }
        parts
    }

    /// Whether the bar shows: on in Settings, an open document, not in
    /// minimal mode.
    pub(super) fn status_bar_shown(&self, st: &Style) -> bool {
        st.file_info && self.status == Status::Open && !st.minimal
    }

    /// The bar, pinned to the bottom of the reader.
    pub(super) fn status_bar(&self, st: &Style, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.status_bar_shown(st) {
            return None;
        }
        let badge = self.signature_badge(st, cx);
        let left = self.status_left(st.status_items).join("  ·  ");
        let right = self.status_right(st.status_items, st).join("  ·  ");
        let path: SharedString = self.path.to_string_lossy().to_string().into();
        Some(
            div()
                .id("status-bar")
                .flex_none()
                .h(px(BAR_H))
                .w_full()
                .flex()
                .items_center()
                .gap(px(16.0))
                .px(px(12.0))
                .bg(st.c(|c| c.bg))
                .border_t_1()
                .border_color(st.c(|c| c.line))
                .text_size(px(11.5))
                .text_color(st.c(|c| c.muted))
                .whitespace_nowrap()
                .children(badge)
                .child(
                    div()
                        .id("status-left")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .tip(path)
                        .child(left),
                )
                .child(div().flex_none().child(right))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_under_home_starts_with_a_tilde() {
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_default();
        if home.is_empty() {
            return;
        }
        let p = std::path::Path::new(&home).join("Books").join("a.pdf");
        let s = short_path(&p);
        assert!(s.starts_with('~') && s.ends_with("a.pdf"), "{s}");
        // A folder that only starts like home is shown in full.
        let other = format!("{home}x");
        assert!(!short_path(std::path::Path::new(&other)).starts_with('~'));
    }

    #[test]
    fn sizes_read_like_a_file_manager() {
        assert_eq!(human_size(312), "312 B");
        assert_eq!(human_size(60_307), "58.9 KB");
        assert_eq!(human_size(22_718_976), "21.7 MB");
        assert_eq!(human_size(300 * 1024 * 1024), "300 MB");
    }

    #[test]
    fn paper_sizes_either_way_round() {
        assert_eq!(paper_name(595.0, 842.0), Some("A4"));
        assert_eq!(paper_name(842.0, 595.3), Some("A4"));
        assert_eq!(paper_name(612.0, 792.0), Some("Letter"));
        assert_eq!(paper_name(400.0, 600.0), None);
    }
}
