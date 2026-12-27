//! Review one historical file against the copy on disk before restoring it.
use super::{App, KeyCode, PREVIEW_BYTES, Popup, View, shifted};
use crate::file_history::FileRevision;
use crate::restore::Restore;
use anyhow::Context;

impl App {
    pub(super) fn review_restore(&mut self, mut file: FileRevision, deleted: bool) {
        let needs_parent = deleted && self.view == View::History;
        self.review("Comparing with the file on disk…", move |repo, job| {
            if needs_parent {
                let id = file
                    .revision
                    .as_deref()
                    .context("Missing deletion commit")?;
                let parent = repo
                    .detail(job, id)?
                    .parents
                    .into_iter()
                    .next()
                    .context("The parent of this deletion is unavailable.")?;
                file.revision = Some(parent);
            }
            let review = Restore::review(&repo, job, file, PREVIEW_BYTES)?;
            Ok(Popup::Restore(Box::new(review)))
        });
    }

    pub(super) fn restore_key(&mut self, mut review: Box<Restore>, code: KeyCode) {
        use KeyCode::*;
        match code {
            Esc => return,
            Enter => {
                return self.write_files("Restoring the file…", move |repo, _| {
                    Some(review.run(repo))
                });
            }
            Char('m') if review.patch.truncated => {
                // This reads the file on disk again, so the larger preview and
                // the state checked on confirmation still belong together.
                return self.review("Reading more of the changes…", move |repo, job| {
                    let limit = review.limit.saturating_mul(2);
                    let mut next = Restore::review(&repo, job, review.file, limit)?;
                    next.scroll = shifted(review.scroll, 0, next.patch.lines.len());
                    next.pan = review.pan;
                    Ok(Popup::Restore(Box::new(next)))
                });
            }
            Left => review.pan = review.pan.saturating_sub(8),
            Right => review.pan = review.pan.saturating_add(8),
            _ => {
                let delta = match code {
                    Up => -1,
                    Down => 1,
                    PageUp => -12,
                    PageDown => 12,
                    Home => isize::MIN,
                    End => isize::MAX,
                    _ => 0,
                };
                review.scroll = shifted(review.scroll, delta, review.patch.lines.len());
            }
        }
        self.popup = Some(Popup::Restore(review));
    }
}
