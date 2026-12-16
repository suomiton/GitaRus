use super::{App, Focus, KeyCode, Msg, Outcome, PREVIEW_BYTES, Patch, Popup, Source, shifted};
use crate::input::TextInput;
use crate::stash::{Action, Entry, Operation, StashedFile};
use anyhow::Result;

pub enum Page {
    List,
    Actions(usize),
    Files,
    Patch,
}

#[derive(Clone, Copy)]
pub enum Command {
    Inspect,
    Review(Action),
    Refresh,
}

impl Command {
    pub fn title(self) -> &'static str {
        match self {
            Self::Inspect => "Inspect files and patches",
            Self::Review(Action::Apply) => "Apply stash…  ·  a",
            Self::Review(Action::Pop) => "Pop stash…  ·  p",
            Self::Review(Action::Drop) => "Drop stash…  ·  d",
            Self::Refresh => "Refresh stashes",
        }
    }
}

pub struct Stashes {
    pub entries: Vec<Entry>,
    pub index: usize,
    pub page: Page,
    pub files: Option<Vec<StashedFile>>,
    pub file: usize,
    pub patch: Option<Patch>,
    pub scroll: usize,
    pub pan: usize,
    limit: usize,
}

impl Stashes {
    pub fn menu(&self) -> &'static [Command] {
        if self.entries.is_empty() {
            &[Command::Refresh]
        } else {
            &[
                Command::Inspect,
                Command::Review(Action::Apply),
                Command::Review(Action::Pop),
                Command::Review(Action::Drop),
                Command::Refresh,
            ]
        }
    }
}

impl App {
    pub(super) fn save_stash(&mut self, include: bool, message: TextInput) {
        self.review("Reviewing changes to stash…", move |repo, job| {
            let op = Operation::save(&repo, job, include, message)?;
            Ok(Popup::StashReview(Box::new(op), 0))
        });
    }

    pub(super) fn list_stashes(&mut self) {
        self.review("Reading stashes…", |repo, job| {
            Ok(Popup::Stashes(Box::new(Stashes {
                entries: Entry::list(&repo, job)?,
                index: 0,
                page: Page::List,
                files: None,
                file: 0,
                patch: None,
                scroll: 0,
                pan: 0,
                limit: PREVIEW_BYTES,
            })))
        });
    }

    pub(super) fn stash_review_key(&mut self, mut op: Box<Operation>, i: usize, code: KeyCode) {
        use KeyCode::*;
        match (&mut *op, code) {
            (Operation::Existing { .. }, Esc) => self.list_stashes(),
            (_, Esc) => {}
            (
                Operation::Save {
                    include, message, ..
                },
                Tab | BackTab,
            ) => {
                self.save_stash(!*include, std::mem::take(message));
            }
            (Operation::Save { work, .. }, Enter) if work.len() == 0 => {
                self.popup = Some(Popup::StashReview(op, 0));
            }
            (_, Enter) => self.changes.pending_stash = Some(*op),
            (Operation::Save { work, message, .. }, _) => {
                message.key(code);
                let next = shifted(i, delta(code), work.len());
                self.popup = Some(Popup::StashReview(op, next));
            }
            _ => self.popup = Some(Popup::StashReview(op, i)),
        }
    }

    pub fn finish_stash(&mut self, result: Result<String>) {
        self.focus = Focus::List;
        self.changes.marked.clear();
        match result {
            Ok(message) => self.notice = Some(message),
            Err(error) => self.popup = Some(Popup::ChangeError(crate::error_message(error))),
        }
        self.refresh();
    }

    pub(super) fn stash_key(&mut self, mut state: Box<Stashes>, code: KeyCode) {
        use KeyCode::*;
        let menu = state.menu();
        let mut command = None;
        match (&mut state.page, code) {
            (Page::List, Esc) => return,
            (Page::List, F(1)) => state.page = Page::Actions(0),
            (Page::List, Enter) => command = Some(Command::Inspect),
            (Page::List | Page::Actions(_), Char('a')) => {
                command = Some(Command::Review(Action::Apply))
            }
            (Page::List | Page::Actions(_), Char('p')) => {
                command = Some(Command::Review(Action::Pop))
            }
            (Page::List | Page::Actions(_), Char('d')) => {
                command = Some(Command::Review(Action::Drop))
            }
            (Page::List, _) => state.index = shifted(state.index, delta(code), state.entries.len()),
            (Page::Actions(_), Esc | F(1)) => state.page = Page::List,
            (Page::Actions(i), Enter) => command = Some(menu[*i]),
            (Page::Actions(i), _) => *i = shifted(*i, delta(code), menu.len()),
            (Page::Files, Esc) => {
                self.review_task.invalidate();
                state.page = Page::List;
            }
            (Page::Files, Enter) => {
                if let Some(file) = state.files.as_ref().and_then(|v| v.get(state.file)) {
                    state.page = Page::Patch;
                    state.limit = PREVIEW_BYTES;
                    state.scroll = 0;
                    state.pan = 0;
                    state.patch = None;
                    self.stash_patch(file, state.limit);
                }
            }
            (Page::Files, _) => {
                state.file = shifted(
                    state.file,
                    delta(code),
                    state.files.as_ref().map_or(0, Vec::len),
                )
            }
            (Page::Patch, Esc) => {
                self.review_task.invalidate();
                state.page = Page::Files;
            }
            (Page::Patch, Left) => state.pan = state.pan.saturating_sub(8),
            (Page::Patch, Right) => state.pan = state.pan.saturating_add(8),
            (Page::Patch, Char('m')) if state.patch.as_ref().is_some_and(|p| p.truncated) => {
                state.limit = state.limit.saturating_mul(2);
                self.stash_patch(&state.files.as_ref().unwrap()[state.file], state.limit);
            }
            (Page::Patch, _) => {
                state.scroll = shifted(
                    state.scroll,
                    delta(code),
                    state.patch.as_ref().map_or(0, |p| p.lines.len()),
                )
            }
        }
        match (command, state.entries.get(state.index)) {
            (Some(Command::Refresh), _) => return self.list_stashes(),
            (Some(Command::Inspect), Some(entry)) => {
                let entry = entry.clone();
                state.page = Page::Files;
                state.file = 0;
                state.files = None;
                self.review_task.start(
                    &self.repo,
                    &self.tx,
                    move |r, j| entry.files(&r, j),
                    Msg::StashFiles,
                );
            }
            (Some(Command::Review(action)), Some(entry)) => {
                let entry = entry.clone();
                return self.review("Checking stash…", move |repo, job| {
                    let op = Operation::existing(&repo, job, entry, action)?;
                    Ok(Popup::StashReview(Box::new(op), 0))
                });
            }
            _ => {}
        }
        self.popup = Some(Popup::Stashes(state));
    }

    fn stash_patch(&mut self, file: &StashedFile, limit: usize) {
        let source = Source::Commit(file.range.clone());
        let target = file.file.clone();
        self.review_task.start(
            &self.repo,
            &self.tx,
            move |r, j| r.patch(j, &target, &source, limit, None),
            Msg::StashPatch,
        );
    }

    pub(super) fn stash_result<T>(
        &mut self,
        result: Outcome<T>,
        set: impl FnOnce(&mut Stashes, T),
    ) {
        if let Some(Popup::Stashes(state)) = &mut self.popup {
            match result {
                Ok(data) => set(state, data),
                Err(message) => self.popup = Some(Popup::ChangeError(message)),
            }
        }
    }
}

fn delta(code: KeyCode) -> isize {
    match code {
        KeyCode::Up => -1,
        KeyCode::Down => 1,
        KeyCode::PageUp => -12,
        KeyCode::PageDown => 12,
        _ => 0,
    }
}
