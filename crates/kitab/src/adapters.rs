// SPDX-License-Identifier: AGPL-3.0-or-later

//! Connect the UI's traits to the real engine (kitab-mupdf) and store
//! (kitab-store). Both are blocking APIs; the UI only calls them from
//! background tasks, and the store lives on its own io thread (PLAN.md §3.1).

use kitab_core::{
    Bitmap, DocInfo, FindHit, FindOptions, Link, OpenError, ReadingState, RenderRequest,
};
use kitab_mupdf::{DocId, Engine};
use kitab_store::{DocMeta, SessionId, Store, TabRecord};
use kitab_ui::{DocEngine, DocHandle, Library, RecentItem, SessionTab};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

// ── engine ──────────────────────────────────────────────────────────────

/// Where trusted signing certificates live (PRIVACY.md: in Kitab's data).
fn trust_dir() -> Option<PathBuf> {
    kitab_os::data_dir().map(|d| d.join("trusted-certs"))
}

pub struct MupdfEngine {
    engine: Engine,
    ids: Mutex<HashMap<DocHandle, DocId>>,
    next: AtomicU64,
}

impl MupdfEngine {
    pub fn new() -> Self {
        Self {
            engine: Engine::new(Engine::default_threads()),
            ids: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
        }
    }

    fn id(&self, h: DocHandle) -> Option<DocId> {
        self.ids.lock().ok()?.get(&h).copied()
    }
}

impl DocEngine for MupdfEngine {
    fn shrink_caches(&self) {
        let _ = self.engine.shrink_caches(0);
    }

    fn open(&self, path: &Path, password: Option<&str>) -> Result<(DocHandle, DocInfo), OpenError> {
        let (id, info) = self.engine.open(path, password)?;
        let h = self.next.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut ids) = self.ids.lock() {
            ids.insert(h, id);
        }
        Ok((h, info))
    }

    fn open_styled(
        &self,
        path: &Path,
        password: Option<&str>,
        style: kitab_core::BookStyle,
    ) -> Result<(DocHandle, DocInfo), OpenError> {
        let layout = kitab_core::BookLayout {
            style,
            ..kitab_core::BookLayout::DEFAULT
        };
        let (id, info) = self.engine.open_with(path, password, layout)?;
        let h = self.next.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut ids) = self.ids.lock() {
            ids.insert(h, id);
        }
        Ok((h, info))
    }

    fn render(&self, doc: DocHandle, req: RenderRequest) -> Result<Option<Bitmap>, String> {
        let id = self.id(doc).ok_or("document is closed")?;
        self.engine.render(id, req)
    }

    fn render_when(
        &self,
        doc: DocHandle,
        req: RenderRequest,
        wanted: kitab_ui::engine::Wanted,
    ) -> Result<Option<Bitmap>, String> {
        let id = self.id(doc).ok_or("document is closed")?;
        self.engine.render_when(id, req, move || wanted())
    }

    fn annotations(&self, doc: DocHandle) -> Vec<kitab_core::FileAnnot> {
        self.id(doc)
            .and_then(|id| self.engine.annotations(id).ok())
            .unwrap_or_default()
    }

    fn form_fields(&self, doc: DocHandle, page: u32) -> Vec<kitab_core::FormField> {
        self.id(doc)
            .and_then(|id| self.engine.form_fields(id, page).ok())
            .unwrap_or_default()
    }

    fn set_field(&self, doc: DocHandle, edit: kitab_core::FieldEdit) -> Result<Vec<u32>, String> {
        let id = self.id(doc).ok_or("the document is not open")?;
        self.engine.set_field(id, edit)
    }

    fn write_marks(
        &self,
        src: &Path,
        password: Option<&str>,
        marks: &[kitab_core::Mark],
        edits: &[kitab_core::AnnotEdit],
        out: &Path,
    ) -> Result<usize, String> {
        kitab_mupdf::marks::write_marks(src, password, marks, edits, out)
    }

    fn write_pdf(&self, doc: DocHandle, pages: &[u32], out: &Path) -> Result<u32, String> {
        let id = self.id(doc).ok_or("the document is not open")?;
        self.engine.write_pdf(id, pages.to_vec(), out.to_path_buf())
    }

    fn relayout(
        &self,
        doc: DocHandle,
        layout: kitab_core::BookLayout,
    ) -> Result<kitab_core::DocInfo, String> {
        let id = self.id(doc).ok_or("document is closed")?;
        self.engine.relayout(id, layout)
    }

    fn set_generation(&self, doc: DocHandle, generation: u64) {
        if let Some(id) = self.id(doc) {
            self.engine.set_generation(id, generation);
        }
    }

    fn links(&self, doc: DocHandle, page: u32) -> Vec<Link> {
        self.id(doc)
            .and_then(|id| self.engine.links(id, page).ok())
            .unwrap_or_default()
    }

    fn find(
        &self,
        doc: DocHandle,
        query: &str,
        options: FindOptions,
        on_hit: &mut dyn FnMut(FindHit) -> bool,
    ) {
        if let Some(id) = self.id(doc) {
            let _ = self.engine.find(id, query, options, on_hit);
        }
    }

    fn find_page(
        &self,
        doc: DocHandle,
        page: u32,
        query: &str,
        options: FindOptions,
    ) -> Vec<FindHit> {
        self.id(doc)
            .and_then(|id| self.engine.find_page(id, page, query, options).ok())
            .unwrap_or_default()
    }

    fn page_chars(&self, doc: DocHandle, page: u32) -> Vec<kitab_core::TextChar> {
        self.id(doc)
            .and_then(|id| self.engine.page_chars(id, page).ok())
            .unwrap_or_default()
    }

    fn page_styles(&self, doc: DocHandle, page: u32) -> Vec<kitab_core::md_copy::CharStyle> {
        self.id(doc)
            .and_then(|id| self.engine.page_styles(id, page).ok())
            .unwrap_or_default()
    }

    fn details(&self, doc: DocHandle) -> Vec<(String, String)> {
        self.id(doc)
            .and_then(|id| self.engine.details(id).ok())
            .unwrap_or_default()
    }

    fn page_text(&self, doc: DocHandle, page: u32) -> Option<String> {
        self.id(doc)
            .and_then(|id| self.engine.page_plain_text(id, page).ok())
    }

    fn page_scan_dpi(&self, doc: DocHandle, page: u32) -> Option<f32> {
        self.id(doc)
            .and_then(|id| self.engine.page_scan_dpi(id, page).ok())
            .flatten()
    }

    fn page_pictures(&self, doc: DocHandle, page: u32) -> Vec<kitab_core::RectPt> {
        self.id(doc)
            .and_then(|id| self.engine.page_pictures(id, page).ok())
            .unwrap_or_default()
    }

    fn page_picture(&self, doc: DocHandle, page: u32, index: usize) -> Option<(Vec<u8>, u32, u32)> {
        self.id(doc)
            .and_then(|id| self.engine.page_picture(id, page, index).ok())
            .flatten()
    }

    fn extract_pages(
        &self,
        src: &Path,
        password: Option<&str>,
        pages: &[u32],
        out: &Path,
    ) -> Result<(), String> {
        kitab_mupdf::tools::extract_pages(src, password, pages, out)
    }

    fn attachments(
        &self,
        src: &Path,
        password: Option<&str>,
    ) -> Result<Vec<kitab_core::Attachment>, String> {
        kitab_mupdf::attachments::list(src, password)
    }

    fn save_attachment(
        &self,
        src: &Path,
        password: Option<&str>,
        file: &kitab_core::Attachment,
        out: &Path,
    ) -> Result<(), String> {
        kitab_mupdf::attachments::save(src, password, file, out)
    }

    fn signatures(
        &self,
        src: &Path,
        password: Option<&str>,
    ) -> Result<Vec<kitab_core::SignatureCheck>, String> {
        let fields = kitab_mupdf::sigs::signed_fields(src, password)?;
        if fields.is_empty() {
            return Ok(Vec::new());
        }
        let bytes = std::fs::read(src).map_err(|e| e.to_string())?;
        let trust = trust_dir()
            .map(|d| kitab_sign::store::load(&d))
            .unwrap_or_default();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        Ok(fields
            .iter()
            .map(|f| kitab_sign::verify(&bytes, f, &trust, now))
            .collect())
    }

    fn page_tool(
        &self,
        src: &Path,
        password: Option<&str>,
        op: &kitab_ui::engine::PageOp,
        out: &Path,
    ) -> Result<String, String> {
        use kitab_mupdf::pages as p;
        use kitab_ui::engine::PageOp;
        let n = |count: usize, one: &str, many: &str| {
            if count == 1 {
                format!("1 {one}")
            } else {
                format!("{count} {many}")
            }
        };
        Ok(match op {
            PageOp::Delete(pages) => {
                let left = p::delete_pages(src, password, pages, out)?;
                format!(
                    "Deleted {}; {} left",
                    n(pages.len(), "page", "pages"),
                    n(left as usize, "page", "pages")
                )
            }
            PageOp::Move(pages, before) => {
                p::move_pages(src, password, pages, *before, out)?;
                format!("Moved {}", n(pages.len(), "page", "pages"))
            }
            PageOp::Arrange(layout) => {
                let left = p::arrange(src, password, layout, out)?;
                format!("Saved {}", n(left as usize, "page", "pages"))
            }
            PageOp::Rotate(pages, deg) => {
                p::rotate_pages(src, password, pages, *deg, out)?;
                format!("Turned {}", n(pages.len(), "page", "pages"))
            }
            PageOp::Compress(shrink) => {
                use kitab_mupdf::compress::{Strength, compress_pdf};
                let strength = match shrink {
                    kitab_ui::Shrink::Lossless => Strength::Lossless,
                    kitab_ui::Shrink::Balanced => Strength::Balanced,
                    kitab_ui::Shrink::Smallest => Strength::Smallest,
                };
                let done = compress_pdf(src, password, strength, out)?;
                if done.after >= done.before {
                    // Nothing gained: don't leave a second, larger copy.
                    let _ = std::fs::remove_file(out);
                    return Err("This PDF is already as small as Kitab can make it.".into());
                }
                let pct = (done.after * 100)
                    .checked_div(done.before)
                    .map_or(0, |share| 100 - share.min(100));
                let pictures = match done.pictures {
                    0 => String::new(),
                    1 => ", 1 picture made smaller".into(),
                    n => format!(", {n} pictures made smaller"),
                };
                format!(
                    "{} → {} ({pct}% smaller{pictures})",
                    kitab_ui::reader::human_size(done.before),
                    kitab_ui::reader::human_size(done.after)
                )
            }
            PageOp::Number(first) => {
                let count = p::number_pages(src, password, *first, out)?;
                format!("Numbered {}", n(count as usize, "page", "pages"))
            }
            PageOp::Watermark(text) => {
                let count = p::watermark(src, password, text, out)?;
                format!("Watermarked {}", n(count as usize, "page", "pages"))
            }
            PageOp::Text => {
                let count = p::extract_text(src, password, out)?;
                format!("Saved the text of {}", n(count as usize, "page", "pages"))
            }
            PageOp::Images => {
                let count = p::extract_images(src, password, out)?.len() as u32;
                if count == 0 {
                    return Err("this PDF has no pictures".into());
                }
                format!("Saved {}", n(count as usize, "picture", "pictures"))
            }
        })
    }

    fn signer_of(&self, key_file: &Path, password: &str) -> Result<(String, String), String> {
        let bytes = std::fs::read(key_file).map_err(|e| e.to_string())?;
        let key = kitab_sign::sign::load_pfx(&bytes, password)?;
        Ok((key.name(), key.subject()))
    }

    fn sign_pdf(
        &self,
        src: &Path,
        req: &kitab_ui::engine::SignRequest,
        out: &Path,
    ) -> Result<(), String> {
        if out == src {
            return Err("choose a different file name than the original".into());
        }
        let bytes = std::fs::read(&req.key_file).map_err(|e| e.to_string())?;
        let key = kitab_sign::sign::load_pfx(&bytes, &req.password)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let stamp = kitab_sign::format_unix(now);
        let digits: String = stamp.chars().filter(char::is_ascii_digit).collect();
        let taken = kitab_mupdf::sigs::signed_fields(src, None)
            .map(|f| f.len())
            .unwrap_or(0);
        let mut lines = vec![format!("Digitally signed by {}", key.name()), stamp.clone()];
        if let Some(r) = &req.reason {
            lines.push(format!("Reason: {r}"));
        }
        let new = kitab_mupdf::sigs::NewSignature {
            field: format!("Signature{}", taken + 1),
            page: req.page,
            rect: req.rect,
            lines,
            name: Some(key.name()),
            reason: req.reason.clone(),
            location: req.location.clone(),
            when: format!("D:{digits}00Z"),
        };
        let mut pdf = kitab_mupdf::sigs::prepare_signature(src, &new)?;
        kitab_sign::sign::fill(
            &mut pdf,
            kitab_mupdf::sigs::RANGE_MARK,
            kitab_mupdf::sigs::SIG_ROOM,
            &key,
            now,
        )?;
        let tmp = out.with_extension("pdf.kitab-tmp");
        std::fs::write(&tmp, &pdf).map_err(|e| format!("could not write: {e}"))?;
        std::fs::rename(&tmp, out).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("could not save: {e}")
        })
    }

    fn trusted_certs(&self) -> Vec<kitab_ui::engine::TrustedCert> {
        trust_dir()
            .map(|d| kitab_sign::store::list(&d))
            .unwrap_or_default()
            .into_iter()
            .map(|t| kitab_ui::engine::TrustedCert {
                subject: t.subject,
                fingerprint: t.fingerprint,
                path: t.path,
            })
            .collect()
    }

    fn trust_cert(&self, file: &Path) -> Result<Vec<String>, String> {
        let dir = trust_dir().ok_or("Kitab has no data folder")?;
        let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
        kitab_sign::store::add(&dir, &bytes)
    }

    fn untrust_cert(&self, path: &Path) -> Result<(), String> {
        let dir = trust_dir().ok_or("Kitab has no data folder")?;
        kitab_sign::store::remove(&dir, path)
    }

    fn set_password(
        &self,
        src: &Path,
        password: Option<&str>,
        new_password: Option<&str>,
        out: &Path,
    ) -> Result<(), String> {
        kitab_mupdf::tools::set_password(src, password, new_password, out)
    }

    fn merge(&self, inputs: &[(PathBuf, Option<String>)], out: &Path) -> Result<u32, String> {
        kitab_mupdf::tools::merge(inputs, out)
    }

    fn images_to_pdf(&self, inputs: &[PathBuf], out: &Path) -> Result<u32, String> {
        kitab_mupdf::tools::images_to_pdf(inputs, out)
    }

    fn export_document(
        &self,
        src: &Path,
        password: Option<&str>,
        kind: kitab_ui::ExportKind,
        out: &Path,
    ) -> Result<kitab_ui::Exported, String> {
        export_document(src, password, kind, out)
    }

    fn rendering(&self) -> bool {
        self.engine.rendering()
    }

    fn release_extra(&self, doc: DocHandle) {
        let id = self.ids.lock().ok().and_then(|ids| ids.get(&doc).copied());
        if let Some(id) = id {
            self.engine.release_helpers(id);
        }
    }

    fn close(&self, doc: DocHandle) {
        let id = self.ids.lock().ok().and_then(|mut ids| ids.remove(&doc));
        if let Some(id) = id {
            self.engine.close(id);
        }
    }
}

// ── library ─────────────────────────────────────────────────────────────

/// The last chunk of every complete PNG file (IEND and its CRC).
const PNG_END: &[u8] = &[b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82];

type Job = Box<dyn FnOnce(&mut IoState) + Send>;

struct IoState {
    store: Option<Store>,
    /// The session this run writes to; begun lazily, after the previous one was read.
    session: Option<SessionId>,
    /// Why the database didn't open, in words for the user.
    problem: Option<String>,
}

/// The library on an io thread that owns SQLite. If the database can't be
/// opened, every call answers as if the library were empty.
pub struct StoreLibrary {
    jobs: Mutex<Sender<Job>>,
}

impl StoreLibrary {
    /// Starts the io thread; the database opens there, off the start-up path.
    pub fn start(db_path: Option<PathBuf>) -> Arc<Self> {
        let (tx, rx) = channel::<Job>();
        let _ = std::thread::Builder::new()
            .name("kitab-io".into())
            .spawn(move || {
                let mut problem = None;
                let store = db_path.and_then(|p| match Store::open(&p) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        log::warn!("library database unavailable: {e}");
                        problem = Some(match e {
                            kitab_store::Error::SchemaTooNew { .. } => "Your library was saved by a newer Kitab, so this one can't read it. Nothing is lost: update Kitab to see it again.".to_string(),
                            e => format!("Kitab couldn't open your library ({e}). Home, bookmarks and reading places won't be kept this time."),
                        });
                        None
                    }
                });
                let mut state = IoState {
                    store,
                    session: None,
                    problem,
                };
                while let Ok(job) = rx.recv() {
                    job(&mut state);
                }
            });
        Arc::new(Self {
            jobs: Mutex::new(tx),
        })
    }

    /// Run `f` on the io thread and wait for its answer (callers are background tasks).
    fn call<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut IoState) -> R + Send + 'static,
    ) -> Option<R> {
        let (tx, rx) = channel();
        let job: Job = Box::new(move |s| {
            let _ = tx.send(f(s));
        });
        self.jobs.lock().ok()?.send(job).ok()?;
        rx.recv().ok()
    }

    /// Queue `f` on the io thread without waiting for it. Jobs run in the
    /// order they're queued, so a later [`Self::call`] waits for this one.
    fn post(&self, f: impl FnOnce(&mut IoState) + Send + 'static) {
        if let Ok(jobs) = self.jobs.lock() {
            let _ = jobs.send(Box::new(f));
        }
    }
}

fn write_state(s: &mut IoState, path: &Path, state: &ReadingState) -> Option<()> {
    let store = s.store.as_mut()?;
    let doc = store.document_by_path(path).ok().flatten()?;
    store.save_reading_state(doc.id, state).ok()
}

fn write_session(s: &mut IoState, tabs: &[SessionTab]) -> Option<()> {
    let store = s.store.as_mut()?;
    let session = match s.session {
        Some(id) => id,
        None => {
            let id = store.begin_session().ok()?;
            s.session = Some(id);
            id
        }
    };
    let records: Vec<TabRecord> = tabs
        .iter()
        .filter_map(|t| {
            let doc = store.document_by_path(&t.path).ok().flatten()?;
            Some(TabRecord {
                document_id: doc.id,
                pinned: t.pinned,
                active: t.active,
                scroll: None,
            })
        })
        .collect();
    store.save_session_tabs(session, &records).ok()
}

/// A file found at `to` that was at `from`: the folder that moved, as the
/// part both paths end in taken off each (`/old/books/a.pdf` found at
/// `/new/books/a.pdf`: `/old` moved to `/new`). `None` when the file was
/// renamed, or nothing but its name is shared and it stayed in a folder of
/// the same name.
fn moved_folder(from: &Path, to: &Path) -> Option<(PathBuf, PathBuf)> {
    let a: Vec<_> = from.components().collect();
    let b: Vec<_> = to.components().collect();
    let shared = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    // The file name at least, and a folder left on each side.
    if shared == 0 || shared >= a.len() || shared >= b.len() {
        return None;
    }
    let old: PathBuf = a[..a.len() - shared].iter().collect();
    let new: PathBuf = b[..b.len() - shared].iter().collect();
    (old != new).then_some((old, new))
}

/// The most files one scan of the watched folders looks at, and how deep.
const SCAN_FILES: usize = 20_000;
const SCAN_DEPTH: u32 = 8;

/// Documents Kitab opens under `dir` (not image files, not hidden folders).
/// A plain `.zip` counts when it's a zip of pictures, a comic by another
/// name (GitHub #10); a `.rar` or `.7z` can't be looked into cheaply, so
/// it's left out.
fn walk_documents(dir: &Path, depth: u32, out: &mut Vec<(PathBuf, kitab_core::Format)>) {
    if depth > SCAN_DEPTH || out.len() >= SCAN_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let hidden = path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'));
        let Ok(kind) = e.file_type() else { continue };
        if hidden || kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            walk_documents(&path, depth + 1, out);
        } else if let Some(format) = document_format(&path) {
            out.push((path, format));
            if out.len() >= SCAN_FILES {
                return;
            }
        }
    }
}

/// The format a folder scan takes the file at `path` to be, if it's a book.
fn document_format(path: &Path) -> Option<kitab_core::Format> {
    let ext = path.extension()?.to_string_lossy();
    let format = kitab_core::Format::from_extension(&ext)?;
    if !format.is_book() {
        return None;
    }
    if kitab_core::Format::is_plain_archive(&ext)
        && !(ext.eq_ignore_ascii_case("zip") && kitab_core::archive::zip_is_pictures(path))
    {
        return None;
    }
    Some(format)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// The title to show: the file's own, unless it's garbled (legacy fonts,
/// stored before those were dropped) or a placeholder ("untitled"); then
/// the file name.
fn title_or_name(title: Option<String>, path: &Path) -> String {
    title
        .filter(|t| kitab_core::meaningful(t).is_some())
        .unwrap_or_else(|| file_name(path))
}

/// The line under a card's title: the author, unless it's a placeholder
/// ("anonymous"); without one, the file name, when the title isn't it.
fn author_or_name(author: Option<String>, title: &str, path: &Path) -> Option<String> {
    if let Some(a) = author.filter(|a| kitab_core::meaningful(a).is_some()) {
        return Some(a);
    }
    let name = file_name(path);
    (!name.is_empty() && name != title).then_some(name)
}

impl StoreLibrary {
    /// The document row for `path`, if the library knows it.
    fn doc_id(store: &kitab_store::Store, path: &Path) -> Option<kitab_store::DocumentId> {
        store.document_by_path(path).ok().flatten().map(|d| d.id)
    }

    /// Put the documents `found` in a folder in collection `id`, adding
    /// the ones the library doesn't know yet. Returns how many are in it.
    fn collect_found(&self, mut found: Vec<(PathBuf, kitab_core::Format)>, id: i64) -> usize {
        found.sort_by(|a, b| a.0.cmp(&b.0));
        // Known files keep their row (and title); new ones are read for
        // their identity here, off the io thread, like a folder scan.
        let known: Vec<bool> = {
            let paths: Vec<PathBuf> = found.iter().map(|(p, _)| p.clone()).collect();
            self.call(move |s| {
                let store = s.store.as_ref()?;
                Some(
                    paths
                        .iter()
                        .map(|p| store.document_by_path(p).ok().flatten().is_some())
                        .collect(),
                )
            })
            .flatten()
            .unwrap_or_default()
        };
        if known.len() != found.len() {
            return 0;
        }
        let docs: Vec<_> = found
            .into_iter()
            .zip(known)
            .filter_map(|((p, f), known)| {
                if known {
                    Some((p, f, None))
                } else {
                    kitab_store::identify(&p).ok().map(|i| (p, f, Some(i)))
                }
            })
            .collect();
        self.call(move |s| {
            let store = s.store.as_mut()?;
            let mut n = 0;
            for (path, format, ident) in docs {
                let doc = match ident {
                    None => Self::doc_id(store, &path),
                    Some(ident) => {
                        let mut meta = kitab_store::DocMeta::new(format);
                        meta.title = path.file_stem().map(|s| s.to_string_lossy().to_string());
                        store.upsert_document(&ident, &path, &meta).ok()
                    }
                };
                if let Some(doc) = doc
                    && store
                        .set_in_collection(kitab_store::CollectionId(id), doc, true)
                        .is_ok()
                {
                    n += 1;
                }
            }
            Some(n)
        })
        .flatten()
        .unwrap_or(0)
    }

    /// The documents under `old` whose files are gone but are at the same
    /// place under `new`: where each goes. The files are looked at here,
    /// off the io thread.
    fn folder_moves(&self, old: &Path, new: &Path) -> Vec<(kitab_store::DocumentId, PathBuf)> {
        let folder = old.to_path_buf();
        let docs = self
            .call(move |s| s.store.as_ref()?.documents_under(&folder).ok())
            .flatten()
            .unwrap_or_default();
        docs.into_iter()
            .filter_map(|(id, path)| {
                let to = new.join(path.strip_prefix(old).ok()?);
                (!path.exists() && to.is_file()).then_some((id, to))
            })
            .collect()
    }

    /// The files of collection `id`'s documents.
    fn collection_paths(&self, id: kitab_store::CollectionId) -> Vec<PathBuf> {
        self.call(move |s| s.store.as_ref()?.collection_paths(id).ok())
            .flatten()
            .unwrap_or_default()
    }
}

impl Library for StoreLibrary {
    fn marks(&self, path: &Path) -> Vec<(i64, kitab_core::Mark)> {
        let path = path.to_path_buf();
        self.call(move |s| {
            let store = s.store.as_ref()?;
            let id = Self::doc_id(store, &path)?;
            let marks = store.marks(id).ok()?;
            Some(marks.into_iter().map(|(m, mark)| (m.0, mark)).collect())
        })
        .flatten()
        .unwrap_or_default()
    }

    fn add_mark(&self, path: &Path, mark: kitab_core::Mark) -> Option<i64> {
        let path = path.to_path_buf();
        self.call(move |s| {
            let store = s.store.as_mut()?;
            let id = Self::doc_id(store, &path)?;
            store.add_mark(id, &mark).ok().map(|m| m.0)
        })
        .flatten()
    }

    fn needs_text(&self, path: &Path, mtime: i64) -> bool {
        let path = path.to_path_buf();
        self.call(move |s| {
            let store = s.store.as_ref()?;
            let id = Self::doc_id(store, &path)?;
            Some(store.text_indexed(id).ok()? != Some(mtime))
        })
        .flatten()
        .unwrap_or(false)
    }

    fn index_text(&self, path: &Path, mtime: i64, pages: Vec<String>) {
        let path = path.to_path_buf();
        let _ = self.call(move |s| {
            let store = s.store.as_mut()?;
            let id = Self::doc_id(store, &path)?;
            store.index_text(id, mtime, &pages).ok()
        });
    }

    fn search(&self, query: &str, limit: usize) -> Vec<kitab_ui::LibraryHit> {
        let query = query.to_string();
        self.call(move |s| {
            let store = s.store.as_ref()?;
            // Books by title, author or file name first (opened or not),
            // then pages whose text has the words.
            let names = store
                .search_names(&query, limit.min(20))
                .unwrap_or_default();
            let mut out: Vec<kitab_ui::LibraryHit> = names
                .into_iter()
                .filter_map(|id| {
                    let doc = store.document(id).ok()??;
                    let file = doc
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let snippet = match &doc.author {
                        Some(a) if !a.trim().is_empty() => format!("{a} · {file}"),
                        _ => file,
                    };
                    Some(kitab_ui::LibraryHit {
                        title: title_or_name(doc.title.clone(), &doc.path),
                        path: doc.path,
                        format: doc.format,
                        page: None,
                        snippet,
                    })
                })
                .collect();
            let rest = limit.saturating_sub(out.len());
            let hits = store.search_text(&query, rest).unwrap_or_default();
            out.extend(hits.into_iter().filter_map(|h| {
                let doc = store.document(h.document_id).ok()??;
                Some(kitab_ui::LibraryHit {
                    title: title_or_name(doc.title.clone(), &doc.path),
                    path: doc.path,
                    format: doc.format,
                    page: Some(h.page),
                    snippet: h.snippet,
                })
            }));
            Some(out)
        })
        .flatten()
        .unwrap_or_default()
    }

    fn add_reading(&self, path: &Path, day: &str, seconds: i64) {
        let (path, day) = (path.to_path_buf(), day.to_string());
        let _ = self.call(move |s| {
            let store = s.store.as_mut()?;
            let id = Self::doc_id(store, &path)?;
            store.add_reading(id, &day, seconds).ok()
        });
    }

    fn reading_stats(&self, today: &str) -> Option<kitab_ui::StatsView> {
        let today = today.to_string();
        self.call(move |s| {
            let store = s.store.as_ref()?;
            let st = store.reading_stats(&today, 28).ok()?;
            let top = st
                .top
                .iter()
                .filter_map(|(id, secs)| {
                    let doc = store.document(*id).ok()??;
                    Some((title_or_name(doc.title.clone(), &doc.path), doc.path, *secs))
                })
                .collect();
            Some(kitab_ui::StatsView {
                today_seconds: st.today_seconds,
                week_seconds: st.week_seconds,
                streak_days: st.streak_days,
                longest_streak: st.longest_streak,
                recent_days: st.recent_days,
                top,
                indexed: store.indexed_count().unwrap_or(0),
            })
        })
        .flatten()
    }

    fn bookmarks(&self, path: &Path) -> Vec<(i64, u32, String)> {
        let path = path.to_path_buf();
        self.call(move |s| {
            let store = s.store.as_ref()?;
            let id = Self::doc_id(store, &path)?;
            let rows = store.bookmarks(id).ok()?;
            Some(
                rows.into_iter()
                    .map(|b| {
                        let kitab_core::Locator::Fixed { page, .. } = b.locator;
                        (b.id.0, page, b.title)
                    })
                    .collect(),
            )
        })
        .flatten()
        .unwrap_or_default()
    }

    fn add_bookmark(&self, path: &Path, page: u32, title: &str) -> Option<i64> {
        let (path, title) = (path.to_path_buf(), title.to_string());
        self.call(move |s| {
            let store = s.store.as_mut()?;
            let id = Self::doc_id(store, &path)?;
            let at = kitab_core::Locator::Fixed {
                page,
                x: 0.0,
                y: 0.0,
            };
            store.add_bookmark(id, &at, &title).ok().map(|b| b.0)
        })
        .flatten()
    }

    fn remove_bookmark(&self, id: i64) {
        let _ = self.call(move |s| {
            let store = s.store.as_mut()?;
            store.remove_bookmark(kitab_store::BookmarkId(id)).ok()
        });
    }

    fn delete_mark(&self, id: i64) {
        let _ = self.call(move |s| {
            let store = s.store.as_mut()?;
            store.delete_mark(kitab_store::MarkId(id)).ok()
        });
    }

    fn clear_history(&self) -> bool {
        // Covers show what was read too; they're drawn again when needed.
        if let Some(dir) = kitab_os::data_dir() {
            let _ = std::fs::remove_dir_all(dir.join("covers"));
        }
        self.call(|s| s.store.as_mut()?.clear_history().ok())
            .flatten()
            .is_some()
    }

    fn optimize(&self) -> Option<(u64, u64)> {
        self.call(|s| s.store.as_mut()?.optimize().ok()).flatten()
    }

    fn size_bytes(&self) -> Option<u64> {
        self.call(|s| s.store.as_ref()?.size_bytes().ok()).flatten()
    }

    fn clear_marks(&self, path: &Path) {
        let path = path.to_path_buf();
        let _ = self.call(move |s| {
            let store = s.store.as_mut()?;
            let id = Self::doc_id(store, &path)?;
            store.clear_marks(id).ok()
        });
    }

    fn opened(&self, path: &Path, info: &DocInfo, mark: bool) -> Option<ReadingState> {
        let (path, meta) = (path.to_path_buf(), DocMeta::from(info));
        self.call(move |s| {
            let store = s.store.as_mut()?;
            let identity = kitab_store::identify(&path).ok()?;
            let id = store.upsert_document(&identity, &path, &meta).ok()?;
            let _ = store.set_description(id, &meta);
            if mark {
                let _ = store.mark_opened(id);
            }
            store.reading_state(id).ok().flatten()
        })
        .flatten()
    }

    fn mark_opened(&self, path: &Path) {
        let path = path.to_path_buf();
        self.post(move |s| {
            if let Some(store) = s.store.as_mut()
                && let Some(id) = Self::doc_id(store, &path)
            {
                let _ = store.mark_opened(id);
            }
        });
    }

    fn save_state(&self, path: &Path, state: ReadingState) {
        let path = path.to_path_buf();
        let _ = self.call(move |s| write_state(s, &path, &state));
    }

    fn shelf(&self, kind: kitab_ui::ShelfKind, sort: kitab_ui::ShelfSort) -> Vec<RecentItem> {
        use kitab_store::{Shelf, ShelfOrder};
        use kitab_ui::ShelfSort as S;
        let order = match sort {
            S::Opened => ShelfOrder::Opened,
            S::Title => ShelfOrder::Title,
            S::FileName => ShelfOrder::FileName,
            S::Added => ShelfOrder::Added,
            S::Modified => ShelfOrder::Modified,
        };
        use kitab_ui::ShelfKind as K;
        let shelf = match kind {
            K::Recent => return self.recent(kitab_store::MAX_SHELF),
            // Grouped in the UI from All (`shell/series.rs`).
            K::Series => return Vec::new(),
            K::All => Shelf::All,
            K::Favourites => Shelf::Favourites,
            K::InProgress => Shelf::InProgress,
            K::Finished => Shelf::Finished,
            K::Collection(id) => Shelf::Collection(kitab_store::CollectionId(id)),
        };
        let items: Vec<RecentItem> = self
            .call(move |s| {
                let store = s.store.as_ref()?;
                Some(
                    store
                        .shelf_sorted(shelf, order)
                        .ok()?
                        .into_iter()
                        .map(|e| {
                            let title = title_or_name(e.title, &e.path);
                            RecentItem {
                                author: author_or_name(e.author, &title, &e.path),
                                title,
                                missing: e.missing,
                                path: e.path,
                                format: e.format,
                                progress: e.progress.unwrap_or(0.0),
                                last_opened_ms: e.last_opened_at,
                                favourite: e.favourite,
                                finished: e.finished,
                            }
                        })
                        .collect(),
                )
            })
            .flatten()
            .unwrap_or_default();
        // The files are checked by Home afterwards (kitab_ui::missing_paths).
        items
    }

    fn library_size(&self) -> usize {
        self.call(|s| s.store.as_ref()?.document_count().ok())
            .flatten()
            .unwrap_or(0)
    }

    fn collections(&self) -> Vec<kitab_ui::CollectionInfo> {
        self.call(|s| {
            let store = s.store.as_ref()?;
            Some(
                store
                    .collections()
                    .ok()?
                    .into_iter()
                    .map(|c| kitab_ui::CollectionInfo {
                        id: c.id.0,
                        name: c.name,
                        count: c.count,
                        synced: c.synced,
                    })
                    .collect(),
            )
        })
        .flatten()
        .unwrap_or_default()
    }

    fn create_collection(&self, name: &str) -> Option<i64> {
        let name = name.to_string();
        self.call(move |s| s.store.as_mut()?.create_collection(&name).ok().map(|c| c.0))
            .flatten()
    }

    fn rename_collection(&self, id: i64, name: &str) -> bool {
        let name = name.to_string();
        self.call(move |s| {
            s.store
                .as_mut()?
                .rename_collection(kitab_store::CollectionId(id), &name)
                .ok()
        })
        .flatten()
        .is_some()
    }

    fn delete_collection(&self, id: i64) {
        let _ = self.call(move |s| {
            s.store
                .as_mut()?
                .delete_collection(kitab_store::CollectionId(id))
                .ok()
        });
    }

    fn set_in_collection(&self, id: i64, path: &Path, inside: bool) {
        let path = path.to_path_buf();
        let _ = self.call(move |s| {
            let store = s.store.as_mut()?;
            let doc = Self::doc_id(store, &path)?;
            store
                .set_in_collection(kitab_store::CollectionId(id), doc, inside)
                .ok()
        });
    }

    fn forget(&self, path: &Path) -> bool {
        let path = path.to_path_buf();
        self.call(move |s| {
            let store = s.store.as_mut()?;
            let doc = store.document_by_path(&path).ok()??;
            store.forget_document(doc.id).ok()
        })
        .flatten()
        .is_some()
    }

    fn relocate(&self, from: &Path, to: &Path) -> bool {
        let (from, to) = (from.to_path_buf(), to.to_path_buf());
        self.call(move |s| {
            let store = s.store.as_mut()?;
            let doc = store.document_by_path(&from).ok()??;
            store.relocate_document(doc.id, &to).ok()
        })
        .flatten()
        .unwrap_or(false)
    }

    fn doc_flags(&self, path: &Path) -> Option<(bool, Vec<i64>)> {
        let path = path.to_path_buf();
        self.call(move |s| {
            let store = s.store.as_ref()?;
            let doc = Self::doc_id(store, &path)?;
            let fav = store.is_favourite(doc).ok()?;
            let cs = store
                .collections_of(doc)
                .ok()?
                .into_iter()
                .map(|c| c.0)
                .collect();
            Some((fav, cs))
        })
        .flatten()
    }

    fn set_favourite(&self, path: &Path, favourite: bool) {
        let path = path.to_path_buf();
        let _ = self.call(move |s| {
            let store = s.store.as_mut()?;
            let doc = Self::doc_id(store, &path)?;
            store.set_favourite(doc, favourite).ok()
        });
    }

    fn set_finished(&self, path: &Path, finished: bool) {
        let path = path.to_path_buf();
        let _ = self.call(move |s| {
            let store = s.store.as_mut()?;
            let doc = Self::doc_id(store, &path)?;
            store.set_finished(doc, finished).ok()
        });
    }

    fn cover(&self, path: &Path, size: u32) -> Option<Vec<u8>> {
        use std::hash::{Hash, Hasher};
        // Not on the store's thread: drawing a page takes a while.
        let meta = std::fs::metadata(path).ok()?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (path, modified, meta.len(), size).hash(&mut h);
        let dir = kitab_os::data_dir()?.join("covers");
        let file = dir.join(format!("{:016x}.png", h.finish()));
        if let Ok(png) = std::fs::read(&file) {
            // A file cut short (a crash mid-write) would fail to show for
            // good: drawn again instead.
            if png.ends_with(PNG_END) {
                return Some(png);
            }
            let _ = std::fs::remove_file(&file);
        }
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        let thumb = if kitab_core::Format::from_extension(&ext) == Some(kitab_core::Format::Image) {
            kitab_thumb::picture(path, size)
        } else {
            kitab_thumb::render(kitab_thumb::Source::Path(path), &ext, size)
        };
        let png = thumb.ok()?.to_png().ok()?;
        if std::fs::create_dir_all(&dir).is_ok() {
            let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
            if std::fs::write(&tmp, &png).is_ok() && std::fs::rename(&tmp, &file).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
        Some(png)
    }

    fn watched_folders(&self) -> Vec<PathBuf> {
        self.call(|s| s.store.as_ref()?.watched_folders().ok())
            .flatten()
            .unwrap_or_default()
    }

    fn watch_folder(&self, path: &Path) {
        let path = path.to_path_buf();
        let _ = self.call(move |s| s.store.as_mut()?.watch_folder(&path).ok());
    }

    fn unwatch_folder(&self, path: &Path) -> usize {
        let path = path.to_path_buf();
        self.call(move |s| s.store.as_mut()?.unwatch_folder(&path).ok())
            .flatten()
            .unwrap_or(0)
    }

    fn scan_watched(&self) -> u32 {
        let folders = self.watched_folders();
        // Walk off the io thread; only the new files go to the store.
        let mut found = Vec::new();
        for f in folders {
            walk_documents(&f, 0, &mut found);
        }
        // Which are new (on the io thread, a lookup each), then their
        // identity (reading the files, here), then one write.
        let unknown: Vec<(PathBuf, kitab_core::Format)> = self
            .call(move |s| {
                let store = s.store.as_ref()?;
                Some(
                    found
                        .into_iter()
                        .filter(|(p, _)| store.document_by_path(p).ok().flatten().is_none())
                        .collect(),
                )
            })
            .flatten()
            .unwrap_or_default();
        let new: Vec<_> = unknown
            .into_iter()
            .filter_map(|(p, f)| kitab_store::identify(&p).ok().map(|i| (p, f, i)))
            .collect();
        self.call(move |s| {
            let store = s.store.as_mut()?;
            let mut added = 0u32;
            for (path, format, ident) in new {
                let mut meta = kitab_store::DocMeta::new(format);
                meta.title = path.file_stem().map(|s| s.to_string_lossy().to_string());
                if store.upsert_document(&ident, &path, &meta).is_ok() {
                    added += 1;
                }
            }
            Some(added)
        })
        .flatten()
        .unwrap_or(0)
    }

    fn collect_folder(&self, dir: &Path, id: i64) -> usize {
        let mut found = Vec::new();
        walk_documents(dir, 0, &mut found);
        let n = self.collect_found(found, id);
        let dir = dir.to_path_buf();
        let _ = self.call(move |s| {
            s.store
                .as_mut()?
                .follow_folder(kitab_store::CollectionId(id), &dir)
                .ok()
        });
        n
    }

    fn collection_folders(&self, id: i64) -> Vec<PathBuf> {
        self.call(move |s| {
            s.store
                .as_ref()?
                .collection_folders(kitab_store::CollectionId(id))
                .ok()
        })
        .flatten()
        .unwrap_or_default()
    }

    fn unfollow_folders(&self, id: i64) {
        let _ = self.call(move |s| {
            s.store
                .as_mut()?
                .unfollow_folders(kitab_store::CollectionId(id))
                .ok()
        });
    }

    fn back_up(&self, to: &Path) -> Result<(), String> {
        let dir = kitab_os::data_dir().ok_or("Kitab has no data folder to back up.")?;
        let copy = dir.join(format!("backup-{}.sqlite3", std::process::id()));
        let _ = std::fs::remove_file(&copy);
        let target = copy.clone();
        let made = self
            .call(move |s| s.store.as_ref().map(|st| st.backup_into(&target)))
            .flatten()
            .ok_or("There's no library to back up.")?;
        let result = made
            .map_err(|e| format!("Kitab couldn't copy the library: {e}"))
            .and_then(|()| {
                crate::backup::write(to, &dir, &copy)
                    .map(|_| ())
                    .map_err(|e| format!("Kitab couldn't write the backup: {e}"))
            });
        let _ = std::fs::remove_file(&copy);
        result
    }

    fn stage_restore(&self, from: &Path) -> Result<kitab_ui::RestoreInfo, String> {
        let dir = kitab_os::data_dir().ok_or("Kitab has no data folder to restore into.")?;
        let staged = crate::backup::stage(from, &dir)?;
        Ok(kitab_ui::RestoreInfo {
            created_ms: staged.manifest.created_ms,
            version: staged.manifest.app_version,
            documents: staged.documents,
            moved_home: staged.moved_home,
        })
    }

    fn cancel_restore(&self) {
        if let Some(dir) = kitab_os::data_dir() {
            crate::backup::cancel(&dir);
        }
    }

    fn moved_with(&self, from: &Path, to: &Path) -> Option<(PathBuf, PathBuf, usize)> {
        let (old, new) = moved_folder(from, to)?;
        let n = self.folder_moves(&old, &new).len();
        (n > 0).then_some((old, new, n))
    }

    fn move_folder(&self, old: &Path, new: &Path) -> usize {
        let moves = self.folder_moves(old, new);
        let (old, new) = (old.to_path_buf(), new.to_path_buf());
        self.call(move |s| {
            let store = s.store.as_mut()?;
            let n = store.move_documents(&moves).ok()?;
            store.move_folder_refs(&old, &new).ok()?;
            Some(n)
        })
        .flatten()
        .unwrap_or(0)
    }

    fn sync_collections(&self) -> kitab_ui::SyncReport {
        let mut report = kitab_ui::SyncReport::default();
        let synced = self
            .call(|s| s.store.as_ref()?.synced_collections().ok())
            .flatten()
            .unwrap_or_default();
        report.collections = synced.len();
        for (id, folders) in synced {
            let before = self.collection_paths(id);
            for folder in folders {
                // Not there (an unplugged drive, an offline share): leave
                // the collection as it is, rather than empty it.
                if !folder.is_dir() {
                    report.offline.push(folder);
                    continue;
                }
                let mut found = Vec::new();
                walk_documents(&folder, 0, &mut found);
                self.collect_found(found, id.0);
                // Only files that are gone leave: ones the walk passes by
                // (a .rar, a hidden or very deep folder) that were put in
                // by hand stay.
                let gone: Vec<PathBuf> = before
                    .iter()
                    .filter(|p| p.starts_with(&folder) && !p.exists())
                    .cloned()
                    .collect();
                if !gone.is_empty() {
                    report.removed += self
                        .call(move |s| s.store.as_mut()?.remove_from_collection(id, &gone).ok())
                        .flatten()
                        .unwrap_or(0);
                }
            }
            let after = self.collection_paths(id);
            let before: std::collections::HashSet<&PathBuf> = before.iter().collect();
            report.added += after.iter().filter(|p| !before.contains(p)).count();
        }
        report
    }

    fn recent(&self, limit: usize) -> Vec<RecentItem> {
        self.call(move |s| {
            let store = s.store.as_ref()?;
            let entries = store.recent(limit).ok()?;
            Some(
                entries
                    .into_iter()
                    .map(|e| {
                        let title = title_or_name(e.title, &e.path);
                        RecentItem {
                            author: author_or_name(e.author, &title, &e.path),
                            title,
                            path: e.path,
                            format: e.format,
                            progress: e.progress.unwrap_or(0.0),
                            last_opened_ms: e.last_opened_at,
                            missing: e.missing,
                            favourite: e.favourite,
                            finished: e.finished,
                        }
                    })
                    .collect(),
            )
        })
        .flatten()
        .unwrap_or_default()
    }

    fn save_session(&self, tabs: Vec<SessionTab>) {
        let _ = self.call(move |s| write_session(s, &tabs));
    }

    fn save_on_quit(&self, states: Vec<(PathBuf, ReadingState)>, tabs: Option<Vec<SessionTab>>) {
        self.post(move |s| {
            for (path, state) in &states {
                write_state(s, path, state);
            }
            if let Some(tabs) = tabs {
                write_session(s, &tabs);
            }
        });
    }

    fn problem(&self) -> Option<String> {
        self.call(|s| s.problem.clone()).flatten()
    }

    fn end_session(&self) {
        let _ = self.call(move |s| {
            let (store, id) = (s.store.as_mut()?, s.session?);
            store.end_session_cleanly(id).ok()
        });
    }

    fn renamed(&self, old: &Path, new: &Path) -> bool {
        let Ok(identity) = kitab_store::identify(new) else {
            return false;
        };
        let (old, new) = (old.to_path_buf(), new.to_path_buf());
        self.call(move |s| s.store.as_ref()?.same_document(&old, &identity, &new).ok())
            .flatten()
            .unwrap_or(false)
    }

    fn last_session(&self) -> Vec<SessionTab> {
        self.call(move |s| {
            let last = s.store.as_ref()?.last_session().ok().flatten()?;
            Some(
                last.tabs
                    .into_iter()
                    .map(|t| SessionTab {
                        path: t.path,
                        active: t.tab.active,
                        pinned: t.tab.pinned,
                    })
                    .collect(),
            )
        })
        .flatten()
        .unwrap_or_default()
    }
}

/// Export as Markdown or text (File menu): pictures go to `<name>_images/`
/// beside a Markdown file, linked relatively, and the folder is removed again
/// when there were none. Written next to `out` first, then renamed, so a
/// failure leaves no half file.
fn export_document(
    src: &Path,
    password: Option<&str>,
    kind: kitab_ui::ExportKind,
    out: &Path,
) -> Result<kitab_ui::Exported, String> {
    use kitab_mupdf::export::{ImageOut, MarkdownOptions, to_markdown, to_text};
    if same_path(src, out) {
        return Err("choose a different file name than the original".into());
    }
    let is_markdown_source = src
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"));
    let done = if is_markdown_source {
        // Markdown is already Markdown (and already text): a copy.
        let text =
            std::fs::read_to_string(src).map_err(|e| format!("could not read the file: {e}"))?;
        kitab_mupdf::export::Exported {
            text,
            pages: 1,
            images: 0,
        }
    } else {
        match kind {
            kitab_ui::ExportKind::Text => to_text(src, password, None)?,
            kitab_ui::ExportKind::Markdown => {
                let stem = out
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "document".into());
                let folder = format!("{stem}_images");
                let dir = out.with_file_name(&folder);
                let opts = MarkdownOptions {
                    pages: None,
                    images: Some(ImageOut {
                        dir: dir.clone(),
                        link_prefix: format!("{folder}/"),
                    }),
                    page_markers: false,
                };
                let done = to_markdown(src, password, &opts)?;
                if done.images == 0 {
                    // Created for nothing (a text-only document).
                    let _ = std::fs::remove_dir(&dir);
                }
                done
            }
        }
    };
    let tmp = out.with_extension("kitab-tmp");
    std::fs::write(&tmp, done.text.as_bytes())
        .map_err(|e| format!("could not write the file: {e}"))?;
    std::fs::rename(&tmp, out).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("could not save the file: {e}")
    })?;
    Ok(kitab_ui::Exported {
        pages: done.pages,
        images: done.images,
    })
}

/// Whether `a` and `b` are the same file (the export would replace its source).
fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pdf(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/pdf")
            .join(name)
    }

    /// File › Export as Markdown / text, as the app runs it: the file is
    /// written, pictures land in `<name>_images/` and are linked from the
    /// Markdown, a text-only export leaves no empty folder, and the source
    /// can't be overwritten.
    #[test]
    fn export_writes_markdown_with_pictures_and_text() {
        let dir = std::env::temp_dir().join(format!("kitab-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let md = dir.join("outline.md");
        let done = export_document(
            &pdf("01-text-outline.pdf"),
            None,
            kitab_ui::ExportKind::Markdown,
            &md,
        )
        .unwrap();
        assert_eq!(done.pages, 40);
        assert!(
            std::fs::read_to_string(&md)
                .unwrap()
                .contains("# Chapter 1")
        );
        assert!(
            !dir.join("outline_images").exists(),
            "no pictures, no folder"
        );

        let md = dir.join("scans.md");
        let done = export_document(
            &pdf("10-scanned-and-images.pdf"),
            None,
            kitab_ui::ExportKind::Markdown,
            &md,
        )
        .unwrap();
        assert!(done.images > 0);
        let text = std::fs::read_to_string(&md).unwrap();
        assert!(text.contains("](scans_images/"), "{text}");
        assert_eq!(
            std::fs::read_dir(dir.join("scans_images")).unwrap().count() as u32,
            done.images
        );

        let txt = dir.join("outline.txt");
        export_document(
            &pdf("01-text-outline.pdf"),
            None,
            kitab_ui::ExportKind::Text,
            &txt,
        )
        .unwrap();
        assert!(
            std::fs::read_to_string(&txt)
                .unwrap()
                .contains("kitab-needle-07")
        );

        let src = pdf("01-text-outline.pdf");
        assert!(export_document(&src, None, kitab_ui::ExportKind::Text, &src).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Export as images, as the app runs it: "Original" draws a scanned page
    /// at the resolution it was scanned at (150 dpi here: 1240 x 1754
    /// pixels), a page that isn't a scan at 150 dpi, a fixed resolution
    /// scales from the page's size, and PNG and JPEG are what they say.
    #[test]
    fn export_images_draws_pages_at_their_resolution() {
        use kitab_ui::shell::export_images::{ImageKind, Resolution, page_picture};
        // A PNG's size, from its header.
        let size_of = |png: &[u8]| -> (u32, u32) {
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
            let be = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
            (be(16), be(20))
        };
        let engine = MupdfEngine::new();
        let (doc, info) = engine
            .open(&pdf("10-scanned-and-images.pdf"), None)
            .expect("fixture opens");
        let at = |page: u32, res: Resolution, kind: ImageKind| {
            page_picture(
                &engine,
                doc,
                page,
                info.page_sizes[page as usize],
                res,
                kind,
                85,
            )
            .unwrap()
        };
        let (w, h) = size_of(&at(0, Resolution::Original, ImageKind::Png));
        assert!(w.abs_diff(1240) <= 2 && h.abs_diff(1754) <= 2, "{w} x {h}");
        let (w, _) = size_of(&at(0, Resolution::Dpi(72), ImageKind::Png));
        assert!(w.abs_diff(595) <= 2, "{w}");
        let (w, _) = size_of(&at(1, Resolution::Original, ImageKind::Png));
        assert!(w.abs_diff(1240) <= 2, "{w}");
        let jpg = at(0, Resolution::Dpi(96), ImageKind::Jpeg);
        assert!(jpg.starts_with(&[0xFF, 0xD8, 0xFF]) && jpg.ends_with(&[0xFF, 0xD9]));
        engine.close(doc);
    }

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/pdf/01-text-outline.pdf")
    }

    /// The session saved after a document opened comes back on the next run,
    /// with its reading state (the shell saves again on `Opened` for this reason).
    #[test]
    fn session_and_state_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("kitab-adapters-{}", std::process::id()));
        // A reused process id must not find an earlier run's database.
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let db = dir.join("library.sqlite3");
        let path = fixture();
        let engine = MupdfEngine::new();
        let (h, info) = engine.open(&path, None).expect("fixture opens");

        let lib = StoreLibrary::start(Some(db.clone()));
        // Before the library has seen the document, a session can't name it.
        lib.save_session(vec![SessionTab {
            path: path.clone(),
            active: true,
            pinned: true,
        }]);
        assert!(lib.opened(&path, &info, true).is_none());
        lib.save_session(vec![SessionTab {
            path: path.clone(),
            active: true,
            pinned: true,
        }]);
        let state = ReadingState {
            locator: kitab_core::Locator::Fixed {
                page: 3,
                x: 0.0,
                y: 12.0,
            },
            zoom: kitab_core::ZoomMode::FitWidth,
            rotation: 0,
            progress: 0.1,
            spread: None,
            book: None,
        };
        lib.save_state(&path, state);
        lib.end_session();
        drop(lib);

        let lib = StoreLibrary::start(Some(db));
        assert_eq!(
            lib.last_session(),
            vec![SessionTab {
                path: path.clone(),
                active: true,
                pinned: true,
            }]
        );
        assert_eq!(lib.opened(&path, &info, true), Some(state));
        assert_eq!(lib.recent(10).len(), 1);
        engine.close(h);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// GitHub #215: a rename the store refuses says so, and one it takes too.
    #[test]
    fn renaming_a_collection_says_whether_it_was() {
        let dir = std::env::temp_dir().join(format!("kitab-adapters-215-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let lib = StoreLibrary::start(Some(dir.join("library.sqlite3")));
        let id = lib.create_collection("Work").unwrap();
        lib.create_collection("Home").unwrap();
        assert!(!lib.rename_collection(id, "home"));
        assert!(lib.collections().iter().any(|c| c.name == "Work"));
        assert!(lib.rename_collection(id, "Office"));
        assert!(lib.collections().iter().any(|c| c.name == "Office"));
        drop(lib);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// GitHub #94: a tab restored after Clear reading history reads its
    /// file without putting it back on Recent; turning to it does.
    #[test]
    fn a_restored_tab_stays_off_recent_until_turned_to() {
        let dir = std::env::temp_dir().join(format!("kitab-adapters-94-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let path = fixture();
        let engine = MupdfEngine::new();
        let (h, info) = engine.open(&path, None).expect("fixture opens");
        let lib = StoreLibrary::start(Some(dir.join("library.sqlite3")));

        let _ = lib.opened(&path, &info, true);
        assert_eq!(lib.recent(10).len(), 1);
        assert!(lib.clear_history());
        assert!(lib.recent(10).is_empty());

        // Kitab starts again and the tab comes back: still cleared.
        let _ = lib.opened(&path, &info, false);
        assert!(lib.recent(10).is_empty());
        // The user turns to the tab.
        lib.mark_opened(&path);
        assert_eq!(lib.recent(10).len(), 1);

        engine.close(h);
        drop(lib);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// GitHub #10: a folder's documents, known or new, all go into one
    /// collection; archives and other files in it don't, and nothing
    /// starts watching the folder.
    #[test]
    fn placeholder_titles_and_authors_give_way_to_the_file_name() {
        let p = Path::new("books/IT Audit.pdf");
        let t = title_or_name(Some("untitled".into()), p);
        assert_eq!(t, "IT Audit.pdf");
        // The title is already the file name: nothing under it.
        assert_eq!(author_or_name(Some("anonymous".into()), &t, p), None);
        // A real title and no author: the file name under it.
        assert_eq!(
            author_or_name(None, "IT Audit Fundamentals", p).as_deref(),
            Some("IT Audit.pdf")
        );
        assert_eq!(
            author_or_name(Some("ISACA".into()), "IT Audit Fundamentals", p).as_deref(),
            Some("ISACA")
        );
    }

    #[test]
    fn a_folder_becomes_a_collection() {
        let dir = std::env::temp_dir().join(format!("kitab-collect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let books = dir.join("books");
        std::fs::create_dir_all(books.join("more")).unwrap();
        std::fs::copy(fixture(), books.join("a.pdf")).unwrap();
        std::fs::copy(fixture(), books.join("more").join("b.pdf")).unwrap();
        std::fs::write(books.join("c.txt"), "Plain text").unwrap();
        std::fs::write(books.join("archive.zip"), b"PK\x05\x06").unwrap();
        std::fs::write(books.join("notes.docx"), b"not read").unwrap();

        let lib = StoreLibrary::start(Some(dir.join("library.sqlite3")));
        let engine = MupdfEngine::new();
        // One of them is already in the library, with its own title.
        let (h, info) = engine.open(&books.join("a.pdf"), None).unwrap();
        let _ = lib.opened(&books.join("a.pdf"), &info, true);
        engine.close(h);

        let id = lib.create_collection("books").unwrap();
        assert_eq!(lib.collect_folder(&books, id), 3);
        let shelf = lib.shelf(
            kitab_ui::ShelfKind::Collection(id),
            kitab_ui::ShelfSort::Opened,
        );
        assert_eq!(shelf.len(), 3);
        // Again: nothing doubles.
        assert_eq!(lib.collect_folder(&books, id), 3);
        assert_eq!(
            lib.shelf(
                kitab_ui::ShelfKind::Collection(id),
                kitab_ui::ShelfSort::Opened
            )
            .len(),
            3
        );
        assert!(lib.watched_folders().is_empty());
        // It follows the folder from now on (GitHub #38).
        assert_eq!(lib.collection_folders(id), [books.as_path()]);
        assert!(lib.collections().iter().any(|c| c.id == id && c.synced));
        drop(lib);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// GitHub #38: new files join, files gone leave (the collection, not the
    /// library), and a folder that can't be seen leaves its collection alone.
    #[test]
    fn collections_keep_in_step_with_their_folders() {
        let dir = std::env::temp_dir().join(format!("kitab-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let books = dir.join("books");
        let away = dir.join("away");
        std::fs::create_dir_all(&books).unwrap();
        std::fs::create_dir_all(&away).unwrap();
        std::fs::copy(fixture(), books.join("a.pdf")).unwrap();
        std::fs::copy(fixture(), books.join("b.pdf")).unwrap();
        std::fs::copy(fixture(), away.join("c.pdf")).unwrap();

        let lib = StoreLibrary::start(Some(dir.join("library.sqlite3")));
        let shelf = |id| {
            lib.shelf(
                kitab_ui::ShelfKind::Collection(id),
                kitab_ui::ShelfSort::FileName,
            )
        };
        let id = lib.create_collection("books").unwrap();
        assert_eq!(lib.collect_folder(&books, id), 2);
        let other = lib.create_collection("away").unwrap();
        assert_eq!(lib.collect_folder(&away, other), 1);

        // Nothing changed: nothing to do.
        let r = lib.sync_collections();
        assert_eq!((r.collections, r.added, r.removed), (2, 0, 0));

        // Another file (a copy of a.pdf would be a.pdf renamed, and follow).
        // Written before a.pdf goes: Linux hands a freed inode to the next
        // file, and d.pdf would then pass for a.pdf renamed.
        std::fs::write(books.join("d.pdf"), b"%PDF-1.4 not the same file").unwrap();
        std::fs::remove_file(books.join("a.pdf")).unwrap();
        // The other folder goes away (an unplugged drive).
        std::fs::remove_dir_all(&away).unwrap();
        let r = lib.sync_collections();
        assert_eq!((r.added, r.removed), (1, 1));
        assert_eq!(r.offline, [away.as_path()]);
        let names: Vec<_> = shelf(id).into_iter().map(|i| i.path).collect();
        assert_eq!(names, [books.join("b.pdf"), books.join("d.pdf")]);
        assert_eq!(shelf(other).len(), 1, "left as it was");
        assert_eq!(lib.library_size(), 4, "a.pdf stays in the library");

        lib.unfollow_folders(id);
        assert!(lib.collection_folders(id).is_empty());
        assert_eq!(lib.sync_collections().collections, 1);
        drop(lib);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_folder_that_moved() {
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(
            moved_folder(&p("/old/books/sub/a.pdf"), &p("/new/place/books/sub/a.pdf")),
            Some((p("/old"), p("/new/place")))
        );
        // Renamed: no telling.
        assert_eq!(moved_folder(&p("/old/a.pdf"), &p("/new/b.pdf")), None);
        // Same place.
        assert_eq!(moved_folder(&p("/a/b.pdf"), &p("/a/b.pdf")), None);
    }

    /// GitHub #40: after a missing file is found, the rest of its folder
    /// follows.
    #[test]
    fn a_moved_folder_is_found_from_one_file() {
        let dir = std::env::temp_dir().join(format!("kitab-moved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let old = dir.join("old").join("books");
        let new = dir.join("new").join("books");
        std::fs::create_dir_all(&old).unwrap();
        for name in ["a.pdf", "b.pdf", "c.pdf"] {
            std::fs::copy(fixture(), old.join(name)).unwrap();
        }
        let lib = StoreLibrary::start(Some(dir.join("library.sqlite3")));
        let id = lib.create_collection("books").unwrap();
        assert_eq!(lib.collect_folder(&old, id), 3);
        std::fs::create_dir_all(dir.join("new")).unwrap();
        std::fs::rename(&old, &new).unwrap();
        // c.pdf didn't come along.
        std::fs::remove_file(new.join("c.pdf")).unwrap();

        assert!(lib.relocate(&old.join("a.pdf"), &new.join("a.pdf")));
        let (from, to, n) = lib
            .moved_with(&old.join("a.pdf"), &new.join("a.pdf"))
            .unwrap();
        assert_eq!(
            (from.as_path(), to.as_path(), n),
            (dir.join("old").as_path(), dir.join("new").as_path(), 1)
        );
        assert_eq!(lib.move_folder(&from, &to), 1);
        let mut paths: Vec<_> = lib
            .shelf(
                kitab_ui::ShelfKind::Collection(id),
                kitab_ui::ShelfSort::FileName,
            )
            .into_iter()
            .map(|i| i.path)
            .collect();
        paths.sort();
        assert_eq!(
            paths,
            [new.join("a.pdf"), new.join("b.pdf"), old.join("c.pdf")]
        );
        // The collection follows the new folder.
        assert_eq!(lib.collection_folders(id), [new.as_path()]);
        drop(lib);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
