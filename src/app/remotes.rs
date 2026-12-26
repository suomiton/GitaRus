use super::form::Purpose;
use super::{App, BranchDialog, BranchOp, KeyCode, Popup, shifted};
use crate::remotes::{Change, Operation, Remote};

pub struct Remotes {
    pub entries: Vec<Remote>,
    pub index: usize,
    pub menu: Option<usize>,
}

#[derive(Clone, Copy)]
pub enum Command {
    Add,
    Edit,
    Rename,
    Remove,
    Refresh,
}

impl Command {
    pub fn title(self) -> &'static str {
        match self {
            Self::Add => "Add remote…  ·  a",
            Self::Edit => "Edit URLs…  ·  e",
            Self::Rename => "Rename remote…  ·  r",
            Self::Remove => "Remove remote…  ·  d",
            Self::Refresh => "Refresh remotes",
        }
    }
}

impl Remotes {
    pub fn commands(&self) -> &'static [Command] {
        if self.entries.is_empty() {
            &[Command::Add, Command::Refresh]
        } else {
            &[
                Command::Edit,
                Command::Rename,
                Command::Remove,
                Command::Add,
                Command::Refresh,
            ]
        }
    }
}

impl App {
    pub(super) fn list_remotes(&mut self) {
        self.review("Reading remotes…", |repo, job| {
            Ok(Popup::Remotes(Box::new(Remotes {
                entries: Remote::list(&repo, job)?,
                index: 0,
                menu: None,
            })))
        });
    }

    pub(super) fn remotes_key(&mut self, mut state: Box<Remotes>, code: KeyCode) {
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
            (Char('a'), _) => Some(Command::Add),
            (Char('e'), _) => Some(Command::Edit),
            (Char('r'), _) => Some(Command::Rename),
            (Char('d'), _) => Some(Command::Remove),
            (Enter, Some(i)) => Some(commands[*i]),
            (Esc | F(1), menu @ Some(_)) => {
                *menu = None;
                None
            }
            (_, Some(i)) => {
                *i = shifted(*i, delta, commands.len());
                None
            }
            (Esc, None) => return,
            (Enter | F(1), menu) => {
                *menu = Some(0);
                None
            }
            _ => {
                state.index = shifted(state.index, delta, state.entries.len());
                None
            }
        };
        let selected = state.entries.get(state.index).cloned();
        match (command, selected) {
            (Some(Command::Add), _) => return self.open_form(Purpose::AddRemote),
            (Some(Command::Refresh), _) => return self.list_remotes(),
            (Some(Command::Edit), Some(remote)) => {
                match remote.require_single_urls() {
                    Ok(()) => self.open_form(Purpose::EditRemote(remote)),
                    Err(e) => self.popup = Some(Popup::ChangeError(crate::error_message(e))),
                }
                return;
            }
            (Some(Command::Rename), Some(remote)) => {
                match remote.require_editable() {
                    Ok(()) => self.open_form(Purpose::RenameRemote(remote)),
                    Err(e) => self.popup = Some(Popup::ChangeError(crate::error_message(e))),
                }
                return;
            }
            (Some(Command::Remove), Some(remote)) => {
                return self.review("Checking branches that use this remote…", |repo, job| {
                    let op = Operation::review(&repo, job, Change::Remove(remote))?;
                    Ok(Popup::BranchAction(BranchDialog::new(BranchOp::Remote(
                        Box::new(op),
                    ))))
                });
            }
            _ => {}
        }
        self.popup = Some(Popup::Remotes(state));
    }
}
