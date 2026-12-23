// SPDX-License-Identifier: AGPL-3.0-or-later

//! "Remember password" on a locked PDF's prompt (GitHub #222), off until
//! ticked. The password goes to the system's password store (Windows
//! Credential Manager, the macOS Keychain, the Linux keyring) and nowhere
//! else; Kitab's settings only list which files have one, by [`key`].

use super::{Reader, ReaderEvent, Status};
use crate::style::Style;
use gpui::Context;
use std::path::Path;
use std::time::Duration;

/// How long "Opening…" waits for the store (which may ask the user to unlock
/// it) before the prompt shows instead.
const PROMPT_AFTER: Duration = Duration::from_millis(1500);

/// Where a prompt is with the remembered password.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Saved {
    /// Not looked for yet.
    #[default]
    Unasked,
    /// Asked the store; no answer yet.
    Asking,
    /// Opening with what the store held.
    Trying,
    /// Used, missing or refused: what's typed counts now.
    Done,
}

/// The store's name for the file at `path`. It says nothing about the path,
/// and stays the same from one version of Kitab to the next.
pub fn key(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path = path.trim_start_matches(r"\\?\");
    let path = if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.to_string()
    };
    // FNV-1a, twice over from two starts.
    let hash = |start: u64| {
        path.bytes().fold(start, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    };
    format!(
        "{:016x}{:016x}",
        hash(0xcbf2_9ce4_8422_2325),
        hash(0x9e37_79b9_7f4a_7c15)
    )
}

impl Reader {
    /// A locked PDF is about to ask for its password: whether the store may
    /// know it, in which case it's asked first.
    pub(super) fn try_saved_password(&mut self, cx: &mut Context<Self>) -> bool {
        let key = key(&self.path);
        if self.saved != Saved::Unasked || !Style::get(cx).saved_passwords.contains(&key) {
            return false;
        }
        self.saved = Saved::Asking;
        let read = cx.read_credentials(&key);
        cx.spawn(async move |this, cx| {
            let found = read.await;
            let _ = this.update(cx, |r, cx| {
                // Typed in the meantime: that password is being tried.
                if r.saved != Saved::Asking {
                    return;
                }
                r.saved = Saved::Done;
                match found {
                    Ok(Some((_, bytes))) => {
                        if let Ok(password) = String::from_utf8(bytes) {
                            r.saved = Saved::Trying;
                            r.password.clear();
                            r.open(Some(password), cx);
                            cx.notify();
                            return;
                        }
                    }
                    // Taken out of the store by hand.
                    Ok(None) => cx.emit(ReaderEvent::ForgetPassword),
                    Err(e) => log::info!("saved password: {e}"),
                }
                r.ask_password(false, cx);
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PROMPT_AFTER).await;
            let _ = this.update(cx, |r, cx| {
                if r.saved == Saved::Asking {
                    r.ask_password(false, cx);
                }
            });
        })
        .detach();
        true
    }

    /// Show the prompt.
    pub(super) fn ask_password(&mut self, wrong: bool, cx: &mut Context<Self>) {
        self.status = Status::NeedsPassword { wrong };
        self.focus_password = true;
        cx.notify();
    }

    /// The store's password didn't open the file (it was replaced, or its
    /// password changed): forgotten, and the prompt asks as if for the first
    /// time. False when the refused password was typed.
    pub(super) fn saved_password_refused(&mut self, cx: &mut Context<Self>) -> bool {
        let was_saved = self.saved == Saved::Trying;
        if was_saved {
            self.saved = Saved::Done;
            cx.emit(ReaderEvent::ForgetPassword);
        }
        was_saved
    }

    /// The file opened: with "Remember password" ticked, keep what opened it.
    pub(super) fn password_accepted(&mut self, cx: &mut Context<Self>) {
        self.saved = Saved::Done;
        if std::mem::take(&mut self.remember) && self.unlock.is_some() {
            cx.emit(ReaderEvent::KeepPassword);
        }
    }

    /// Whether the prompt shows, and says the last password was wrong.
    #[cfg(test)]
    pub(crate) fn asks_password(&self) -> Option<bool> {
        match self.status {
            Status::NeedsPassword { wrong } => Some(wrong),
            _ => None,
        }
    }

    pub(super) fn toggle_remember(&mut self, cx: &mut Context<Self>) {
        self.remember = !self.remember;
        // The click took the focus: back to the field, to go on typing.
        self.focus_password = true;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::key;
    use std::path::Path;

    #[test]
    fn a_files_key_is_its_own_and_never_changes() {
        // Fixed: another value would lose every remembered password.
        assert_eq!(
            key(Path::new("/a/b.pdf")),
            "cd87a9d1427d4bdcf2618516ad2ae7ec"
        );
        assert_ne!(key(Path::new("/a/b.pdf")), key(Path::new("/a/c.pdf")));
        assert!(!key(Path::new("/a/secret name.pdf")).contains("secret"));
        if cfg!(windows) {
            assert_eq!(
                key(Path::new(r"\\?\C:\Docs\A.pdf")),
                key(Path::new(r"c:\docs\a.PDF"))
            );
        }
    }
}
