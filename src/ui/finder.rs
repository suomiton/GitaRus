use super::*;
use crate::app::finder::Finder;
use crate::app::palette::Palette;

pub(super) fn hint(finder: &Finder) -> &'static str {
    if finder.menu.is_some() {
        " ↑↓ select   Enter open   F1 / Esc back"
    } else {
        " Type to filter   ↑↓ select   Enter / F1 actions   Esc close"
    }
}

// One search row above the results. A single remaining row shows a result.
fn split(inner: Rect) -> [Rect; 2] {
    Layout::vertical([
        Constraint::Length(u16::from(inner.height > 1)),
        Constraint::Fill(1),
    ])
    .areas(inner)
}

pub(super) fn draw(f: &mut Frame, area: Rect, app: &App, finder: &Finder) {
    let title = format!(
        "Find tracked file · {}/{}",
        finder.matches.len(),
        finder.total()
    );
    let inner = panel::dialog(f, area, 100, 17, &title);
    let [search, rows] = split(inner);
    input_line(f, search, "Search  ", &finder.filter);
    if finder.matches.is_empty() {
        let message = if finder.total() == 0 {
            "No tracked files"
        } else {
            "No matching files"
        };
        note(f, rows, message, DIM);
    }
    let room = usize::from(rows.width).saturating_sub(2);
    draw_rows(f, rows, finder.matches.len(), finder.index, true, |i| {
        let name = finder.file(i).map_or("", |file| file.name.as_str());
        Line::from(text(startup::tail(name, room), FG))
    });
    if let Some((actions, index)) = &finder.menu
        && let Some(file) = finder.selected()
    {
        let columns = panel::columns(f.area(), 54);
        let title = startup::tail(&file.name, usize::from(columns).saturating_sub(2));
        let inner = panel::dialog(f, area, columns, actions.len().max(2) as u16, &title);
        if actions.is_empty() {
            let message = "Nothing to open. This entry has no history and no file on disk.";
            return note(f, inner, message, DIM);
        }
        draw_rows(f, inner, actions.len(), *index, true, |i| {
            Line::from(actions[i].title(app))
        });
    }
}

pub(super) fn palette(f: &mut Frame, area: Rect, app: &App, palette: &Palette, index: usize) {
    let title = if app.focused_view() == View::Branches {
        app.branches.branch().map_or_else(
            || "Branch actions".into(),
            |b| format!("Actions · {}", b.display()),
        )
    } else {
        "Actions".into()
    };
    // Size the menu for every action, so it stays in place while filtering.
    let height = palette.len().saturating_add(1).min(u16::MAX as usize);
    let inner = panel::dialog(f, area, 54, height as u16, &title);
    let [search, rows] = split(inner);
    input_line(f, search, "Search  ", &palette.filter);
    let matches = palette.matches(app);
    if matches.is_empty() {
        return note(f, rows, "No matching actions", DIM);
    }
    draw_rows(f, rows, matches.len(), index, true, |i| {
        Line::from(palette[matches[i]].title(app))
    });
}
