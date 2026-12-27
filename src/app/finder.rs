//! Find any tracked file, including unchanged ones, and open it.
use super::{Action, App, KeyCode, Popup, shifted};
use crate::file_history::FileRevision;
use crate::finder::{Files, Tracked};
use crate::input::TextInput;
use std::path::Path;

pub struct Finder {
    files: Files,
    pub filter: TextInput,
    /// Positions of the matching files, best first.
    pub matches: Vec<usize>,
    pub index: usize,
    /// What the selected file offers, and the highlighted entry.
    pub menu: Option<(Vec<Action>, usize)>,
}

impl Finder {
    fn new(files: Files) -> Self {
        Self {
            matches: files.search(""),
            files,
            filter: TextInput::default(),
            index: 0,
            menu: None,
        }
    }

    pub fn total(&self) -> usize {
        self.files.entries.len()
    }

    pub fn file(&self, row: usize) -> Option<&Tracked> {
        self.files.entries.get(*self.matches.get(row)?)
    }

    pub fn selected(&self) -> Option<&Tracked> {
        self.file(self.index)
    }

    fn edit(&mut self, change: impl FnOnce(&mut TextInput)) {
        let before = self.filter.value.clone();
        change(&mut self.filter);
        if self.filter.value != before {
            self.matches = self.files.search(&self.filter.value);
            self.index = 0;
        }
    }

    pub(super) fn paste(&mut self, value: &str) {
        if self.menu.is_none() {
            self.edit(|filter| filter.insert(value));
        }
    }

    fn actions(&self, file: &Tracked, root: &Path) -> Vec<Action> {
        let mut actions = Vec::new();
        if let Some(history) = self.files.history(file) {
            actions.push(Action::FileHistory(history));
        }
        // A submodule is a directory. A deleted file has nothing to open.
        if root
            .join(&file.path)
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file() || meta.is_symlink())
        {
            if self.files.head.is_some() {
                actions.push(Action::Blame(
                    FileRevision {
                        path: file.path.clone(),
                        revision: None,
                    },
                    false,
                ));
            }
            actions.push(Action::EditPath(file.path.clone()));
        }
        actions
    }
}

impl App {
    pub(super) fn find_file(&mut self) {
        self.review("Reading tracked files…", |repo, job| {
            let files = Files::read(&repo, job)?;
            Ok(Popup::Finder(Box::new(Finder::new(files))))
        });
    }

    pub(super) fn finder_key(&mut self, mut finder: Box<Finder>, code: KeyCode) {
        use KeyCode::*;
        let delta = match code {
            Up => -1,
            Down => 1,
            PageUp => -12,
            PageDown => 12,
            _ => 0,
        };
        if let Some((actions, index)) = &mut finder.menu {
            match code {
                Esc | F(1) => finder.menu = None,
                Enter => {
                    if let Some(action) = actions.get(*index).cloned() {
                        return self.act(action);
                    }
                }
                _ => *index = shifted(*index, delta, actions.len()),
            }
        } else {
            match code {
                Esc => return,
                Enter | F(1) => {
                    let menu = finder
                        .selected()
                        .map(|file| (finder.actions(file, &self.repo.root), 0));
                    finder.menu = menu;
                }
                Up | Down | PageUp | PageDown => {
                    finder.index = shifted(finder.index, delta, finder.matches.len());
                }
                _ => finder.edit(|filter| filter.key(code)),
            }
        }
        self.popup = Some(Popup::Finder(finder));
    }
}
