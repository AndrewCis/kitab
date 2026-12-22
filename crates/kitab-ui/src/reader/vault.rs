// SPDX-License-Identifier: AGPL-3.0-or-later

//! Links and pictures found by file name, as Obsidian finds them: `[[Note]]`
//! or `![[photo.png]]` whose file isn't next to the note is looked up in the
//! vault (the nearest folder above with `.obsidian`, else the note's own
//! folder and those below it), and its target rewritten to where it is.
//!
//! Runs off the UI thread with the parse. Costs nothing when every target is
//! where the link says; otherwise one bounded walk of the folder tree, kept
//! for a few seconds so typing in the editor doesn't walk again.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kitab_md::{Block, Inline, MdDoc};

/// Folders above the note searched for `.obsidian`.
const MAX_UP: usize = 24;
/// The walk's limits: depth, entries read and time.
const MAX_DEPTH: usize = 12;
const MAX_ENTRIES: usize = 50_000;
const MAX_WALK: Duration = Duration::from_millis(400);
/// Targets checked on disk per parse (each is a `stat`).
const MAX_CHECKS: usize = 4_096;
/// How long a walked vault is trusted before it is walked again.
const FRESH: Duration = Duration::from_secs(10);

/// Lower-case file name -> every file with that name, shortest path first.
type Index = HashMap<String, Vec<PathBuf>>;

struct Walked {
    root: PathBuf,
    at: Instant,
    index: Arc<Index>,
}

static LAST: Mutex<Option<Walked>> = Mutex::new(None);

/// Point links and pictures in `doc` whose file isn't where they say (from
/// `dir`, the note's folder) at the file of that name in the vault.
pub(super) fn resolve(doc: &mut MdDoc, dir: &Path) {
    let mut checked: HashMap<String, bool> = HashMap::new();
    let mut missing = false;
    each_target(&mut doc.blocks, &mut |target| {
        let Some(path) = local_path(dir, target) else {
            return;
        };
        if checked.len() >= MAX_CHECKS && !checked.contains_key(&path) {
            return;
        }
        let here = *checked
            .entry(path.clone())
            .or_insert_with(|| dir.join(&path).exists());
        missing |= !here;
    });
    if !missing {
        return;
    }
    let root = vault_root(dir);
    let index = index_for(&root);
    if index.is_empty() {
        return;
    }
    each_target(&mut doc.blocks, &mut |target| {
        let Some(path) = local_path(dir, target) else {
            return;
        };
        if checked.get(&path) != Some(&false) {
            return;
        }
        if let Some(found) = find(&index, &path) {
            let rest = &target[target.find(['#', '?']).unwrap_or(target.len())..];
            *target = format!("{}{rest}", found.display());
        }
    });
}

/// A link's file name with its `%XX` escapes read, or as written when only a
/// file of that very name is in `dir`.
pub(crate) fn local_name(dir: &Path, written: &str) -> String {
    let mut bytes = Vec::with_capacity(written.len());
    let mut rest = written.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = |b: u8| char::from(b).to_digit(16);
        match (first, tail) {
            (b'%', [a, b, tail @ ..]) if hex(*a).is_some() && hex(*b).is_some() => {
                bytes.push((hex(*a).unwrap_or(0) * 16 + hex(*b).unwrap_or(0)) as u8);
                rest = tail;
            }
            _ => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    match String::from_utf8(bytes) {
        Ok(read)
            if read != written && (dir.join(&read).exists() || !dir.join(written).exists()) =>
        {
            read
        }
        _ => written.to_string(),
    }
}

/// `path` with its `.` and `..` steps worked out, so one file has one path
/// (and one tab).
pub(super) fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        let after = out.components().next_back();
        match part {
            Component::CurDir => {}
            Component::ParentDir if matches!(after, Some(Component::Normal(_))) => {
                out.pop();
            }
            _ => out.push(part),
        }
    }
    out
}

/// The file part of a relative link or picture: no address, anchor or query,
/// escapes read. `None` for anything that isn't a file nearby.
fn local_path(dir: &Path, target: &str) -> Option<String> {
    let t = target.trim();
    if t.is_empty() || t.starts_with('#') || t.starts_with("fn:") {
        return None;
    }
    let lower = t.get(..8).unwrap_or(t).to_ascii_lowercase();
    if lower.starts_with("http:") || lower.starts_with("https:") || lower.starts_with("mailto:") {
        return None;
    }
    let file = local_name(dir, t.split(['#', '?']).next().unwrap_or(""));
    if file.is_empty() || Path::new(&file).is_absolute() || file.starts_with(['/', '\\']) {
        return None;
    }
    Some(file)
}

/// The nearest folder at or above `dir` with an `.obsidian` folder, else `dir`.
fn vault_root(dir: &Path) -> PathBuf {
    dir.ancestors()
        .take(MAX_UP)
        .find(|d| d.join(".obsidian").is_dir())
        .unwrap_or(dir)
        .to_path_buf()
}

/// The vault's files by name: the last walk if it is of `root` and fresh.
fn index_for(root: &Path) -> Arc<Index> {
    let Ok(mut last) = LAST.lock() else {
        return Arc::new(walk(root));
    };
    if let Some(w) = last.as_ref()
        && w.root == root
        && w.at.elapsed() < FRESH
    {
        return w.index.clone();
    }
    let index = Arc::new(walk(root));
    *last = Some(Walked {
        root: root.to_path_buf(),
        at: Instant::now(),
        index: index.clone(),
    });
    index
}

/// Every file under `root` by lower-case name, within the walk's limits.
/// Hidden folders, `node_modules` and `target` are skipped; links to folders
/// aren't followed, so a loop can't trap it. Unreadable folders are passed by.
fn walk(root: &Path) -> Index {
    let started = Instant::now();
    let mut index: Index = HashMap::new();
    let mut seen = 0usize;
    let mut todo = vec![(root.to_path_buf(), 0usize)];
    'walk: while let Some((dir, depth)) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > MAX_ENTRIES || started.elapsed() > MAX_WALK {
                break 'walk;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if kind.is_dir() {
                let skip = name.starts_with('.')
                    || name.eq_ignore_ascii_case("node_modules")
                    || name.eq_ignore_ascii_case("target");
                if !skip && depth < MAX_DEPTH {
                    todo.push((entry.path(), depth + 1));
                }
            } else if kind.is_file() {
                index
                    .entry(name.to_lowercase())
                    .or_default()
                    .push(entry.path());
            }
        }
    }
    for paths in index.values_mut() {
        paths.sort_by_key(|p| (p.components().count(), p.clone()));
    }
    index
}

/// The file `path` (`Note.md`, `folder/Note.md`) names: one with that name
/// whose path ends with `path`'s folders if it has any, the nearest the
/// vault's top first.
fn find<'a>(index: &'a Index, path: &str) -> Option<&'a PathBuf> {
    let parts: Vec<String> = path
        .split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .map(str::to_lowercase)
        .collect();
    if parts.iter().any(|p| p == "..") {
        return None;
    }
    let name = parts.last()?;
    let all = index.get(name)?;
    all.iter().find(|p| {
        let mut comps = p
            .components()
            .rev()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase());
        parts
            .iter()
            .rev()
            .all(|want| comps.next().as_deref() == Some(want.as_str()))
    })
}

/// Calls `f` with every link target and picture source in `blocks`.
fn each_target(blocks: &mut [Block], f: &mut impl FnMut(&mut String)) {
    fn inlines(list: &mut [Inline], f: &mut impl FnMut(&mut String)) {
        for i in list {
            match i {
                Inline::Text { link: Some(l), .. } => f(l),
                Inline::Image { src, .. } => f(src),
                _ => {}
            }
        }
    }
    for b in blocks {
        match b {
            Block::Heading { content, .. } => inlines(content, f),
            Block::Paragraph(i) => inlines(i, f),
            Block::List { items, .. } => {
                for item in items {
                    each_target(&mut item.blocks, f);
                }
            }
            Block::Quote(b) | Block::Footnote { body: b, .. } => each_target(b, f),
            Block::Callout { title, body, .. } => {
                inlines(title, f);
                each_target(body, f);
            }
            Block::Details { summary, body } => {
                inlines(summary, f);
                each_target(body, f);
            }
            Block::Table { head, rows, .. } => {
                for cell in head.iter_mut().chain(rows.iter_mut().flatten()) {
                    inlines(cell, f);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(doc: &MdDoc) -> Vec<String> {
        let mut out = Vec::new();
        let mut blocks = doc.blocks.clone();
        each_target(&mut blocks, &mut |t| out.push(t.clone()));
        out
    }

    #[test]
    fn wikilinks_and_embeds_are_found_by_name_in_the_vault() {
        let root = std::env::temp_dir().join(format!("kitab-vault-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in [
            ".obsidian",
            "notes/daily",
            "assets",
            ".trash",
            "node_modules",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let write = |p: &str| std::fs::write(root.join(p), b"x").unwrap();
        write("notes/daily/Today.md");
        write("notes/Other.md");
        write("assets/Photo.PNG");
        write("notes/daily/Here.md");
        write(".trash/Gone.md");
        write("node_modules/Dep.md");
        let dir = root.join("notes/daily");
        let mut doc = kitab_md::parse(
            "[[Other]] [[Other#Part]] ![[photo.png]] [[daily/Here]] [[Here]] \
             [[Gone]] [[Dep]] [[Nowhere]] [web](https://example.com) [[#Top]] \
             [[../Other]]",
        );
        resolve(&mut doc, &dir);
        let got = links(&doc);
        let at = |p: &str| {
            p.split('/')
                .fold(root.clone(), |a, c| a.join(c))
                .display()
                .to_string()
        };
        assert_eq!(
            got,
            vec![
                at("notes/Other.md"),
                format!("{}#Part", at("notes/Other.md")),
                at("assets/Photo.PNG"),
                at("notes/daily/Here.md"),
                "Here.md".to_string(),
                "Gone.md".to_string(),
                "Dep.md".to_string(),
                "Nowhere.md".to_string(),
                "https://example.com".to_string(),
                "#Top".to_string(),
                "../Other.md".to_string(),
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn link_escapes_are_read_and_dot_steps_worked_out() {
        let dir = std::env::temp_dir().join(format!("kitab-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(local_name(&dir, "caf%C3%A9%20%231.md"), "café #1.md");
        assert_eq!(local_name(&dir, "100%.md"), "100%.md");
        assert_eq!(local_name(&dir, "bad%FF.md"), "bad%FF.md");
        // A file really named with the escape is still found.
        std::fs::write(dir.join("a%20b.md"), b"x").unwrap();
        assert_eq!(local_name(&dir, "a%20b.md"), "a%20b.md");
        let joined = dir.join("notes").join("../index.md");
        assert_eq!(tidy(&joined), dir.join("index.md"));
        assert_eq!(tidy(Path::new("../a/./b/../c")), Path::new("../a/c"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_is_walked_when_every_link_is_there() {
        let dir = std::env::temp_dir().join(format!("kitab-vault-none-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Next.md"), b"x").unwrap();
        let mut doc = kitab_md::parse("[[Next]] [x](Next.md)");
        let before = doc.clone();
        resolve(&mut doc, &dir);
        assert_eq!(doc, before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_without_a_vault_is_its_own() {
        let dir = std::env::temp_dir().join(format!("kitab-vault-own-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/Deep.md"), b"x").unwrap();
        let mut doc = kitab_md::parse("[[Deep]]");
        resolve(&mut doc, &dir);
        assert_eq!(
            links(&doc),
            vec![dir.join("sub").join("Deep.md").display().to_string()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
