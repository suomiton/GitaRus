mod working_tree;

use crate::branch_list::{BranchDialog, BranchList};
use crate::branches::{BranchKey, BranchOp, Branches};
use crate::changes::{Draft, Outgoing};
use crate::git::{
    Commit, Comparison, Detail, File, PREVIEW_BYTES, Patch, Repo, Row, Search, Side, Source, Status,
};
use crate::integration::{Integration, IntegrationKind};
use crate::process::Job;
use crate::rebase::RebaseAction;
use anyhow::Result;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, ModifierKeyCode};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::thread;

type Outcome<T> = Result<T, String>;
pub enum Msg {
    Console,
    Input(std::io::Result<Event>),
    IntegrationPreview(u64, Outcome<Vec<String>>),
    Branches(u64, Outcome<Branches>),
    StageWarning(Vec<File>, String),
    Index(Outcome<String>, Outcome<Status>),
    Outgoing(u64, Outcome<Outgoing>),
    Status(u64, Outcome<Status>),
    Page(u64, Outcome<Vec<Row>>, bool),
    Detail(u64, Outcome<Detail>),
    Files(u64, Outcome<Vec<File>>),
    Patch(u64, Outcome<Patch>),
}

#[derive(Default)]
struct Task {
    id: u64,
    job: Job,
}
impl Task {
    fn invalidate(&mut self) {
        self.job.cancel();
        self.id += 1;
    }
    fn start<T: Send + 'static>(
        &mut self,
        repo: &Repo,
        tx: &Sender<Msg>,
        work: impl FnOnce(Repo, &Job) -> Result<T> + Send + 'static,
        reply: impl FnOnce(u64, Outcome<T>) -> Msg + Send + 'static,
    ) {
        self.invalidate();
        self.job = Job::default();
        let (id, repo, tx, job) = (self.id, repo.clone(), tx.clone(), self.job.clone());
        thread::spawn(move || {
            let result = work(repo, &job).map_err(|e| format!("{e:#}"));
            if !job.cancelled() {
                let _ = tx.send(reply(id, result));
            }
        });
    }
}
impl Drop for Task {
    fn drop(&mut self) {
        self.job.cancel();
    }
}

pub struct History {
    id: u64,
    job: Job,
    next: Sender<()>,
    pub rows: Vec<Row>,
    pub index: usize,
    pub done: bool,
    pub waiting: bool,
    pub error: Option<String>,
    pub search: Option<Search>,
}
impl History {
    fn start(id: u64, repo: Repo, output: Sender<Msg>, all: bool, search: Option<Search>) -> Self {
        let job = Job::default();
        let worker = job.clone();
        let query = search.clone();
        let (next, requests) = mpsc::channel();
        thread::spawn(move || {
            let result = repo.history(&worker, all, query.as_ref(), |rows, done| {
                if worker.cancelled() || output.send(Msg::Page(id, Ok(rows), done)).is_err() {
                    return false;
                }
                done || requests.recv().is_ok()
            });
            if let Err(error) = result
                && !worker.cancelled()
            {
                let _ = output.send(Msg::Page(id, Err(format!("{error:#}")), true));
            }
        });
        Self {
            id,
            job,
            next,
            rows: Vec::new(),
            index: 0,
            done: false,
            waiting: true,
            error: None,
            search,
        }
    }
    fn more(&mut self) {
        if !self.done && !self.waiting {
            self.waiting = self.next.send(()).is_ok();
        }
    }
    fn select(&mut self, delta: isize) {
        for _ in 0..delta.unsigned_abs() {
            let pos = if delta < 0 {
                (0..self.index)
                    .rev()
                    .find(|&i| self.rows[i].commit.is_some())
            } else {
                (self.index + 1..self.rows.len()).find(|&i| self.rows[i].commit.is_some())
            };
            let Some(i) = pos else {
                break;
            };
            self.index = i;
        }
        if self.index + 12 >= self.rows.len() {
            self.more();
        }
    }
    pub fn selected(&self) -> Option<&Commit> {
        self.rows.get(self.index)?.commit.as_ref()
    }
}
impl Drop for History {
    fn drop(&mut self) {
        self.job.cancel();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Changes,
    History,
    Files,
    Branches,
}
impl View {
    pub fn is_history(self) -> bool {
        matches!(self, Self::History | Self::Files)
    }
    pub fn tab(self) -> usize {
        match self {
            Self::Changes => 0,
            Self::History | Self::Files => 1,
            Self::Branches => 2,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    List,
    Preview,
}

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
    CreateBranch,
    PublishBranch(String),
    CheckoutBranch,
    DeleteBranch,
    Branch(BranchOp),
    FindBranch,
    FetchBranches(Option<String>),
    Scope,
    Metadata,
    Parent(usize),
    More,
    Refresh,
    Quit,
}
impl Action {
    pub fn title(&self, app: &App) -> String {
        match self {
            Self::EditFile => "Open file in editor  ·  e".into(),
            Self::Index => {
                if app.working().is_some_and(|(s, _)| *s == Side::Staged) {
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
            Self::PublishBranch(r) => format!("Create branch on {r}…"),
            Self::CreateBranch => "Create local branch…".into(),
            Self::CheckoutBranch => "Check out branch…".into(),
            Self::Branch(BranchOp::Integrate(op)) => format!("{}…", op.description()),
            Self::Branch(op) => format!("{}…", op.title()),
            Self::DeleteBranch => "Delete branch…".into(),
            Self::FindBranch => "Search branches…".into(),
            Self::FetchBranches(_) if app.view.is_history() => "Fetch all remotes…".into(),
            Self::FetchBranches(_) => "Fetch branches…".into(),
            Self::ClearSearch => "Return to graph".into(),
            Self::Scope => if app.all {
                "Show current HEAD"
            } else {
                "Show all branches"
            }
            .into(),
            Self::Metadata => "Read commit metadata".into(),
            Self::Parent(i) => {
                let hash = &app.detail.as_ref().unwrap().parents[*i];
                format!("Compare with parent {} · {}", i + 1, &hash[..10])
            }
            Self::More => "Load more of this patch".into(),
            Self::Refresh => "Refresh repository".into(),
            Self::Quit => "Quit GitaRus".into(),
        }
    }
}

#[derive(Default)]
pub struct Form {
    pub fields: [String; 5],
    pub changes: bool,
    pub row: usize,
    pub cursor: usize, // byte offset at a character boundary
}
impl Form {
    fn query(&self) -> Search {
        let [term, author, since, until, path] = self.fields.clone();
        Search {
            changes: self.changes,
            term,
            author,
            since,
            until,
            path,
        }
    }
    fn key(&mut self, key: KeyCode) {
        match key {
            KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::BackTab => {
                let forward = matches!(key, KeyCode::Down | KeyCode::Tab);
                self.row = self
                    .row
                    .saturating_add_signed(if forward { 1 } else { -1 })
                    .min(6);
                self.cursor = self
                    .row
                    .checked_sub(1)
                    .and_then(|i| self.fields.get(i))
                    .map_or(0, String::len);
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') if self.row == 0 => {
                self.changes = !self.changes
            }
            _ if (1..=5).contains(&self.row) => {
                let value = &mut self.fields[self.row - 1];
                edit_text(value, &mut self.cursor, key);
            }
            _ => {}
        }
    }
}

fn edit_text(value: &mut String, cursor: &mut usize, key: KeyCode) {
    let prev = value[..*cursor]
        .char_indices()
        .next_back()
        .map_or(0, |(p, _)| p);
    let next = *cursor + value[*cursor..].chars().next().map_or(0, char::len_utf8);
    match key {
        KeyCode::Left => *cursor = prev,
        KeyCode::Right => *cursor = next,
        KeyCode::Home => *cursor = 0,
        KeyCode::End => *cursor = value.len(),
        KeyCode::Backspace => {
            value.replace_range(prev..*cursor, "");
            *cursor = prev;
        }
        KeyCode::Delete => {
            value.replace_range(*cursor..next, "");
        }
        KeyCode::Char(c) if !c.is_control() => {
            value.insert(*cursor, c);
            *cursor += c.len_utf8();
        }
        _ => {}
    }
}

pub enum Popup {
    StageWarning(Vec<File>, String),
    Commit(Draft),
    ChangeError(String),
    Outgoing(usize),
    Actions(Vec<Action>, usize),
    Search(Form),
    BranchFilter { previous: String, cursor: usize },
    BranchAction(BranchDialog),
}

pub struct App {
    pub console_open: bool,
    pub console_anchor: Option<u64>,
    pub console_offset: std::cell::Cell<usize>,
    pub repo: Repo,
    tx: Sender<Msg>,
    pub view: View,
    pub focus: Focus,
    pub popup: Option<Popup>,
    pub status: Option<Status>,
    pub index_busy: bool,
    pub marked: BTreeSet<PathBuf>,
    expanded_dirs: BTreeSet<PathBuf>,
    pub outgoing: Option<Outgoing>,
    outgoing_task: Task,
    outgoing_limit: usize,
    pub outgoing_error: Option<String>,
    pub notice: Option<String>,
    pub pending_change: Option<Draft>,
    pub pending_editor: Option<PathBuf>,
    solo_shift: Option<ModifierKeyCode>,
    pub branches: BranchList,
    pub pending_branch: Option<BranchDialog>,
    integration_task: Task,
    branches_task: Task,
    pub index: usize,
    pub graph: History,
    pub results: Option<History>,
    pub all: bool,
    generation: u64,
    pub detail: Option<Detail>,
    pub detail_error: Option<String>,
    pub parent: usize,
    pub files: Option<Vec<File>>,
    pub file_index: usize,
    pub patch: Option<Patch>,
    pub preview_error: Option<String>,
    pub status_error: Option<String>,
    pub scroll: usize,
    pub pan: usize,
    limit: usize,
    status_task: Task,
    detail_task: Task,
    detail_due: Option<std::time::Instant>,
    files_task: Task,
    patch_task: Task,
    pub quit: bool,
}
impl App {
    pub fn new(repo: Repo, tx: Sender<Msg>) -> Self {
        let graph = History::start(1, repo.clone(), tx.clone(), false, None);
        let mut app = Self {
            console_open: false,
            console_anchor: None,
            console_offset: 0.into(),
            repo,
            tx,
            graph,
            view: View::Changes,
            focus: Focus::List,
            popup: None,
            status: None,
            marked: BTreeSet::new(),
            expanded_dirs: BTreeSet::new(),
            index_busy: false,
            outgoing: None,
            outgoing_task: Task::default(),
            outgoing_limit: 64,
            outgoing_error: None,
            notice: None,
            pending_change: None,
            pending_editor: None,
            solo_shift: None,
            branches: BranchList::default(),
            integration_task: Task::default(),
            branches_task: Task::default(),
            pending_branch: None,
            index: 0,
            results: None,
            all: false,
            generation: 1,
            detail: None,
            detail_error: None,
            parent: 0,
            files: None,
            file_index: 0,
            patch: None,
            preview_error: None,
            status_error: None,
            scroll: 0,
            pan: 0,
            limit: PREVIEW_BYTES,
            status_task: Task::default(),
            detail_task: Task::default(),
            detail_due: None,
            files_task: Task::default(),
            patch_task: Task::default(),
            quit: false,
        };
        app.read_status();
        app.read_outgoing();
        app
    }

    pub fn history(&self) -> &History {
        self.results.as_ref().unwrap_or(&self.graph)
    }
    fn history_mut(&mut self) -> &mut History {
        self.results.as_mut().unwrap_or(&mut self.graph)
    }
    pub fn working(&self) -> Option<&(Side, File)> {
        self.status.as_ref()?.files.get(self.index)
    }
    pub fn current_file(&self) -> Option<&File> {
        self.files.as_ref()?.get(self.file_index)
    }
    pub fn read_status(&mut self) {
        self.status_error = None;
        let dirs = self.expanded_dirs.clone();
        self.status_task.start(
            &self.repo,
            &self.tx,
            move |r, j| r.expanded_status(j, &dirs),
            Msg::Status,
        );
    }
    fn new_history(&mut self, search: Option<Search>) -> History {
        self.generation += 1;
        History::start(
            self.generation,
            self.repo.clone(),
            self.tx.clone(),
            self.all,
            search,
        )
    }
    pub fn next_message(&mut self, rx: &mpsc::Receiver<Msg>) -> Result<Msg> {
        if let Some(deadline) = self.detail_due {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if !remaining.is_zero() {
                match rx.recv_timeout(remaining) {
                    Ok(message) => return Ok(message),
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        anyhow::bail!("Event channel closed")
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            self.read_detail();
        }
        Ok(rx.recv()?)
    }

    fn read_detail(&mut self) {
        self.detail_due = None;
        self.detail = None;
        self.detail_error = None;
        self.parent = 0;
        self.scroll = 0;
        self.pan = 0;
        if let Some(commit) = self.history().selected() {
            let id = commit.id.clone();
            self.detail_task.start(
                &self.repo,
                &self.tx,
                move |r, j| r.detail(j, &id),
                Msg::Detail,
            );
        }
    }
    fn range(&self) -> Option<Comparison> {
        let d = self.detail.as_ref()?;
        Some(Comparison {
            id: d.id.clone(),
            parent: d.parents.get(self.parent).cloned(),
        })
    }
    fn read_files(&mut self) {
        self.patch_task.invalidate();
        self.files = None;
        self.preview_error = None;
        self.patch = None;
        self.file_index = 0;
        if let Some(range) = self.range() {
            let query = self.history().search.clone();
            self.files_task.start(
                &self.repo,
                &self.tx,
                move |r, j| r.files(j, &range, query.as_ref()),
                Msg::Files,
            );
        }
    }
    fn read_patch(&mut self, more: bool) {
        if !more {
            self.scroll = 0;
            self.pan = 0;
            self.limit = PREVIEW_BYTES;
            self.patch = None;
        }
        self.preview_error = None;
        let selection = match self.view {
            View::Changes => self
                .working()
                .map(|(side, file)| (file.clone(), Source::Work(*side))),
            View::Files => self
                .current_file()
                .cloned()
                .zip(self.range().map(Source::Commit)),
            View::History | View::Branches => None,
        };
        if let Some((file, source)) = selection {
            let term = self
                .history()
                .search
                .as_ref()
                .filter(|q| self.view == View::Files && q.changes && !q.term.is_empty())
                .map(|q| q.term.clone());
            let limit = self.limit;
            self.patch_task.start(
                &self.repo,
                &self.tx,
                move |r, j| r.patch(j, &file, &source, limit, term.as_deref()),
                Msg::Patch,
            );
        } else {
            self.patch_task.invalidate();
        }
    }

    pub fn update(&mut self, msg: Msg) {
        match msg {
            Msg::StageWarning(files, warning) => {
                self.index_busy = false;
                self.notice = None;
                self.popup = Some(Popup::StageWarning(files, warning));
            }
            Msg::Index(result, status) => {
                self.index_busy = false;
                match result {
                    Ok(message) => {
                        self.marked.clear();
                        self.notice = Some(message);
                    }
                    Err(error) => {
                        self.notice = None;
                        self.popup = Some(Popup::ChangeError(error));
                    }
                }
                self.accept_status(status);
            }
            Msg::Outgoing(id, result) if id == self.outgoing_task.id => match result {
                Ok(data) => self.outgoing = Some(data),
                Err(e) => {
                    self.outgoing = None;
                    self.outgoing_error = Some(e);
                }
            },
            Msg::IntegrationPreview(id, result) if id == self.integration_task.id => {
                if let Some(Popup::BranchAction(dialog)) = &mut self.popup
                    && matches!(dialog.operation, BranchOp::Integrate(_))
                {
                    match result {
                        Ok(lines) => dialog.preview = Some(lines),
                        Err(error) => dialog.error = Some(error),
                    }
                }
            }
            Msg::Branches(id, result) if id == self.branches_task.id => match result {
                Ok(data) => self.branches.replace(data),
                Err(e) => self.branches.error = Some(e),
            },
            Msg::Status(id, result) if id == self.status_task.id => self.accept_status(result),
            Msg::Page(id, result, done) => {
                let active = self.history().id == id;
                let hist = if self.graph.id == id {
                    &mut self.graph
                } else if let Some(h) = self.results.as_mut().filter(|h| h.id == id) {
                    h
                } else {
                    return;
                };
                let first = hist.selected().is_none();
                hist.waiting = false;
                hist.done = done;
                match result {
                    Ok(rows) => hist.rows.extend(rows),
                    Err(e) => hist.error = Some(e),
                }
                if first {
                    if hist.search.is_some() && !done {
                        hist.more();
                    }
                    hist.index = hist
                        .rows
                        .iter()
                        .position(|r| r.commit.is_some())
                        .unwrap_or(0);
                    if active && self.view.is_history() {
                        self.read_detail();
                    }
                }
            }
            Msg::Detail(id, result) if id == self.detail_task.id && self.view.is_history() => {
                match result {
                    Ok(d) if self.history().selected().is_some_and(|c| c.id == d.id) => {
                        self.detail = Some(d);
                        if self.view == View::Files {
                            self.read_files();
                        }
                    }
                    Ok(_) => {}
                    Err(e) => self.detail_error = Some(e),
                }
            }
            Msg::Files(id, result) if id == self.files_task.id && self.view == View::Files => {
                match result {
                    Ok(files) => {
                        self.files = Some(files);
                        self.read_patch(false);
                    }
                    Err(e) => self.preview_error = Some(e),
                }
            }
            Msg::Patch(id, result)
                if id == self.patch_task.id && matches!(self.view, View::Changes | View::Files) =>
            {
                match result {
                    Ok(patch) => {
                        if self.patch.is_none() {
                            self.scroll = patch.match_line;
                        }
                        self.patch = Some(patch);
                    }
                    Err(e) => self.preview_error = Some(e),
                }
            }
            _ => {}
        }
    }
    fn show(&mut self, view: View) {
        if self.view == View::Changes && view != View::Changes {
            self.marked.clear();
            self.notice = None;
        }
        if self.detail_due.take().is_some() && view == View::Files {
            self.read_detail();
        }
        self.files_task.invalidate();
        self.patch_task.invalidate();
        self.view = view;
        self.focus = Focus::List;
        match view {
            View::Changes => {
                self.read_status();
                self.read_outgoing();
                self.read_patch(false);
            }
            View::History => self.read_detail(),
            View::Files => self.read_files(),
            View::Branches => {
                self.read_branches();
                self.read_status();
            }
        }
    }
    fn read_branches(&mut self) {
        self.branches_task
            .start(&self.repo, &self.tx, |r, j| r.branches(j), Msg::Branches);
    }
    fn refresh_history(&mut self) {
        let query = self.history().search.clone();
        self.graph = self.new_history(None);
        self.results = query.map(|q| self.new_history(Some(q)));
    }
    fn refresh(&mut self) {
        self.refresh_history();
        self.read_outgoing();
        self.read_status();
        if self.view.is_history() {
            self.show(View::History);
        }
        if self.view == View::Branches {
            self.read_branches();
        }
    }
    pub fn finish_branch(&mut self, mut dialog: BranchDialog, result: Result<Option<BranchKey>>) {
        match result {
            Ok(target) => {
                let message = dialog.operation.success_message();
                if self.view != View::Branches {
                    self.notice = Some(message);
                } else {
                    self.branches.notice = Some(message);
                }
                if target.is_some() {
                    self.branches.filter.clear();
                }
                self.branches.select_after = target;
            }
            Err(e) if dialog.operation.show_error_popup() => {
                self.popup = Some(Popup::ChangeError(format!("{e:#}")));
            }
            Err(e) => {
                dialog.error = Some(format!("{e:#}"));
                self.popup = Some(Popup::BranchAction(dialog));
            }
        }
        self.refresh();
    }
    pub fn actions(&self) -> Vec<Action> {
        let mut actions = Vec::new();
        let status = self.status.as_ref();
        let rebase = status.and_then(|s| s.pending_rebase.as_ref());
        if matches!(self.view, View::Branches | View::Changes)
            && let Some(status) = status
        {
            let resolved = status
                .files
                .iter()
                .all(|(side, _)| *side != Side::Conflicted);
            if let Some(state) = rebase {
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
        if self.view == View::Changes {
            if self.working().is_some() {
                actions.extend([
                    Action::Index,
                    Action::Mark,
                    Action::Section,
                    Action::EditFile,
                ]);
            }
            if status.and_then(Status::operation_name).is_none() && self.has_staged() {
                actions.push(Action::Commit);
            }
            actions.extend([Action::Outgoing, Action::Push, Action::Pull]);
        }
        if self.view == View::Branches {
            let selected = self.branches.branch();
            let can_switch = selected.is_some_and(|b| !b.current);
            if can_switch {
                actions.push(Action::CheckoutBranch);
                if status.and_then(Status::operation_name).is_none()
                    && let (Some(selected), Some(current)) = (selected, self.branches.current())
                {
                    for kind in [IntegrationKind::Merge, IntegrationKind::Rebase] {
                        actions.push(Action::Branch(BranchOp::Integrate(Box::new(Integration {
                            kind,
                            selected: selected.clone(),
                            current: current.clone(),
                        }))));
                    }
                }
            }
            actions.push(Action::CreateBranch);
            if can_switch {
                actions.push(Action::DeleteBranch);
            }
            actions.push(Action::FindBranch);
            if let Some(data) = &self.branches.data
                && !data.remotes.is_empty()
            {
                let selected_remote = self.branches.selected_remote();
                actions.push(Action::FetchBranches(selected_remote.cloned()));
                actions.extend(
                    data.remotes
                        .iter()
                        .filter(|r| selected_remote.is_none_or(|selected| selected == *r))
                        .cloned()
                        .map(Action::PublishBranch),
                );
            }
        }
        if self.view.is_history() {
            actions.push(Action::Search);
            if self.results.is_some() {
                actions.push(Action::ClearSearch);
            }
            actions.extend([Action::Scope, Action::FetchBranches(None)]);
            if self.view == View::History && self.history().selected().is_some() {
                actions.push(Action::Metadata);
            }
            if self.view == View::Files
                && let Some(d) = &self.detail
                && d.parents.len() > 1
            {
                actions.extend((0..d.parents.len()).map(Action::Parent));
            }
        }
        if matches!(self.view, View::Changes | View::Files)
            && self.patch.as_ref().is_some_and(|p| p.truncated)
        {
            actions.push(Action::More);
        }
        actions.extend([Action::Refresh, Action::Quit]);
        actions
    }
    fn branch_dialog(&mut self, operation: BranchOp) {
        self.popup = Some(Popup::BranchAction(BranchDialog::new(operation)));
    }
    fn act(&mut self, action: Action) {
        match action {
            Action::EditFile => {
                if let Some((_, file)) = self.working() {
                    self.pending_editor = Some(file.path.clone());
                } else {
                    self.notice = Some("Select a file to edit".into());
                }
            }
            Action::Index => self.stage_selection(),
            Action::Mark => self.toggle_mark(),
            Action::Section => self.switch_section(),
            Action::Commit => {
                if let Some(name) = self.status.as_ref().and_then(Status::operation_name) {
                    self.notice = Some(format!(
                        "Use F1 → Continue {name} to commit the staged resolution."
                    ));
                } else if self.has_staged() {
                    self.popup = Some(Popup::Commit(Draft::default()));
                } else {
                    self.notice = Some("Stage files before committing".into());
                }
            }
            Action::Push => {
                if let Some(target) = self.outgoing.as_ref().and_then(|o| o.target.clone()) {
                    self.branch_dialog(BranchOp::Push(target));
                } else {
                    self.notice = Some("Review a push destination in Unpushed first.".into());
                }
            }
            Action::Pull => {
                if let Some(source) = self.status.as_ref().and_then(|s| s.pull_source.clone()) {
                    self.branch_dialog(BranchOp::Pull(source));
                } else {
                    self.notice = Some(
                        "Pull requires a configured upstream. Refresh Changes to review it.".into(),
                    );
                }
            }
            Action::Outgoing => self.popup = Some(Popup::Outgoing(0)),
            Action::PublishBranch(remote) => {
                let op = BranchOp::Publish {
                    base: self.branches.branch().cloned(),
                    remote,
                    name: String::new(),
                };
                self.branch_dialog(op);
            }
            Action::FindBranch => {
                self.popup = Some(Popup::BranchFilter {
                    previous: self.branches.filter.clone(),
                    cursor: self.branches.filter.len(),
                });
            }
            Action::CreateBranch => {
                let base = self.branches.branch().cloned();
                self.branch_dialog(BranchOp::Create {
                    unborn: base.is_none() && self.status.as_ref().is_some_and(|s| s.unborn),
                    base,
                    name: String::new(),
                });
            }
            Action::CheckoutBranch => {
                if let Some(b) = self.branches.branch() {
                    self.branch_dialog(self.branches.checkout(b.clone()));
                }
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
            Action::DeleteBranch => {
                if let Some(b) = self.branches.branch() {
                    self.branch_dialog(BranchOp::Remove(b.clone()));
                }
            }
            Action::FetchBranches(remote) => self.branch_dialog(BranchOp::Fetch(remote)),
            Action::Search => {
                self.popup = Some(Popup::Search(Form {
                    changes: true,
                    row: 1,
                    ..Form::default()
                }))
            }
            Action::ClearSearch => {
                self.results = None;
                self.show(View::History);
            }
            Action::Scope => {
                self.all = !self.all;
                self.results = None;
                self.graph = self.new_history(None);
                self.show(View::History);
            }
            Action::Metadata => {
                self.focus = Focus::Preview;
            }
            Action::Parent(i) => {
                self.parent = i;
                self.focus = Focus::List;
                self.read_files();
            }
            Action::More => {
                self.limit = self.limit.saturating_mul(2);
                self.read_patch(true);
            }
            Action::Refresh => self.refresh(),
            Action::Quit => self.quit = true,
        }
    }
    fn back(&mut self) {
        match (self.focus, self.view) {
            (Focus::Preview, _) => self.focus = Focus::List,
            (Focus::List, View::Changes) => {
                if let Some((_, file)) = self.working()
                    && let Some(dir) = self
                        .expanded_dirs
                        .iter()
                        .find(|dir| file.path.starts_with(dir))
                        .cloned()
                {
                    self.expanded_dirs.remove(&dir);
                    self.read_status();
                }
            }
            (Focus::List, View::Files) => self.show(View::History),
            (Focus::List, View::History) if self.results.is_some() => self.act(Action::ClearSearch),
            (Focus::List, View::Branches) if !self.branches.filter.is_empty() => {
                self.branches.filter.clear();
                self.branches.filter_changed();
            }
            (Focus::List, View::Branches) => self.branches.parent(),
            (Focus::List, _) => {}
        }
    }
    fn has_selection(&self) -> bool {
        match self.view {
            View::Changes => self.working().is_some(),
            View::History => self.history().selected().is_some(),
            View::Files => self.current_file().is_some(),
            View::Branches => self.branches.branch().is_some(),
        }
    }
    fn expand_directory(&mut self) -> bool {
        if self.view == View::Changes
            && let Some((_, file)) = self.working()
            && file.untracked_directory()
        {
            self.expanded_dirs.insert(file.path.clone());
            self.read_status();
            return true;
        }
        false
    }
    fn open(&mut self) {
        if self.expand_directory() {
            return;
        }
        if self.view == View::Branches
            && self.branches.error.is_none()
            && self.branches.toggle_folder()
        {
            return;
        }
        if !self.has_selection() {
            return;
        }
        if self.view == View::Branches {
            self.popup = Some(Popup::Actions(self.actions(), 0));
        } else if self.view == View::History {
            self.show(View::Files);
            if self
                .history()
                .search
                .as_ref()
                .is_some_and(|q| q.changes && !q.term.is_empty())
            {
                self.focus = Focus::Preview;
            }
        } else {
            self.focus = Focus::Preview;
        }
    }
    fn move_by(&mut self, delta: isize) {
        if self.focus == Focus::Preview {
            let count = if self.view == View::History {
                self.detail.as_ref().map_or(0, |d| d.text.len())
            } else {
                self.patch.as_ref().map_or(0, |p| p.lines.len())
            };
            self.scroll = shifted(self.scroll, delta, count);
            return;
        }
        match self.view {
            View::Branches => self.branches.move_by(delta),
            View::History => {
                let index = self.history().index;
                self.history_mut().select(delta);
                if self.history().index != index {
                    self.detail = None;
                    self.detail_error = None;
                    self.detail_task.invalidate();
                    self.detail_due =
                        Some(std::time::Instant::now() + std::time::Duration::from_millis(75));
                }
            }
            View::Changes | View::Files => {
                let old_side = self.working().map(|(s, _)| *s);
                let (index, count) = if self.view == View::Changes {
                    (
                        &mut self.index,
                        self.status.as_ref().map_or(0, |s| s.files.len()),
                    )
                } else {
                    (
                        &mut self.file_index,
                        self.files.as_ref().map_or(0, Vec::len),
                    )
                };
                let new = shifted(*index, delta, count);
                if new != *index {
                    *index = new;
                    if self.view == View::Changes && old_side != self.working().map(|(s, _)| *s) {
                        self.marked.clear();
                    }
                    self.read_patch(false);
                }
            }
        }
    }
    pub fn paste(&mut self, value: &str) {
        self.solo_shift = None;
        match &mut self.popup {
            Some(Popup::Commit(draft)) => {
                let value: String = value
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .chars()
                    .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
                    .collect();
                draft.message.insert_str(draft.cursor, &value);
                draft.cursor += value.len();
            }
            Some(Popup::BranchFilter { .. } | Popup::BranchAction(_) | Popup::Search(_)) => {
                for c in value.chars().filter(|c| !c.is_control()) {
                    self.key(KeyEvent::from(KeyCode::Char(c)), false);
                }
            }
            _ => {}
        }
    }
    pub fn key(&mut self, key: KeyEvent, panes_side_by_side: bool) {
        use KeyCode::*;
        if let Modifier(m @ (ModifierKeyCode::LeftShift | ModifierKeyCode::RightShift)) = key.code {
            match key.kind {
                KeyEventKind::Press
                    if self.solo_shift.is_none()
                        && key.modifiers.difference(KeyModifiers::SHIFT).is_empty() =>
                {
                    self.solo_shift = Some(m)
                }
                KeyEventKind::Release => {
                    if self.solo_shift.take() == Some(m)
                        && self.popup.is_none()
                        && self.view == View::Changes
                    {
                        self.act(Action::Section);
                    }
                }
                _ => self.solo_shift = None,
            }
            return;
        }
        if key.kind == KeyEventKind::Release {
            return;
        }
        self.solo_shift = None;
        if key.kind == KeyEventKind::Repeat
            && !matches!(
                key.code,
                Up | Down | Left | Right | PageUp | PageDown | Backspace | Delete
            )
            && (self.popup.is_none() || !matches!(key.code, Char(_)))
        {
            return;
        }
        if key.modifiers == KeyModifiers::CONTROL && key.code == Char('c') {
            self.quit = true;
            return;
        }
        if let Some(popup) = self.popup.take() {
            match popup {
                Popup::StageWarning(files, warning) => match key.code {
                    Enter => self.update_index(Side::Conflicted, files, true),
                    Esc => {}
                    _ => self.popup = Some(Popup::StageWarning(files, warning)),
                },
                Popup::Commit(mut draft) => match key.code {
                    Esc => {}
                    Enter if !draft.message.trim().is_empty() => self.pending_change = Some(draft),
                    code => {
                        if code == Enter {
                            draft.error = Some("Enter a commit message".into());
                        } else if code == F(3) {
                            draft.message.insert(draft.cursor, '\n');
                            draft.cursor += 1;
                        } else {
                            edit_text(&mut draft.message, &mut draft.cursor, code);
                        }
                        self.popup = Some(Popup::Commit(draft));
                    }
                },
                Popup::ChangeError(message) => {
                    if !matches!(key.code, Enter | Esc) {
                        self.popup = Some(Popup::ChangeError(message));
                    }
                }
                Popup::Outgoing(i) => self.outgoing_key(i, key.code),
                Popup::Actions(actions, i) => match key.code {
                    Esc | F(1) => {}
                    Enter => self.act(actions[i].clone()),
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
                Popup::BranchFilter {
                    previous,
                    mut cursor,
                } => match key.code {
                    Esc => {
                        self.branches.filter = previous;
                        self.branches.filter_changed();
                    }
                    Enter => {}
                    code => {
                        edit_text(&mut self.branches.filter, &mut cursor, code);
                        self.branches.filter_changed();
                        self.popup = Some(Popup::BranchFilter { previous, cursor });
                    }
                },
                Popup::BranchAction(mut dialog) => match key.code {
                    Esc => self.integration_task.invalidate(),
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
                        if let Some(value) = &mut dialog.input {
                            edit_text(value, &mut dialog.cursor, code);
                        }
                        self.popup = Some(Popup::BranchAction(dialog));
                    }
                },
                Popup::Search(mut form) => match key.code {
                    Esc => {}
                    Enter if form.row != 0 => {
                        self.results = Some(self.new_history(Some(form.query())));
                        self.show(View::History);
                    }
                    code => {
                        if code == Enter {
                            form.changes = !form.changes;
                        } else {
                            form.key(code);
                        }
                        self.popup = Some(Popup::Search(form));
                    }
                },
            }
            return;
        }
        if matches!(key.code, Char(_)) && !key.modifiers.is_empty() {
            return;
        }
        self.notice = None;
        match key.code {
            Char('v') if key.modifiers.is_empty() => {
                self.console_open = !self.console_open;
                self.console_anchor = None;
                self.console_offset.set(0);
                self.repo
                    .console
                    .listen(self.console_open.then(|| self.tx.clone()));
            }
            End if self.console_open => {
                self.console_anchor = None;
                self.console_offset.set(0);
            }
            PageUp | PageDown
                if self.console_open && key.modifiers.contains(KeyModifiers::SHIFT) =>
            {
                if key.code == PageUp {
                    self.console_anchor
                        .get_or_insert_with(|| self.repo.console.end());
                    self.console_offset
                        .set(self.console_offset.get().saturating_add(5));
                } else {
                    self.console_offset
                        .set(self.console_offset.get().saturating_sub(5));
                    if self.console_offset.get() == 0 {
                        self.console_anchor = None;
                    }
                }
            }
            Char(' ') if self.view == View::Changes => self.act(Action::Index),
            Char('e') if self.view == View::Changes && key.modifiers.is_empty() => {
                self.act(Action::EditFile)
            }
            Char('x') if self.view == View::Changes => self.act(Action::Mark),
            F(4) if self.view == View::Changes => self.act(Action::Section),
            Char('c') if self.view == View::Changes => self.act(Action::Commit),
            Char('p') if self.view == View::Changes => self.act(Action::Push),
            Char('s') if self.view == View::Changes => self.act(Action::Pull),
            Tab | BackTab => {
                let tabs = [View::Changes, View::History, View::Branches];
                let step = if key.code == BackTab {
                    tabs.len() - 1
                } else {
                    1
                };
                self.show(tabs[(self.view.tab() + step) % tabs.len()]);
            }
            Char('n') if self.view == View::Branches => self.act(Action::CreateBranch),
            Char('s' | '/') if self.view == View::Branches => self.act(Action::FindBranch),
            F(1) => self.popup = Some(Popup::Actions(self.actions(), 0)),
            Char('s' | '/') if self.view.is_history() => self.act(Action::Search),
            Char('q') => self.quit = true,
            Esc => self.back(),
            Left | Right
                if self.focus == Focus::Preview && key.modifiers.contains(KeyModifiers::SHIFT) =>
            {
                self.pan = self
                    .pan
                    .saturating_add_signed(if key.code == Right { 8 } else { -8 });
            }
            Left if panes_side_by_side => self.focus = Focus::List,
            Right if panes_side_by_side && self.view != View::Branches && self.has_selection() => {
                self.focus = Focus::Preview
            }
            Enter => self.open(),
            Up => self.move_by(-1),
            Down => self.move_by(1),
            PageUp => self.move_by(-12),
            PageDown => self.move_by(12),
            _ => {}
        }
    }
}

fn shifted(index: usize, delta: isize, length: usize) -> usize {
    index
        .saturating_add_signed(delta)
        .min(length.saturating_sub(1))
}
