// SPDX-License-Identifier: AGPL-3.0-or-later

//! The command palette's commands (Ctrl+K / Ctrl+Shift+P, PLAN.md §3.10):
//! every action a reader would look for, by name, with its group, and a
//! small fuzzy matcher. The view is in `shell/palette_ui.rs`.

use crate::actions::*;
use gpui::Action;

/// One command: what it's called, its group, and the action it runs.
pub struct Command {
    pub label: &'static str,
    pub group: &'static str,
    /// Other words that find it ("open" finds Open a file, "print" finds
    /// nothing yet).
    pub keywords: &'static str,
    /// Only with a document open.
    pub doc: bool,
    pub action: fn() -> Box<dyn Action>,
}

macro_rules! cmd {
    ($group:expr, $label:expr, $kw:expr, $doc:expr, $action:expr) => {
        Command {
            label: $label,
            group: $group,
            keywords: $kw,
            doc: $doc,
            action: || Box::new($action),
        }
    };
}

pub const COMMANDS: &[Command] = &[
    // Files and tabs
    cmd!(
        "File",
        "Open a file…",
        "open browse pdf epub",
        false,
        OpenFile
    ),
    cmd!(
        "File",
        "Make a PDF from pictures…",
        "images to pdf photos pictures jpg jpeg png webp scan scans convert receipt",
        false,
        ImagesToPdf
    ),
    cmd!("File", "Close tab", "close", true, CloseTab),
    #[cfg(windows)]
    cmd!(
        "File",
        "Move to Recycle Bin…",
        "delete remove trash bin recycle file",
        true,
        MoveToTrashAsk
    ),
    #[cfg(not(windows))]
    cmd!(
        "File",
        "Move to Trash…",
        "delete remove trash bin recycle file",
        true,
        MoveToTrashAsk
    ),
    cmd!(
        "File",
        "Document info…",
        "properties details metadata author title size pages about file info",
        true,
        DocumentInfo
    ),
    cmd!(
        "File",
        "Copy file path",
        "copy path location clipboard full name",
        true,
        CopyFilePath
    ),
    #[cfg(target_os = "macos")]
    cmd!(
        "File",
        "Show in Finder",
        "reveal folder open containing location finder",
        true,
        ShowInFolder
    ),
    #[cfg(not(target_os = "macos"))]
    cmd!(
        "File",
        "Show in folder",
        "reveal folder open containing location explorer file manager",
        true,
        ShowInFolder
    ),
    cmd!(
        "File",
        "Reopen closed tab",
        "undo close restore",
        false,
        ReopenClosedTab
    ),
    cmd!("File", "Next tab", "switch", false, NextTab),
    cmd!("File", "Previous tab", "switch", false, PrevTab),
    cmd!("File", "Move tab left", "reorder order", false, MoveTabLeft),
    cmd!(
        "File",
        "Pin or unpin tab",
        "pin keep front always",
        false,
        PinTab
    ),
    cmd!(
        "File",
        "Move tab right",
        "reorder order",
        false,
        MoveTabRight
    ),
    cmd!("File", "Home", "recent library start", false, ShowHome),
    cmd!(
        "File",
        "Save pages as a new PDF…",
        "extract export split",
        true,
        ExtractPages
    ),
    cmd!(
        "File",
        "Export as Markdown…",
        "export convert markdown md save as llm ai agent pdf epub to markdown",
        true,
        ExportMarkdown
    ),
    cmd!(
        "File",
        "Save as PDF…",
        "convert markdown md to pdf export save as print",
        true,
        SaveAsPdf
    ),
    cmd!(
        "File",
        "Export as text…",
        "export convert text txt plain save as extract",
        true,
        ExportText
    ),
    cmd!(
        "File",
        "Export as images…",
        "export pages pictures png jpeg jpg scan scanned convert pdf to image save as",
        true,
        ExportImages
    ),
    cmd!(
        "File",
        "Make a smaller copy…",
        "compress shrink reduce size smaller email optimise optimize file size",
        true,
        CompressPdf
    ),
    cmd!(
        "File",
        "Split view with the next tab",
        "side by side compare",
        true,
        ToggleSplit
    ),
    cmd!("File", "Print…", "printer paper", true, Print),
    cmd!(
        "File",
        "Password…",
        "protect lock encrypt unlock decrypt remove add",
        true,
        PdfPassword
    ),
    cmd!(
        "File",
        "Page tools…",
        "delete move reorder rotate turn compress shrink page numbers watermark extract text pictures images",
        true,
        PageTools
    ),
    cmd!(
        "File",
        "Sign…",
        "signature certificate pfx p12 digital",
        true,
        SignPdf
    ),
    // Navigate
    cmd!("Go", "Go to page…", "jump number", true, GoToPage),
    cmd!("Go", "Next page", "forward down", true, NextPage),
    cmd!("Go", "Previous page", "back up", true, PrevPage),
    cmd!("Go", "First page", "start beginning top", true, FirstPage),
    cmd!("Go", "Last page", "end bottom", true, LastPage),
    cmd!("Go", "Back", "history previous place", true, HistoryBack),
    cmd!("Go", "Forward", "history next place", true, HistoryForward),
    // Find
    cmd!("Find", "Find in document", "search look", true, Find),
    cmd!("Find", "Next result", "search", true, FindNext),
    cmd!("Find", "Previous result", "search", true, FindPrev),
    // View
    cmd!(
        "View",
        "Private reading on or off",
        "incognito history remember forget clean slate",
        false,
        TogglePrivate
    ),
    cmd!("View", "Zoom in", "bigger larger magnify", true, ZoomIn),
    cmd!("View", "Zoom out", "smaller", true, ZoomOut),
    cmd!("View", "Fit page", "whole", true, FitPage),
    cmd!(
        "View",
        "Custom zoom…",
        "zoom percent percentage magnify scale type set level",
        true,
        CustomZoom
    ),
    cmd!("View", "Single page", "one page layout", true, SinglePage),
    cmd!(
        "View",
        "Two pages side by side",
        "facing spread double layout",
        true,
        TwoPages
    ),
    cmd!(
        "View",
        "Book view",
        "cover spread facing double layout manga comic",
        true,
        BookView
    ),
    cmd!("View", "Fit width", "wide", true, FitWidth),
    cmd!(
        "View",
        "Hand tool",
        "drag move pan grab scroll sideways space",
        true,
        ToggleHand
    ),
    cmd!("View", "Actual size", "100 one", true, ActualSize),
    cmd!("View", "Rotate clockwise", "turn right", true, RotateRight),
    cmd!(
        "View",
        "Rotate counter-clockwise",
        "turn left anticlockwise",
        true,
        RotateLeft
    ),
    cmd!(
        "View",
        "Sidebar",
        "contents outline toc pages panel",
        false,
        ToggleSidebar
    ),
    cmd!(
        "View",
        "Fold all contents",
        "collapse contents outline toc chapters sections close",
        true,
        FoldContents
    ),
    cmd!(
        "View",
        "Unfold all contents",
        "expand contents outline toc chapters sections open",
        true,
        UnfoldContents
    ),
    cmd!("View", "Hide or show the dock", "toolbar", true, ToggleDock),
    cmd!(
        "View",
        "Switch page colour",
        "page colour color dark invert night white original toggle sumatra",
        true,
        TogglePageColour
    ),
    cmd!(
        "View",
        "Show or hide the status bar",
        "file info size details status",
        true,
        ToggleFileInfo
    ),
    cmd!(
        "View",
        "Focus mode",
        "focus distraction full screen",
        false,
        ToggleMinimal
    ),
    cmd!(
        "View",
        "Next theme",
        "dark light colour color appearance",
        false,
        CycleTheme
    ),
    cmd!(
        "View",
        "Presentation mode",
        "slides present full screen slideshow",
        true,
        Present
    ),
    // Markup
    cmd!(
        "Mark up",
        "Draw and mark up",
        "pen annotate ink shapes markup",
        true,
        ToggleMarkup
    ),
    cmd!(
        "Mark up",
        "Highlight the selected text",
        "marker",
        true,
        HighlightSelection
    ),
    cmd!(
        "Mark up",
        "Bookmark this page",
        "favourite favorite remember",
        true,
        ToggleBookmark
    ),
    cmd!(
        "Read",
        "Read aloud (or pause, or carry on)",
        "speak speech voice narrator tts listen text to speech",
        true,
        ReadAloud
    ),
    cmd!(
        "Read",
        "Stop reading aloud",
        "speak speech voice silence",
        true,
        StopReading
    ),
    cmd!("Mark up", "Undo a mark", "", true, MarkupUndo),
    cmd!("Mark up", "Redo a mark", "", true, MarkupRedo),
    cmd!(
        "Mark up",
        "Save marks into the PDF",
        "write annotations",
        true,
        SaveMarks
    ),
    cmd!(
        "Mark up",
        "Save a copy with marks…",
        "export annotations duplicate save as",
        true,
        SaveCopyWithMarks
    ),
    cmd!(
        "Markdown",
        "Edit beside the preview",
        "markdown editor write",
        true,
        ToggleEdit
    ),
    // App
    cmd!(
        "Kitab",
        "Settings",
        "preferences options",
        false,
        OpenSettings
    ),
    cmd!(
        "Kitab",
        "Keyboard shortcuts",
        "keys cheat sheet bindings",
        false,
        ShowShortcuts
    ),
    cmd!(
        "Kitab",
        "Edit keymap.json",
        "keys bindings rebind customise customize",
        false,
        OpenKeymap
    ),
    cmd!(
        "Kitab",
        "Check for updates",
        "version new release",
        false,
        CheckForUpdates
    ),
    cmd!(
        "Kitab",
        "Guide",
        "help docs documentation manual how",
        false,
        OpenGuide
    ),
    cmd!(
        "Kitab",
        "Kitab on GitHub",
        "source code repository",
        false,
        OpenRepo
    ),
    cmd!(
        "Kitab",
        "Report an issue",
        "bug problem feedback feature request",
        false,
        ReportIssue
    ),
];

/// How well `query` matches `text`: `None` when some query letter is
/// missing, else higher is better. Letters must appear in order; a run of
/// letters, a word start and an early start all score more.
pub fn score(query: &str, text: &str) -> Option<i32> {
    // Very long titles aren't worth scanning letter by letter.
    let text: String = text.chars().take(200).collect();
    let text = text.as_str();
    let q: Vec<char> = query
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if q.is_empty() {
        return Some(0);
    }
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let mut qi = 0;
    let mut total = 0;
    let mut last: Option<usize> = None;
    for (i, &c) in t.iter().enumerate() {
        if qi < q.len() && c == q[qi] {
            let word_start = i == 0 || !t[i - 1].is_alphanumeric();
            total += 1;
            if word_start {
                total += 8;
            }
            if last.is_some_and(|l| l + 1 == i) {
                total += 5;
            }
            if i < 3 {
                total += 3;
            }
            last = Some(i);
            qi += 1;
        }
    }
    (qi == q.len()).then_some(total - (t.len() as i32) / 8)
}

/// The commands for `query`, best first. `has_doc` hides commands that need
/// a document when none is open. Indexes into COMMANDS.
pub fn matches(query: &str, has_doc: bool) -> Vec<usize> {
    let mut hits: Vec<(i32, usize)> = COMMANDS
        .iter()
        .enumerate()
        .filter(|(_, c)| has_doc || !c.doc)
        .filter_map(|(i, c)| {
            // The label in the interface's language finds it, and so does
            // the English (shortcuts and help pages name it that way).
            let shown = crate::i18n::tr(c.label);
            let by_label = score(query, c.label).max(if shown == c.label {
                None
            } else {
                score(query, shown)
            });
            // Keywords find a command, but rank below a label match.
            let by_word = c
                .keywords
                .split_whitespace()
                .filter_map(|w| score(query, w))
                .max()
                .map(|s| s - 20);
            let best = by_label.max(by_word)?;
            Some((best, i))
        })
        .collect();
    // Stable: equal scores keep the list's order (grouped, common first).
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    hits.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(query: &str, doc: bool) -> Vec<&'static str> {
        matches(query, doc)
            .into_iter()
            .map(|i| COMMANDS[i].label)
            .collect()
    }

    #[test]
    fn letters_in_order_match_and_word_starts_win() {
        assert!(score("zi", "Zoom in").is_some());
        assert!(score("iz", "Zoom in").is_none());
        assert!(score("zi", "Zoom in") > score("zi", "Fit size"));
        assert_eq!(labels("zoom in", true)[0], "Zoom in");
        assert_eq!(labels("gtp", true)[0], "Go to page…");
    }

    #[test]
    fn keywords_find_commands() {
        assert!(labels("toc", true).contains(&"Sidebar"));
        assert!(labels("dark", false).contains(&"Next theme"));
    }

    #[test]
    fn home_hides_document_commands() {
        let home = labels("", false);
        assert!(home.contains(&"Open a file…"));
        assert!(!home.contains(&"Zoom in"));
        assert_eq!(labels("", true).len(), COMMANDS.len());
    }

    #[test]
    fn every_command_builds_its_action() {
        for c in COMMANDS {
            let a = (c.action)();
            assert!(!a.name().is_empty(), "{}", c.label);
        }
    }
}
