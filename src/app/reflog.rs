//! Choose an earlier position of HEAD and recover its commit into a branch.
use super::{App, BranchOp, KeyCode, Popup, shifted};
use crate::reflog::{self, Entry, PAGE, Recover};
use std::cell::Cell;

pub struct Reflog {
    pub entries: Vec<Entry>,
    /// Git has older entries than the ones read so far.
    pub more: bool,
    limit: usize,
    pub index: usize,
    pub menu: Option<usize>,
    /// Details of the selected commit, while inspecting it.
    pub detail: Option<Vec<String>>,
    /// Wrapped rows above the visible part of the details.
    pub scroll: Cell<u16>,
}

#[derive(Clone, Copy)]
pub enum Command {
    Inspect,
    Recover,
    Refresh,
}

impl Command {
    pub fn title(self) -> &'static str {
        match self {
            Self::Inspect => "Inspect commit",
            Self::Recover => "Create branch from this commit…  ·  n",
            Self::Refresh => "Refresh reflog",
        }
    }
}

impl Reflog {
    pub fn commands(&self) -> &'static [Command] {
        if self.entries.is_empty() {
            &[Command::Refresh]
        } else {
            &[Command::Inspect, Command::Recover, Command::Refresh]
        }
    }
}

impl App {
    pub(super) fn open_reflog(&mut self) {
        self.read_reflog(PAGE, None);
    }

    // Continue below the last entry that was shown. HEAD can move between two
    // reads, which shifts every entry. Start at the top again in that case.
    fn read_reflog(&mut self, limit: usize, last: Option<(usize, Entry)>) {
        self.review("Reading the reflog…", move |repo, job| {
            let page = reflog::read(&repo, job, limit)?;
            let index = last
                .filter(|(i, entry)| page.entries.get(*i) == Some(entry))
                .map_or(0, |(i, _)| shifted(i, 1, page.entries.len()));
            Ok(Popup::Reflog(Box::new(Reflog {
                entries: page.entries,
                more: page.more,
                limit,
                index,
                menu: None,
                detail: None,
                scroll: Cell::default(),
            })))
        });
    }

    pub(super) fn reflog_key(&mut self, mut state: Box<Reflog>, code: KeyCode) {
        use KeyCode::*;
        let commands = state.commands();
        let delta: isize = match code {
            Up => -1,
            Down => 1,
            PageUp => -12,
            PageDown => 12,
            _ => 0,
        };
        let mut command = None;
        if code == Char('n') {
            command = Some(Command::Recover);
        } else if let Some(i) = state.menu {
            match code {
                Esc | F(1) => state.menu = None,
                Enter => command = commands.get(i).copied(),
                _ => state.menu = Some(shifted(i, delta, commands.len())),
            }
        } else if code == F(1) {
            state.menu = Some(0);
        } else if state.detail.is_some() {
            let scroll = state.scroll.get();
            match code {
                Esc => state.detail = None,
                Home => state.scroll.set(0),
                End => state.scroll.set(u16::MAX),
                _ => state.scroll.set(scroll.saturating_add_signed(delta as i16)),
            }
        } else {
            match code {
                Esc => return,
                Enter => command = Some(Command::Inspect),
                _ if delta > 0 && state.more && state.index + 1 >= state.entries.len() => {
                    let last = state.entries.get(state.index).cloned();
                    let last = last.map(|entry| (state.index, entry));
                    return self.read_reflog(state.limit.saturating_mul(2), last);
                }
                _ => state.index = shifted(state.index, delta, state.entries.len()),
            }
        }
        let selected = state.entries.get(state.index).cloned();
        match (command, selected) {
            (Some(Command::Refresh), _) => return self.open_reflog(),
            (Some(Command::Inspect), Some(entry)) => {
                return self.review("Reading commit…", move |repo, job| {
                    state.detail = Some(entry.inspect(&repo, job)?);
                    state.menu = None;
                    state.scroll.set(0);
                    Ok(Popup::Reflog(state))
                });
            }
            (Some(Command::Recover), Some(entry)) => {
                return self.open_dialog(BranchOp::Recover(Box::new(Recover {
                    entry,
                    name: String::new(),
                })));
            }
            _ => {}
        }
        self.popup = Some(Popup::Reflog(state));
    }
}
