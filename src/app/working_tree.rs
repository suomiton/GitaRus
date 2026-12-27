use super::{App, Draft, Focus, Job, Msg, Outcome, Popup, Side, Status, View, shifted};
use crate::git::File;
use anyhow::Result;
use crossterm::event::KeyCode;
use std::thread;

impl App {
    pub(super) fn read_outgoing(&mut self) {
        let limit = if self.view != View::Changes {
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
        self.invalidate_saved_changes();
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
        if let Some((side, files)) = self.changes.selection() {
            self.update_index(side, files, false);
        }
    }

    pub(super) fn review_revert(&mut self) {
        let Some((side, files)) = self.changes.selection() else {
            return;
        };
        if side == Side::Conflicted {
            self.notice = Some("Resolve the selected conflict before reverting.".into());
            return;
        }
        self.changes.index_busy = true;
        self.notice = Some("Reading selected changes…".into());
        let (repo, tx) = (self.repo.clone(), self.tx.clone());
        thread::spawn(move || {
            let result =
                crate::revert::Revert::review(&repo, side, files).map_err(crate::error_message);
            let _ = tx.send(Msg::RevertReview(result));
        });
    }

    pub(super) fn revert(&mut self, review: crate::revert::Revert) {
        self.write_files("Reverting selected files…", move |repo, _| {
            Some(review.run(repo).map(|()| review.success_message()))
        });
    }

    pub(super) fn ignore(&mut self, review: crate::ignore::Ignore) {
        self.write_files("Updating .gitignore…", move |repo, _| {
            Some(review.append(repo))
        });
    }

    pub(super) fn update_index(
        &mut self,
        side: Side,
        files: Vec<crate::git::File>,
        confirmed: bool,
    ) {
        self.write_files("Updating the index…", move |repo, tx| {
            let checked = if side != Side::Staged && !confirmed {
                repo.conflict_warning(&files)
            } else {
                Ok(None)
            };
            if let Ok(Some(message)) = checked {
                let _ = tx.send(Msg::StageWarning(files, message));
                return None;
            }
            Some(
                checked
                    .and_then(|_| repo.change_index(side, &files))
                    .map(|()| {
                        let verb = if side == Side::Staged {
                            "Unstaged"
                        } else {
                            "Staged"
                        };
                        format!("{verb} {}", crate::counted(files.len(), "file"))
                    }),
            )
        });
    }

    pub(super) fn write_files(
        &mut self,
        notice: &str,
        write: impl FnOnce(&crate::git::Repo, &super::Sender<Msg>) -> Option<Result<String>>
        + Send
        + 'static,
    ) {
        self.changes.status_task.invalidate();
        self.changes.index_busy = true;
        self.notice = Some(notice.into());
        let (repo, tx) = (self.repo.clone(), self.tx.clone());
        let dirs = self.changes.expanded_dirs.clone();
        thread::spawn(move || {
            let Some(result) = write(&repo, &tx) else {
                return;
            };
            let result = result.map_err(crate::error_message);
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
                let mut message = crate::error_message(error);
                match draft.refresh_amend(&self.repo) {
                    Ok(true) => message.push_str("\nIndex changed. Review the updated staged files before pressing Enter again."),
                    Ok(false) => {}
                    Err(error) => message.push_str(&format!("\nCould not refresh staged files. {error:#}")),
                }
                draft.error = Some(message);
                self.popup = Some(Popup::Commit(draft));
            }
        }
        self.read_status();
        self.refresh_history();
        self.read_outgoing();
    }
    pub(super) fn toggle_mark(&mut self) {
        let Some((side, file)) = self.changes.selected() else {
            return;
        };
        let (side, path) = (*side, file.path.clone());
        let now = std::time::Instant::now();
        if self
            .changes
            .last_mark
            .take()
            .is_some_and(|(last, section, previous)| {
                section == side
                    && previous == path
                    && now.duration_since(last) <= std::time::Duration::from_millis(450)
            })
        {
            if let Some(status) = &self.changes.status {
                self.changes.marked = status.files[status.section(side)]
                    .iter()
                    .map(|(_, file)| file.path.clone())
                    .collect();
            }
        } else {
            self.changes.last_mark = Some((now, side, path.clone()));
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
    fn selection(&self) -> Option<(Side, Vec<File>)> {
        let (side, file) = self.selected()?;
        let status = self.status.as_ref()?;
        let files = if self.marked.is_empty() {
            vec![file.clone()]
        } else {
            status.files[status.section(*side)]
                .iter()
                .filter(|(_, file)| self.marked.contains(&file.path))
                .map(|(_, file)| file.clone())
                .collect()
        };
        Some((*side, files))
    }
    pub fn selected(&self) -> Option<&(Side, File)> {
        self.status.as_ref()?.files.get(self.index)
    }
    pub(super) fn has_staged(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|s| !s.section(Side::Staged).is_empty())
    }

    pub(super) fn actions(&self, actions: &mut Vec<super::Action>, can_select_hunks: bool) {
        use super::Action;
        if let Some((side, file)) = self.selected() {
            actions.extend([
                Action::Index,
                Action::Mark,
                Action::Section,
                Action::EditFile,
            ]);
            if can_select_hunks {
                actions.push(Action::Hunks);
            }
            if *side != Side::Conflicted {
                actions.push(Action::Revert);
            }
            if file.status == "?" {
                actions.push(Action::Ignore(file.clone()));
            }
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
        if self
            .status
            .as_ref()
            .is_some_and(|s| !s.unborn && s.operation_name().is_none())
        {
            actions.extend([Action::Amend, Action::Stash]);
        }
        actions.push(Action::Stashes);
        actions.extend([Action::Outgoing, Action::Push]);
        if let Some(status) = &self.status
            && !status.unborn
            && status.operation_name().is_none()
            && let Some(branch) = &status.local_branch
            && self.outgoing.as_ref().is_some_and(|o| o.target.is_some())
        {
            let mut local = std::ffi::OsString::from("refs/heads/");
            local.push(branch);
            actions.push(Action::ForcePush(local));
        }
        actions.push(Action::Pull);
    }
    pub(super) fn shortcut(key: KeyCode) -> Option<super::Action> {
        use super::Action;
        Some(match key {
            KeyCode::Char(' ') => Action::Index,
            KeyCode::Char('h') => Action::Hunks,
            KeyCode::Char('e') => Action::EditFile,
            KeyCode::Char('x') => Action::Mark,
            KeyCode::Char('r') => Action::Revert,
            KeyCode::F(4) => Action::Section,
            KeyCode::Char('c') => Action::Commit,
            KeyCode::Char('p') => Action::Push,
            KeyCode::Char('s') => Action::Pull,
            _ => return None,
        })
    }
}
