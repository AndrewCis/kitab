// SPDX-License-Identifier: AGPL-3.0-or-later

//! The passwords "Remember password" keeps (`reader/saved_password.rs`):
//! into the system's password store, and out of it again.

use super::Workspace;
use crate::reader::{Reader, password_key};
use crate::style::Style;
use gpui::{Context, Entity};
use std::path::Path;
use std::sync::Arc;

impl Workspace {
    /// Keep the password `reader` was just opened with.
    pub(super) fn keep_password(&mut self, reader: &Entity<Reader>, cx: &mut Context<Self>) {
        let r = reader.read(cx);
        let Some(password) = r.unlock() else { return };
        if Style::get(cx).private {
            return;
        }
        let key = password_key(&r.path);
        // Shown beside the entry in the system's own list of passwords.
        let name = r
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let write = cx.write_credentials(&key, &name, password.as_bytes());
        cx.spawn(async move |this, cx| {
            let done = write.await;
            let _ = this.update(cx, |ws, cx| match done {
                Ok(()) => ws.list_password(key, true, cx),
                Err(e) => {
                    log::warn!("saving a password: {e}");
                    ws.toast(
                        crate::i18n::tr(
                            "Couldn't save the password: your system's password store didn't take it.",
                        ),
                        true,
                        None,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// The remembered password no longer opens the file.
    pub(super) fn forget_password(&mut self, path: &Path, cx: &mut Context<Self>) {
        let key = password_key(path);
        let gone = cx.delete_credentials(&key);
        cx.spawn(async move |_, _| {
            if let Err(e) = gone.await {
                log::info!("forgetting a password: {e}");
            }
        })
        .detach();
        self.list_password(key, false, cx);
    }

    /// Settings › Advanced › Saved passwords: forget them all. One the store
    /// won't give up stays listed, so it can be tried again.
    pub(crate) fn forget_passwords(&mut self, cx: &mut Context<Self>) {
        let keys = Style::get(cx).saved_passwords.clone();
        cx.spawn(async move |this, cx| {
            let mut kept = Vec::new();
            for key in keys.iter() {
                let Ok(gone) = cx.update(|cx| cx.delete_credentials(key)) else {
                    return;
                };
                if gone.await.is_err() {
                    // Not there any more counts as forgotten.
                    let Ok(read) = cx.update(|cx| cx.read_credentials(key)) else {
                        return;
                    };
                    if matches!(read.await, Ok(Some(_))) {
                        kept.push(key.clone());
                    }
                }
            }
            let _ = this.update(cx, |ws, cx| {
                let failed = !kept.is_empty();
                let kept = Arc::new(kept);
                ws.change_style(&move |st: &mut Style| st.saved_passwords = kept.clone(), cx);
                let text = if failed {
                    crate::i18n::tr("Some passwords couldn't be removed.")
                } else {
                    crate::i18n::tr("Saved passwords removed.")
                };
                ws.toast(text, failed, None, cx);
            });
        })
        .detach();
    }

    fn list_password(&mut self, key: String, saved: bool, cx: &mut Context<Self>) {
        if Style::get(cx).saved_passwords.contains(&key) == saved {
            return;
        }
        self.change_style(
            &move |st: &mut Style| {
                let mut keys = (*st.saved_passwords).clone();
                keys.retain(|k| *k != key);
                if saved {
                    keys.push(key.clone());
                }
                st.saved_passwords = Arc::new(keys);
            },
            cx,
        );
    }
}
