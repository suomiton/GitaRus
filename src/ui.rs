use crate::app::{App, Focus, Form, Popup, View};
use crate::git::{File, Side, label};
use ratatui::prelude::*;
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};

const BG: Color = Color::Rgb(15, 17, 26);
const BORDER: Color = Color::Rgb(66, 75, 100);
const FG: Color = Color::Rgb(192, 202, 245);
const DIM: Color = Color::Rgb(148, 157, 181);
const BLUE: Color = Color::Rgb(130, 170, 255);
const TEAL: Color = Color::Rgb(79, 214, 190);
const GREEN: Color = Color::Rgb(158, 206, 106);
const RED: Color = Color::Rgb(247, 118, 142);
const GOLD: Color = Color::Rgb(224, 175, 104);
const SELECT: Color = Color::Rgb(42, 52, 78);

fn text(s: impl Into<String>, color: Color) -> Span<'static> {
    Span::styled(s.into(), Style::default().fg(color))
}
fn panel(title: &str, focus: bool) -> Block<'_> {
    Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if focus { BLUE } else { BORDER }))
        .title(Span::styled(
            format!(" {title} "),
            Style::default().fg(if focus { BLUE } else { FG }).bold(),
        ))
}
fn content(f: &mut Frame, area: Rect, title: &str, focused: bool) -> Rect {
    let block = panel(title, focused);
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}
fn note(f: &mut Frame, area: Rect, msg: &str, color: Color) {
    f.render_widget(
        Paragraph::new(msg).fg(color).wrap(Wrap { trim: false }),
        area,
    );
}

pub fn panes_side_by_side(width: u16) -> bool {
    width >= 78
}

pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    f.render_widget(Block::default().style(Style::default().bg(BG).fg(FG)), area);
    let [header, bar, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let name = app
        .repo
        .0
        .file_name()
        .unwrap_or(app.repo.0.as_os_str())
        .to_string_lossy();
    let branch = app.status.as_ref().map_or("…", |s| s.branch.as_str());
    f.render_widget(
        Paragraph::new(Line::from(vec![
            text(" GitaRus  ", TEAL).bold(),
            text(label(&name), FG),
            text("  ·  ", BORDER),
            text(branch, GOLD),
        ])),
        header,
    );
    let mut tabs = vec![text(" ", FG)];
    let current = usize::from(app.view != View::Changes);
    for (i, title) in ["Changes", "History"].into_iter().enumerate() {
        let span = text(format!(" {title} "), if i == current { TEAL } else { DIM });
        tabs.push(if i == current {
            span.bold().underlined()
        } else {
            span
        });
        tabs.push(text("  ", DIM));
    }
    f.render_widget(Paragraph::new(Line::from(tabs)), bar);

    if !panes_side_by_side(body.width) {
        if app.focus == Focus::Preview {
            preview(f, body, app);
        } else {
            listing(f, body, app);
        }
    } else {
        let left = if app.view == View::History { 57 } else { 35 };
        let [list, detail] =
            Layout::horizontal([Constraint::Percentage(left), Constraint::Fill(1)]).areas(body);
        listing(f, list, app);
        preview(f, detail, app);
    }
    let hints = match (app.focus, app.view) {
        (Focus::Preview, View::History) => "Enter files   ↑↓ scroll   Esc list",
        (Focus::Preview, _) => "Esc list   ↑↓ scroll   Shift+←→ pan",
        (Focus::List, View::History) if app.results.is_some() => {
            "Enter files   ↑↓ results   Esc graph"
        }
        (Focus::List, View::History) => "Enter files   ↑↓ commits",
        (Focus::List, View::Files) => "Enter patch   ↑↓ files   Esc history",
        (Focus::List, View::Changes) => "Enter patch   ↑↓ files",
    };
    let search_hint = if app.view == View::Changes {
        ""
    } else {
        "   s search"
    };
    let footer_text = match &app.popup {
        Some(Popup::Actions(..)) => " ↑↓ select   Enter apply   F1 / Esc close".to_owned(),
        Some(Popup::Search(_)) => " Tab next field   Enter search   Esc close".to_owned(),
        None => format!(" Tab views   F1 actions{search_hint}   {hints}"),
    };
    f.render_widget(Paragraph::new(footer_text).fg(DIM), footer);
    match &app.popup {
        Some(Popup::Actions(actions, i)) => {
            let outer = centered(area, 44, actions.len() as u16 + 2);
            f.render_widget(Clear, outer);
            let inner = content(f, outer, "Actions", true);
            draw_rows(f, inner, actions.len(), *i, true, |n| {
                Line::from(actions[n].title(app))
            });
        }
        Some(Popup::Search(form)) => search(f, area, form),
        None => {}
    }
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let (w, h) = (width.min(area.width), height.min(area.height));
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

// Construct only the visible rows, even after paging deep into a graph.
fn draw_rows(
    f: &mut Frame,
    area: Rect,
    count: usize,
    selected: usize,
    focused: bool,
    mut render: impl FnMut(usize) -> Line<'static>,
) {
    let height = area.height as usize;
    let first = selected
        .saturating_sub(height / 2)
        .min(count.saturating_sub(height));
    for (y, n) in (first..count).take(height).enumerate() {
        let on = n == selected;
        let mut line = render(n);
        line.spans.insert(
            0,
            text(
                if on { "▸ " } else { "  " },
                if focused { BLUE } else { DIM },
            ),
        );
        let row = Rect::new(area.x, area.y + y as u16, area.width, 1);
        let style = if on {
            Style::default().bg(SELECT)
        } else {
            Style::default()
        };
        f.render_widget(Paragraph::new(line).style(style), row);
    }
}

fn file_line(file: &File) -> Line<'static> {
    let color = match file.status {
        'A' | '?' => GREEN,
        'D' => RED,
        'U' => GOLD,
        _ => BLUE,
    };
    Line::from(vec![
        text(format!("{}  ", file.status), color),
        text(file.name(), FG),
    ])
}
fn listing(f: &mut Frame, area: Rect, app: &App) {
    let focused = app.focus == Focus::List;
    match app.view {
        View::Changes => {
            let inner = content(f, area, "Changes", focused);
            if let Some(e) = &app.status_error {
                return note(f, inner, e, RED);
            }
            let Some(status) = &app.status else {
                return note(f, inner, "Reading working tree…", DIM);
            };
            if status.files.is_empty() {
                return note(f, inner, "Working tree clean", TEAL);
            }
            let mut headings = Vec::with_capacity(3);
            let mut selected = app.index;
            let mut start = 0;
            for (side, color) in [
                (Side::Staged, TEAL),
                (Side::Unstaged, GOLD),
                (Side::Conflicted, RED),
            ] {
                let end = status.files.partition_point(|(s, _)| *s <= side);
                if end > start {
                    headings.push((
                        start + headings.len(),
                        format!("{side:?}  {}", end - start),
                        color,
                    ));
                    if app.index >= start {
                        selected += 1;
                    }
                }
                start = end;
            }
            draw_rows(
                f,
                inner,
                status.files.len() + headings.len(),
                selected,
                focused,
                |row| {
                    let prior = headings.partition_point(|(i, _, _)| *i < row);
                    if let Some((i, title, color)) = headings.get(prior)
                        && *i == row
                    {
                        return Line::from(text(title, *color).bold());
                    }
                    file_line(&status.files[row - prior].1)
                },
            );
        }
        View::History => {
            let hist = app.history();
            let title = if let Some(q) = &hist.search {
                format!(
                    "Search · {}",
                    if q.term.is_empty() {
                        "filtered history"
                    } else {
                        &q.term
                    }
                )
            } else if app.all {
                "History · all branches".into()
            } else {
                "History · HEAD".into()
            };
            let inner = content(f, area, &title, focused);
            if let Some(err) = &hist.error {
                return note(f, inner, err, RED);
            }
            if hist.rows.is_empty() {
                let message = if !hist.done {
                    "Reading history…"
                } else if hist.search.is_some() {
                    "No matching commits"
                } else {
                    "No commits yet"
                };
                return note(f, inner, message, DIM);
            }
            draw_rows(f, inner, hist.rows.len(), hist.index, focused, |n| {
                let row = &hist.rows[n];
                let lane = row.lane.replace('*', "●");
                let mut spans = vec![text(lane, TEAL)];
                if let Some(c) = &row.commit {
                    spans.push(text(format!("{} ", &c.id[..8]), GOLD));
                    if !c.refs.is_empty() {
                        spans.push(text(format!("({}) ", c.refs), BLUE));
                    }
                    spans.extend([
                        text(&c.subject, FG),
                        text(format!("  {} · {}", c.author, c.date), DIM),
                    ]);
                }
                Line::from(spans)
            });
        }
        View::Files => {
            let title = if let Some(d) = &app.detail {
                if d.parents.len() > 1 {
                    format!(
                        "Files · parent {}/{} · {}",
                        app.parent + 1,
                        d.parents.len(),
                        &d.parents[app.parent][..8]
                    )
                } else {
                    format!("Files · {}", &d.id[..8])
                }
            } else {
                "Files".into()
            };
            let inner = content(f, area, &title, focused);
            if let Some(err) = app.detail_error.as_ref().or(app.preview_error.as_ref())
                && app.files.is_none()
            {
                return note(f, inner, err, RED);
            }
            let Some(files) = &app.files else {
                return note(f, inner, "Reading changed files…", DIM);
            };
            if files.is_empty() {
                return note(f, inner, "No changed files in this comparison", DIM);
            }
            draw_rows(f, inner, files.len(), app.file_index, focused, |n| {
                file_line(&files[n])
            });
        }
    }
}

fn preview(f: &mut Frame, area: Rect, app: &App) {
    let focus = app.focus == Focus::Preview;
    if app.view == View::History {
        let inner = content(f, area, "Commit", focus);
        if let Some(e) = &app.detail_error {
            return note(f, inner, e, RED);
        }
        if let Some(d) = &app.detail {
            let lines = d
                .text
                .iter()
                .skip(app.scroll)
                .map(|s| Line::from(s.as_str()))
                .collect::<Vec<_>>();
            f.render_widget(
                Paragraph::new(lines)
                    .fg(FG)
                    .scroll((0, app.pan.min(u16::MAX as usize) as u16)),
                inner,
            );
        } else if app.history().selected().is_some() {
            note(f, inner, "Reading commit…", DIM);
        }
        return;
    }
    let title = match app.view {
        View::Changes => app
            .working()
            .map(|(side, file)| format!("{side:?} · {}", file.name())),
        _ => app.current_file().map(File::name),
    };
    let inner = content(f, area, title.as_deref().unwrap_or("Patch"), focus);
    if let Some(e) = &app.preview_error {
        return note(f, inner, e, RED);
    }
    if title.is_none() {
        return;
    }
    let Some(patch) = &app.patch else {
        return note(f, inner, "Reading patch…", DIM);
    };
    if patch.lines.is_empty() {
        return note(f, inner, "No textual changes", DIM);
    }
    let [body, foot] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(u16::from(patch.truncated)),
    ])
    .areas(inner);
    let lines = patch
        .lines
        .iter()
        .skip(app.scroll)
        .take(body.height.into())
        .map(|s| {
            let color = if s.starts_with("@@") {
                BLUE
            } else if s.starts_with("+++") || s.starts_with("---") {
                DIM
            } else if s.starts_with('+') {
                GREEN
            } else if s.starts_with('-') {
                RED
            } else {
                FG
            };
            Line::from(Span::styled(s.as_str(), Style::default().fg(color)))
        })
        .collect::<Vec<_>>();
    f.render_widget(
        Paragraph::new(lines).scroll((0, app.pan.min(u16::MAX as usize) as u16)),
        body,
    );
    if patch.truncated {
        note(f, foot, "F1 · Load more of this patch", GOLD);
    }
}
fn search(f: &mut Frame, area: Rect, form: &Form) {
    let outer = centered(area, 72, 12);
    f.render_widget(Clear, outer);
    let inner = content(f, outer, "Search history", true);
    let [fields, hint] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(inner);
    let names = ["Search in", "Text", "Author", "Since", "Until", "Path", ""];
    draw_rows(f, fields, names.len(), form.row, true, |i| {
        let value = match i {
            0 => {
                if form.changes {
                    "‹ Changed lines ›".into()
                } else {
                    "‹ Commit message ›".into()
                }
            }
            6 => "Run search".into(),
            _ if i == form.row => {
                let (a, b) = form.fields[i - 1].split_at(form.cursor);
                format!("{a}▏{b}")
            }
            _ => form.fields[i - 1].clone(),
        };
        Line::from(vec![
            text(format!("{:<11}", names[i]), DIM),
            text(value, if i == 6 { TEAL } else { FG }),
        ])
    });
    note(
        f,
        hint,
        " ↑↓ field   ←→ edit   Enter search   Esc back",
        DIM,
    );
}
