use super::{App, BranchDialog, BranchOp, Draft, KeyCode, Popup, Side, View, shifted};
use crate::pull::Strategy;
use crate::reset::ResetMode;
impl App {
    pub(super) fn popup_key(&mut self, popup: Popup, code: KeyCode) {
        use KeyCode::*;
        match popup {
            Popup::Blame(state) => self.blame_key(state, code),
            Popup::Selection(state) => self.selection_key(state, code),
            Popup::Copying => self.popup = Some(Popup::Copying),
            Popup::Ignore(rule, pan) => match code {
                Esc => {}
                Enter => self.ignore(rule),
                _ => {
                    let delta = match code {
                        Left => -8,
                        Right => 8,
                        _ => 0,
                    };
                    let pan = shifted(pan, delta, rule.pattern.len());
                    self.popup = Some(Popup::Ignore(rule, pan));
                }
            },
            Popup::Stashes(state) => self.stash_key(state, code),
            Popup::Remotes(state) => self.remotes_key(state, code),
            Popup::Tags(state) => self.tags_key(state, code),
            Popup::Form(form) => self.form_key(form, code),
            Popup::Pick(picker) => self.picker_key(picker, code),
            Popup::StashReview(op, index) => self.stash_review_key(op, index, code),
            Popup::Loading(task) => match code {
                Esc => match task {
                    super::Loading::Review(_) => self.review_task.invalidate(),
                    super::Loading::RevertMessage(_) => self.show(View::Changes),
                },
                _ => self.popup = Some(Popup::Loading(task)),
            },
            Popup::Revert(review, index) => match code {
                Enter => self.revert(review),
                Esc => {}
                _ => {
                    let delta = match code {
                        Up => -1,
                        Down => 1,
                        PageUp => -12,
                        PageDown => 12,
                        _ => 0,
                    };
                    let index = shifted(index, delta, review.files.len());
                    self.popup = Some(Popup::Revert(review, index));
                }
            },
            Popup::StageWarning(files, warning) => match code {
                Enter => self.update_index(Side::Conflicted, files, true),
                Esc => {}
                _ => self.popup = Some(Popup::StageWarning(files, warning)),
            },
            Popup::DiscardDraft { draft, quit } => match code {
                Enter => self.quit = quit,
                Esc => self.popup = Some(Popup::Commit(draft)),
                _ => self.popup = Some(Popup::DiscardDraft { draft, quit }),
            },
            Popup::Commit(draft) => self.draft_key(draft, code),
            Popup::ChangeError(message) => {
                if !matches!(code, Enter | Esc) {
                    self.popup = Some(Popup::ChangeError(message));
                }
            }
            Popup::Outgoing(i) => self.outgoing_key(i, code),
            Popup::Actions(actions, i) => match code {
                Esc | F(1) => self.commit_branches_task.invalidate(),
                Enter if !matches!(actions[i], super::Action::CheckingBranches) => {
                    self.commit_branches_task.invalidate();
                    self.act(actions[i].clone());
                }
                code => {
                    let delta = match code {
                        Up => -1,
                        Down => 1,
                        _ => 0,
                    };
                    let new = shifted(i, delta, actions.len());
                    self.popup = Some(Popup::Actions(actions, new));
                }
            },
            Popup::BranchFilter { previous } => match code {
                Esc => {
                    self.branches.filter = previous.into();
                    self.branches.filter_changed();
                }
                Enter => {}
                code => {
                    self.branches.filter.key(code);
                    self.branches.filter_changed();
                    self.popup = Some(Popup::BranchFilter { previous });
                }
            },
            Popup::BranchAction(dialog) => self.branch_dialog_key(dialog, code),
            Popup::ConfirmHardReset(dialog) => match code {
                Enter => self.pending_branch = Some(dialog),
                Esc => {}
                _ => self.popup = Some(Popup::ConfirmHardReset(dialog)),
            },
            Popup::Search(mut form) => match code {
                Esc => {}
                Enter => {
                    if let Some(query) = form.query(&self.repo) {
                        self.history.results = Some(self.new_history(Some(query)));
                        self.show(View::History);
                    } else {
                        self.popup = Some(Popup::Search(form));
                    }
                }
                code => {
                    form.key(code);
                    self.popup = Some(Popup::Search(form));
                }
            },
        }
    }
    fn draft_key(&mut self, mut draft: Draft, code: KeyCode) {
        use KeyCode::*;
        match code {
            Esc if !draft.message.value.is_empty() => {
                self.popup = Some(Popup::DiscardDraft { draft, quit: false })
            }
            Esc => {}
            Enter if !draft.message.value.trim().is_empty() => {
                self.changes.pending_commit = Some(draft)
            }
            code => {
                if code == Enter {
                    draft.error = Some("Enter a commit message".into());
                } else if code == F(3) {
                    draft.message.insert("\n");
                } else {
                    draft.message.key(code);
                }
                self.popup = Some(Popup::Commit(draft));
            }
        }
    }
    fn branch_dialog_key(&mut self, mut dialog: BranchDialog, code: KeyCode) {
        use KeyCode::*;
        match code {
            Esc => {
                self.integration_task.invalidate();
                if self.view == View::History && dialog.revert_message().is_some() {
                    self.show(View::Changes);
                }
            }
            Enter if matches!(&dialog.operation, BranchOp::Reset(reset) if reset.mode == ResetMode::Hard) =>
            {
                self.popup = Some(Popup::ConfirmHardReset(dialog));
            }
            Enter
                if matches!(dialog.operation, BranchOp::Integrate(_))
                    && dialog.preview.is_none() =>
            {
                self.popup = Some(Popup::BranchAction(dialog));
            }
            Enter => {
                if let Err(message) = dialog.apply_input() {
                    dialog.error = Some(message.into());
                    self.popup = Some(Popup::BranchAction(dialog));
                } else {
                    self.pending_branch = Some(dialog);
                }
            }
            Tab if let BranchOp::Pull(pull) = dialog.operation => {
                let checkout = pull.checkout.clone();
                self.pick(super::picker::Purpose::PullSource(checkout, Some(pull)));
            }
            code => {
                let delta = match code {
                    Up | Left => -1,
                    Down | Right => 1,
                    _ => 0,
                };
                if let BranchOp::Pull(pull) = &mut dialog.operation {
                    let all = Strategy::ALL;
                    let index = all.iter().position(|&s| s == pull.strategy).unwrap();
                    pull.strategy = all[shifted(index, delta, all.len())];
                }
                if let BranchOp::Reset(reset) = &mut dialog.operation {
                    let modes = ResetMode::MODES;
                    let index = modes.iter().position(|&mode| mode == reset.mode).unwrap();
                    reset.mode = modes[shifted(index, delta, modes.len())];
                }
                if let Some(value) = &mut dialog.input {
                    value.key(code);
                }
                let pull = matches!(dialog.operation, BranchOp::Pull(_));
                if pull || dialog.operation.scrolls() {
                    let scroll = dialog.scroll.get();
                    dialog.scroll.set(match code {
                        // Up and Down choose the strategy of a pull. Page by
                        // one row, so even a tiny terminal shows every row.
                        Up | Down if pull => scroll,
                        PageUp if pull => scroll.saturating_sub(1),
                        PageDown if pull => scroll.saturating_add(1),
                        Up => scroll.saturating_sub(1),
                        Down => scroll.saturating_add(1),
                        PageUp => scroll.saturating_sub(5),
                        PageDown => scroll.saturating_add(5),
                        Home if dialog.input.is_none() => 0,
                        End if dialog.input.is_none() => u16::MAX,
                        _ => scroll,
                    });
                }
                self.popup = Some(Popup::BranchAction(dialog));
            }
        }
    }
}
