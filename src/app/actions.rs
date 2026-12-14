use super::{
    App, BranchDialog, BranchList, BranchOp, Draft, Focus, Form, Integration, IntegrationKind,
    KeyCode, Msg, Popup, RebaseAction, Side, Status, View,
};
#[derive(Clone)]
pub enum Action {
    EditFile,
    Index,
    Mark,
    Section,
    Commit,
    Push,
    Pull,
    Outgoing,
    Search,
    ClearSearch,
    Branch(BranchOp),
    FindBranch,
    Scope,
    Metadata,
    Parent(usize, String),
    More,
    Refresh,
    Quit,
}
impl Action {
    pub fn title(&self, app: &App) -> String {
        match self {
            Self::EditFile => "Open file in editor  ·  e".into(),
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
            Self::Section => "Switch file section  ·  Shift / F4".into(),
            Self::Commit => "Commit staged changes…  ·  c".into(),
            Self::Push => "Push current branch  ·  p".into(),
            Self::Pull => "Pull with rebase  ·  s".into(),
            Self::Outgoing => "View unpushed commits…".into(),
            Self::Search => "Search history…".into(),
            Self::Branch(BranchOp::Publish { remote, .. }) => format!("Create branch on {remote}…"),
            Self::Branch(BranchOp::Fetch(_)) if app.view.is_history() => {
                "Fetch all remotes…".into()
            }
            Self::Branch(BranchOp::Integrate(op)) => format!("{}…", op.description()),
            Self::Branch(op) => format!("{}…", op.title()),
            Self::FindBranch => "Search branches…".into(),
            Self::ClearSearch => "Return to graph".into(),
            Self::Scope => if app.history.all {
                "Show current HEAD"
            } else {
                "Show all branches"
            }
            .into(),
            Self::Metadata => "Read commit metadata".into(),
            Self::Parent(i, hash) => format!("Compare with parent {} · {:.10}", i + 1, hash),
            Self::More => "Load more of this patch".into(),
            Self::Refresh => "Refresh repository".into(),
            Self::Quit => "Quit GitaRus".into(),
        }
    }
}

impl App {
    pub fn actions(&self) -> Vec<Action> {
        let mut actions = Vec::new();
        let status = self.changes.status.as_ref();
        if matches!(self.view, View::Changes | View::Branches)
            && let Some(status) = status
        {
            recovery_actions(status, &mut actions);
        }
        match self.view {
            View::Changes => self.changes.actions(&mut actions),
            View::Branches => self.branches.actions(status, &mut actions),
            View::History | View::Files => self.history.actions(self.view, &mut actions),
        }
        if matches!(self.view, View::Changes | View::Files)
            && self.preview.patch.as_ref().is_some_and(|p| p.truncated)
        {
            actions.push(Action::More);
        }
        actions.extend([Action::Refresh, Action::Quit]);
        actions
    }
    fn branch_dialog(&mut self, operation: BranchOp) {
        self.popup = Some(Popup::BranchAction(BranchDialog::new(operation)));
    }
    pub(super) fn act(&mut self, action: Action) {
        match action {
            Action::EditFile => {
                if let Some((_, file)) = self.changes.selected() {
                    self.changes.pending_editor = Some(file.path.clone());
                } else {
                    self.notice = Some("Select a file to edit".into());
                }
            }
            Action::Index => self.stage_selection(),
            Action::Mark => self.toggle_mark(),
            Action::Section => self.switch_section(),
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
            Action::Pull => {
                if let Some(source) = self
                    .changes
                    .status
                    .as_ref()
                    .and_then(|s| s.pull_source.clone())
                {
                    self.branch_dialog(BranchOp::Pull(source));
                } else {
                    self.notice = Some(
                        "Pull requires a configured upstream. Refresh Changes to review it.".into(),
                    );
                }
            }
            Action::Outgoing => self.popup = Some(Popup::Outgoing(0)),
            Action::FindBranch => {
                self.popup = Some(Popup::BranchFilter {
                    previous: self.branches.filter.value.clone(),
                });
            }
            Action::Branch(operation) => {
                if let BranchOp::Integrate(op) = &operation {
                    let preview = op.clone();
                    self.integration_task.start(
                        &self.repo,
                        &self.tx,
                        move |r, j| preview.preview(&r, j),
                        Msg::IntegrationPreview,
                    );
                }
                self.branch_dialog(operation);
            }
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
            Action::Metadata => {
                self.focus = Focus::Preview;
            }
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
        if let Some(branch) = switchable {
            actions.push(Action::Branch(BranchOp::Remove(branch.clone())));
        }
        actions.push(Action::FindBranch);
        if let Some(data) = &self.data
            && !data.remotes.is_empty()
        {
            let selected_remote = self.selected_remote();
            actions.push(Action::Branch(BranchOp::Fetch(selected_remote.cloned())));
            actions.extend(
                data.remotes
                    .iter()
                    .filter(|r| selected_remote.is_none_or(|selected| selected == *r))
                    .cloned()
                    .map(|remote| {
                        Action::Branch(BranchOp::Publish {
                            base: selected.cloned(),
                            remote,
                            name: String::new(),
                        })
                    }),
            );
        }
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
