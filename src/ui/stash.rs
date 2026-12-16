use super::*;
use crate::app::stashes::{Page, Stashes};
use crate::stash::Operation;

pub fn hint(page: &Page) -> &'static str {
    match page {
        Page::List => " Enter files   F1 actions   Esc close   a apply   p pop   d drop",
        Page::Actions(_) => " ↑↓ select   Enter review   Esc back",
        Page::Files => " Enter patch   ↑↓ files   Esc stashes",
        Page::Patch => " ↑↓ scroll   ←→ pan   Esc files   m more",
    }
}

fn row(section: &str, file: &File) -> Line<'static> {
    let mut line = file_line(file);
    line.spans.insert(0, text(format!("{section:<10}"), TEAL));
    line
}

pub fn review(f: &mut Frame, body: Rect, op: &Operation, i: usize) {
    match op {
        Operation::Save {
            work,
            include,
            message,
        } => {
            let outer = centered(body, 84, 19);
            f.render_widget(Clear, outer);
            let inner = content(
                f,
                outer,
                &format!("Stash changes · {:.10}", work.index.oid),
                true,
            );
            let [field, toggle, warning, files] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(u16::from(work.replaces_files())),
                Constraint::Fill(1),
            ])
            .areas(inner);
            input_line(f, field, "Message (optional)  ", message);
            let check = if *include { 'x' } else { ' ' };
            if work.replaces_files() {
                note(f, warning, "Replaced = saved, then reset to HEAD", GOLD);
            }
            note(
                f,
                toggle,
                &format!("[{check}] Include untracked · Save and clear"),
                GOLD,
            );
            if work.len() == 0 {
                let info = if *include {
                    "No changes to stash"
                } else {
                    "No tracked edits. Tab includes untracked files."
                };
                return note(f, files, info, DIM);
            }
            draw_rows(f, files, work.len(), i, true, |n| {
                let (section, file) = work.row(n);
                row(section, file)
            });
        }
        Operation::Existing {
            entry,
            action,
            work,
        } => {
            let outer = centered(body, 78, 11);
            f.render_widget(Clear, outer);
            let title = format!("{} {} · {:.10}", action.verb(), entry.reference, entry.oid);
            let inner = content(f, outer, &title, true);
            let mut lines = vec![Line::from(text(action.effect(), GOLD))];
            if let Some(work) = work {
                let branch = work
                    .index
                    .branch
                    .as_deref()
                    .map_or_else(|| "Detached HEAD".into(), |b| label(&b.to_string_lossy()));
                lines.push(Line::from(text(
                    format!("On {branch} · {:.10}", work.index.oid),
                    TEAL,
                )));
            }
            lines.push(Line::from(entry.subject.as_str()));
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
    }
}

pub fn draw(f: &mut Frame, body: Rect, state: &Stashes) {
    f.render_widget(Clear, body);
    if matches!(state.page, Page::List | Page::Actions(_)) {
        let inner = content(f, body, "Stashes", true);
        if state.entries.is_empty() {
            note(f, inner, "No stashes", DIM);
        } else {
            draw_rows(f, inner, state.entries.len(), state.index, true, |i| {
                let entry = &state.entries[i];
                Line::from(vec![
                    text(format!("{}  ", entry.reference), TEAL),
                    text(&entry.subject, FG),
                ])
            });
        }
        if let Page::Actions(i) = state.page {
            let outer = centered(body, 48, 7);
            f.render_widget(Clear, outer);
            let title = state
                .entries
                .get(state.index)
                .map_or("Stashes", |e| e.reference.as_str());
            let menu = content(f, outer, title, true);
            let actions = state.menu();
            draw_rows(f, menu, actions.len(), i, true, |n| {
                Line::from(actions[n].title())
            });
        }
        return;
    }
    let entry = &state.entries[state.index];
    let title = format!(
        "{} · {:.10} · {}",
        entry.reference, entry.oid, entry.subject
    );
    let Some(files) = &state.files else {
        return note(f, body, "Reading stash files…", DIM);
    };
    if matches!(state.page, Page::Files) {
        let inner = content(f, body, &title, true);
        if files.is_empty() {
            return note(f, inner, "No changed files", DIM);
        }
        draw_rows(f, inner, files.len(), state.file, true, |i| {
            row(files[i].section, &files[i].file)
        });
    } else {
        let file = &files[state.file];
        let inner = content(
            f,
            body,
            &format!("{} · {}", file.section, file.file.name()),
            true,
        );
        if let Some(patch) = &state.patch {
            draw_patch(
                f,
                inner,
                patch,
                state.scroll,
                state.pan,
                "m · Load more of this patch",
            );
        } else {
            note(f, inner, "Reading patch…", DIM);
        }
    }
}
