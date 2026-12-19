use super::history::Pages;
use super::{App, History, KeyCode, Mode, Msg, Outcome, Popup, View, shifted};
use crate::blame::Line;
use crate::file_history::FileRevision;

pub struct Blame {
    id: u64,
    pages: Pages,
    pub source: FileRevision,
    pub deleted: bool,
    pub lines: Vec<Line>,
    pub index: usize,
    pub pan: usize,
    pub menu: Option<usize>,
    pub done: bool,
    waiting: bool,
    pub error: Option<String>,
}

impl Blame {
    pub fn origin(&self) -> Option<&str> {
        self.lines.get(self.index)?.id.as_deref()
    }
    pub fn actions(&self) -> &'static [&'static str] {
        if self.origin().is_some() {
            &["Show commit in History  ·  Enter", "Return to file  ·  Esc"]
        } else {
            &["Return to file  ·  Esc"]
        }
    }
}

impl App {
    pub(super) fn blame(&mut self, source: FileRevision, deleted: bool) {
        self.history.generation += 1;
        let id = self.history.generation;
        let repo = self.repo.clone();
        let file = source.clone();
        let pages = Pages::start(
            id,
            self.tx.clone(),
            move |job, page| crate::blame::read(&repo, job, &file, page),
            Msg::Blame,
        );
        self.popup = Some(Popup::Blame(Box::new(Blame {
            id,
            pages,
            source,
            deleted,
            lines: Vec::new(),
            index: 0,
            pan: 0,
            menu: None,
            done: false,
            waiting: true,
            error: None,
        })));
    }

    pub(super) fn blame_page(&mut self, id: u64, result: Outcome<Vec<Line>>, done: bool) {
        let state = match &mut self.popup {
            Some(Popup::Blame(state)) if state.id == id => state,
            _ => {
                let Some(state) = self
                    .history
                    .visits
                    .iter_mut()
                    .find_map(|v| match &mut v.mode {
                        Mode::Origin(state) if state.id == id => Some(state),
                        _ => None,
                    })
                else {
                    return;
                };
                state
            }
        };
        state.waiting = false;
        state.done = done;
        match result {
            Ok(lines) => state.lines.extend(lines),
            Err(error) => state.error = Some(error),
        }
    }

    pub(super) fn blame_key(&mut self, mut state: Box<Blame>, code: KeyCode) {
        use KeyCode::*;
        match (state.menu, code) {
            (Some(_), F(1) | Esc) => state.menu = None,
            (Some(i), Up | Down) => {
                state.menu = Some(shifted(
                    i,
                    if code == Up { -1 } else { 1 },
                    state.actions().len(),
                ))
            }
            (Some(i), Enter) if i + 1 == state.actions().len() => return,
            (_, Enter) => {
                if let Some(id) = state.origin().map(str::to_owned) {
                    state.menu = None;
                    self.origin(state, id);
                    return;
                }
            }
            (Some(_), _) => {}
            (_, Esc) => return,
            (_, F(1)) => state.menu = Some(0),
            (_, Left) => state.pan = state.pan.saturating_sub(8),
            (_, Right) => state.pan = state.pan.saturating_add(8),
            _ => {
                let delta = match code {
                    Up => -1,
                    Down => 1,
                    PageUp => -12,
                    PageDown => 12,
                    Home => isize::MIN,
                    _ => 0,
                };
                state.index = shifted(state.index, delta, state.lines.len());
                if !state.done && !state.waiting && state.index + 12 >= state.lines.len() {
                    state.waiting = state.pages.more();
                }
            }
        }
        self.popup = Some(Popup::Blame(state));
    }

    fn origin(&mut self, blame: Box<Blame>, oid: String) {
        self.history.generation += 1;
        let id = self.history.generation;
        let repo = self.repo.clone();
        let target = oid.clone();
        let pages = Pages::start(
            id,
            self.tx.clone(),
            move |job, page| repo.history_including(job, true, None, Some(&target), page),
            Msg::Page,
        );
        let mut graph = History::new(id, pages, None);
        graph.locate(oid.clone());
        self.visit(Mode::Origin(blame), Some(graph));
        self.notice = Some(format!("Finding {oid:.10} in History…   Esc cancel"));
        self.view = View::History;
    }
}
