mod actions;
pub mod blame;
mod dialogs;
pub mod finder;
pub mod form;
mod history;
mod investigate;
mod navigation;
pub mod palette;
pub mod picker;
pub mod reflog;
pub mod remotes;
mod restore;
mod search;
mod selection;
pub mod stashes;
pub mod tags;
mod working_tree;

pub use actions::Action;
use history::History;
pub use investigate::{Endpoint, Mode};
pub use search::{Field, Form};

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
    Copied(Outcome<String>),
    Input(std::io::Result<Event>),
    Review(u64, Outcome<Popup>),
    StashFiles(u64, Outcome<Vec<crate::stash::StashedFile>>),
    StashPatch(u64, Outcome<Patch>),
    IntegrationPreview(u64, Outcome<Vec<String>>),
    CommitBranches(u64, Outcome<Branches>),
    Branches(u64, Outcome<Branches>),
    StageWarning(Vec<File>, String),
    RevertReview(Outcome<crate::revert::Revert>),
    Index(Outcome<String>, Outcome<Status>),
    Outgoing(u64, Outcome<Outgoing>),
    Status(u64, Outcome<Status>),
    Page(u64, Outcome<Vec<Row>>, bool),
    Blame(u64, Outcome<Vec<crate::blame::Line>>, bool),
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
        // Nested file views replace entire tasks. A late reply must never
        // match a newly created task or the task restored on return.
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.job.cancel();
        self.id = NEXT.fetch_add(1, Ordering::Relaxed);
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
            let result = work(repo, &job).map_err(crate::error_message);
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
    Branches,
}

pub enum Loading {
    Review(&'static str),
    RevertMessage(Box<crate::commit_action::CommitAction>),
}

pub enum Popup {
    Blame(Box<blame::Blame>),
    Selection(Box<crate::patch_selection::Selection>),
    Copying,
    Loading(Loading),
    Ignore(crate::ignore::Ignore, usize),
    Stashes(Box<stashes::Stashes>),
    Remotes(Box<remotes::Remotes>),
    Tags(Box<tags::Tags>),
    Form(Box<form::EntryForm>),
    Pick(Box<picker::Picker>),
    StashReview(Box<crate::stash::Operation>, usize),
    Revert(crate::revert::Revert, usize),
    StageWarning(Vec<File>, String),
    DiscardDraft {
        draft: Draft,
        quit: bool,
    },
    Commit(Draft),
    ChangeError(String),
    Outgoing(usize),
    /// The index counts the actions that match the filter.
    Actions(palette::Palette, usize),
    Finder(Box<finder::Finder>),
    Reflog(Box<reflog::Reflog>),
    Restore(Box<crate::restore::Restore>),
    Search(Form),
    BranchFilter {
        previous: String,
    },
    BranchAction(BranchDialog),
    ConfirmHardReset(BranchDialog),
}

#[derive(Default)]
pub struct ChangesState {
    pub status: Option<Status>,
    pub status_error: Option<String>,
    status_task: Task,
    pub index_busy: bool,
    pub marked: BTreeSet<PathBuf>,
    last_mark: Option<(std::time::Instant, Side, PathBuf)>,
    expanded_dirs: BTreeSet<PathBuf>,
    pub index: usize,
    pub outgoing: Option<Outgoing>,
    pub outgoing_error: Option<String>,
    outgoing_task: Task,
    outgoing_limit: usize,
    pub pending_commit: Option<Draft>,
    pub pending_stash: Option<crate::stash::Operation>,
    pub pending_editor: Option<PathBuf>,
}

#[derive(Default)]
pub struct ConsoleState {
    pub open: bool,
    pub anchor: Option<u64>,
    pub offset: usize,
}

pub struct HistoryState {
    visits: Vec<investigate::Visit>,
    pub graph: History,
    pub results: Option<History>,
    pub all: bool,
    pub branches_visible: bool,
    pub details_visible: bool,
    generation: u64,
    pub detail: Option<Detail>,
    pub detail_error: Option<String>,
    detail_task: Task,
    detail_due: Option<std::time::Instant>,
}

#[derive(Default)]
pub struct FilesState {
    pub entries: Option<Vec<File>>,
    pub index: usize,
    task: Task,
    pub parent: usize,
}

#[derive(Default)]
pub struct PreviewState {
    pub patch: Option<Patch>,
    pub can_select_hunks: bool,
    pub error: Option<String>,
    task: Task,
    pub scroll: usize,
    pub pan: usize,
    limit: usize,
}

pub struct App {
    pub base: Option<Endpoint>,
    pub clipboard: std::sync::Arc<dyn crate::clipboard::Clipboard>,
    pub changes: ChangesState,
    pub console: ConsoleState,
    pub history: HistoryState,
    pub files: FilesState,
    pub preview: PreviewState,

    pub repo: Repo,
    tx: Sender<Msg>,
    pub view: View,
    pub focus: Focus,
    pub popup: Option<Popup>,
    pub notice: Option<String>,
    solo_shift: Option<ModifierKeyCode>,
    pub branches: BranchList,
    pub pending_branch: Option<BranchDialog>,
    integration_task: Task,
    commit_branches_task: Task,
    branches_task: Task,
    review_task: Task,
    pub quit: bool,
}
impl App {
    pub fn new(repo: Repo, tx: Sender<Msg>) -> Self {
        let graph = History::start(1, repo.clone(), tx.clone(), false, None);
        let mut app = Self {
            base: None,
            clipboard: std::sync::Arc::new(crate::clipboard::System),
            changes: ChangesState {
                outgoing_limit: 64,
                ..Default::default()
            },
            console: ConsoleState::default(),
            history: HistoryState {
                visits: Vec::new(),
                graph,
                generation: 1,
                all: false,
                branches_visible: true,
                details_visible: true,
                results: None,
                detail: None,
                detail_error: None,
                detail_due: None,
                detail_task: Task::default(),
            },
            files: FilesState::default(),
            preview: PreviewState {
                limit: PREVIEW_BYTES,
                ..Default::default()
            },

            repo,
            tx,
            view: View::Changes,
            focus: Focus::List,
            popup: None,
            notice: None,
            solo_shift: None,
            branches: BranchList::default(),
            integration_task: Task::default(),
            commit_branches_task: Task::default(),
            branches_task: Task::default(),
            review_task: Task::default(),
            pending_branch: None,
            quit: false,
        };
        app.read_status();
        app.read_outgoing();
        app
    }

    pub fn current_file(&self) -> Option<&File> {
        self.files.entries.as_ref()?.get(self.files.index)
    }
    pub fn focused_view(&self) -> View {
        if self.view == View::History && self.focus == Focus::Branches {
            View::Branches
        } else {
            self.view
        }
    }
    pub fn read_status(&mut self) {
        self.changes.status_error = None;
        let dirs = self.changes.expanded_dirs.clone();
        self.changes.status_task.start(
            &self.repo,
            &self.tx,
            move |r, j| r.expanded_status(j, &dirs),
            Msg::Status,
        );
    }
    fn new_history(&mut self, search: Option<Search>) -> History {
        self.history.generation += 1;
        History::start(
            self.history.generation,
            self.repo.clone(),
            self.tx.clone(),
            self.history.all,
            search,
        )
    }
    pub fn next_message(&mut self, rx: &mpsc::Receiver<Msg>) -> Result<Msg> {
        if let Some(deadline) = self.history.detail_due {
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
        self.history.detail_due = None;
        self.history.detail = None;
        self.history.detail_error = None;
        self.files.parent = 0;
        self.preview.scroll = 0;
        self.preview.pan = 0;
        if self.view == View::History && !self.history.details_visible {
            self.history.detail_task.invalidate();
        } else if let Some(commit) = self.history.active().selected() {
            let id = commit.id.clone();
            self.history.detail_task.start(
                &self.repo,
                &self.tx,
                move |r, j| r.detail(j, &id),
                Msg::Detail,
            );
        }
    }
    fn range(&self) -> Option<Comparison> {
        if let Some(range) = self.comparison_range() {
            return Some(range);
        }
        let d = self.history.detail.as_ref()?;
        Some(Comparison {
            id: d.id.clone(),
            parent: d.parents.get(self.files.parent).cloned(),
        })
    }
    fn read_files(&mut self) {
        self.preview.task.invalidate();
        self.files.entries = None;
        self.preview.error = None;
        self.preview.patch = None;
        self.preview.can_select_hunks = false;
        self.files.index = 0;
        if let Some(range) = self.range() {
            if matches!(self.mode(), Some(Mode::File(_))) {
                let history = self.history.active();
                self.files.entries = history.rows[history.index].file.clone().map(|f| vec![f]);
                self.read_patch(false);
                return;
            }
            let query = self.file_search().cloned();
            self.files.task.start(
                &self.repo,
                &self.tx,
                move |r, j| r.files(j, &range, query.as_ref()),
                Msg::Files,
            );
        }
    }
    fn file_search(&self) -> Option<&Search> {
        if self.view == View::Files && self.mode().is_none() {
            self.history.active().search.as_ref()
        } else {
            None
        }
    }
    fn read_patch(&mut self, more: bool) {
        self.preview.can_select_hunks = false;
        if !more {
            self.preview.scroll = 0;
            self.preview.pan = 0;
            self.preview.limit = PREVIEW_BYTES;
            self.preview.patch = None;
        }
        self.preview.error = None;
        let selection = match self.view {
            View::Changes => self
                .changes
                .selected()
                .map(|(side, file)| (file.clone(), Source::Work(*side))),
            View::Files => self
                .current_file()
                .cloned()
                .zip(self.range().map(Source::Commit)),
            View::History | View::Branches => None,
        };
        if let Some((file, source)) = selection {
            let term = self
                .file_search()
                .filter(|q| q.changes && !q.term.is_empty())
                .map(|q| q.term.clone());
            let limit = self.preview.limit;
            self.preview.task.start(
                &self.repo,
                &self.tx,
                move |r, j| r.patch(j, &file, &source, limit, term.as_deref()),
                Msg::Patch,
            );
        } else {
            self.preview.task.invalidate();
        }
    }

    fn review(
        &mut self,
        title: &'static str,
        work: impl FnOnce(Repo, &Job) -> Result<Popup> + Send + 'static,
    ) {
        self.popup = Some(Popup::Loading(Loading::Review(title)));
        self.review_task
            .start(&self.repo, &self.tx, work, Msg::Review);
    }

    pub fn update(&mut self, msg: Msg) {
        match msg {
            Msg::Console => self.repo.console.acknowledge(),
            Msg::Copied(result) => {
                self.popup = None;
                match result {
                    Ok(message) => self.notice = Some(message),
                    Err(error) => self.popup = Some(Popup::ChangeError(error)),
                }
            }
            Msg::Review(id, result) if id == self.review_task.id => {
                self.popup = Some(result.unwrap_or_else(Popup::ChangeError));
            }
            Msg::StashFiles(id, result) if id == self.review_task.id => {
                self.stash_result(result, |s, files| s.files = Some(files));
            }
            Msg::StashPatch(id, result) if id == self.review_task.id => {
                self.stash_result(result, |s, patch| s.patch = Some(patch));
            }
            Msg::RevertReview(result) => {
                self.changes.index_busy = false;
                self.notice = None;
                self.popup = Some(match result {
                    Ok(review) => Popup::Revert(review, 0),
                    Err(error) => Popup::ChangeError(error),
                });
            }
            Msg::StageWarning(files, warning) => {
                self.changes.index_busy = false;
                self.notice = None;
                self.popup = Some(Popup::StageWarning(files, warning));
            }
            Msg::Index(result, status) => {
                self.changes.index_busy = false;
                match result {
                    Ok(message) => {
                        self.changes.marked.clear();
                        self.notice = Some(message);
                    }
                    Err(error) => {
                        self.notice = None;
                        self.popup = Some(Popup::ChangeError(error));
                    }
                }
                self.accept_status(status);
            }
            Msg::Outgoing(id, result) if id == self.changes.outgoing_task.id => match result {
                Ok(data) => self.changes.outgoing = Some(data),
                Err(e) => {
                    self.changes.outgoing = None;
                    self.changes.outgoing_error = Some(e);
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
            Msg::CommitBranches(id, result) if id == self.commit_branches_task.id => {
                self.resolve_commit_actions(result);
            }
            Msg::Status(id, result) if id == self.changes.status_task.id => {
                if let Some(Popup::Loading(Loading::RevertMessage(action))) = &self.popup {
                    self.popup = Some(match &result {
                        Ok(status) => match action.prepared_revert(status) {
                            Ok(state) => Popup::BranchAction(BranchDialog::new(
                                BranchOp::Sequence(crate::recovery::Step::Continue, state),
                            )),
                            Err(error) => Popup::ChangeError(crate::error_message(error)),
                        },
                        Err(error) => Popup::ChangeError(error.clone()),
                    });
                }
                self.accept_status(result)
            }
            Msg::Page(id, result, done) => self.accept_page(id, result, done),
            Msg::Blame(id, result, done) => self.blame_page(id, result, done),
            Msg::Detail(id, result)
                if id == self.history.detail_task.id && self.view.is_history() =>
            {
                match result {
                    Ok(d)
                        if self
                            .history
                            .active()
                            .selected()
                            .is_some_and(|c| c.id == d.id) =>
                    {
                        self.history.detail = Some(d);
                        if self.view == View::Files {
                            self.read_files();
                        }
                    }
                    Ok(_) => {}
                    Err(e) => self.history.detail_error = Some(e),
                }
            }
            Msg::Files(id, result) if id == self.files.task.id && self.view == View::Files => {
                match result {
                    Ok(files) => {
                        self.files.entries = Some(files);
                        self.read_patch(false);
                    }
                    Err(e) => self.preview.error = Some(e),
                }
            }
            Msg::Patch(id, result)
                if id == self.preview.task.id
                    && matches!(self.view, View::Changes | View::Files) =>
            {
                match result {
                    Ok(patch) => {
                        if self.preview.patch.is_none() {
                            self.preview.scroll = patch.match_line;
                        }
                        if self.view == View::Changes
                            && let Some(status) = &self.changes.status
                            && let Some((side, file)) = self.changes.selected()
                        {
                            self.preview.can_select_hunks =
                                crate::patch_selection::available(status, *side, file, &patch);
                        }
                        self.preview.patch = Some(patch);
                    }
                    Err(e) => self.preview.error = Some(e),
                }
            }
            _ => {}
        }
    }
    fn show(&mut self, view: View) {
        if self.view == View::Changes && view != View::Changes {
            self.changes.marked.clear();
            self.notice = None;
        }
        self.history.detail_due = None;
        self.files.task.invalidate();
        self.preview.task.invalidate();
        self.view = view;
        self.focus = Focus::List;
        match view {
            View::Changes => {
                self.read_status();
                self.read_outgoing();
                self.read_patch(false);
            }
            View::History => {
                self.read_detail();
                self.read_branches();
            }
            View::Files => {
                self.read_files();
                if self.history.detail.is_none() {
                    self.read_detail();
                }
            }
            View::Branches => {
                self.read_branches();
                self.read_status();
                self.read_outgoing();
            }
        }
    }
    fn read_branches(&mut self) {
        self.branches_task
            .start(&self.repo, &self.tx, |r, j| r.branches(j), Msg::Branches);
    }
    fn refresh_history(&mut self) {
        let query = self.history.active().search.clone();
        self.history.graph = self.new_history(None);
        self.history.results = query.map(|q| self.new_history(Some(q)));
    }
    fn refresh(&mut self) {
        self.refresh_history();
        self.read_outgoing();
        self.read_status();
        if self.view == View::Files {
            self.show(View::History);
        } else if self.view == View::History {
            self.read_detail();
            self.read_branches();
        } else if self.view == View::Branches {
            self.read_branches();
        }
    }
    pub fn finish_branch(&mut self, mut dialog: BranchDialog, result: Result<Option<BranchKey>>) {
        if let BranchOp::OnCommit(action) = &dialog.operation
            && matches!(action.kind, crate::commit_action::Kind::Revert)
            && result.is_ok()
        {
            self.popup = Some(Popup::Loading(Loading::RevertMessage(action.clone())));
            self.read_status();
            return;
        }
        match result {
            Ok(target) => {
                let message = dialog.operation.success_message();
                if self.focused_view() != View::Branches {
                    self.notice = Some(message);
                } else {
                    self.branches.notice = Some(message);
                }
                if target.is_some() {
                    self.branches.filter = Default::default();
                }
                self.branches.select_after = target;
            }
            Err(e) if dialog.operation.show_error_popup() => {
                if self.view == View::History && e.is::<crate::recovery::Paused>() {
                    self.show(View::Changes);
                    self.read_branches();
                }
                self.popup = Some(Popup::ChangeError(crate::error_message(e)));
            }
            Err(e) => {
                dialog.error = Some(crate::error_message(e));
                self.popup = Some(Popup::BranchAction(dialog));
            }
        }
        self.refresh();
    }
    pub fn paste(&mut self, value: &str) {
        self.solo_shift = None;
        let line = || -> String { value.chars().filter(|c| !c.is_control()).collect() };
        match &mut self.popup {
            Some(Popup::Actions(palette, index)) => {
                palette.filter.insert(&line());
                *index = 0;
            }
            Some(Popup::Finder(finder)) => finder.paste(&line()),
            Some(Popup::Commit(draft)) => {
                let value: String = value
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .chars()
                    .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
                    .collect();
                draft.message.insert(&value);
            }
            Some(Popup::StashReview(op, _)) => {
                if let crate::stash::Operation::Save { message, .. } = op.as_mut() {
                    message.insert(&line());
                }
            }
            Some(Popup::Form(form)) => form.paste(value),
            Some(
                Popup::BranchFilter { .. }
                | Popup::BranchAction(_)
                | Popup::Search(_)
                | Popup::Pick(_),
            ) => {
                for c in value.chars().filter(|c| !c.is_control()) {
                    self.key(KeyEvent::from(KeyCode::Char(c)));
                }
            }
            _ => {}
        }
    }
}

fn shifted(index: usize, delta: isize, length: usize) -> usize {
    index
        .saturating_add_signed(delta)
        .min(length.saturating_sub(1))
}
