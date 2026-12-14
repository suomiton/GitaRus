use crate::git::{
    Commit, Comparison, Detail, File, PREVIEW_BYTES, Patch, Repo, Row, Search, Side, Source, Status,
};
use crate::process::Job;
use anyhow::Result;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use std::sync::mpsc::{self, Sender};
use std::thread;

type Outcome<T> = Result<T, String>;
pub enum Msg {
    Input(std::io::Result<Event>),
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
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Bar,
    List,
    Preview,
}

#[derive(Clone)]
pub enum Action {
    Search,
    ClearSearch,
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
            Self::Search => "Search history…".into(),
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
                let prev = value[..self.cursor]
                    .char_indices()
                    .next_back()
                    .map_or(0, |(p, _)| p);
                let next = self.cursor
                    + value[self.cursor..]
                        .chars()
                        .next()
                        .map_or(0, char::len_utf8);
                match key {
                    KeyCode::Left => self.cursor = prev,
                    KeyCode::Right => self.cursor = next,
                    KeyCode::Home => self.cursor = 0,
                    KeyCode::End => self.cursor = value.len(),
                    KeyCode::Backspace => {
                        value.replace_range(prev..self.cursor, "");
                        self.cursor = prev;
                    }
                    KeyCode::Delete => {
                        value.replace_range(self.cursor..next, "");
                    }
                    KeyCode::Char(c) if !c.is_control() => {
                        value.insert(self.cursor, c);
                        self.cursor += c.len_utf8();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

pub enum Popup {
    Actions(Vec<Action>, usize),
    Search(Form),
}

pub struct App {
    pub repo: Repo,
    tx: Sender<Msg>,
    pub view: View,
    pub focus: Focus,
    pub bar: usize,
    pub popup: Option<Popup>,
    pub status: Option<Status>,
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
    files_task: Task,
    patch_task: Task,
    pub quit: bool,
}
impl App {
    pub fn new(repo: Repo, tx: Sender<Msg>) -> Self {
        let graph = History::start(1, repo.clone(), tx.clone(), false, None);
        let mut app = Self {
            repo,
            tx,
            graph,
            view: View::Changes,
            focus: Focus::List,
            bar: 0,
            popup: None,
            status: None,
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
            files_task: Task::default(),
            patch_task: Task::default(),
            quit: false,
        };
        app.read_status();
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
    fn read_status(&mut self) {
        self.status_error = None;
        self.status_task
            .start(&self.repo, &self.tx, |r, j| r.status(j), Msg::Status);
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
    fn read_detail(&mut self) {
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
            View::History => None,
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
            Msg::Status(id, result) if id == self.status_task.id => match result {
                Ok(status) => {
                    let pos = self.working().and_then(|(side, file)| {
                        status
                            .files
                            .iter()
                            .position(|(s, f)| s == side && f.path == file.path)
                    });
                    self.index =
                        pos.unwrap_or_else(|| self.index.min(status.files.len().saturating_sub(1)));
                    self.status = Some(status);
                    if self.view == View::Changes {
                        self.read_patch(false);
                    }
                }
                Err(e) => self.status_error = Some(e),
            },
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
                    if active && self.view != View::Changes {
                        self.read_detail();
                    }
                }
            }
            Msg::Detail(id, result) if id == self.detail_task.id && self.view != View::Changes => {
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
            Msg::Patch(id, result) if id == self.patch_task.id && self.view != View::History => {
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
        self.files_task.invalidate();
        self.patch_task.invalidate();
        self.view = view;
        self.focus = Focus::List;
        self.bar = usize::from(view != View::Changes);
        match view {
            View::Changes => self.read_patch(false),
            View::History => self.read_detail(),
            View::Files => self.read_files(),
        }
    }
    pub fn actions(&self) -> Vec<Action> {
        let mut actions = Vec::new();
        if self.view != View::Changes {
            actions.push(Action::Search);
            if self.results.is_some() {
                actions.push(Action::ClearSearch);
            }
            actions.push(Action::Scope);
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
        if self.view != View::History && self.patch.as_ref().is_some_and(|p| p.truncated) {
            actions.push(Action::More);
        }
        actions.extend([Action::Refresh, Action::Quit]);
        actions
    }
    fn act(&mut self, action: Action) {
        match action {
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
            Action::Refresh => {
                let query = self.history().search.clone();
                self.graph = self.new_history(None);
                self.results = query.map(|q| self.new_history(Some(q)));
                self.read_status();
                if self.view != View::Changes {
                    self.show(View::History);
                }
            }
            Action::Quit => self.quit = true,
        }
    }
    fn back(&mut self) {
        match (self.focus, self.view) {
            (Focus::Preview, _) => self.focus = Focus::List,
            (Focus::List, View::Files) => self.show(View::History),
            (Focus::List, View::History) if self.results.is_some() => self.act(Action::ClearSearch),
            (Focus::List, _) => self.focus = Focus::Bar,
            (Focus::Bar, _) => {
                self.bar = usize::from(self.view != View::Changes);
                self.focus = Focus::List;
            }
        }
    }
    fn open(&mut self) {
        match self.focus {
            Focus::Bar => self.show(if self.bar == 0 {
                View::Changes
            } else {
                View::History
            }),
            Focus::List if self.view == View::History && self.history().selected().is_some() => {
                self.show(View::Files);
                if self
                    .history()
                    .search
                    .as_ref()
                    .is_some_and(|q| q.changes && !q.term.is_empty())
                {
                    self.focus = Focus::Preview;
                }
            }
            Focus::List
                if self.working().is_some() && self.view == View::Changes
                    || self.current_file().is_some() && self.view == View::Files =>
            {
                self.focus = Focus::Preview
            }
            _ => {}
        }
    }
    fn move_by(&mut self, delta: isize) {
        if self.focus == Focus::Bar {
            if delta > 0 {
                self.open();
            }
            return;
        }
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
            View::History => {
                let index = self.history().index;
                self.history_mut().select(delta);
                if self.history().index != index {
                    self.read_detail();
                }
            }
            View::Changes | View::Files => {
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
                    self.read_patch(false);
                }
            }
        }
    }
    pub fn key(&mut self, key: KeyEvent) {
        use KeyCode::*;
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == Char('c') {
            self.quit = true;
            return;
        }
        if let Some(popup) = self.popup.take() {
            match popup {
                Popup::Actions(actions, i) => match key.code {
                    Esc | Left | F(1) => {}
                    Right | Enter => self.act(actions[i].clone()),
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
        match key.code {
            Tab | BackTab => self.show(if self.view == View::Changes {
                View::History
            } else {
                View::Changes
            }),
            F(1) => self.popup = Some(Popup::Actions(self.actions(), 0)),
            Char('s' | '/') if self.view != View::Changes => self.act(Action::Search),
            Char('q') => self.quit = true,
            Esc => self.back(),
            Left | Right if self.focus == Focus::Bar => {
                self.bar = usize::from(key.code == Right);
            }
            Left | Right
                if self.focus == Focus::Preview && key.modifiers.contains(KeyModifiers::SHIFT) =>
            {
                self.pan = self
                    .pan
                    .saturating_add_signed(if key.code == Right { 8 } else { -8 });
            }
            Left => self.back(),
            Right | Enter => self.open(),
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
