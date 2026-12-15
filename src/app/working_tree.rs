use super::{App, Draft, Focus, Job, Msg, Outcome, Popup, Side, Status, View, shifted};
use crate::git::File;
use anyhow::Result;
use crossterm::event::KeyCode;
use std::thread;

impl App {
    pub(super) fn read_outgoing(&mut self) {
        let limit = if self.view == View::Branches {
            0 // The branch action menu only needs the push destination.
        } else {
            self.changes.outgoing_limit
        };
        self.changes.outgoing = None;
        self.changes.outgoing_error = None;
        self.changes.outgoing_task.start(
            &self.repo,
            &self.tx,
            move |r, j| r.outgoing(j, limit),
            Msg::Outgoing,
        );
    }
    fn replace_status(&mut self, status: Status) {
        let old_side = self.changes.selected().map(|(side, _)| *side);
        let pos = self.changes.selected().and_then(|(side, file)| {
            status
                .files
                .iter()
                .position(|(s, f)| s == side && f.path == file.path)
        });
        self.changes.index = pos
            .or_else(|| {
                status
                    .files
                    .iter()
                    .enumerate()
                    .filter(|(_, (side, _))| Some(*side) == old_side)
                    .min_by_key(|(i, _)| i.abs_diff(self.changes.index))
                    .map(|(i, _)| i)
            })
            .unwrap_or_else(|| self.changes.index.min(status.files.len().saturating_sub(1)));
        let retained = status
            .files
            .iter()
            .filter(|(s, _)| Some(*s) == old_side)
            .filter(|(_, f)| self.changes.marked.contains(&f.path))
            .map(|(_, f)| f.path.clone())
            .collect();
        self.changes.marked = retained;
        self.changes.status = Some(status);
        self.changes.status_error = None;
        if self.view == View::Changes {
            self.read_patch(false);
        }
    }
    pub(super) fn accept_status(&mut self, status: Outcome<Status>) {
        match status {
            Ok(status) => self.replace_status(status),
            Err(error) => {
                self.changes.status = None;
                self.changes.marked.clear();
                self.read_patch(false);
                self.changes.status_error = Some(error);
            }
        }
    }
    pub(super) fn stage_selection(&mut self) {
        if self.changes.marked.is_empty() && self.expand_directory() {
            return;
        }
        let Some((side, file)) = self.changes.selected() else {
            return;
        };
        let side = *side;
        let files = if self.changes.marked.is_empty() {
            vec![file.clone()]
        } else {
            self.changes
                .status
                .as_ref()
                .unwrap()
                .files
                .iter()
                .filter(|(s, f)| *s == side && self.changes.marked.contains(&f.path))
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
        self.changes.status_task.invalidate();
        self.changes.index_busy = true;
        self.notice = Some("Updating the index…".into());
        let (repo, tx) = (self.repo.clone(), self.tx.clone());
        let dirs = self.changes.expanded_dirs.clone();
        thread::spawn(move || {
            let checked = if side != Side::Staged && !confirmed {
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
                    format!("{verb} {}", crate::counted(files.len(), "file"))
                })
                .map_err(crate::error_message);
            let status = repo
                .expanded_status(&Job::default(), &dirs)
                .map_err(crate::error_message);
            let _ = tx.send(Msg::Index(result, status));
        });
    }
    pub fn finish_change(&mut self, mut draft: Draft, result: Result<String>) {
        match result {
            Ok(message) => self.notice = Some(message),
            Err(error) => {
                draft.error = Some(crate::error_message(error));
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
        if let Some((_, f)) = self.changes.selected() {
            let path = f.path.clone();
            if !self.changes.marked.remove(&path) {
                self.changes.marked.insert(path);
            }
        }
    }
    pub(super) fn switch_section(&mut self) {
        if let (Some((side, _)), Some(status)) = (self.changes.selected(), &self.changes.status)
            && let Some(i) = status.next_section(*side)
        {
            self.changes.marked.clear();
            self.changes.index = i;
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
        let count = self
            .changes
            .outgoing
            .as_ref()
            .map_or(0, |o| o.commits.len());
        let next = shifted(index, delta, count);
        if delta > 0
            && next + 12 >= count
            && count == self.changes.outgoing_limit
            && self.changes.outgoing.as_ref().is_some_and(|o| o.more)
        {
            self.changes.outgoing_limit = self.changes.outgoing_limit.saturating_mul(2);
            self.read_outgoing();
        }
        self.popup = Some(Popup::Outgoing(next));
    }
}

impl super::ChangesState {
    pub fn selected(&self) -> Option<&(Side, File)> {
        self.status.as_ref()?.files.get(self.index)
    }
    pub(super) fn has_staged(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|s| !s.section(Side::Staged).is_empty())
    }

    pub(super) fn actions(&self, actions: &mut Vec<super::Action>) {
        use super::Action;
        if self.selected().is_some() {
            actions.extend([
                Action::Index,
                Action::Mark,
                Action::Section,
                Action::EditFile,
            ]);
        }
        if self
            .status
            .as_ref()
            .and_then(Status::operation_name)
            .is_none()
            && self.has_staged()
        {
            actions.push(Action::Commit);
        }
        actions.extend([Action::Outgoing, Action::Push, Action::Pull]);
    }
    pub(super) fn shortcut(key: KeyCode) -> Option<super::Action> {
        use super::Action;
        Some(match key {
            KeyCode::Char(' ') => Action::Index,
            KeyCode::Char('e') => Action::EditFile,
            KeyCode::Char('x') => Action::Mark,
            KeyCode::F(4) => Action::Section,
            KeyCode::Char('c') => Action::Commit,
            KeyCode::Char('p') => Action::Push,
            KeyCode::Char('s') => Action::Pull,
            _ => return None,
        })
    }
}
