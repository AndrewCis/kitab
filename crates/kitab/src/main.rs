// SPDX-License-Identifier: AGPL-3.0-or-later

//! Kitab Reader entry point. The start-up path is sacred (AGENTS.md rule 1):
//! with a file to open, the first frame (page 1, painted with GDI) is up before
//! GPUI has created its GPU device; GPUI then takes over.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adapters;
mod backup;
mod print_cli;

use gpui::{AppContext, Application};
use kitab_ui::{DocEngine, FirstPaint, Library};
use std::path::PathBuf;
use std::sync::Arc;

fn main() {
    // `kitab <command> ...` from a terminal or an AI agent (crate kitab-cli):
    // run it and stop, before anything else. macOS and Linux only: there the
    // app's binary is the `kitab` on PATH. On Windows the windowed kitab.exe
    // can't print to a terminal, so the console bin\kitab.exe runs commands.
    // `is_command_line` only compares strings, so opening a file stays as
    // fast (AGENTS.md rule 1).
    #[cfg(not(windows))]
    {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        if kitab_cli::is_command_line(&args) {
            std::process::exit(kitab_cli::run(args));
        }
    }
    // Uninstalling: take Kitab's file types, thumbnails and right-click
    // tools off this account (the Windows uninstaller and Scoop run this),
    // then stop.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--unregister")
    {
        kitab_os::assoc::unregister_on_uninstall();
        kitab_os::context_menu::uninstall_if_here();
        return;
    }
    // Installing (Windows setup, as the signed-in user): file types and
    // right-click tools whose program moved point at this one, then stop.
    // Kitab moved from %LOCALAPPDATA%\Programs to Program Files in 1.7.0.
    if std::env::args_os().nth(1).is_some_and(|a| a == "--relink") {
        let _ = kitab_os::assoc::relink();
        let _ = kitab_os::context_menu::relink();
        return;
    }
    // Print without a window (Explorer's Print verb, PLAN.md §3.8).
    if std::env::args_os().nth(1).is_some_and(|a| a == "--print") {
        let args: Option<Vec<String>> = std::env::args_os()
            .skip(2)
            .map(|a| a.into_string().ok())
            .collect();
        std::process::exit(args.map_or(1, |a| print_cli::run(&a)));
    }
    // File-manager thumbnails (PLAN.md §3.9): a separate short-lived process
    // the shell starts; no settings, no instance check, no window.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--thumbnail")
    {
        // `args()` would panic on a path that isn't Unicode; refuse it instead.
        let args: Option<Vec<String>> = std::env::args_os()
            .skip(2)
            .map(|a| a.into_string().ok())
            .collect();
        // Turned off in Settings: no picture, so the icon shows (GitHub #97).
        if kitab_os::file_thumbnails_off() {
            std::process::exit(2);
        }
        let code = match args {
            Some(args) => kitab_thumb::cli(
                &args,
                &mut std::io::stdin().lock(),
                &mut std::io::stdout().lock(),
            ),
            None => 1,
        };
        std::process::exit(code);
    }

    kitab_os::trace::mark("main");
    // Restarted after a problem: let the old one go first.
    kitab_os::wait_for_predecessor();
    // A panic anywhere writes unsaved work to disk at once (crash recovery).
    kitab_ui::recovery::install_panic_hook();
    let mut files: Vec<PathBuf> = Vec::new();
    // `--tool merge a.pdf b.pdf`: the file manager's right-click menu asks
    // for one of Kitab's tools on the files.
    let mut tool = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let s = arg.to_string_lossy();
        if s == "--version" {
            println!("Kitab Reader {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        if s == "--tool" {
            tool = args
                .next()
                .and_then(|t| kitab_os::instance::Tool::from_word(&t.to_string_lossy()));
            continue;
        }
        if !s.starts_with("--") {
            files.push(PathBuf::from(arg));
        }
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    let request = kitab_os::instance::Request {
        tool,
        paths: files
            .iter()
            .map(|f| {
                if f.is_absolute() {
                    f.clone()
                } else {
                    cwd.join(f)
                }
            })
            .collect(),
    };
    // A tool's files aren't opened as tabs: the tool takes them, once the
    // window is up.
    if tool.is_some() {
        files.clear();
    }

    // settings.json is read before the first frame because the theme and density
    // are needed to draw it (AGENTS.md rule 1); it is a few hundred bytes.
    // One Kitab per user: a second launch (a double-clicked file) hands its
    // files to the running one, which opens them as tabs, and exits.
    let listener = match kitab_os::instance::claim(&request) {
        kitab_os::instance::Claim::Forwarded => return,
        kitab_os::instance::Claim::Primary(listener) => listener,
    };

    // A backup restored last time (Settings › Advanced) moves in now, before
    // settings.json or the library is read (GitHub #40).
    if let Some(dir) = kitab_os::data_dir() {
        backup::apply_pending(&dir);
    }
    let settings_path = kitab_os::data_dir().map(|d| d.join("settings.json"));
    let settings = settings_path
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|text| {
            kitab_ui::Settings::from_json(&text).unwrap_or_else(|e| {
                log::warn!("settings.json is not valid, using defaults: {e}");
                // Kept beside it: the next save would otherwise overwrite
                // every setting the user had.
                if let Some(p) = &settings_path {
                    let _ = std::fs::copy(p, p.with_extension("json.bad"));
                }
                kitab_ui::Settings::default()
            })
        })
        .unwrap_or_default();
    // The right-click tools match the setting (added, moved with Kitab, or
    // taken off): a few registry keys or files, on a thread of their own.
    {
        let on = settings
            .context_menu
            .unwrap_or_else(kitab_os::context_menu::default_on);
        let _ = std::thread::Builder::new()
            .name("kitab-context-menu".into())
            .spawn(move || {
                if let Err(e) = kitab_os::context_menu::sync(on) {
                    log::warn!("right-click tools: {e}");
                }
                // File types registered for a Kitab that moved (or was
                // reinstalled elsewhere) point at this one again.
                if let Err(e) = kitab_os::assoc::relink() {
                    log::warn!("file types: {e}");
                }
            });
    }
    // Saves come from several background tasks at once (a text-size step,
    // the window moving): one at a time, and an older one that arrives late
    // never overwrites a newer one.
    let save_seq = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let written = Arc::new(std::sync::Mutex::new(0u64));
    let save_settings: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |json: String| {
        let seq = save_seq.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let Some(path) = &settings_path else { return };
        let Ok(mut last) = written.lock() else { return };
        if seq < *last {
            return;
        }
        *last = seq;
        if let Err(e) = write_atomically(path, &json) {
            log::warn!("could not save settings: {e}");
        }
    });
    let theme =
        // A user theme whose file is gone or broken falls back to Dark.
        match kitab_ui::themes::find(&settings.theme)
            .ok_or(())
            .or_else(|_| kitab_theme::builtin("dark"))
        {
            Ok(t) => t,
            Err(e) => {
                eprintln!("Kitab: built-in theme failed to load: {e}");
                std::process::exit(1);
            }
        };
    kitab_os::trace::mark("settings and theme");
    let engine: Arc<dyn DocEngine> = Arc::new(adapters::MupdfEngine::new());
    kitab_os::trace::mark("engine");
    // The library database opens on its own io thread, off the start-up path.
    let library: Arc<dyn Library> =
        adapters::StoreLibrary::start(kitab_os::data_dir().map(|d| d.join("library.sqlite3")));

    // Files from later launches arrive on a background thread (Windows,
    // Linux) or as "open" events from the system (macOS's Finder).
    let (tx, rx) = smol::channel::unbounded::<kitab_os::instance::Request>();
    let app = Application::new().with_assets(kitab_ui::Assets);
    {
        let tx = tx.clone();
        app.on_open_urls(move |urls| {
            // Finder's Quick Actions: kitab://tool/WORD?list=FILE.
            for url in urls.iter().filter(|u| u.starts_with("kitab://")) {
                if let Some(req) = kitab_os::instance::Request::from_tool_url(url) {
                    let _ = tx.send_blocking(req);
                }
            }
            let paths: Vec<PathBuf> = urls.iter().filter_map(|u| path_of_url(u)).collect();
            if !paths.is_empty() {
                let _ = tx.send_blocking(kitab_os::instance::Request::open(paths));
            }
        });
    }
    // macOS: closing the window leaves Kitab running in the Dock; clicking
    // it there opens the window again.
    app.on_reopen(kitab_ui::reopen);
    kitab_os::trace::mark("gpui application");
    app.run(move |cx| {
        kitab_os::trace::mark("gpui running");
        cx.set_global(FirstPaint(None));
        {
            let tx = tx.clone();
            listener.run(move |req| {
                let _ = tx.send_blocking(req);
            });
        }
        cx.spawn(async move |cx| {
            while let Ok(req) = rx.recv().await {
                let _ = cx.update(|cx| kitab_ui::handle_request(cx, req));
            }
        })
        .detach();
        let on_quit = library.clone();
        cx.on_app_quit(move |cx| {
            // An update downloaded with Install goes in now, once Kitab has gone.
            if let Err(e) = kitab_os::install::install_staged() {
                log::warn!("could not start installing the update: {e}");
            }
            let library = on_quit.clone();
            // Off the UI thread; the quit waits for it (bounded by GPUI's quit timeout).
            cx.background_spawn(async move { library.end_session() })
        })
        .detach();
        kitab_os::trace::mark("opening window");
        if !kitab_ui::open_main_window(cx, engine, library, theme, settings, save_settings, files) {
            eprintln!("Kitab: could not open a window");
            cx.quit();
        }
        // Launched for a tool (the right-click menu): it opens in the window.
        if request.tool.is_some() {
            let _ = tx.send_blocking(request);
        }
    });
}

/// A `file://` URL (macOS hands opened files over as these) as a path.
fn path_of_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // Undo %-escapes ("%20" for a space), byte by byte, then read as UTF-8.
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let path = PathBuf::from(String::from_utf8(out).ok()?);
    path.is_absolute().then_some(path)
}

/// Write through a temporary file and rename, so a crash never leaves half a file.
fn write_atomically(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod url_tests {
    use super::path_of_url;

    #[test]
    fn file_urls_become_paths() {
        #[cfg(not(windows))]
        assert_eq!(
            path_of_url("file:///Users/me/My%20Books/a.pdf"),
            Some(std::path::PathBuf::from("/Users/me/My Books/a.pdf"))
        );
        assert_eq!(path_of_url("https://example.com/a.pdf"), None);
        assert_eq!(path_of_url("file://relative.pdf"), None);
        assert_eq!(path_of_url("file:///bad%zz"), None);
    }
}
