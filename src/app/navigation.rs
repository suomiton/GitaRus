use super::{
    Action, App, ChangesState, Focus, HistoryState, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
    ModifierKeyCode, Popup, View, shifted,
};
impl App {
    pub(super) fn back(&mut self) {
        match (self.focus, self.view) {
            (Focus::Preview, _) => self.focus = Focus::List,
            (Focus::List, View::History) if self.mode().is_some() => self.return_from_visit(),
            (Focus::List, View::Files) if self.comparison().is_some() => self.return_from_visit(),
            (Focus::List, View::Changes) => {
                if let Some((_, file)) = self.changes.selected()
                    && let Some(dir) = self
                        .changes
                        .expanded_dirs
                        .iter()
                        .find(|dir| file.path.starts_with(dir))
                        .cloned()
                {
                    self.changes.expanded_dirs.remove(&dir);
                    self.read_status();
                }
            }
            (Focus::List, View::Files) => self.show(View::History),
            (Focus::List, View::History) if self.history.results.is_some() => {
                self.act(Action::ClearSearch)
            }
            _ if self.focused_view() == View::Branches
                && !self.branches.filter.value.is_empty() =>
            {
                self.branches.filter = Default::default();
                self.branches.filter_changed();
            }
            (Focus::List, View::Branches) => self.branches.parent(),
            (Focus::Branches, _) => self.focus = Focus::List,
            (Focus::List, _) => {}
        }
    }
    pub(super) fn expand_directory(&mut self) -> bool {
        if self.view == View::Changes
            && let Some((_, file)) = self.changes.selected()
            && file.untracked_directory()
        {
            self.changes.expanded_dirs.insert(file.path.clone());
            self.read_status();
            return true;
        }
        false
    }
    fn open(&mut self) {
        match self.focused_view() {
            View::Branches => {
                if let Some(branch) = self.branches.branch() {
                    if branch.current {
                        self.notice = Some(format!("Already on {}", branch.display()));
                    } else {
                        self.act(Action::Branch(self.branches.checkout(branch.clone())));
                    }
                }
            }
            View::Changes if !self.expand_directory() && self.changes.selected().is_some() => {
                self.focus = Focus::Preview;
            }
            View::Files if self.current_file().is_some() => self.focus = Focus::Preview,
            View::History if self.history.active().selected().is_some() => {
                if self.focus == Focus::List && self.history.details_visible {
                    self.focus = Focus::Preview;
                    return;
                }
                self.show(View::Files);
                if self
                    .history
                    .active()
                    .search
                    .as_ref()
                    .is_some_and(|q| q.changes && !q.term.is_empty())
                {
                    self.focus = Focus::Preview;
                }
            }
            _ => {}
        }
    }
    fn move_by(&mut self, delta: isize) {
        if self.focus == Focus::Preview {
            let count = if self.view == View::History {
                self.history.detail.as_ref().map_or(0, |d| d.text.len())
            } else {
                self.preview.patch.as_ref().map_or(0, |p| p.lines.len())
            };
            self.preview.scroll = shifted(self.preview.scroll, delta, count);
            return;
        }
        match self.focused_view() {
            View::Branches => self.branches.move_by(delta),
            View::History => {
                let index = self.history.active().index;
                self.history.active_mut().select(delta);
                if self.history.active().index != index {
                    self.history.detail = None;
                    self.history.detail_error = None;
                    self.history.detail_task.invalidate();
                    if self.history.details_visible {
                        self.history.detail_due =
                            Some(std::time::Instant::now() + std::time::Duration::from_millis(75));
                    }
                }
            }
            View::Changes | View::Files => {
                let old_side = self.changes.selected().map(|(s, _)| *s);
                let (index, count) = if self.view == View::Changes {
                    (
                        &mut self.changes.index,
                        self.changes.status.as_ref().map_or(0, |s| s.files.len()),
                    )
                } else {
                    (
                        &mut self.files.index,
                        self.files.entries.as_ref().map_or(0, Vec::len),
                    )
                };
                let new = shifted(*index, delta, count);
                if new != *index {
                    *index = new;
                    if self.view == View::Changes
                        && old_side != self.changes.selected().map(|(s, _)| *s)
                    {
                        self.changes.marked.clear();
                    }
                    self.read_patch(false);
                }
            }
        }
    }
    pub fn key(&mut self, key: KeyEvent) {
        use KeyCode::*;
        if let Modifier(m @ (ModifierKeyCode::LeftShift | ModifierKeyCode::RightShift)) = key.code {
            match key.kind {
                KeyEventKind::Press
                    if self.solo_shift.is_none()
                        && key.modifiers.difference(KeyModifiers::SHIFT).is_empty() =>
                {
                    self.solo_shift = Some(m)
                }
                KeyEventKind::Release => {
                    if self.solo_shift.take() == Some(m)
                        && self.popup.is_none()
                        && self.view == View::Changes
                    {
                        self.act(Action::Section);
                    }
                }
                _ => self.solo_shift = None,
            }
            return;
        }
        if key.kind == KeyEventKind::Release {
            return;
        }
        let mark_key = self.view == View::Changes
            && self.popup.is_none()
            && key.code == Char('x')
            && key.modifiers.is_empty();
        if !mark_key {
            self.changes.last_mark = None;
        }
        self.solo_shift = None;
        if key.kind == KeyEventKind::Repeat
            && !matches!(
                key.code,
                Up | Down | Left | Right | PageUp | PageDown | Backspace | Delete
            )
            && (self.popup.is_none() || !matches!(key.code, Char(_)))
        {
            return;
        }
        if key.modifiers == KeyModifiers::CONTROL && key.code == Char('c') {
            match self.popup.take() {
                Some(Popup::Commit(draft)) if !draft.message.value.is_empty() => {
                    self.popup = Some(Popup::DiscardDraft { draft, quit: true });
                }
                Some(popup @ Popup::DiscardDraft { .. }) => self.popup = Some(popup),
                _ => self.quit = true,
            }
            return;
        }
        if matches!(key.code, Char(_)) && !key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
        {
            return;
        }
        if let Some(popup) = self.popup.take() {
            return self.popup_key(popup, key.code);
        }
        if matches!(key.code, Char(_)) && !key.modifiers.is_empty() {
            return;
        }
        self.browse_key(key);
    }
    fn shortcut(&self, code: KeyCode) -> Option<Action> {
        use KeyCode::Char;
        if self.mode().is_some() {
            return None;
        }
        if self.view == View::History {
            match code {
                Char('1') => return Some(Action::FocusPane(Focus::Branches)),
                Char('2') => return Some(Action::FocusPane(Focus::List)),
                Char('3') => return Some(Action::FocusPane(Focus::Preview)),
                Char('b') => return Some(Action::ToggleBranches),
                Char('d') => return Some(Action::ToggleDetails),
                Char('g') if self.focused_view() == View::Branches => {
                    return self.branches.tip_action();
                }
                _ => {}
            }
        }
        match self.focused_view() {
            View::Branches => self.branches.shortcut(code, self.changes.status.as_ref()),
            View::Changes => ChangesState::shortcut(code),
            View::History | View::Files => HistoryState::shortcut(code),
        }
    }

    fn browse_key(&mut self, key: KeyEvent) {
        use KeyCode::*;
        if self.mode().is_some() && self.history.active().locating() {
            match key.code {
                Esc => self.return_from_visit(),
                Char('q') => self.quit = true,
                _ => {}
            }
            return;
        }
        self.notice = None;
        if self.cancel_locating() && key.code == Esc {
            return;
        }
        if let Some(action) = self.shortcut(key.code) {
            return self.act(action);
        }
        match key.code {
            Char('v') if key.modifiers.is_empty() => {
                self.console.open = !self.console.open;
                self.console.anchor = None;
                self.console.offset = 0;
                self.repo
                    .console
                    .listen(self.console.open.then(|| self.tx.clone()));
            }
            End if self.console.open => {
                self.console.anchor = None;
                self.console.offset = 0;
            }
            PageUp | PageDown
                if self.console.open && key.modifiers.contains(KeyModifiers::SHIFT) =>
            {
                if key.code == PageUp {
                    self.console
                        .anchor
                        .get_or_insert_with(|| self.repo.console.end());
                    self.console.offset = self.console.offset.saturating_add(5);
                } else {
                    self.console.offset = self.console.offset.saturating_sub(5);
                    if self.console.offset == 0 {
                        self.console.anchor = None;
                    }
                }
            }
            Tab | BackTab => {
                let tabs = [View::Changes, View::History, View::Branches];
                let tab = self.view.tab();
                self.history.visits.clear();
                let step = if key.code == BackTab {
                    tabs.len() - 1
                } else {
                    1
                };
                self.show(tabs[(tab + step) % tabs.len()]);
            }
            F(1) => self.open_actions(),
            Char('q') => self.quit = true,
            Esc => self.back(),
            Left if self.focused_view() == View::Branches => {
                self.branches.collapse_or_parent();
            }
            Right if self.focused_view() == View::Branches => {
                self.branches.set_folder_expanded(true);
            }
            Left | Right
                if self.focus == Focus::Preview && key.modifiers.contains(KeyModifiers::SHIFT) =>
            {
                self.preview.pan = self
                    .preview
                    .pan
                    .saturating_add_signed(if key.code == Right { 8 } else { -8 });
            }
            Enter => self.open(),
            Up => self.move_by(-1),
            Down => self.move_by(1),
            PageUp => self.move_by(-12),
            PageDown => self.move_by(12),
            _ => {}
        }
    }
}
