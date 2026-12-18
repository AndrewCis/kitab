// SPDX-License-Identifier: AGPL-3.0-or-later

//! GitHub #9: going on past the last page offers the next file in the same
//! folder (name order, numbers counted: "Vol 2" before "Vol 10"), and going
//! on once more opens it in the same tab. Settings › Reading turns it off.
//! A comic in a series goes straight on to its next chapter (`series.rs`).

use super::Workspace;
use super::series::{SeriesNext, is_comic, series_next};
use crate::reader::Reader;
use crate::style::Style;
use gpui::{AppContext, Context, Entity, EntityId, Window};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The offer stands this long.
const OFFER_FOR: Duration = Duration::from_secs(8);
/// A held key repeats; only a press after a pause this long takes the offer.
const PAUSE: Duration = Duration::from_millis(250);
/// The wheel still turning from the push that opened a chapter doesn't
/// push on through the next one for this long.
const SETTLE: Duration = Duration::from_secs(1);

pub(super) struct Offer {
    reader: EntityId,
    /// `None`: the folder had no next book (said once, not again).
    next: Option<PathBuf>,
    first: Instant,
    last: Instant,
    /// The toast that made the offer, closed when the book opens.
    toast: u64,
}

/// The next chapter looked for at the end of a comic (GitHub #60).
pub(super) struct Hunt {
    reader: EntityId,
    state: HuntState,
}

impl Hunt {
    /// A chapter just opened: `reader`'s own hunt is still to come.
    fn opened(reader: EntityId) -> Self {
        Self {
            reader,
            state: HuntState::Opened(Instant::now()),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum HuntState {
    /// The folder is being read.
    Looking,
    /// "That was the last chapter." was said then; not again for a while.
    Said(Instant),
    /// Not a series: the next-book offer applies to this comic.
    NotSeries,
    /// Opened as the next chapter then (`SETTLE`).
    Opened(Instant),
}

impl Workspace {
    /// Going on past the last page; `pushed`: by pushing on with the wheel,
    /// which goes on only to a next chapter.
    pub(super) fn past_end(
        &mut self,
        reader: Entity<Reader>,
        pushed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let st = Style::get(cx);
        let id = reader.entity_id();
        let path = reader.read(cx).path.clone();
        if st.next_chapter && is_comic(&path) {
            match self.chapter_hunt.as_ref().filter(|h| h.reader == id) {
                Some(Hunt {
                    state: HuntState::NotSeries,
                    ..
                }) => {}
                Some(Hunt {
                    state: HuntState::Looking,
                    ..
                }) => return,
                Some(Hunt {
                    state: HuntState::Said(at),
                    ..
                }) if at.elapsed() < OFFER_FOR => return,
                Some(Hunt {
                    state: HuntState::Opened(at),
                    ..
                }) if pushed && at.elapsed() < SETTLE => return,
                _ => {
                    self.hunt_next_chapter(reader, path, pushed, window, cx);
                    return;
                }
            }
        }
        if pushed || !st.next_book {
            return;
        }
        self.offer_next_book(reader, window, cx);
    }

    /// A comic: its next chapter opens in its place, or the next-book
    /// offer comes when it isn't one of a series.
    fn hunt_next_chapter(
        &mut self,
        reader: Entity<Reader>,
        path: PathBuf,
        pushed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = reader.entity_id();
        self.chapter_hunt = Some(Hunt {
            reader: id,
            state: HuntState::Looking,
        });
        cx.spawn_in(window, async move |this, cx| {
            let next = cx.background_spawn(async move { series_next(&path) }).await;
            let _ = this.update_in(cx, |ws, window, cx| {
                // Closed or moved on meanwhile: nothing to do.
                if !ws.chapter_hunt.as_ref().is_some_and(|h| h.reader == id)
                    || !ws.tabs.contains(&reader)
                {
                    return;
                }
                match next {
                    SeriesNext::Next(next) => {
                        ws.chapter_hunt = None;
                        let text =
                            crate::i18n::trf("Next chapter: {name}", &[("name", &stem_of(&next))]);
                        ws.open_in_place(&reader, next.clone(), window, cx);
                        if let Some(new) = ws.tabs.iter().find(|t| t.read(cx).path == next) {
                            ws.chapter_hunt = Some(Hunt::opened(new.entity_id()));
                        }
                        ws.toast(text, false, None, cx);
                    }
                    SeriesNext::Last => {
                        ws.chapter_hunt = Some(Hunt {
                            reader: id,
                            state: HuntState::Said(Instant::now()),
                        });
                        ws.toast(
                            crate::i18n::tr("That was the last chapter."),
                            false,
                            None,
                            cx,
                        );
                    }
                    SeriesNext::NotSeries => {
                        ws.chapter_hunt = Some(Hunt {
                            reader: id,
                            state: HuntState::NotSeries,
                        });
                        if !pushed && Style::get(cx).next_book {
                            ws.offer_next_book(reader, window, cx);
                        }
                    }
                }
            });
        })
        .detach();
    }

    /// `next` opens in `reader`'s tab, which closes; a presentation goes on
    /// into it, still full screen.
    pub(super) fn open_in_place(
        &mut self,
        reader: &Entity<Reader>,
        next: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let presenting = reader.read(cx).presenting();
        let ix = self.tabs.iter().position(|t| t == reader);
        self.insert_tab(next.clone(), ix.map(|i| i + 1), true, window, cx);
        if presenting && let Some(new) = self.tabs.iter().find(|t| t.read(cx).path == next) {
            new.update(cx, |r, cx| r.present_when_open(cx));
            self.present_carried = true;
        }
        if let Some(ix) = ix {
            self.close_tab(ix, window, cx);
        }
    }

    /// The next file in the folder: offered on the first press, opened on
    /// the next (#9).
    fn offer_next_book(
        &mut self,
        reader: Entity<Reader>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = reader.entity_id();
        let now = Instant::now();
        if let Some(offer) = self.next_book.as_mut()
            && offer.reader == id
            && now.duration_since(offer.first) < OFFER_FOR
        {
            let paused = now.duration_since(offer.last) >= PAUSE;
            offer.last = now;
            if paused && let Some(next) = offer.next.clone() {
                let toast = offer.toast;
                self.next_book = None;
                self.dismiss_toast(toast, cx);
                self.open_in_place(&reader, next, window, cx);
            }
            return;
        }
        // Asked for now; a second press while the folder is read finds the
        // offer when it comes.
        self.next_book = Some(Offer {
            reader: id,
            next: None,
            first: now,
            last: now,
            toast: 0,
        });
        let current = reader.read(cx).path.clone();
        cx.spawn(async move |this, cx| {
            let next = cx
                .background_spawn(async move { next_in_folder(&current) })
                .await;
            let _ = this.update(cx, |ws, cx| {
                let Some(offer) = ws.next_book.as_mut().filter(|o| o.reader == id) else {
                    return;
                };
                offer.next = next.clone();
                // The offer runs from when it shows.
                offer.first = Instant::now();
                let text = match &next {
                    Some(p) => crate::i18n::trf(
                        "End of the book. Go on again to open {name}.",
                        &[("name", &file_name(p))],
                    ),
                    None => crate::i18n::tr("That was the last book in this folder.").to_string(),
                };
                ws.toast(text, false, None, cx);
                let serial = ws.tools.toast_serial;
                if let Some(offer) = ws.next_book.as_mut() {
                    offer.toast = serial;
                }
            });
        })
        .detach();
    }
}

fn stem_of(p: &Path) -> String {
    p.file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Whether Kitab would open this file as a book from a folder: a format it
/// reads; plain archives only next to another plain archive.
fn readable(path: &Path, archives: bool) -> bool {
    let Some(ext) = path.extension().map(|e| e.to_string_lossy()) else {
        return false;
    };
    if kitab_core::Format::is_plain_archive(&ext) && !archives {
        return false;
    }
    kitab_core::Format::from_extension(&ext).is_some_and(kitab_core::Format::is_book)
}

/// The file after `current` in its folder, in name order.
pub(crate) fn next_in_folder(current: &Path) -> Option<PathBuf> {
    let dir = current.parent()?;
    let archives = current
        .extension()
        .is_some_and(|e| kitab_core::Format::is_plain_archive(&e.to_string_lossy()));
    let name = current.file_name()?.to_string_lossy().into_owned();
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| !file_name(p).starts_with('.') && readable(p, archives))
        .filter(|p| natural_cmp(&file_name(p), &name) == Ordering::Greater)
        .min_by(|a, b| natural_cmp(&file_name(a), &file_name(b)))
}

/// File names in the order people expect: case aside, and runs of digits
/// by their value ("2" before "10").
pub(crate) fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (x, y) = (take(&mut a), take(&mut b));
                let (tx, ty) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                let o = tx.len().cmp(&ty.len()).then_with(|| tx.cmp(ty));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                let o = x.to_lowercase().cmp(y.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                a.next();
                b.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_sort_by_their_numbers() {
        assert_eq!(natural_cmp("Vol 2.cbz", "Vol 10.cbz"), Ordering::Less);
        assert_eq!(natural_cmp("vol 10", "Vol 9"), Ordering::Greater);
        assert_eq!(natural_cmp("a", "B"), Ordering::Less);
        assert_eq!(natural_cmp("ch01", "ch1"), Ordering::Equal);
    }

    #[test]
    fn the_next_book_is_the_next_readable_file() {
        let dir = std::env::temp_dir().join(format!("kitab-next-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "Vol 1.cbz",
            "Vol 2.cbz",
            "Vol 10.cbz",
            "Vol 3.jpg",
            "Vol 4.zip",
            ".Vol 5.pdf",
            "notes.docx",
        ] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let next = |f: &str| next_in_folder(&dir.join(f)).map(|p| file_name(&p));
        assert_eq!(next("Vol 1.cbz").as_deref(), Some("Vol 2.cbz"));
        // Pictures, plain archives, hidden and unread files are skipped.
        assert_eq!(next("Vol 2.cbz").as_deref(), Some("Vol 10.cbz"));
        assert_eq!(next("Vol 10.cbz"), None);
        // From a plain archive, archives count.
        std::fs::write(dir.join("Vol 0.zip"), b"x").unwrap();
        assert_eq!(next("Vol 0.zip").as_deref(), Some("Vol 1.cbz"));
        assert_eq!(next("Vol 3.zip").as_deref(), Some("Vol 4.zip"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
