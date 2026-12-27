use super::palette::Palette;
use super::{
    App, BranchDialog, BranchList, BranchOp, Draft, Focus, Form, Integration, IntegrationKind,
    KeyCode, Msg, Popup, RebaseAction, Side, Status, View,
};
use crate::branches::Branches;
use crate::clipboard::Value;
use crate::commit_action::{CommitAction, Kind};
use crate::force_push::ForcePush;
use crate::reset::{BranchReset, ResetMode};
use std::sync::Arc;

#[derive(Clone)]
pub enum Action {
    MarkBase(super::Endpoint),
    Compare(super::Endpoint, super::Endpoint),
    FileHistory(crate::file_history::FileRevision),
    Blame(crate::file_history::FileRevision, bool),
    /// The flag marks the version before a deletion.
    RestoreFile(crate::file_history::FileRevision, bool),
    FindFile,
    Back,
    Copy(Value),
    EditFile,
    EditPath(std::path::PathBuf),
    Ignore(crate::git::File),
    Index,
    Hunks,
    Revert,
    Mark,
    Section,
    Commit,
    Amend,
    Stash,
    Stashes,
    Push,
    /// Holds the full local ref.
    ForcePush(std::ffi::OsString),
    Pull,
    Outgoing,
    Reflog,
    Search,
    ClearSearch,
    Branch(BranchOp),
    Remotes,
    SetUpstream(crate::branches::Branch),
    Upstream(
        crate::branches::Branch,
        Option<Box<crate::branches::Branch>>,
    ),
    CreateTag(Arc<crate::git::Commit>),
    Tags,
    OnCommit(Kind, Arc<crate::git::Commit>),
    CheckingBranches,
    FindBranch,
    Scope,
    ToggleBranches,
    ToggleDetails,
    FocusPane(Focus),
    BranchTip {
        name: String,
        oid: String,
    },
    Parent(usize, String),
    More,
    Refresh,
    Quit,
}
impl Action {
    pub fn title(&self, app: &App) -> String {
        match self {
            Self::MarkBase(target) => format!("Mark comparison base · {}", target.label()),
            Self::Compare(base, target) => {
                format!("Compare {:.8} → {:.8} · {}", base.id, target.id, base.name)
            }
            Self::FileHistory(_) => "Show file history".into(),
            Self::Blame(_, true) => "Blame before deletion".into(),
            Self::Blame(_, false) => "Blame file".into(),
            Self::RestoreFile(_, true) => "Restore version before deletion…".into(),
            Self::RestoreFile(_, false) => "Restore this version…".into(),
            Self::FindFile => "Find tracked file…".into(),
            Self::Back => "Return  ·  Esc".into(),
            Self::Copy(value) => format!("Copy {}", value.kind()),
            Self::EditFile => "Open file in editor  ·  e".into(),
            Self::EditPath(_) => "Open file in editor".into(),
            Self::Hunks => "Select hunks or lines  ·  h".into(),
            Self::Ignore(_) => "Ignore in root .gitignore…".into(),
            Self::Index => {
                if app
                    .changes
                    .selected()
                    .is_some_and(|(s, _)| *s == Side::Staged)
                {
                    "Unstage files  ·  Space".into()
                } else {
                    "Stage files  ·  Space".into()
                }
            }
            Self::Mark => "Mark or unmark file  ·  x".into(),
            Self::Revert => "Revert selected changes…  ·  r".into(),
            Self::Section => "Switch file section  ·  Shift / F4".into(),
            Self::Commit => "Commit staged changes…  ·  c".into(),
            Self::Amend => "Amend last commit…".into(),
            Self::Stash => "Stash changes…".into(),
            Self::Stashes => "View stashes…".into(),
            Self::Push => "Push current branch  ·  p".into(),
            Self::ForcePush(local) => {
                let local = local.to_string_lossy();
                let name = local.strip_prefix("refs/heads/").unwrap_or(&local);
                format!("Force push {} with lease…", crate::git::label(name))
            }
            Self::Pull => "Pull…  ·  s".into(),
            Self::Remotes => "Manage remotes…".into(),
            Self::SetUpstream(branch) if branch.tracking.is_some() => "Change upstream…".into(),
            Self::SetUpstream(_) => "Set upstream…".into(),
            Self::Upstream(_, None) => "Unset upstream…".into(),
            Self::Upstream(branch, Some(_)) => {
                format!("Set as upstream of {}…", branch.display())
            }
            Self::CreateTag(_) => "Create tag here…".into(),
            Self::Tags => "View tags…".into(),
            Self::Outgoing => "View unpushed commits…".into(),
            Self::Reflog => "Browse reflog…".into(),
            Self::Search => "Search history…  ·  s".into(),
            Self::CheckingBranches => "Checking branches for this commit…".into(),
            Self::OnCommit(kind, _) => format!("{}…", kind.title()),
            Self::Branch(BranchOp::Checkout { branch, .. })
                if app.focused_view() == View::History =>
            {
                format!("Checkout branch · {}…", branch.display())
            }
            Self::Branch(BranchOp::Fetch(None))
                if app.view.is_history() && app.focused_view() != View::Branches =>
            {
                "Fetch all remotes…".into()
            }
            Self::Branch(BranchOp::Integrate(op)) => format!("{}…", op.description()),
            Self::Branch(op @ BranchOp::Create { .. }) => format!("{}…  ·  n", op.title()),
            Self::Branch(op) => format!("{}…", op.title()),
            Self::FindBranch => "Search branches…  ·  s".into(),
            Self::ClearSearch => "Return to graph".into(),
            Self::Scope => if app.history.all {
                "Show current HEAD"
            } else {
                "Show all branches"
            }
            .into(),
            Self::ToggleBranches => format!(
                "{} branch panel  ·  b",
                if app.history.branches_visible {
                    "Hide"
                } else {
                    "Show"
                }
            ),
            Self::ToggleDetails => format!(
                "{} commit details  ·  d",
                if app.history.details_visible {
                    "Hide"
                } else {
                    "Show"
                }
            ),
            Self::FocusPane(Focus::Branches) => "Focus branches  ·  1".into(),
            Self::FocusPane(Focus::List) => "Focus history graph  ·  2".into(),
            Self::FocusPane(Focus::Preview) => "Focus commit details  ·  3".into(),
            Self::BranchTip { name, .. } => format!("Show {name} in history  ·  g"),
            Self::Parent(i, hash) => format!("Compare with parent {} · {:.10}", i + 1, hash),
            Self::More => "Load more of this patch".into(),
            Self::Refresh => "Refresh repository".into(),
            Self::Quit => "Quit GitaRus  ·  q".into(),
        }
    }
}

impl App {
    pub fn actions(&self) -> Vec<Action> {
        let mut actions = Vec::new();
        if self.mode().is_some() {
            self.investigation_actions(&mut actions);
            self.copy_actions(&mut actions);
            if self.view == View::Files && self.preview.patch.as_ref().is_some_and(|p| p.truncated)
            {
                actions.push(Action::More);
            }
            actions.extend([Action::FindFile, Action::Back, Action::Quit]);
            return actions;
        }
        let status = self.changes.status.as_ref();
        if matches!(self.focused_view(), View::Changes | View::Branches)
            && let Some(status) = status
        {
            recovery_actions(status, &mut actions);
        }
        match self.focused_view() {
            View::Branches => {
                if self.view == View::History
                    && let Some(tip) = self.branches.tip_action()
                {
                    actions.push(tip);
                }
                self.branches.actions(status, &mut actions);
                actions.push(Action::Reflog);
            }
            View::Changes => self
                .changes
                .actions(&mut actions, self.preview.can_select_hunks),
            View::History | View::Files => {
                self.history.actions(self.view, &mut actions);
                if self.view == View::History
                    && let Some(commit) = self.history.active().selected()
                {
                    actions.push(Action::CreateTag(Arc::new(commit.clone())));
                }
                actions.push(Action::Tags);
                if self.view == View::History {
                    actions.push(Action::Reflog);
                }
                if self.view == View::History
                    && let Some(commit) = self.history.active().selected()
                    && status.and_then(Status::operation_name).is_none()
                {
                    let source = Arc::new(commit.clone());
                    for kind in [
                        Kind::Checkout,
                        Kind::Create(String::new()),
                        Kind::CherryPick,
                        Kind::Revert,
                    ] {
                        actions.push(Action::OnCommit(kind, source.clone()));
                    }
                    if let Some(data) = &self.branches.data
                        && self.branches.error.is_none()
                        && !self.history.all
                    {
                        actions.extend(self.commit_actions(data));
                    } else {
                        actions.push(Action::CheckingBranches);
                    }
                }
            }
        }
        self.investigation_actions(&mut actions);
        self.copy_actions(&mut actions);
        if self.view == View::History {
            actions.extend([Action::ToggleBranches, Action::ToggleDetails]);
            if self.focused_view() == View::Branches {
                actions.push(Action::FocusPane(Focus::List));
            } else {
                actions.push(Action::FocusPane(Focus::Branches));
            }
        }
        if let Some(sync) = self.sync_action() {
            actions.push(sync);
        }
        if matches!(self.view, View::Changes | View::Files)
            && self.preview.patch.as_ref().is_some_and(|p| p.truncated)
        {
            actions.push(Action::More);
        }
        actions.extend([Action::FindFile, Action::Refresh, Action::Quit]);
        actions
    }

    fn copy_actions(&self, actions: &mut Vec<Action>) {
        let file = match self.focused_view() {
            View::Changes => self.changes.selected().map(|(_, f)| f),
            View::Files => self.current_file(),
            View::Branches => {
                if let Some(branch) = self.branches.branch() {
                    let mut name = std::ffi::OsString::new();
                    if let Some(remote) = &branch.remote {
                        name.push(remote);
                        name.push("/");
                    }
                    name.push(&branch.name);
                    actions.push(Action::Copy(Value::Branch(name)));
                }
                return;
            }
            View::History => None,
        };
        if let Some(file) = file {
            actions.push(Action::Copy(Value::Path(file.path.as_os_str().to_owned())));
        }
        if let Some((_, target)) = self.comparison() {
            actions.push(Action::Copy(Value::Hash(target.id.clone())));
        } else if self.view.is_history()
            && let Some(commit) = self.history.active().selected()
        {
            actions.push(Action::Copy(Value::Hash(commit.id.clone())));
        }
    }

    fn copy(&mut self, value: Value) {
        self.popup = Some(Popup::Copying);
        let clipboard = self.clipboard.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = value
                .copy(clipboard.as_ref())
                .map(|()| format!("Copied {}", value.kind()))
                .map_err(crate::error_message);
            let _ = tx.send(Msg::Copied(result));
        });
    }

    pub(super) fn open_actions(&mut self) {
        let actions = self.actions();
        if actions
            .iter()
            .any(|a| matches!(a, Action::CheckingBranches))
            && let Some(commit) = self.history.active().selected()
        {
            let id = commit.id.clone();
            self.commit_branches_task.start(
                &self.repo,
                &self.tx,
                move |r, j| r.read_branches(j, Some(&id)),
                Msg::CommitBranches,
            );
        }
        self.popup = Some(Popup::Actions(Palette::new(actions), 0));
    }

    // HEAD-only history already guarantees reachability. In all-branches history
    // Git filters the candidates with --contains, including for search results.
    fn commit_actions(&self, branches: &Branches) -> Vec<Action> {
        let Some(commit) = self.history.active().selected() else {
            return Vec::new();
        };
        let current = branches.items.iter().find(|b| b.current);
        let switchable = branches
            .items
            .iter()
            .filter(|b| !b.current && !current.is_some_and(|head| head.upstream == b.reference));
        let checkout =
            |b: &crate::branches::Branch| Action::Branch(self.branches.checkout(b.clone()));
        let mut actions: Vec<_> = switchable
            .clone()
            .filter(|b| b.oid == commit.id)
            .map(checkout)
            .collect();
        if let Some(current) = current {
            if current.oid != commit.id {
                actions.push(Action::Branch(BranchOp::Reset(Box::new(BranchReset {
                    current: current.clone(),
                    target: commit.clone(),
                    mode: ResetMode::Soft,
                }))));
            }
        } else if actions.is_empty() && self.history.all {
            return switchable.map(checkout).collect();
        }
        actions
    }

    pub(super) fn resolve_commit_actions(&mut self, result: super::Outcome<Branches>) {
        if !matches!(&self.popup, Some(Popup::Actions(p, _)) if p.pending().is_some()) {
            return;
        }
        let resolved = match result {
            Ok(data) => self.commit_actions(&data),
            Err(error) => {
                self.notice = Some(error);
                Vec::new()
            }
        };
        if let Some(Popup::Actions(mut palette, index)) = self.popup.take() {
            let index = palette.resolve(self, index, resolved);
            self.popup = Some(Popup::Actions(palette, index));
        }
    }

    fn sync_action(&self) -> Option<Action> {
        let status = self.changes.status.as_ref()?;
        let target = self.changes.outgoing.as_ref()?.target.as_ref()?;
        let sync = crate::changes::BranchSync::review(status, target)?;
        match self.focused_view() {
            View::Changes => {}
            View::Branches if self.branches.branch()?.reference == sync.local_ref() => {}
            _ => return None,
        }
        Some(Action::Branch(BranchOp::Sync(sync)))
    }

    fn branch_dialog(&mut self, operation: BranchOp) {
        if let BranchOp::Integrate(op) = &operation {
            let preview = op.clone();
            self.integration_task.start(
                &self.repo,
                &self.tx,
                move |r, j| preview.preview(&r, j),
                Msg::IntegrationPreview,
            );
        }
        self.popup = Some(Popup::BranchAction(BranchDialog::new(operation)));
    }
    pub(super) fn act(&mut self, action: Action) {
        match action {
            Action::MarkBase(base) => {
                self.notice = Some(format!("Comparison base · {}", base.label()));
                self.base = Some(base);
            }
            Action::Compare(from, to) => self.compare(from, to),
            Action::FileHistory(file) => self.file_history(file),
            Action::Blame(file, deleted) => self.blame(file, deleted),
            Action::RestoreFile(file, deleted) => self.review_restore(file, deleted),
            Action::FindFile => self.find_file(),
            Action::EditPath(path) => self.changes.pending_editor = Some(path),
            Action::Back => self.back(),
            Action::Copy(value) => self.copy(value),
            Action::Ignore(file) => self.review("Checking .gitignore…", move |repo, job| {
                crate::ignore::Ignore::review(&repo, job, file).map(|rule| Popup::Ignore(rule, 0))
            }),
            Action::EditFile => {
                if let Some((_, file)) = self.changes.selected() {
                    self.changes.pending_editor = Some(file.path.clone());
                } else {
                    self.notice = Some("Select a file to edit".into());
                }
            }
            Action::Index => self.stage_selection(),
            Action::Hunks => self.select_hunks(),
            Action::Revert => self.review_revert(),
            Action::Mark => self.toggle_mark(),
            Action::Section => self.switch_section(),
            Action::Stash => self.save_stash(false, Default::default()),
            Action::Stashes => self.list_stashes(),
            Action::Amend => self.review("Reading last commit…", |repo, job| {
                Draft::amend(&repo, job).map(Popup::Commit)
            }),
            Action::Commit => {
                if let Some(name) = self
                    .changes
                    .status
                    .as_ref()
                    .and_then(Status::operation_name)
                {
                    self.notice = Some(format!(
                        "Use F1 → Continue {name} to commit the staged resolution."
                    ));
                } else if self.changes.has_staged() {
                    self.popup = Some(Popup::Commit(Draft::default()));
                } else {
                    self.notice = Some("Stage files before committing".into());
                }
            }
            Action::Push => {
                if let Some(target) = self
                    .changes
                    .outgoing
                    .as_ref()
                    .and_then(|o| o.target.clone())
                {
                    self.branch_dialog(BranchOp::Push(target));
                } else {
                    self.notice = Some("Review a push destination in Unpushed first.".into());
                }
            }
            Action::ForcePush(local) => {
                self.review("Checking the last fetched tip…", move |repo, job| {
                    let op = ForcePush::review(&repo, job, local)?;
                    Ok(Popup::BranchAction(BranchDialog::new(BranchOp::ForcePush(
                        Box::new(op),
                    ))))
                })
            }
            Action::Pull => self.pull(),
            Action::Reflog => self.open_reflog(),
            Action::Remotes => self.list_remotes(),
            Action::SetUpstream(branch) => self.pick(super::picker::Purpose::Upstream(branch)),
            Action::Upstream(branch, target) => {
                self.review_upstream(branch, target.map(|target| *target));
            }
            Action::CreateTag(commit) => self.open_form(super::form::Purpose::CreateTag(commit)),
            Action::Tags => self.list_tags(),
            Action::Outgoing => self.popup = Some(Popup::Outgoing(0)),
            Action::FindBranch => {
                self.popup = Some(Popup::BranchFilter {
                    previous: self.branches.filter.value.clone(),
                });
            }
            Action::Branch(operation) => self.branch_dialog(operation),
            Action::OnCommit(kind, commit) => {
                self.review("Checking commit and checkout…", move |repo, job| {
                    let review = CommitAction::review(&repo, job, kind, commit)?;
                    Ok(Popup::BranchAction(BranchDialog::new(BranchOp::OnCommit(
                        Box::new(review),
                    ))))
                })
            }
            Action::CheckingBranches => {}
            Action::Search => self.popup = Some(Popup::Search(Form::new())),
            Action::ClearSearch => {
                self.history.results = None;
                self.show(View::History);
            }
            Action::Scope => {
                self.history.all = !self.history.all;
                self.history.results = None;
                self.history.graph = self.new_history(None);
                self.show(View::History);
            }
            Action::FocusPane(Focus::List) => self.focus = Focus::List,
            Action::FocusPane(Focus::Branches) => self.set_branch_panel(true),
            Action::FocusPane(Focus::Preview) => self.set_detail_panel(true),
            Action::ToggleBranches => self.set_branch_panel(!self.history.branches_visible),
            Action::ToggleDetails => self.set_detail_panel(!self.history.details_visible),
            Action::BranchTip { name, oid } => self.locate_branch_tip(name, oid),
            Action::Parent(i, hash) => {
                if self.history.detail.as_ref().and_then(|d| d.parents.get(i)) != Some(&hash) {
                    return;
                }
                self.files.parent = i;
                self.focus = Focus::List;
                self.read_files();
            }
            Action::More => {
                self.preview.limit = self.preview.limit.saturating_mul(2);
                self.read_patch(true);
            }
            Action::Refresh => self.refresh(),
            Action::Quit => self.quit = true,
        }
    }
}

fn recovery_actions(status: &Status, actions: &mut Vec<Action>) {
    let resolved = status.section(Side::Conflicted).is_empty();
    if let Some(state) = &status.pending_rebase {
        let mut add = |step| {
            actions.push(Action::Branch(BranchOp::RebaseStep(
                step,
                Box::new(state.clone()),
            )))
        };
        if resolved {
            add(RebaseAction::Continue);
        }
        if state.commit.is_some() {
            add(RebaseAction::Skip);
        }
        add(RebaseAction::Abort);
    } else if let Some(merge) = &status.pending_merge {
        if resolved {
            actions.push(Action::Branch(BranchOp::ContinueMerge(merge.clone())));
        }
        actions.push(Action::Branch(BranchOp::AbortMerge(merge.clone())));
    } else if let Some(state) = &status.sequence {
        use crate::recovery::Step;
        for step in [Step::Continue, Step::Skip, Step::Abort] {
            if resolved || !matches!(step, Step::Continue) {
                actions.push(Action::Branch(BranchOp::Sequence(step, state.clone())));
            }
        }
    }
}

impl BranchList {
    pub(super) fn tip_action(&self) -> Option<Action> {
        let branch = self.branch()?;
        Some(Action::BranchTip {
            name: branch.display(),
            oid: branch.oid.clone(),
        })
    }

    pub(super) fn actions(&self, status: Option<&Status>, actions: &mut Vec<Action>) {
        let selected = self.branch();
        let switchable = selected.filter(|b| !b.current);
        if let Some(branch) = switchable {
            actions.push(Action::Branch(self.checkout(branch.clone())));
            if status.and_then(Status::operation_name).is_none()
                && let Some(current) = self.current()
            {
                for kind in [IntegrationKind::Merge, IntegrationKind::Rebase] {
                    actions.push(Action::Branch(BranchOp::Integrate(Box::new(Integration {
                        kind,
                        selected: branch.clone(),
                        current: current.clone(),
                    }))));
                }
            }
        }
        actions.push(self.create_action(status));
        if let Some(branch) = selected.filter(|b| b.remote.is_none())
            && status.and_then(Status::operation_name).is_none()
            && let Some(name) = branch.name.to_str()
        {
            actions.push(Action::Branch(BranchOp::Rename {
                branch: branch.clone(),
                name: name.into(),
            }));
        }
        if status.and_then(Status::operation_name).is_none() {
            match selected {
                Some(local) if local.remote.is_none() => {
                    actions.push(Action::SetUpstream(local.clone()));
                    if local.tracking.is_some() {
                        actions.push(Action::Upstream(local.clone(), None));
                    }
                    if self.data.as_ref().is_some_and(|d| !d.remotes.is_empty()) {
                        actions.push(Action::ForcePush(local.reference.clone()));
                    }
                }
                Some(target) => {
                    if let Some(current) = self.current().filter(|local| !local.tracks(target)) {
                        actions.push(Action::Upstream(
                            current.clone(),
                            Some(target.clone().into()),
                        ));
                    }
                }
                None => {}
            }
        }
        if let Some(branch) = switchable {
            actions.push(Action::Branch(BranchOp::Remove(branch.clone())));
        }
        actions.push(Action::FindBranch);
        if let Some(data) = &self.data
            && !data.remotes.is_empty()
        {
            actions.push(Action::Branch(BranchOp::Fetch(
                self.selected_remote().cloned(),
            )));
        }
        actions.push(Action::Remotes);
    }
    fn create_action(&self, status: Option<&Status>) -> Action {
        let base = self.branch().cloned();
        Action::Branch(BranchOp::Create {
            unborn: base.is_none() && status.is_some_and(|s| s.unborn),
            base,
            name: String::new(),
        })
    }
    pub(super) fn shortcut(&self, key: KeyCode, status: Option<&Status>) -> Option<Action> {
        match key {
            KeyCode::Char('n') => Some(self.create_action(status)),
            KeyCode::Char('s' | '/') => Some(Action::FindBranch),
            _ => None,
        }
    }
}
