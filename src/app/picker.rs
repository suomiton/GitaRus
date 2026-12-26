//! Choose a fetched remote branch or a remote. Picking only returns the
//! selection to its purpose. It never changes the configuration.
use super::{App, BranchDialog, BranchOp, KeyCode, Popup, shifted};
use crate::branches::Branch;
use crate::input::TextInput;
use crate::pull::{Checkout, Pull};
use crate::remotes::{Remote, shown};
use crate::tags::{self, Tag};
use crate::upstream::Upstream;

#[derive(Clone)]
pub enum Purpose {
    /// Holds the pull to return to when choosing another source is cancelled.
    PullSource(Checkout, Option<Box<Pull>>),
    Upstream(Branch),
    PushTag(Tag),
    DeleteRemoteTag(Tag),
}

pub enum Choice {
    Branch(Branch),
    Remote(Remote),
}

impl Choice {
    pub fn name(&self) -> String {
        match self {
            Self::Branch(branch) => branch.display(),
            Self::Remote(remote) => remote.name.clone(),
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Self::Branch(branch) => format!("{:.8}  {}", branch.oid, branch.subject),
            Self::Remote(remote) => shown(&remote.push),
        }
    }
}

pub struct Picker {
    pub purpose: Purpose,
    pub choices: Vec<Choice>,
    pub filter: TextInput,
    pub index: usize,
}

impl Picker {
    pub fn title(&self) -> String {
        match &self.purpose {
            Purpose::PullSource(..) => "Pull from".into(),
            Purpose::Upstream(branch) => format!("Upstream for {}", branch.display()),
            Purpose::PushTag(tag) => format!("Push tag {} to", tag.name()),
            Purpose::DeleteRemoteTag(tag) => format!("Delete tag {} from", tag.name()),
        }
    }

    pub fn empty_message(&self) -> &'static str {
        if !self.choices.is_empty() {
            return "No matches";
        }
        match self.purpose {
            Purpose::PullSource(..) | Purpose::Upstream(_) => {
                "No fetched remote branches. Use F1 in Branches to add a remote or fetch."
            }
            Purpose::PushTag(_) | Purpose::DeleteRemoteTag(_) => {
                "No remotes. Use F1 → Manage remotes in Branches to add one."
            }
        }
    }

    pub fn matches(&self) -> Vec<&Choice> {
        let query = self.filter.value.to_lowercase();
        self.choices
            .iter()
            .filter(|choice| choice.name().to_lowercase().contains(&query))
            .collect()
    }
}

impl App {
    pub(super) fn pick(&mut self, purpose: Purpose) {
        self.review("Reading remotes…", move |repo, job| {
            let mut index = 0;
            let choices: Vec<_> = match &purpose {
                Purpose::PullSource(..) | Purpose::Upstream(_) => repo
                    .branches(job)?
                    .items
                    .into_iter()
                    .filter(|branch| branch.remote.is_some())
                    .map(Choice::Branch)
                    .collect(),
                Purpose::PushTag(_) | Purpose::DeleteRemoteTag(_) => Remote::list(&repo, job)?
                    .into_iter()
                    .map(Choice::Remote)
                    .collect(),
            };
            if let Purpose::Upstream(local) = &purpose {
                let current = |choice: &Choice| {
                    matches!(choice, Choice::Branch(b) if b.reference == local.upstream)
                };
                index = choices.iter().position(current).unwrap_or(0);
            }
            Ok(Popup::Pick(Box::new(Picker {
                purpose,
                choices,
                filter: TextInput::default(),
                index,
            })))
        });
    }

    pub(super) fn picker_key(&mut self, mut picker: Box<Picker>, code: KeyCode) {
        use KeyCode::*;
        match code {
            Esc => {
                if let Purpose::PullSource(_, Some(pull)) = picker.purpose {
                    self.open_dialog(BranchOp::Pull(pull));
                }
                return;
            }
            Enter => {
                let selected = picker
                    .matches()
                    .get(picker.index)
                    .map(|choice| match choice {
                        Choice::Branch(branch) => Choice::Branch(branch.clone()),
                        Choice::Remote(remote) => Choice::Remote(remote.clone()),
                    });
                if let Some(choice) = selected {
                    return self.picked(picker.purpose, choice);
                }
            }
            Up | Down | PageUp | PageDown => {
                let delta = match code {
                    Up => -1,
                    Down => 1,
                    PageUp => -12,
                    _ => 12,
                };
                picker.index = shifted(picker.index, delta, picker.matches().len());
            }
            _ => {
                let before = picker.filter.value.clone();
                picker.filter.key(code);
                if picker.filter.value != before {
                    picker.index = 0;
                }
            }
        }
        self.popup = Some(Popup::Pick(picker));
    }

    fn picked(&mut self, purpose: Purpose, choice: Choice) {
        match (purpose, choice) {
            (Purpose::PullSource(checkout, previous), Choice::Branch(branch)) => {
                let mut pull = checkout.pull_from(&branch);
                if let Some(previous) = previous {
                    pull.strategy = previous.strategy;
                }
                self.open_dialog(BranchOp::Pull(Box::new(pull)));
            }
            (Purpose::Upstream(local), Choice::Branch(target)) => {
                self.review_upstream(local, Some(target));
            }
            (Purpose::PushTag(tag), Choice::Remote(remote)) => {
                self.review_tag(tags::Change::Push(tag, remote));
            }
            (Purpose::DeleteRemoteTag(tag), Choice::Remote(remote)) => {
                self.review_tag(tags::Change::DeleteRemote(tag, remote));
            }
            _ => {}
        }
    }

    pub(super) fn open_dialog(&mut self, operation: BranchOp) {
        self.popup = Some(Popup::BranchAction(BranchDialog::new(operation)));
    }

    pub(super) fn review_upstream(&mut self, local: Branch, target: Option<Branch>) {
        self.review("Checking the upstream…", move |repo, job| {
            let op = Upstream::review(&repo, job, local, target)?;
            Ok(Popup::BranchAction(BranchDialog::new(BranchOp::Upstream(
                Box::new(op),
            ))))
        });
    }

    pub(super) fn review_tag(&mut self, change: tags::Change) {
        self.review("Checking the tag…", move |repo, job| {
            let op = tags::Operation::review(&repo, job, change)?;
            Ok(Popup::BranchAction(BranchDialog::new(BranchOp::Tag(
                Box::new(op),
            ))))
        });
    }

    pub(super) fn pull(&mut self) {
        let Some(status) = &self.changes.status else {
            self.notice = Some("Refresh Changes before pulling.".into());
            return;
        };
        match Checkout::review(status) {
            Ok(checkout) => match checkout.upstream_pull() {
                Some(pull) => self.open_dialog(BranchOp::Pull(Box::new(pull))),
                None => self.pick(Purpose::PullSource(checkout, None)),
            },
            Err(error) => self.notice = Some(crate::error_message(error)),
        }
    }
}
