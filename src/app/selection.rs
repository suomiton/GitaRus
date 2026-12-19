use super::{App, KeyCode, Popup, Side, shifted};
use crate::patch_selection::Selection;

impl Selection {
    pub fn actions(&self) -> [(&'static str, KeyCode); 7] {
        use KeyCode::*;
        let stage = if self.side == Side::Staged {
            "Unstage selection  ·  Space"
        } else {
            "Stage selection  ·  Space"
        };
        let mode = if self.line.is_some() {
            ("Select whole hunk  ·  h", Char('h'))
        } else {
            ("Select a changed line  ·  l", Char('l'))
        };
        [
            (stage, Char(' ')),
            ("Discard selection…  ·  r", Char('r')),
            mode,
            ("Start or clear a range  ·  x", Char('x')),
            ("Previous hunk  ·  [", Char('[')),
            ("Next hunk  ·  ]", Char(']')),
            ("Return to file actions  ·  Esc", Esc),
        ]
    }
}

impl App {
    pub(super) fn select_hunks(&mut self) {
        let Some((side, file)) = self.changes.selected().cloned() else {
            return;
        };
        if self.preview.patch.as_ref().is_some_and(|p| p.truncated) {
            self.popup = Some(Popup::ChangeError(
                "Incomplete patch. Use F1 → Load more of this patch before selecting hunks.".into(),
            ));
            return;
        }
        let preview = self.preview.patch.as_ref().map(|p| p.raw.clone());
        let limit = self.preview.limit;
        self.review("Reading hunks…", move |repo, job| {
            let state = Selection::review(&repo, job, side, file, preview, limit)?;
            Ok(Popup::Selection(Box::new(state)))
        });
    }

    pub(super) fn selection_key(&mut self, mut state: Box<Selection>, mut code: KeyCode) {
        use KeyCode::*;
        if let Some(i) = state.menu.take() {
            let actions = state.actions();
            match code {
                Enter => code = actions[i].1,
                Esc | F(1) => code = Null,
                _ => {
                    let delta = match code {
                        Up => -1,
                        Down => 1,
                        _ => 0,
                    };
                    state.menu = Some(shifted(i, delta, actions.len()));
                    code = Null;
                }
            }
        }
        if matches!((state.confirm, code), (true, Enter) | (false, Char(' '))) {
            let discard = state.confirm;
            self.write_files("Applying selection…", move |repo, _| {
                Some(state.run(repo, discard))
            });
            return;
        }
        match code {
            PageUp => state.scroll = state.scroll.saturating_sub(3),
            PageDown => state.scroll = shifted(state.scroll, 3, state.rows().count()),
            Up if state.confirm => state.scroll = state.scroll.saturating_sub(1),
            Down if state.confirm => state.scroll = shifted(state.scroll, 1, state.rows().count()),
            Left => state.pan = state.pan.saturating_sub(8),
            Right => state.pan = state.pan.saturating_add(8),
            Esc if state.confirm => state.confirm = false,
            _ if state.confirm => {}
            Esc => return,
            F(1) => state.menu = Some(0),
            Char('r') => {
                state.confirm = true;
                state.pan = 0;
                state.scroll = state.selected()[0].saturating_sub(1);
            }
            Char('x') => {
                let line = *state.line.get_or_insert(0);
                state.anchor = state.anchor.is_none().then_some(line);
                state.focus();
            }
            Char('l') if state.line.is_none() => {
                state.line = Some(0);
                state.focus();
            }
            Char('h') => {
                state.line = None;
                state.anchor = None;
                state.focus();
            }
            Up | Down | Char('[' | ']') => {
                let delta = if matches!(code, Up | Char('[')) {
                    -1
                } else {
                    1
                };
                if let Some(line) = state.line
                    && matches!(code, Up | Down)
                {
                    state.line = Some(shifted(line, delta, state.changes().len()));
                } else {
                    state.hunk = shifted(state.hunk, delta, state.count());
                    state.line = None;
                    state.anchor = None;
                }
                state.focus();
            }
            _ => {}
        }
        self.popup = Some(Popup::Selection(state));
    }
}
