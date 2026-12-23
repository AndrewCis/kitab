// SPDX-License-Identifier: AGPL-3.0-or-later

//! The files kept inside a PDF (GitHub #223), listed off the UI thread when
//! it opens. The sidebar shows them; Kitab never opens one itself.

use super::{Reader, ReaderEvent};
use gpui::{AppContext, Context};
use kitab_core::Attachment;

impl Reader {
    pub(super) fn load_attachments(&mut self, cx: &mut Context<Self>) {
        if !self.is_pdf() {
            return;
        }
        let (engine, path, unlock) = (self.engine.clone(), self.path.clone(), self.unlock());
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { engine.attachments(&path, unlock.as_deref()) })
                .await;
            let _ = this.update(cx, |r, cx| {
                let found = found.unwrap_or_else(|e| {
                    log::warn!("attachments: {e}");
                    Vec::new()
                });
                // None before and none now (most PDFs): no redraw.
                if r.attachments != found {
                    r.attachments = found;
                    cx.emit(ReaderEvent::Attachments);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn attachments(&self) -> &[Attachment] {
        &self.attachments
    }
}
