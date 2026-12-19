use super::{
    Action, BranchOp, Commit, Focus, HistoryState, Job, KeyCode, Msg, Repo, Row, Search, Sender,
    View, mpsc, thread,
};
// Keep the Git process alive between pages, with at most one page in flight.
// Dropping the sender also wakes a worker waiting for the next request.
pub(super) struct Pages {
    job: Job,
    next: Sender<()>,
}

impl Pages {
    pub(super) fn start<T: Send + 'static>(
        id: u64,
        output: Sender<Msg>,
        read: impl FnOnce(&Job, &mut dyn FnMut(Vec<T>, bool) -> bool) -> anyhow::Result<()>
        + Send
        + 'static,
        reply: fn(u64, super::Outcome<Vec<T>>, bool) -> Msg,
    ) -> Self {
        let job = Job::default();
        let worker = job.clone();
        let (next, requests) = mpsc::channel();
        thread::spawn(move || {
            // EOF can also mean Git failed. Publish the final page only once
            // the job has checked the exit status and collected stderr.
            let mut last = Vec::new();
            let result = read(&worker, &mut |rows, done| {
                if done {
                    last = rows;
                    return true;
                }
                if worker.cancelled() || output.send(reply(id, Ok(rows), done)).is_err() {
                    return false;
                }
                requests.recv().is_ok()
            });
            if !worker.cancelled() {
                let page = result.map(|()| last).map_err(crate::error_message);
                let _ = output.send(reply(id, page, true));
            }
        });
        Self { job, next }
    }
    pub(super) fn more(&self) -> bool {
        self.next.send(()).is_ok()
    }
}
impl Drop for Pages {
    fn drop(&mut self) {
        self.job.cancel();
    }
}

pub struct History {
    pub(super) id: u64,
    pages: Pages,
    pub rows: Vec<Row>,
    pub index: usize,
    pub done: bool,
    pub waiting: bool,
    pub error: Option<String>,
    pub search: Option<Search>,
    locating: Option<String>,
}
impl History {
    pub(super) fn start(
        id: u64,
        repo: Repo,
        output: Sender<Msg>,
        all: bool,
        search: Option<Search>,
    ) -> Self {
        let query = search.clone();
        let pages = Pages::start(
            id,
            output,
            move |job, page| repo.history(job, all, query.as_ref(), page),
            Msg::Page,
        );
        Self::new(id, pages, search)
    }

    pub(super) fn new(id: u64, pages: Pages, search: Option<Search>) -> Self {
        Self {
            id,
            pages,
            rows: Vec::new(),
            index: 0,
            done: false,
            waiting: true,
            error: None,
            search,
            locating: None,
        }
    }
    pub(super) fn more(&mut self) {
        if !self.done && !self.waiting {
            self.waiting = self.pages.more();
        }
    }
    pub(super) fn select(&mut self, delta: isize) {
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

    pub(super) fn locate(&mut self, id: String) {
        self.locating = Some(id);
    }

    pub fn locating(&self) -> bool {
        self.locating.is_some()
    }

    fn find_commit(&self, oid: &str, start: usize) -> Option<usize> {
        self.rows[start..]
            .iter()
            .position(|row| row.commit.as_ref().is_some_and(|c| c.id == oid))
            .map(|offset| start + offset)
    }
}
impl HistoryState {
    pub fn active(&self) -> &History {
        self.visits
            .iter()
            .rev()
            .find_map(|v| v.history.as_ref())
            .or(self.results.as_ref())
            .unwrap_or(&self.graph)
    }
    pub(super) fn active_mut(&mut self) -> &mut History {
        self.visits
            .iter_mut()
            .rev()
            .find_map(|v| v.history.as_mut())
            .or(self.results.as_mut())
            .unwrap_or(&mut self.graph)
    }

    pub(super) fn actions(&self, view: View, actions: &mut Vec<Action>) {
        actions.push(Action::Search);
        if self.results.is_some() {
            actions.push(Action::ClearSearch);
        }
        actions.extend([Action::Scope, Action::Branch(BranchOp::Fetch(None))]);
        if view == View::History && self.active().selected().is_some() {
            actions.push(Action::FocusPane(Focus::Preview));
        }
        if view == View::Files
            && let Some(d) = &self.detail
            && d.parents.len() > 1
        {
            actions.extend(
                d.parents
                    .iter()
                    .cloned()
                    .enumerate()
                    .map(|(i, hash)| Action::Parent(i, hash)),
            );
        }
    }
    pub(super) fn shortcut(key: KeyCode) -> Option<Action> {
        matches!(key, KeyCode::Char('s' | '/')).then_some(Action::Search)
    }
}

impl super::App {
    pub(super) fn set_branch_panel(&mut self, visible: bool) {
        if !visible {
            self.history.branches_visible = false;
            if self.focus == Focus::Branches {
                self.focus = Focus::List;
            }
            return;
        }
        if !self.history.branches_visible {
            self.history.branches_visible = true;
            self.read_branches();
        }
        if self.focus != Focus::Branches {
            self.focus = Focus::Branches;
            self.read_status();
            self.read_outgoing();
        }
    }

    pub(super) fn set_detail_panel(&mut self, visible: bool) {
        if self.history.details_visible != visible {
            self.history.details_visible = visible;
            self.read_detail();
        }
        if visible {
            self.focus = Focus::Preview;
        } else if self.focus == Focus::Preview {
            self.focus = Focus::List;
        }
    }

    pub(super) fn locate_branch_tip(&mut self, name: String, oid: String) {
        self.focus = Focus::List;
        self.history.results = None;
        if let Some(index) = self.history.graph.find_commit(&oid, 0) {
            self.history.graph.index = index;
        } else {
            // A freshly read branch can be outside HEAD or newer than the existing graph.
            self.history.all = true;
            self.history.graph = self.new_history(None);
            self.history.graph.locate(oid);
            self.notice = Some(format!("Finding {name} in history…   Esc cancel"));
        }
        self.read_detail();
    }

    pub(super) fn cancel_locating(&mut self) -> bool {
        if self.history.graph.locating.take().is_none() {
            return false;
        }
        self.read_detail();
        true
    }

    pub(super) fn accept_page(&mut self, id: u64, result: super::Outcome<Vec<Row>>, done: bool) {
        let active = self.history.active().id == id;
        let hist = if self.history.graph.id == id {
            &mut self.history.graph
        } else if let Some(h) = self
            .history
            .visits
            .iter_mut()
            .filter_map(|v| v.history.as_mut())
            .chain(self.history.results.as_mut())
            .find(|h| h.id == id)
        {
            h
        } else {
            return;
        };
        let first = hist.selected().is_none();
        let start = hist.rows.len();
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
        }
        let locating = hist.locating.is_some();
        if let Some(oid) = &hist.locating {
            if let Some(index) = hist.find_commit(oid, start) {
                hist.index = index;
                self.notice = None;
            } else if !done {
                hist.more();
                return;
            } else {
                self.notice = Some(
                    "Commit is no longer in the graph. Refresh the repository to reread branches."
                        .into(),
                );
            }
            hist.locating = None;
        }
        if (first || locating) && active && self.view.is_history() && self.comparison().is_none() {
            self.read_detail();
        }
    }
}
