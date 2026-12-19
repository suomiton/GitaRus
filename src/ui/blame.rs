use super::*;
use crate::app::blame::Blame;

pub(super) fn hint(state: &Blame) -> &'static str {
    if state.menu.is_some() {
        " ↑↓ select   Enter apply   F1 / Esc close"
    } else if state.origin().is_some() {
        " Enter commit   Esc back   F1 actions   ↑↓ line   PgUp/Dn page   ←→ pan"
    } else {
        " Esc back   F1 actions   ↑↓ line   PgUp/Dn page   ←→ pan"
    }
}

pub(super) fn draw(f: &mut Frame, area: Rect, state: &Blame) {
    f.render_widget(Clear, area);
    let kind = if state.deleted {
        "Blame before deletion"
    } else {
        "Blame"
    };
    let title = format!("{kind} · {}", state.source.title());
    let inner = pane(f, area, &title, true);
    if let Some(error) = &state.error {
        error_tail(f, inner, error);
    } else if state.lines.is_empty() {
        note(
            f,
            inner,
            if state.done {
                "Empty file"
            } else {
                "Reading blame…"
            },
            DIM,
        );
    } else {
        let compact = inner.width < 68;
        let [details, body] =
            Layout::vertical([Constraint::Length(u16::from(compact)), Constraint::Fill(1)])
                .areas(inner);
        let selected = &state.lines[state.index];
        if compact {
            let metadata = match &selected.id {
                Some(id) => format!("{id:.8}  {}  {}", selected.date, selected.author),
                None => "Uncommitted".into(),
            };
            f.render_widget(text(metadata, GOLD), details);
        }
        let digits = state.lines.len().to_string().len();
        let width = usize::from((inner.width / 4).min(24));
        for (i, n) in visible_rows(state.lines.len(), state.index, body.height).enumerate() {
            let line = &state.lines[n];
            let mut prefix = Line::from(vec![
                text(if state.index == n { "▸ " } else { "  " }, BLUE),
                text(format!("{:>digits$} ", line.number), DIM),
            ]);
            if !compact {
                if let Some(id) = &line.id {
                    prefix.push_span(text(format!("{id:.8} "), GOLD));
                    prefix.push_span(text(format!("{} ", line.date), TEAL));
                    let name = ellipsize(&line.author, width);
                    let pad = width.saturating_sub(Span::raw(name.as_ref()).width());
                    prefix.push_span(text(format!("{name}{}", " ".repeat(1 + pad)), FG));
                } else {
                    prefix.push_span(text(format!("{:w$}", "Uncommitted", w = 21 + width), GOLD));
                }
            }
            let row = Rect::new(body.x, body.y + i as u16, body.width, 1);
            let [meta, data] = Layout::horizontal([
                Constraint::Length(prefix.width() as u16),
                Constraint::Fill(1),
            ])
            .areas(row);
            let style = if n == state.index {
                Style::new().reversed()
            } else {
                Style::new()
            };
            f.render_widget(Paragraph::new(prefix).style(style), meta);
            f.render_widget(
                Paragraph::new(line.text.as_str())
                    .style(style)
                    .scroll((0, state.pan.min(u16::MAX as usize) as u16)),
                data,
            );
        }
    }
    if let Some(index) = state.menu {
        let items = state.actions();
        let inner = panel::dialog(f, area, 40, items.len() as u16, "Blame actions");
        draw_rows(f, inner, items.len(), index, true, |i| Line::from(items[i]));
    }
}
