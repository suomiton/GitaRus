//! The F1 menu. Typing filters it, and Enter only acts on a visible match.
use super::{Action, App, KeyCode, Popup, shifted};
use crate::input::TextInput;
use std::ops::Deref;

pub struct Palette {
    actions: Vec<Action>,
    pub filter: TextInput,
}

impl Deref for Palette {
    type Target = [Action];
    fn deref(&self) -> &[Action] {
        &self.actions
    }
}

impl Palette {
    pub(super) fn new(actions: Vec<Action>) -> Self {
        Self {
            actions,
            filter: TextInput::default(),
        }
    }

    /// Positions of the matching actions. Every word must occur in the title,
    /// which includes the shortcut. Whole word starts come first, otherwise
    /// the menu keeps its order.
    pub fn matches(&self, app: &App) -> Vec<usize> {
        let query = self.filter.value.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        if words.is_empty() {
            return (0..self.actions.len()).collect();
        }
        let mut found: Vec<(u8, usize)> = Vec::new();
        for (i, action) in self.actions.iter().enumerate() {
            // The lookup can still add matches, so keep it in view at the end.
            if matches!(action, Action::CheckingBranches) {
                found.push((2, i));
                continue;
            }
            let title = action.title(app).to_lowercase();
            if !words.iter().all(|word| title.contains(*word)) {
                continue;
            }
            let starts = words.iter().all(|word| {
                title
                    .match_indices(*word)
                    .any(|(at, _)| !title[..at].ends_with(char::is_alphanumeric))
            });
            found.push((u8::from(!starts), i));
        }
        found.sort_unstable();
        found.into_iter().map(|(_, i)| i).collect()
    }

    pub(super) fn pending(&self) -> Option<usize> {
        self.actions
            .iter()
            .position(|action| matches!(action, Action::CheckingBranches))
    }

    /// Replace the branch lookup with its result. Return the new index of the
    /// highlighted action, so a late reply never moves another one under it.
    pub(super) fn resolve(&mut self, app: &App, index: usize, found: Vec<Action>) -> usize {
        let Some(slot) = self.pending() else {
            return index;
        };
        let selected = self
            .matches(app)
            .get(index)
            .map(|&i| if i > slot { i - 1 + found.len() } else { i });
        self.actions.splice(slot..=slot, found);
        self.matches(app)
            .iter()
            .position(|&i| Some(i) == selected)
            .unwrap_or(0)
    }
}

impl App {
    pub(super) fn palette_key(&mut self, mut palette: Palette, mut index: usize, code: KeyCode) {
        use KeyCode::*;
        let matches = palette.matches(self);
        let delta = match code {
            Up => -1,
            Down => 1,
            PageUp => -12,
            PageDown => 12,
            _ => 0,
        };
        match code {
            Esc | F(1) => return self.commit_branches_task.invalidate(),
            Enter => {
                let action = matches.get(index).map(|&i| palette[i].clone());
                if let Some(action) = action.filter(|a| !matches!(a, Action::CheckingBranches)) {
                    self.commit_branches_task.invalidate();
                    return self.act(action);
                }
            }
            Up | Down | PageUp | PageDown => index = shifted(index, delta, matches.len()),
            _ => {
                let before = palette.filter.value.clone();
                palette.filter.key(code);
                if palette.filter.value != before {
                    index = 0;
                }
            }
        }
        self.popup = Some(Popup::Actions(palette, index));
    }
}
