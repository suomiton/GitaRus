use super::*;
use crate::patch_selection::Selection;

pub(super) fn hint(state: &Selection) -> &'static str {
    if state.confirm {
        " Enter discard   Esc cancel   ↑↓ scroll   ←→ pan"
    } else if state.menu.is_some() {
        " ↑↓ select   Enter apply   F1 / Esc close"
    } else if state.line.is_some() {
        " ↑↓ line  x range  h hunk  F1 actions  Space stage/unstage  r discard  Esc back"
    } else {
        " ↑↓ hunk  l lines  F1 actions  Esc back  Space stage/unstage  r discard  PgUp/Dn scroll  ←→ pan"
    }
}

pub(super) fn draw(f: &mut Frame, area: Rect, state: &Selection) {
    f.render_widget(Clear, area);
    let title = format!(
        "{} · Hunk {}/{} · {}",
        state.side,
        state.hunk + 1,
        state.count(),
        state.file.name()
    );
    let inner = pane(f, area, &title, true);
    let [info, body] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(inner);
    let selected = state.selected();
    let count = crate::counted(selected.len(), "line");
    let (info_text, color) = if state.confirm {
        let target = if state.side == Side::Staged {
            "index + disk"
        } else {
            "disk"
        };
        (format!("Discard {count} from {target}?"), RED)
    } else {
        let verb = if state.side == Side::Staged {
            "unstage"
        } else {
            "stage"
        };
        let range = if state.anchor.is_some() {
            " · Range"
        } else {
            ""
        };
        (format!("Space {verb} {count} · r discard{range}"), GOLD)
    };
    note(f, info, &info_text, color);
    for (i, (row, raw)) in state
        .rows()
        .skip(state.scroll)
        .take(body.height.into())
        .enumerate()
    {
        let active = selected.binary_search(&row).is_ok();
        let marker = if state.line.is_some_and(|n| state.changes()[n] == row) {
            "▸ "
        } else if active {
            "● "
        } else {
            "  "
        };
        let value = String::from_utf8_lossy(crate::git::trim_lf(raw));
        let color = match raw[0] {
            b'+' => GREEN,
            b'-' => RED,
            b'@' => BLUE,
            _ => FG,
        };
        let mut style = Style::default().fg(color);
        if active {
            style = style.reversed();
        }
        let line = Rect::new(body.x, body.y + i as u16, body.width, 1);
        let [pointer, data] =
            Layout::horizontal([Constraint::Length(2), Constraint::Fill(1)]).areas(line);
        f.render_widget(text(marker, TEAL), pointer);
        let value = label(&value.replace('\t', "⇥   ").replace('\r', "␍"));
        f.render_widget(
            Paragraph::new(value)
                .style(style)
                .scroll((0, state.pan.min(u16::MAX as usize) as u16)),
            data,
        );
    }
    if let Some(i) = state.menu {
        let actions = state.actions();
        let inner = panel::dialog(f, area, 40, actions.len() as u16, "Selection actions");
        draw_rows(f, inner, actions.len(), i, true, |n| {
            Line::from(actions[n].0)
        });
    }
}
