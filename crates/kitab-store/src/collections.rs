// SPDX-License-Identifier: AGPL-3.0-or-later

//! Collections, the smart lists (favourites, in progress, finished, every
//! document) and watched folders (PLAN.md Phase 9).

use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, params};

use crate::codec::format_from_str;
use crate::documents::{DocumentId, RecentEntry};
use crate::{MAX_META_CHARS, Result, Store};

/// A row in `collections`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CollectionId(pub i64);

/// A collection and how many documents it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub id: CollectionId,
    pub name: String,
    pub count: u32,
    /// It follows one or more folders (GitHub #38).
    pub synced: bool,
}

/// Which documents a library list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shelf {
    /// Every document the library knows, opened or found in a watched folder.
    All,
    Favourites,
    /// Started and not finished.
    InProgress,
    Finished,
    Collection(CollectionId),
}

/// The most documents a list returns.
pub const MAX_SHELF: usize = 2_000;

/// How a shelf is ordered (GitHub #39).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShelfOrder {
    /// Most recently opened first; never-opened ones after, by title.
    #[default]
    Opened,
    /// By the title shown on the card (the file name when there's none), A to Z.
    Title,
    /// By file name, A to Z.
    FileName,
    /// Most recently added to the library first.
    Added,
    /// Most recently changed on disk first (as last seen by the library).
    Modified,
}

/// The title a card shows: the document's own, unless it's garbled or a
/// placeholder, then the file name.
fn shown_title<'a>(title: Option<&'a str>, path: &'a Path) -> std::borrow::Cow<'a, str> {
    match title.and_then(kitab_core::meaningful) {
        Some(t) => std::borrow::Cow::Borrowed(t),
        None => path
            .file_name()
            .map_or_else(|| std::borrow::Cow::Borrowed(""), |n| n.to_string_lossy()),
    }
}

/// Compare names the way people read them: case doesn't matter and runs of
/// digits compare as numbers, so "Part 2" comes before "Part 10".
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = a.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    a.next();
                }
                let mut nb = String::new();
                while let Some(c) = b.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    b.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let o = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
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

impl Store {
    pub fn collections(&self) -> Result<Vec<Collection>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT c.id, c.name, count(i.document_id),
                    EXISTS (SELECT 1 FROM collection_folders f WHERE f.collection_id = c.id)
             FROM collections c LEFT JOIN collection_items i ON i.collection_id = c.id
             GROUP BY c.id ORDER BY c.name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Collection {
                id: CollectionId(r.get(0)?),
                name: r.get(1)?,
                count: r.get::<_, i64>(2)?.max(0) as u32,
                synced: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// A new collection, or the one already called `name` (any case).
    pub fn create_collection(&mut self, name: &str) -> Result<CollectionId> {
        let name: String = name.trim().chars().take(MAX_META_CHARS).collect();
        if let Some(id) = self
            .conn
            .prepare_cached("SELECT id FROM collections WHERE name = ?1")?
            .query_row([&name], |r| r.get(0))
            .optional()?
        {
            return Ok(CollectionId(id));
        }
        let now = self.now_ms();
        self.conn
            .prepare_cached("INSERT INTO collections (name, created_at) VALUES (?1, ?2)")?
            .execute(params![name, now])?;
        Ok(CollectionId(self.conn.last_insert_rowid()))
    }

    pub fn rename_collection(&mut self, id: CollectionId, name: &str) -> Result<()> {
        let name: String = name.trim().chars().take(MAX_META_CHARS).collect();
        self.conn
            .prepare_cached("UPDATE collections SET name = ?1 WHERE id = ?2")?
            .execute(params![name, id.0])?;
        Ok(())
    }

    /// Delete a collection; its documents stay in the library.
    pub fn delete_collection(&mut self, id: CollectionId) -> Result<()> {
        self.conn
            .prepare_cached("DELETE FROM collections WHERE id = ?1")?
            .execute([id.0])?;
        Ok(())
    }

    /// Put a document in a collection (`true`) or take it out.
    pub fn set_in_collection(
        &mut self,
        collection: CollectionId,
        doc: DocumentId,
        inside: bool,
    ) -> Result<()> {
        if inside {
            let now = self.now_ms();
            self.conn
                .prepare_cached(
                    "INSERT OR IGNORE INTO collection_items (collection_id, document_id, added_at)
                     VALUES (?1, ?2, ?3)",
                )?
                .execute(params![collection.0, doc.0, now])?;
        } else {
            self.conn
                .prepare_cached(
                    "DELETE FROM collection_items WHERE collection_id = ?1 AND document_id = ?2",
                )?
                .execute(params![collection.0, doc.0])?;
        }
        Ok(())
    }

    /// The collections a document is in.
    pub fn collections_of(&self, doc: DocumentId) -> Result<Vec<CollectionId>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT collection_id FROM collection_items WHERE document_id = ?1")?;
        let rows = stmt.query_map([doc.0], |r| Ok(CollectionId(r.get(0)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// The documents on a shelf, most recently opened first (never-opened
    /// ones after, by title).
    pub fn shelf(&self, shelf: Shelf) -> Result<Vec<RecentEntry>> {
        self.shelf_sorted(shelf, ShelfOrder::Opened)
    }

    /// The documents on a shelf, in `order`. At most [`MAX_SHELF`]: the
    /// first ones in that order.
    pub fn shelf_sorted(&self, shelf: Shelf, order: ShelfOrder) -> Result<Vec<RecentEntry>> {
        let (filter, arg) = match shelf {
            Shelf::All => ("1", 0),
            Shelf::Favourites => ("d.favourite = 1", 0),
            Shelf::InProgress => (
                "rs.progress > 0.0 AND rs.progress < 0.995 AND d.finished_at IS NULL",
                0,
            ),
            Shelf::Finished => ("(d.finished_at IS NOT NULL OR rs.progress >= 0.995)", 0),
            Shelf::Collection(c) => (
                "d.id IN (SELECT document_id FROM collection_items WHERE collection_id = ?2)",
                c.0,
            ),
        };
        // Titles and file names sort here, in Rust (the title shown may be
        // the file name, and SQLite can't take a path's last part), so
        // those read every row and keep the first MAX_SHELF after.
        let (order_by, limit) = match order {
            ShelfOrder::Opened => (
                "d.last_opened_at IS NULL, d.last_opened_at DESC,
                 coalesce(d.title, d.path) COLLATE NOCASE",
                MAX_SHELF as i64,
            ),
            ShelfOrder::Added => ("d.added_at DESC, d.id DESC", MAX_SHELF as i64),
            ShelfOrder::Modified => (
                "d.mtime_ms IS NULL, d.mtime_ms DESC, d.id DESC",
                MAX_SHELF as i64,
            ),
            ShelfOrder::Title | ShelfOrder::FileName => ("d.id", -1),
        };
        let sql = format!(
            "SELECT d.id, d.path, d.title, d.author, d.format, rs.progress,
                    coalesce(d.last_opened_at, 0), d.missing, d.favourite,
                    d.finished_at IS NOT NULL
             FROM documents d
             LEFT JOIN reading_state rs ON rs.document_id = d.id
             WHERE {filter} AND (?2 = ?2)
             ORDER BY {order_by}
             LIMIT ?1"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![limit, arg], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<f64>>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, bool>(7)?,
                r.get::<_, bool>(8)?,
                r.get::<_, bool>(9)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, path, title, author, format, progress, last, missing, favourite, finished) =
                row?;
            out.push(RecentEntry {
                id: DocumentId(id),
                path: PathBuf::from(path),
                title,
                author,
                format: format_from_str(&format)?,
                progress: progress.map(|p| (p as f32).clamp(0.0, 1.0)),
                last_opened_at: last,
                favourite,
                finished,
                missing,
            });
        }
        match order {
            ShelfOrder::Title => {
                out.sort_by(|a, b| {
                    natural_cmp(
                        &shown_title(a.title.as_deref(), &a.path),
                        &shown_title(b.title.as_deref(), &b.path),
                    )
                    .then_with(|| a.path.cmp(&b.path))
                });
                out.truncate(MAX_SHELF);
            }
            ShelfOrder::FileName => {
                let name = |e: &RecentEntry| {
                    e.path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                };
                out.sort_by(|a, b| {
                    natural_cmp(&name(a), &name(b)).then_with(|| a.path.cmp(&b.path))
                });
                out.truncate(MAX_SHELF);
            }
            _ => {}
        }
        Ok(out)
    }

    /// Whether a document is a favourite.
    pub fn is_favourite(&self, doc: DocumentId) -> Result<bool> {
        Ok(self
            .conn
            .prepare_cached("SELECT favourite FROM documents WHERE id = ?1")?
            .query_row([doc.0], |r| r.get::<_, bool>(0))
            .optional()?
            .unwrap_or(false))
    }

    /// The folders a collection follows (GitHub #38).
    pub fn collection_folders(&self, id: CollectionId) -> Result<Vec<PathBuf>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT path FROM collection_folders WHERE collection_id = ?1 ORDER BY path",
        )?;
        let rows = stmt.query_map([id.0], |r| Ok(PathBuf::from(r.get::<_, String>(0)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Every collection that follows a folder, with its folders.
    pub fn synced_collections(&self) -> Result<Vec<(CollectionId, Vec<PathBuf>)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT collection_id, path FROM collection_folders ORDER BY collection_id, path",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                CollectionId(r.get(0)?),
                PathBuf::from(r.get::<_, String>(1)?),
            ))
        })?;
        let mut out: Vec<(CollectionId, Vec<PathBuf>)> = Vec::new();
        for row in rows {
            let (id, path) = row?;
            match out.last_mut() {
                Some((last, folders)) if *last == id => folders.push(path),
                _ => out.push((id, vec![path])),
            }
        }
        Ok(out)
    }

    /// Make a collection follow `folder` (GitHub #38).
    pub fn follow_folder(&mut self, id: CollectionId, folder: &Path) -> Result<()> {
        let now = self.now_ms();
        self.conn
            .prepare_cached(
                "INSERT OR IGNORE INTO collection_folders (collection_id, path, added_at)
                 VALUES (?1, ?2, ?3)",
            )?
            .execute(params![id.0, folder.to_string_lossy(), now])?;
        Ok(())
    }

    /// Stop a collection following its folders; what's in it stays.
    pub fn unfollow_folders(&mut self, id: CollectionId) -> Result<()> {
        self.conn
            .prepare_cached("DELETE FROM collection_folders WHERE collection_id = ?1")?
            .execute([id.0])?;
        Ok(())
    }

    /// The files of a collection's documents.
    pub fn collection_paths(&self, id: CollectionId) -> Result<Vec<PathBuf>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT d.path FROM collection_items i
             JOIN documents d ON d.id = i.document_id
             WHERE i.collection_id = ?1",
        )?;
        let rows = stmt.query_map([id.0], |r| Ok(PathBuf::from(r.get::<_, String>(0)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Take these documents out of a collection (they stay in the library).
    /// Returns how many were in it.
    pub fn remove_from_collection(&mut self, id: CollectionId, paths: &[PathBuf]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut removed = 0;
        {
            let mut del = tx.prepare_cached(
                "DELETE FROM collection_items WHERE collection_id = ?1
                 AND document_id = (SELECT id FROM documents WHERE path = ?2)",
            )?;
            for path in paths {
                removed += del.execute(params![id.0, path.to_string_lossy()])?;
            }
        }
        tx.commit()?;
        Ok(removed)
    }

    pub fn watched_folders(&self) -> Result<Vec<PathBuf>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT path FROM watched_folders ORDER BY path")?;
        let rows = stmt.query_map([], |r| Ok(PathBuf::from(r.get::<_, String>(0)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn watch_folder(&mut self, path: &Path) -> Result<()> {
        let now = self.now_ms();
        self.conn
            .prepare_cached(
                "INSERT OR IGNORE INTO watched_folders (path, added_at) VALUES (?1, ?2)",
            )?
            .execute(params![path.to_string_lossy(), now])?;
        Ok(())
    }

    /// Stop watching a folder, and let go of the documents only it brought
    /// in: ones under it that were never opened, aren't favourites, aren't
    /// in a collection and aren't under another watched folder. Documents
    /// you've used stay. Returns how many left the library. Files on disk
    /// are never touched.
    pub fn unwatch_folder(&mut self, path: &Path) -> Result<usize> {
        let tx = self.conn.transaction()?;
        tx.prepare_cached("DELETE FROM watched_folders WHERE path = ?1")?
            .execute([path.to_string_lossy()])?;
        let others: Vec<String> = {
            let mut stmt = tx.prepare_cached("SELECT path FROM watched_folders")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let candidates: Vec<(i64, String)> = {
            let mut stmt = tx.prepare_cached(
                "SELECT d.id, d.path FROM documents d
                 WHERE d.last_opened_at IS NULL AND d.favourite = 0
                   AND NOT EXISTS (SELECT 1 FROM collection_items c WHERE c.document_id = d.id)",
            )?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let mut removed = 0;
        {
            let mut del = tx.prepare_cached("DELETE FROM documents WHERE id = ?1")?;
            for (id, doc) in candidates {
                let doc = Path::new(&doc);
                if doc.starts_with(path) && !others.iter().any(|o| doc.starts_with(o)) {
                    removed += del.execute([id])?;
                }
            }
        }
        tx.commit()?;
        Ok(removed)
    }
}
