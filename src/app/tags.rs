use super::picker::Purpose;
use super::{App, KeyCode, Popup, View, shifted};
use crate::tags::{Change, Tag};
use std::cell::Cell;

pub struct Tags {
    pub entries: Vec<Tag>,
    pub index: usize,
    pub menu: Option<usize>,
    /// Details of the selected tag, while inspecting it.
    pub detail: Option<Vec<String>>,
    /// Wrapped rows above the visible part of the details.
    pub scroll: Cell<u16>,
}

#[derive(Clone, Copy)]
pub enum Command {
    Inspect,
    Locate,
    Push,
    DeleteLocal,
    DeleteRemote,
    Refresh,
}

impl Command {
    pub fn title(self) -> &'static str {
        match self {
            Self::Inspect => "Inspect tag and target",
            Self::Locate => "Show target in history  ·  g",
            Self::Push => "Push tag to a remote…  ·  p",
            Self::DeleteLocal => "Delete local tag…  ·  d",
            Self::DeleteRemote => "Delete tag on a remote…",
            Self::Refresh => "Refresh tags",
        }
    }
}

impl Tags {
    pub fn commands(&self) -> &'static [Command] {
        match self.entries.get(self.index) {
            None => &[Command::Refresh],
            Some(tag) if tag.is_commit() => &[
                Command::Inspect,
                Command::Locate,
                Command::Push,
                Command::DeleteLocal,
                Command::DeleteRemote,
                Command::Refresh,
            ],
            Some(_) => &[
                Command::Inspect,
                Command::Push,
                Command::DeleteLocal,
                Command::DeleteRemote,
                Command::Refresh,
            ],
        }
    }
}

impl App {
    pub(super) fn list_tags(&mut self) {
        self.review("Reading tags…", |repo, job| {
            Ok(Popup::Tags(Box::new(Tags {
                entries: Tag::list(&repo, job)?,
                index: 0,
                menu: None,
                detail: None,
                scroll: Cell::default(),
            })))
        });
    }

    pub(super) fn tags_key(&mut self, mut state: Box<Tags>, code: KeyCode) {
        use KeyCode::*;
        let commands = state.commands();
        let delta = match code {
            Up => -1,
            Down => 1,
            PageUp => -12,
            PageDown => 12,
            _ => 0,
        };
        let command = match (code, &mut state.menu) {
            (Char('g'), _) => Some(Command::Locate),
            (Char('p'), _) => Some(Command::Push),
            (Char('d'), _) => Some(Command::DeleteLocal),
            (Enter, Some(i)) => Some(commands[*i]),
            (Esc | F(1), menu @ Some(_)) => {
                *menu = None;
                None
            }
            (_, Some(i)) => {
                *i = shifted(*i, delta, commands.len());
                None
            }
            (F(1), menu) => {
                *menu = Some(0);
                None
            }
            (Esc, None) if state.detail.is_some() => {
                state.detail = None;
                None
            }
            (Esc, None) => return,
            (Enter, None) if state.detail.is_none() => Some(Command::Inspect),
            _ => {
                if state.detail.is_some() {
                    let scroll = state.scroll.get();
                    state.scroll.set(match code {
                        Home => 0,
                        End => u16::MAX,
                        _ => scroll.saturating_add_signed(delta as i16),
                    });
                } else {
                    state.index = shifted(state.index, delta, state.entries.len());
                }
                None
            }
        };
        let selected = state.entries.get(state.index).cloned();
        match (command, selected) {
            (Some(Command::Refresh), _) => return self.list_tags(),
            (Some(Command::Inspect), Some(tag)) => {
                return self.review("Reading tag…", move |repo, job| {
                    state.detail = Some(tag.inspect(&repo, job)?);
                    state.menu = None;
                    state.scroll.set(0);
                    Ok(Popup::Tags(state))
                });
            }
            (Some(Command::Locate), Some(tag)) if tag.is_commit() => {
                self.view = View::History;
                return self.locate_branch_tip(tag.name(), tag.target);
            }
            (Some(Command::Push), Some(tag)) => return self.pick(Purpose::PushTag(tag)),
            (Some(Command::DeleteLocal), Some(tag)) => {
                return self.review_tag(Change::DeleteLocal(tag));
            }
            (Some(Command::DeleteRemote), Some(tag)) => {
                return self.pick(Purpose::DeleteRemoteTag(tag));
            }
            _ => {}
        }
        self.popup = Some(Popup::Tags(state));
    }
}
