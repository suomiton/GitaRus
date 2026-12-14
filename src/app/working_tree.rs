use super::{App, Draft, Focus, Job, Msg, Outcome, Popup, Side, Status, View, shifted};
use anyhow::Result;
use crossterm::event::KeyCode;
use std::thread;

impl App {
    pub(super) fn read_outgoing(&mut self) {
        let limit = self.outgoing_limit;
        self.outgoing = None;
        self.outgoing_error = None;
        self.outgoing_task.start(
            &self.repo,
            &self.tx,
            move |r, j| r.outgoing(j, limit),
            Msg::Outgoing,
        );
    }
    fn replace_status(&mut self, status: Status) {
        let old_side = self.working().map(|(side, _)| *side);
        let pos = self.working().and_then(|(side, file)| {
            status
                .files
                .iter()
                .position(|(s, f)| s == side && f.path == file.path)
        });
        self.index = pos
            .or_else(|| {
                status
                    .files
                    .iter()
                    .enumerate()
                    .filter(|(_, (side, _))| Some(*side) == old_side)
                    .min_by_key(|(i, _)| i.abs_diff(self.index))
                    .map(|(i, _)| i)
            })
            .unwrap_or_else(|| self.index.min(status.files.len().saturating_sub(1)));
        let retained = status
            .files
            .iter()
            .filter(|(s, _)| Some(*s) == old_side)
            .filter(|(_, f)| self.marked.contains(&f.path))
            .map(|(_, f)| f.path.clone())
            .collect();
        self.marked = retained;
        self.status = Some(status);
        self.status_error = None;
        if self.view == View::Changes {
            self.read_patch(false);
        }
    }
    pub(super) fn accept_status(&mut self, status: Outcome<Status>) {
        match status {
            Ok(status) => self.replace_status(status),
            Err(error) => {
                self.status = None;
                self.marked.clear();
                self.read_patch(false);
                self.status_error = Some(error);
            }
        }
    }
    pub(super) fn has_staged(&self) -> bool {
        self.status
            .as_ref()
            .and_then(|s| s.files.first())
            .is_some_and(|(side, _)| *side == Side::Staged)
    }
    pub(super) fn stage_selection(&mut self) {
        if self.marked.is_empty() && self.expand_directory() {
            return;
        }
        let Some((side, file)) = self.working() else {
            return;
        };
        let side = *side;
        let files = if self.marked.is_empty() {
            vec![file.clone()]
        } else {
            self.status
                .as_ref()
                .unwrap()
                .files
                .iter()
                .filter(|(s, f)| *s == side && self.marked.contains(&f.path))
                .map(|(_, f)| f.clone())
                .collect()
        };
        self.update_index(side, files, false);
    }
    pub(super) fn update_index(
        &mut self,
        side: Side,
        files: Vec<crate::git::File>,
        confirmed: bool,
    ) {
        self.status_task.invalidate();
        self.index_busy = true;
        self.notice = Some("Updating the index…".into());
        let (repo, tx) = (self.repo.clone(), self.tx.clone());
        let dirs = self.expanded_dirs.clone();
        thread::spawn(move || {
            let checked = if side == Side::Conflicted && !confirmed {
                repo.conflict_warning(&files)
            } else {
                Ok(None)
            };
            if let Ok(Some(message)) = checked {
                let _ = tx.send(Msg::StageWarning(files, message));
                return;
            }
            let result = checked
                .and_then(|_| repo.change_index(side, &files))
                .map(|()| {
                    let verb = if side == Side::Staged {
                        "Unstaged"
                    } else {
                        "Staged"
                    };
                    format!(
                        "{verb} {} {}",
                        files.len(),
                        if files.len() == 1 { "file" } else { "files" }
                    )
                })
                .map_err(|e| format!("{e:#}"));
            let status = repo
                .expanded_status(&Job::default(), &dirs)
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Index(result, status));
        });
    }
    pub fn finish_change(&mut self, mut draft: Draft, result: Result<String>) {
        match result {
            Ok(message) => self.notice = Some(message),
            Err(error) => {
                draft.error = Some(format!("{error:#}"));
                self.popup = Some(Popup::Commit(draft));
            }
        }
        self.read_status();
        self.refresh_history();
        self.read_outgoing();
    }
    pub(super) fn toggle_mark(&mut self) {
        if self.expand_directory() {
            return;
        }
        if let Some((_, f)) = self.working() {
            let path = f.path.clone();
            if !self.marked.remove(&path) {
                self.marked.insert(path);
            }
        }
    }
    pub(super) fn switch_section(&mut self) {
        if let (Some((side, _)), Some(status)) = (self.working(), &self.status)
            && let Some(i) = status
                .files
                .iter()
                .position(|(s, _)| s > side)
                .or_else(|| status.files.iter().position(|(s, _)| s != side))
        {
            self.marked.clear();
            self.index = i;
            self.focus = Focus::List;
            self.read_patch(false);
        }
    }
    pub(super) fn outgoing_key(&mut self, index: usize, code: KeyCode) {
        let delta = match code {
            KeyCode::Esc => return,
            KeyCode::Up => -1,
            KeyCode::Down => 1,
            KeyCode::PageUp => -12,
            KeyCode::PageDown => 12,
            _ => 0,
        };
        let count = self.outgoing.as_ref().map_or(0, |o| o.commits.len());
        let next = shifted(index, delta, count);
        if delta > 0
            && next + 12 >= count
            && count == self.outgoing_limit
            && self.outgoing.as_ref().is_some_and(|o| o.more)
        {
            self.outgoing_limit = self.outgoing_limit.saturating_mul(2);
            self.read_outgoing();
        }
        self.popup = Some(Popup::Outgoing(next));
    }
}
