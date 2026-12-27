//! Draw the reflog and the review of a restored file.
use super::*;
use crate::app::reflog::Reflog;
use crate::restore::Restore;

pub(super) fn reflog_hint(state: &Reflog) -> &'static str {
    if state.menu.is_some() {
        " ↑↓ select   Enter apply   F1 / Esc close"
    } else if state.detail.is_some() {
        " Esc reflog   n create branch   F1 actions   ↑↓ scroll"
    } else if state.entries.is_empty() {
        " F1 actions   Esc close"
    } else {
        " Enter inspect   n create branch   F1 actions   Esc close   ↑↓ select"
    }
}

pub(super) fn reflog(f: &mut Frame, area: Rect, state: &Reflog) {
    f.render_widget(Clear, area);
    let selected = state.entries.get(state.index);
    if let (Some(detail), Some(entry)) = (&state.detail, selected) {
        let title = format!("Reflog · {:.10} · {}", entry.oid, entry.date);
        let inner = pane(f, area, &title, true);
        let lines = Paragraph::new(detail.join("\n"))
            .fg(FG)
            .wrap(Wrap { trim: false });
        scrolled(f, inner, lines, &state.scroll);
    } else {
        let title = if state.more {
            format!("Reflog · newest {}", state.entries.len())
        } else {
            "Reflog".into()
        };
        let inner = pane(f, area, &title, true);
        if state.entries.is_empty() {
            note(f, inner, "Git has not recorded any moves of HEAD.", DIM);
        }
        // Git skips some records (including the old ref during a rename).
        // A visible row number is not a valid Git reflog selector.
        draw_rows(f, inner, state.entries.len(), state.index, true, |i| {
            let entry = &state.entries[i];
            let mut line = Line::from(vec![
                text(format!("{:.8}  ", entry.oid), GOLD),
                text(format!("{:.16}  ", entry.date), TEAL),
            ]);
            line.push_span(text(entry.action.as_str(), FG));
            // A commit already repeats its subject in the action.
            if !entry.action.contains(&entry.subject) {
                line.push_span(text(format!("  ·  {}", entry.subject), FG));
            }
            line
        });
    }
    if let Some(index) = state.menu {
        let title = selected.map_or_else(
            || "Reflog".into(),
            |entry| format!("Reflog · {:.10}", entry.oid),
        );
        let commands = state.commands();
        let inner = panel::dialog(f, area, 46, commands.len() as u16, &title);
        draw_rows(f, inner, commands.len(), index, true, |i| {
            Line::from(commands[i].title())
        });
    }
}

pub(super) fn restore_hint(review: &Restore) -> &'static str {
    if review.patch.truncated {
        " Enter restore   Esc cancel   ↑↓ scroll   ←→ pan   m load more"
    } else {
        " Enter restore   Esc cancel   ↑↓ scroll   ←→ pan"
    }
}

pub(super) fn restore(f: &mut Frame, area: Rect, review: &Restore) {
    f.render_widget(Clear, area);
    let name = review.name();
    // Keep the end of a long path in the title.
    let name = startup::tail(&name, usize::from(area.width).saturating_sub(26));
    let title = format!("Restore {:.10} · {name}", review.revision());
    let inner = pane(f, area, &title, true);
    let about = Paragraph::new(vec![
        Line::from(text(review.effect(), GOLD).bold()),
        Line::from("The index and all other files stay unchanged."),
        Line::from(text(review.subject.as_str(), TEAL)),
    ])
    .wrap(Wrap { trim: false });
    let rows = about.line_count(inner.width).min(inner.height as usize / 2) as u16;
    let [top, _, patch] = Layout::vertical([
        Constraint::Length(rows),
        Constraint::Length(u16::from(inner.height > rows + 6)),
        Constraint::Fill(1),
    ])
    .areas(inner);
    f.render_widget(about, top);
    draw_patch(
        f,
        patch,
        &review.patch,
        review.scroll,
        review.pan,
        "m · Load more of this patch",
    );
}
