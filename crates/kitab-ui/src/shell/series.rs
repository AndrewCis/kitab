// SPDX-License-Identifier: AGPL-3.0-or-later

//! GitHub #60: a comic that's one chapter of a series goes straight on to the
//! next chapter past its last page, in the same tab, and from the last
//! chapter of one season folder into the first of the next. Chapters go in
//! the order of their numbers read from the file names ("Ch. 12.5",
//! "v02 c015"; "[v2]" and "(2019)" aside), chapters without a number after
//! the numbered ones. Anything else keeps the offer of the next book
//! (`next_book.rs`).
//!
//! Home's Series shelf groups those chapters: one card per series, opening
//! where you are in it ([`find_series`]).

use super::next_book::natural_cmp;
use crate::library::RecentItem;
use kitab_core::Format;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One series on Home's Series shelf.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Series {
    /// Its card: the chapter it opens (where you are in it) as the path,
    /// the folder's name as the title, "Chapter 4 of 12" in the author's
    /// place, and how far through the series as the progress.
    pub card: RecentItem,
    /// The series folder (the one the season folders are in, if any).
    pub root: PathBuf,
    /// Its first chapter: the cover, and "Start from chapter 1".
    pub first: PathBuf,
    /// All its chapters, in order: what picking its card stands for.
    pub chapters: Vec<PathBuf>,
}

/// A path as an identity: without case on Windows only, so that "Willow" and
/// "willow" stay two folders where the volume tells them apart (GitHub #204).
pub(super) fn path_key(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.into_owned()
    }
}

/// The series among the library's documents (`items`, each with its
/// progress), most recently read first, then by name. A series is a folder
/// of two or more numbered comics, or a run of season folders; its chapters
/// are read from the disk, so ones not opened yet count too.
pub(crate) fn find_series(items: &[RecentItem]) -> Vec<Series> {
    let key = path_key;
    let known: HashMap<String, &RecentItem> = items.iter().map(|i| (key(&i.path), i)).collect();
    // Each folder of numbered comics, rolled up into its series folder.
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut seen_dirs: HashMap<String, ()> = HashMap::new();
    for item in items {
        if item.missing {
            continue;
        }
        let Some(dir) = item.path.parent() else {
            continue;
        };
        if !may_be_chapter(&item.path) || seen_dirs.insert(key(dir), ()).is_some() {
            continue;
        }
        let Some(root) = series_root(&item.path) else {
            continue;
        };
        if !roots.iter().any(|r| key(r) == key(&root)) {
            roots.push(root);
        }
    }
    let mut out: Vec<Series> = roots
        .into_iter()
        .filter_map(|root| series_at(&root, &known, key))
        .collect();
    out.sort_by(|a, b| {
        b.card
            .last_opened_ms
            .cmp(&a.card.last_opened_ms)
            .then_with(|| natural_cmp(&a.card.title, &b.card.title))
    });
    out
}

/// A numbered comic: perhaps a chapter of a series.
fn may_be_chapter(path: &Path) -> bool {
    is_comic(path) && chapter_number(&stem(path)).is_some()
}

/// The folder of the series a numbered comic would be a chapter of: its
/// own folder, or the one above when that holds season folders.
fn series_root(path: &Path) -> Option<PathBuf> {
    let dir = path.parent()?;
    Some(match dir.parent() {
        Some(parent) if seasons(dir).len() >= 2 => parent.to_path_buf(),
        _ => dir.to_path_buf(),
    })
}

/// Home's Recent shelf with each series' chapters as one card (GitHub #86):
/// the series' card where its most recently read chapter was, the others
/// left out. `all` is every document with its progress, for where you are
/// in each series. Also the series, by the chapter each card opens.
pub(crate) fn group_recent(
    recent: Vec<RecentItem>,
    all: &[RecentItem],
) -> (Vec<RecentItem>, HashMap<PathBuf, Series>) {
    let key = path_key;
    let known: HashMap<String, &RecentItem> = all.iter().map(|i| (key(&i.path), i)).collect();
    let mut out = Vec::with_capacity(recent.len());
    let mut series = HashMap::new();
    // Each folder looked at, and the series it is in (`None`: not one).
    let mut roots: HashMap<String, Option<PathBuf>> = HashMap::new();
    let mut shown: HashMap<String, ()> = HashMap::new();
    for item in recent {
        let root = (!item.missing && is_comic(&item.path))
            .then(|| series_root(&item.path))
            .flatten();
        let Some(root) = root else {
            out.push(item);
            continue;
        };
        let at = roots.entry(key(&root)).or_insert_with(|| {
            series_at(&root, &known, key).map(|s| {
                let card = s.card.path.clone();
                series.insert(card.clone(), s);
                card
            })
        });
        // A chapter without a number keeps its own card, unless it is the
        // one the series' card opens: two cards for one file would be picked
        // together, and stand for the whole series (GitHub #197).
        let numbered = may_be_chapter(&item.path);
        match at.clone().filter(|card| numbered || *card == item.path) {
            Some(card) => {
                // Once: the series' other chapters are left out.
                if shown.insert(key(&root), ()).is_none() {
                    out.push(series.get(&card).map_or(item, |s| s.card.clone()));
                }
            }
            None => out.push(item),
        }
    }
    // A series only an unnumbered comic led to isn't on the shelf.
    series.retain(|_, s| shown.contains_key(&key(&s.root)));
    (out, series)
}

/// The chapters of the series in `root`, in order (its own, then its
/// season folders'), if it is one.
fn chapters_at(root: &Path) -> Option<Vec<PathBuf>> {
    let season_dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .find(|p| seasons(p).len() >= 2)
        .map(|p| seasons(&p))
        .unwrap_or_default();
    let mut chapters = chapters_in(root);
    for dir in &season_dirs {
        chapters.extend(chapters_in(dir));
    }
    let numbered = chapters
        .iter()
        .filter(|p| chapter_number(&stem(p)).is_some())
        .count();
    (numbered >= 2 || season_dirs.len() >= 2).then_some(chapters)
}

/// Every chapter of the series `current` is a chapter of, in order, for
/// the sidebar's Chapters pane (GitHub #86). `None` when it isn't one.
pub(crate) fn series_chapters(current: &Path) -> Option<Vec<PathBuf>> {
    // A chapter without a number is one too once it is listed (GitHub #185).
    if !is_comic(current) {
        return None;
    }
    let chapters = chapters_at(&series_root(current)?)?;
    let name = path_key(current);
    chapters
        .iter()
        .any(|p| path_key(p) == name)
        .then_some(chapters)
}

/// The series in `root` (its own chapters, or its season folders' in
/// order), if it is one.
fn series_at(
    root: &Path,
    known: &HashMap<String, &RecentItem>,
    key: impl Fn(&Path) -> String,
) -> Option<Series> {
    let chapters = chapters_at(root)?;
    let first = chapters.first()?.clone();
    let read = |p: &Path| known.get(&key(p)).copied();
    // The chapter read last; on to the next once it's finished.
    let last = chapters
        .iter()
        .enumerate()
        .filter_map(|(i, p)| read(p).map(|r| (i, r)))
        .filter(|(_, r)| r.last_opened_ms > 0)
        .max_by_key(|(_, r)| r.last_opened_ms);
    let total = chapters.len();
    let (at, done_in_it, finished) = match last {
        None => (0, 0.0, false),
        Some((i, r)) if r.finished || r.progress >= 0.995 => match chapters.get(i + 1) {
            Some(_) => (
                i + 1,
                read(&chapters[i + 1]).map_or(0.0, |n| n.progress),
                false,
            ),
            None => (i, 1.0, true),
        },
        Some((i, r)) => (i, r.progress, false),
    };
    let target = chapters[at].clone();
    let progress = if finished {
        1.0
    } else {
        ((at as f32 + done_in_it.min(0.995)) / total as f32).clamp(0.0, 1.0)
    };
    let line = if finished {
        crate::i18n::trf(
            "Finished · {total} chapters",
            &[("total", &total.to_string())],
        )
    } else {
        crate::i18n::trf(
            "Chapter {chapter} of {total}",
            &[
                ("chapter", &(at + 1).to_string()),
                ("total", &total.to_string()),
            ],
        )
    };
    let format = target
        .extension()
        .and_then(|e| Format::from_extension(&e.to_string_lossy()))
        .unwrap_or(Format::Cbz);
    Some(Series {
        card: RecentItem {
            path: target,
            title: file_name(root),
            author: Some(line),
            format,
            progress,
            last_opened_ms: last.map_or(0, |(_, r)| r.last_opened_ms),
            missing: false,
            favourite: false,
            // Marked finished where the card opens: out of Continue reading.
            finished: read(&chapters[at]).is_some_and(|r| r.finished),
        },
        root: root.to_path_buf(),
        first,
        chapters,
    })
}

/// What comes after a chapter.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SeriesNext {
    /// Not a comic in a series: the next-book offer applies.
    NotSeries,
    Next(PathBuf),
    /// The last chapter there is.
    Last,
}

/// A comic Kitab reads: CBZ, CBR, CB7, or a plain archive of pictures.
pub(crate) fn is_comic(path: &Path) -> bool {
    path.extension()
        .and_then(|e| Format::from_extension(&e.to_string_lossy()))
        .is_some_and(|f| matches!(f, Format::Cbz | Format::Cbr | Format::Cb7))
}

/// The chapter after `current`, read from its folder (and the next season
/// folder beside it).
pub(crate) fn series_next(current: &Path) -> SeriesNext {
    let Some(dir) = current.parent() else {
        return SeriesNext::NotSeries;
    };
    let chapters = chapters_in(dir);
    let same = |a: &Path, b: &Path| {
        path_key(Path::new(&file_name(a))) == path_key(Path::new(&file_name(b)))
    };
    let Some(at) = chapters.iter().position(|p| same(p, current)) else {
        return SeriesNext::NotSeries;
    };
    let numbered = chapters
        .iter()
        .filter(|p| chapter_number(&stem(p)).is_some())
        .count();
    let seasons = seasons(dir);
    // A series: a numbered chapter, with another beside it or in a season
    // folder with others beside it.
    if chapter_number(&stem(current)).is_none() || (numbered < 2 && seasons.len() < 2) {
        return SeriesNext::NotSeries;
    }
    if let Some(next) = chapters.get(at + 1) {
        return SeriesNext::Next(next.clone());
    }
    // On into the first chapter of the next season that has any.
    seasons
        .iter()
        .skip_while(|p| !same(p, dir))
        .skip(1)
        .find_map(|p| chapters_in(p).into_iter().next())
        .map_or(SeriesNext::Last, SeriesNext::Next)
}

/// The comics in `dir`, in chapter order.
fn chapters_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| !file_name(p).starts_with('.') && is_comic(p))
        .collect();
    sort_chapters(&mut files);
    files
}

/// Chapter order: by number (by volume first when every numbered chapter
/// has one, for chapters numbered afresh in each volume), then the ones
/// without a number in name order.
fn sort_chapters(files: &mut [PathBuf]) {
    let keys: Vec<(PathBuf, Option<Chapter>)> = files
        .iter()
        .map(|p| (p.clone(), chapter_number(&stem(p))))
        .collect();
    let by_volume = keys.iter().any(|(_, c)| c.is_some())
        && keys
            .iter()
            .filter_map(|(_, c)| c.as_ref())
            .all(|c| c.volume.is_some());
    let mut keys = keys;
    keys.sort_by(|(pa, a), (pb, b)| {
        let numbers = match (a, b) {
            (Some(a), Some(b)) => {
                let vol = |c: &Chapter| c.volume.unwrap_or(-1.0);
                if by_volume {
                    vol(a)
                        .total_cmp(&vol(b))
                        .then(a.number.total_cmp(&b.number))
                } else {
                    a.number
                        .total_cmp(&b.number)
                        .then(vol(a).total_cmp(&vol(b)))
                }
            }
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        numbers.then_with(|| natural_cmp(&file_name(pa), &file_name(pb)))
    });
    for (slot, (p, _)) in files.iter_mut().zip(keys) {
        *slot = p;
    }
}

/// The season folders `dir` is one of, in number order: it and the folders
/// beside it named the same but for their number ("Season 1", "Season 2").
/// Empty when `dir` isn't named with a number.
fn seasons(dir: &Path) -> Vec<PathBuf> {
    let (Some((kind, _)), Some(parent)) = (season_key(&file_name(dir)), dir.parent()) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut all: Vec<(f64, PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter_map(|p| {
            let (k, n) = season_key(&file_name(&p))?;
            (k == kind).then_some((n, p))
        })
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.into_iter().map(|(_, p)| p).collect()
}

/// A season or volume folder's name, as its words and its number:
/// "Season 02" is ("season", 2).
fn season_key(name: &str) -> Option<(String, f64)> {
    let (_, number) = numbers(&strip_tags(name)).into_iter().next()?;
    let words: String = name
        .chars()
        .filter(|c| c.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect();
    Some((words, number))
}

/// A chapter's number, and its volume when the name gives one.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Chapter {
    volume: Option<f64>,
    number: f64,
}

/// Words that name the number after them as a volume.
const VOLUME: &[&str] = &["v", "vol", "volume", "tome", "t", "book"];
/// Words that name the number after them as the chapter.
const CHAPTER: &[&str] = &[
    "c", "ch", "chap", "chapter", "e", "ep", "episode", "issue", "no", "#",
];
/// Words whose number isn't the chapter's.
const OTHER: &[&str] = &["s", "season", "part", "pt"];

/// The chapter number in a file name (without its extension): after a word
/// such as "Ch." or "c", else the last number in it. Bracketed tags ("[v2]",
/// "(2019)") don't count, nor a "v2" after the chapter's number.
fn chapter_number(name: &str) -> Option<Chapter> {
    let mut volume = None;
    let mut chapter = None;
    let mut plain = None;
    for (word, n) in numbers(&strip_tags(name)) {
        let word = word.as_str();
        if CHAPTER.contains(&word) {
            chapter.get_or_insert(n);
        } else if VOLUME.contains(&word) {
            // After the chapter's number, "v2" is the file's version.
            if chapter.is_none() && plain.is_none() {
                volume.get_or_insert(n);
            }
        } else if !OTHER.contains(&word) {
            plain = Some(n);
        }
    }
    chapter.or(plain).map(|number| Chapter { volume, number })
}

/// Each number in `s` (decimals too: "12.5"), with the word just before it
/// in lower case ("ch" for "Ch. 12", "#" for "#12", "" when none).
fn numbers(s: &str) -> Vec<(String, f64)> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        // A decimal part: "12.5", not "12." before a word.
        if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1].is_ascii_digit() {
            i += 1;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
        }
        let text: String = chars[start..i].iter().collect();
        let Ok(n) = text.parse::<f64>() else { continue };
        // The word before it, past a few separators ("Ch. 12", "c_12").
        let mut j = start;
        let mut gap = 0;
        while j > 0 && matches!(chars[j - 1], ' ' | '.' | '_' | '-') && gap < 3 {
            j -= 1;
            gap += 1;
        }
        let word = if j > 0 && chars[j - 1] == '#' {
            "#".to_string()
        } else {
            let end = j;
            while j > 0 && chars[j - 1].is_alphabetic() {
                j -= 1;
            }
            chars[j..end]
                .iter()
                .flat_map(|c| c.to_lowercase())
                .collect()
        };
        out.push((word, n));
    }
    out
}

/// `s` without its bracketed parts: "[Group] Name (2019) [v2]" is "Name".
fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0u32;
    for c in s.chars() {
        match c {
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn stem(p: &Path) -> String {
    p.file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(name: &str) -> Option<(Option<f64>, f64)> {
        chapter_number(name).map(|c| (c.volume, c.number))
    }

    #[test]
    fn chapter_numbers_are_read_from_names() {
        assert_eq!(ch("Chapter 10.5"), Some((None, 10.5)));
        assert_eq!(ch("Ch. 012 v2"), Some((None, 12.0)));
        assert_eq!(ch("Vol. 01 Ch. 003"), Some((Some(1.0), 3.0)));
        assert_eq!(ch("Berserk v02 c015"), Some((Some(2.0), 15.0)));
        assert_eq!(ch("[Group] One Piece 1000 [v2]"), Some((None, 1000.0)));
        assert_eq!(ch("Saga (2012) #7"), Some((None, 7.0)));
        assert_eq!(ch("Show S01E03"), Some((None, 3.0)));
        assert_eq!(ch("Ep. 001"), Some((None, 1.0)));
        assert_eq!(ch("Extras"), None);
        assert_eq!(ch("Omake [v2]"), None);
    }

    fn sorted(names: &[&str]) -> Vec<String> {
        let mut files: Vec<PathBuf> = names
            .iter()
            .map(|n| PathBuf::from(format!("{n}.cbz")))
            .collect();
        sort_chapters(&mut files);
        files.iter().map(|p| stem(p)).collect()
    }

    #[test]
    fn chapters_go_in_number_order_specials_last() {
        assert_eq!(
            sorted(&[
                "Ch 10",
                "Ch 2",
                "Extras",
                "Ch 2.5",
                "Ch 1 [v2]",
                "Afterword"
            ]),
            [
                "Ch 1 [v2]",
                "Ch 2",
                "Ch 2.5",
                "Ch 10",
                "Afterword",
                "Extras"
            ]
        );
        // Chapters numbered afresh in each volume.
        assert_eq!(
            sorted(&["v2 c1", "v1 c2", "v1 c1", "v2 c2"]),
            ["v1 c1", "v1 c2", "v2 c1", "v2 c2"]
        );
        // Numbered right through, the later ones not yet in a volume.
        assert_eq!(
            sorted(&["Ch 101", "v01 c001", "v10 c100"]),
            ["v01 c001", "v10 c100", "Ch 101"]
        );
        // Nothing numbered: name order.
        assert_eq!(sorted(&["b", "A", "c"]), ["A", "b", "c"]);
    }

    #[test]
    fn the_series_shelf_opens_where_you_are() {
        let tmp = std::env::temp_dir().join(format!("kitab-series-shelf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let a = tmp.join("Alpha");
        let b = tmp.join("Beta");
        for dir in [
            a.join("Season 1"),
            a.join("Season 2"),
            b.clone(),
            tmp.join("Loose"),
        ] {
            std::fs::create_dir_all(&dir).unwrap();
        }
        for p in [
            a.join("Season 1").join("Ch 1.cbz"),
            a.join("Season 1").join("Ch 2.cbz"),
            a.join("Season 2").join("Ch 3.cbz"),
            b.join("Beta 01.cbz"),
            b.join("Beta 02.cbz"),
            b.join("Beta 03.cbz"),
            tmp.join("Loose").join("One shot.cbz"),
        ] {
            std::fs::write(p, b"x").unwrap();
        }
        let item = |p: PathBuf, progress: f32, at: i64| RecentItem {
            path: p,
            title: String::new(),
            author: None,
            format: Format::Cbz,
            progress,
            last_opened_ms: at,
            missing: false,
            favourite: false,
            finished: false,
        };
        let items = vec![
            // Alpha: chapter 2 finished, so chapter 3 (in Season 2) is next.
            item(a.join("Season 1").join("Ch 2.cbz"), 1.0, 200),
            // Beta: chapter 2 half read, and read more recently.
            item(b.join("Beta 02.cbz"), 0.5, 300),
            item(b.join("Beta 01.cbz"), 1.0, 100),
            item(tmp.join("Loose").join("One shot.cbz"), 0.2, 400),
        ];
        let found = find_series(&items);
        let names: Vec<&str> = found.iter().map(|s| s.card.title.as_str()).collect();
        assert_eq!(names, ["Beta", "Alpha"]);
        assert_eq!(found[0].card.path, b.join("Beta 02.cbz"));
        assert_eq!(found[0].card.author.as_deref(), Some("Chapter 2 of 3"));
        assert_eq!(found[0].first, b.join("Beta 01.cbz"));
        assert_eq!(found[1].card.path, a.join("Season 2").join("Ch 3.cbz"));
        assert_eq!(found[1].card.author.as_deref(), Some("Chapter 3 of 3"));
        assert_eq!(found[1].root, a);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn recent_shows_a_series_once_where_it_was_read_last() {
        let tmp = std::env::temp_dir().join(format!("kitab-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let b = tmp.join("Beta");
        std::fs::create_dir_all(&b).unwrap();
        std::fs::create_dir_all(tmp.join("Loose")).unwrap();
        for p in [
            b.join("Beta 01.cbz"),
            b.join("Beta 02.cbz"),
            b.join("Beta 03.cbz"),
            tmp.join("Loose").join("One shot 1.cbz"),
            tmp.join("Book.pdf"),
        ] {
            std::fs::write(p, b"x").unwrap();
        }
        let item = |p: PathBuf, progress: f32, at: i64| RecentItem {
            path: p,
            title: String::new(),
            author: None,
            format: Format::Cbz,
            progress,
            last_opened_ms: at,
            missing: false,
            favourite: false,
            finished: false,
        };
        let recent = vec![
            item(b.join("Beta 02.cbz"), 0.5, 500),
            item(tmp.join("Book.pdf"), 0.1, 400),
            item(b.join("Beta 01.cbz"), 1.0, 300),
            item(tmp.join("Loose").join("One shot 1.cbz"), 0.2, 200),
        ];
        let (shown, series) = group_recent(recent.clone(), &recent);
        let paths: Vec<&Path> = shown.iter().map(|i| i.path.as_path()).collect();
        // The series once, in its first chapter's place; the rest as they were
        // (a lone numbered comic isn't a series).
        assert_eq!(
            paths,
            [
                b.join("Beta 02.cbz").as_path(),
                tmp.join("Book.pdf").as_path(),
                tmp.join("Loose").join("One shot 1.cbz").as_path(),
            ]
        );
        assert_eq!(shown[0].title, "Beta");
        assert_eq!(shown[0].author.as_deref(), Some("Chapter 2 of 3"));
        assert_eq!(series.len(), 1);
        assert_eq!(series[&b.join("Beta 02.cbz")].first, b.join("Beta 01.cbz"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// GitHub #185: a listed chapter without a number keeps the list.
    #[test]
    fn an_unnumbered_chapter_is_in_its_series() {
        let tmp = std::env::temp_dir().join(format!("kitab-extra-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = tmp.join("Orchard");
        std::fs::create_dir_all(&dir).unwrap();
        let files = ["Orchard 01.cbz", "Orchard 02.cbz", "Afterword.cbz"].map(|f| dir.join(f));
        for f in &files {
            std::fs::write(f, b"x").unwrap();
        }
        assert_eq!(series_chapters(&files[2]).unwrap(), files);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// GitHub #204: folders differing only in case are one only on Windows.
    #[test]
    fn case_tells_folders_apart_off_windows() {
        let same = path_key(Path::new("Willow/1.cbz")) == path_key(Path::new("willow/1.cbz"));
        assert_eq!(same, cfg!(windows));
    }

    #[test]
    fn the_next_chapter_runs_on_into_the_next_season() {
        let top = std::env::temp_dir().join(format!("kitab-series-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let root = top.join("Show");
        let s1 = root.join("Season 1");
        let s2 = root.join("Season 2");
        let s10 = root.join("Season 10");
        let other = root.join("Specials 1");
        for d in [&s1, &s2, &s10, &other] {
            std::fs::create_dir_all(d).unwrap();
        }
        for f in [
            s1.join("Ep. 2.cbz"),
            s1.join("Ep. 10.cbz"),
            s1.join("Ep. 1.cbz"),
            s1.join("notes.txt"),
            s2.join("Ep. 11.cbz"),
            s2.join("Ep. 12.cbz"),
            s10.join("Ep. 90.cbz"),
            other.join("Ep. 0.cbz"),
            root.join("loose.cbz"),
            root.join("Vol 1.pdf"),
        ] {
            std::fs::write(f, b"x").unwrap();
        }
        let next = |p: PathBuf| match series_next(&p) {
            SeriesNext::Next(n) => Some(n),
            SeriesNext::Last => None,
            SeriesNext::NotSeries => panic!("{} isn't in a series", p.display()),
        };
        assert_eq!(next(s1.join("Ep. 1.cbz")), Some(s1.join("Ep. 2.cbz")));
        assert_eq!(next(s1.join("Ep. 2.cbz")), Some(s1.join("Ep. 10.cbz")));
        // The end of Season 1 goes on into Season 2, not "Specials 1".
        assert_eq!(next(s1.join("Ep. 10.cbz")), Some(s2.join("Ep. 11.cbz")));
        assert_eq!(next(s2.join("Ep. 12.cbz")), Some(s10.join("Ep. 90.cbz")));
        assert_eq!(next(s10.join("Ep. 90.cbz")), None);
        // A comic on its own isn't a series; nor is anything but a comic.
        assert_eq!(series_next(&root.join("loose.cbz")), SeriesNext::NotSeries);
        assert_eq!(series_next(&root.join("Vol 1.pdf")), SeriesNext::NotSeries);
        let _ = std::fs::remove_dir_all(&top);
    }
}
