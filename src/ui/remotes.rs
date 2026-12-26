use super::*;
use crate::app::remotes::Remotes;
use crate::app::tags::Tags;

fn menu(
    f: &mut Frame,
    area: Rect,
    title: &str,
    index: usize,
    titles: impl ExactSizeIterator<Item = &'static str>,
) {
    let titles: Vec<_> = titles.collect();
    let inner = panel::dialog(f, area, 46, titles.len() as u16, title);
    draw_rows(f, inner, titles.len(), index, true, |i| {
        Line::from(titles[i])
    });
}

pub(super) fn hint(state: &Remotes) -> &'static str {
    if state.menu.is_some() {
        " ↑↓ select   Enter apply   F1 / Esc close"
    } else if state.entries.is_empty() {
        " a add   F1 actions   Esc close"
    } else {
        " Enter / F1 actions   Esc close   a add   e edit URLs   r rename   d remove"
    }
}

pub(super) fn draw(f: &mut Frame, area: Rect, state: &Remotes) {
    f.render_widget(Clear, area);
    let inner = pane(f, area, "Remotes", true);
    let selected = state.entries.get(state.index);
    if let Some(remote) = selected {
        let details = Paragraph::new(remote.addresses().join("\n"))
            .fg(FG)
            .wrap(Wrap { trim: false });
        // Keep the selected remote in view and give the rest to its URLs.
        let height = (details.line_count(inner.width) as u16).min(inner.height.saturating_sub(1));
        let [rows, _, urls] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(u16::from(inner.height > height + 3)),
            Constraint::Length(height),
        ])
        .areas(inner);
        let width = state
            .entries
            .iter()
            .map(|remote| Span::raw(&remote.name).width())
            .max()
            .unwrap_or(0)
            .min(24);
        draw_rows(f, rows, state.entries.len(), state.index, true, |i| {
            let remote = &state.entries[i];
            let name = label(&remote.name);
            let mut line = Line::from(vec![
                text(format!("{name:<width$}  "), TEAL),
                text(crate::remotes::shown(&remote.fetch), FG),
            ]);
            if let Some(push) = remote.separate_push() {
                line.push_span(text(
                    format!("  push → {}", crate::remotes::shown(push)),
                    GOLD,
                ));
            }
            line
        });
        f.render_widget(details, urls);
    } else {
        note(f, inner, "No remotes. Press a to add one.", DIM);
    }
    if let Some(index) = state.menu {
        let title = selected.map_or("Remotes", |remote| &remote.name);
        let commands = state.commands();
        menu(f, area, title, index, commands.iter().map(|c| c.title()));
    }
}

pub(super) fn tags_hint(state: &Tags) -> &'static str {
    if state.menu.is_some() {
        " ↑↓ select   Enter apply   F1 / Esc close"
    } else if state.detail.is_some() {
        " Esc tags   F1 actions   ↑↓ scroll   g target   p push   d delete local"
    } else if state.entries.is_empty() {
        " F1 actions   Esc close"
    } else {
        " Enter inspect   F1 actions   Esc close   g target   p push   d delete local"
    }
}

pub(super) fn tags(f: &mut Frame, area: Rect, state: &Tags) {
    f.render_widget(Clear, area);
    let selected = state.entries.get(state.index);
    if let (Some(detail), Some(tag)) = (&state.detail, selected) {
        let inner = pane(f, area, &format!("Tag · {}", tag.name()), true);
        let lines = Paragraph::new(detail.join("\n"))
            .fg(FG)
            .wrap(Wrap { trim: false });
        scrolled(f, inner, lines, &state.scroll);
    } else {
        let inner = pane(f, area, "Tags", true);
        if state.entries.is_empty() {
            note(
                f,
                inner,
                "No tags. Use F1 → Create tag here on a commit in History.",
                DIM,
            );
        }
        draw_rows(f, inner, state.entries.len(), state.index, true, |i| {
            let tag = &state.entries[i];
            let (kind, color) = if tag.annotated {
                ("annotated  ", GOLD)
            } else {
                ("lightweight", FG)
            };
            Line::from(vec![
                text(format!("{}  ", tag.name()), TEAL),
                text(format!("{kind}  "), color),
                text(format!("{:.8}  {}  ", tag.target, tag.date), FG),
                text(&tag.subject, FG),
            ])
        });
    }
    if let Some(index) = state.menu {
        let title = selected.map_or_else(|| "Tags".into(), |tag| tag.name());
        let commands = state.commands();
        menu(f, area, &title, index, commands.iter().map(|c| c.title()));
    }
}
