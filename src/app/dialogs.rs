use super::{App, BranchDialog, BranchOp, Draft, KeyCode, Popup, Side, View, shifted};
use crate::reset::ResetMode;
impl App {
    pub(super) fn popup_key(&mut self, popup: Popup, code: KeyCode) {
        use KeyCode::*;
        match popup {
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
            Popup::StashReview(op, index) => self.stash_review_key(op, index, code),
            Popup::Loading(title) => match code {
                Esc => self.review_task.invalidate(),
                _ => self.popup = Some(Popup::Loading(title)),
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
            Esc => self.integration_task.invalidate(),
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
            code => {
                if let BranchOp::Reset(reset) = &mut dialog.operation {
                    match code {
                        Up | Left => reset.mode = ResetMode::Soft,
                        Down | Right => reset.mode = ResetMode::Hard,
                        _ => {}
                    }
                }
                if let Some(value) = &mut dialog.input {
                    value.key(code);
                }
                self.popup = Some(Popup::BranchAction(dialog));
            }
        }
    }
}
