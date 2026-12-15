use crate::app::{App, Field, Focus, Form, Popup, View};
use crate::branch_list::{BranchDialog, BranchRow};
use crate::branches::BranchOp;
use crate::changes::Draft;
use crate::console::Console;
use crate::git::{File, Side, label};
use ratatui::prelude::*;
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, Paragraph, Row, Table, TableState, Wrap,
};

const BORDER: Color = Color::DarkGray;
const FG: Color = Color::Reset;
const DIM: Color = Color::Reset;
const BLUE: Color = Color::Blue;
const TEAL: Color = Color::Cyan;
const GREEN: Color = Color::Green;
const RED: Color = Color::Red;
const GOLD: Color = Color::Yellow;

fn apply_color_preference(buffer: &mut Buffer) {
    static NO_COLOR: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()));
    if *NO_COLOR {
        for cell in &mut buffer.content {
            cell.fg = Color::Reset;
            cell.bg = Color::Reset;
        }
    }
}

fn text(s: impl Into<String>, color: Color) -> Span<'static> {
    Span::styled(s.into(), Style::default().fg(color))
}
fn panel(title: &str, focus: bool) -> Block<'_> {
    Block::new()
        .borders(Borders::ALL)
        .border_type(if focus {
            BorderType::Double
        } else {
            BorderType::Rounded
        })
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

fn error_tail(f: &mut Frame, area: Rect, error: &str) {
    let paragraph = Paragraph::new(error).fg(RED).wrap(Wrap { trim: false });
    let offset = paragraph
        .line_count(area.width)
        .saturating_sub(area.height as usize);
    f.render_widget(
        paragraph.scroll((offset.min(u16::MAX as usize) as u16, 0)),
        area,
    );
}

pub fn panes_side_by_side(width: u16) -> bool {
    width >= 78
}

pub fn regions(area: Rect, app: &App) -> [Rect; 5] {
    Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(if app.console.open {
            (area.height / 3).max(3).min(area.height.saturating_sub(5))
        } else {
            0
        }),
        Constraint::Length(
            if (app.view == View::Changes && app.popup.is_none())
                || (app.console.open
                    && (app.changes.pending_commit.is_some() || app.pending_branch.is_some()))
            {
                2 + u16::from(
                    app.notice.is_some() && app.view == View::Changes && app.popup.is_none(),
                )
            } else {
                1
            },
        ),
    ])
    .areas(area)
}

pub fn draw(f: &mut Frame, app: &App) -> usize {
    let area = f.area();
    let [header, bar, body, console, footer] = regions(area, app);
    let offset = if app.console.open {
        draw_console(
            f.buffer_mut(),
            console,
            &app.repo.console,
            app.console.anchor,
            app.console.offset,
        )
    } else {
        0
    };
    header_bar(f, header, bar, app);
    view_body(f, body, app);
    draw_footer(f, footer, app);
    draw_popup(f, body, app);
    apply_color_preference(f.buffer_mut());
    offset
}

fn header_bar(f: &mut Frame, header: Rect, bar: Rect, app: &App) {
    let name = app
        .repo
        .root
        .file_name()
        .unwrap_or(app.repo.root.as_os_str())
        .to_string_lossy();
    let status = app.changes.status.as_ref();
    let branch = status.map_or("…", |s| s.branch.as_str());
    let remote = status.map_or("…", |s| s.remote.as_deref().unwrap_or("none"));
    let identity_width = if header.width >= 70 {
        (header.width / 3).min(36)
    } else {
        0
    };
    let [identity, branch_area, remote_area] = Layout::horizontal([
        Constraint::Length(identity_width),
        Constraint::Fill(1),
        Constraint::Fill(1),
    ])
    .areas(header);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            text(" GitaRus  ", TEAL).bold(),
            text(label(&name), FG),
        ])),
        identity,
    );
    f.render_widget(
        Paragraph::new(Line::from(vec![text(" Branch ", DIM), text(branch, GOLD)])),
        branch_area,
    );
    f.render_widget(
        Paragraph::new(Line::from(vec![text(" Remote ", DIM), text(remote, TEAL)])),
        remote_area,
    );
    let mut tabs = vec![text(" ", FG)];
    let current = app.view.tab();
    for (i, title) in ["Changes", "History", "Branches"].into_iter().enumerate() {
        let span = text(format!(" {title} "), if i == current { TEAL } else { DIM });
        tabs.push(if i == current {
            span.bold().underlined()
        } else {
            span
        });
        tabs.push(text("  ", DIM));
    }
    f.render_widget(Paragraph::new(Line::from(tabs)), bar);
}

fn view_body(f: &mut Frame, body: Rect, app: &App) {
    if app.view == View::History {
        history_body(f, body, app);
    } else if app.view == View::Branches {
        branch_list(f, body, app);
    } else if !panes_side_by_side(body.width) {
        if app.focus == Focus::Preview {
            preview(f, body, app);
        } else {
            listing(f, body, app);
        }
    } else {
        let [list, detail] =
            Layout::horizontal([Constraint::Percentage(35), Constraint::Fill(1)]).areas(body);
        listing(f, list, app);
        preview(f, detail, app);
    }
}

fn history_body(f: &mut Frame, body: Rect, app: &App) {
    if !panes_side_by_side(body.width) {
        match app.focus {
            Focus::Branches => branch_list(f, body, app),
            Focus::List => history_list(f, body, app, true),
            Focus::Preview => preview(f, body, app),
        }
        return;
    }
    let remaining = if app.history.branches_visible {
        let [tree, rest] = Layout::horizontal([
            Constraint::Length((body.width / 4).min(36)),
            Constraint::Fill(1),
        ])
        .areas(body);
        branch_list(f, tree, app);
        rest
    } else {
        body
    };
    let graph = if app.history.details_visible {
        let [graph, details] =
            Layout::horizontal([Constraint::Percentage(57), Constraint::Fill(1)]).areas(remaining);
        preview(f, details, app);
        graph
    } else {
        remaining
    };
    history_list(f, graph, app, app.focus == Focus::List);
}

fn navigation_hints(app: &App) -> &'static str {
    match (app.focus, app.view) {
        (Focus::Preview, View::History) => "Enter files   ↑↓ scroll   Esc list",
        (Focus::Preview, _) => "Esc list   ↑↓ scroll   Shift+←→ pan",
        (Focus::List, View::History) if app.history.details_visible => "Enter details   ↑↓ commits",
        (Focus::List, View::History) if app.history.results.is_some() => {
            "Enter files   ↑↓ results   Esc graph"
        }
        (Focus::List, View::History) => "Enter files   ↑↓ commits",
        (Focus::List, View::Files) => "Enter patch   ↑↓ files   Esc history",
        (Focus::List, View::Branches) | (Focus::Branches, _)
            if matches!(
                app.branches.rows.get(app.branches.selected),
                Some(BranchRow::Folder { .. })
            ) =>
        {
            "→ expand   ← collapse/parent   ↑↓ select"
        }
        (Focus::Branches, _) => "Enter check out   g go to tip   ↑↓ select   ← parent",
        (Focus::List, View::Branches) => "Enter check out   ← parent   ↑↓ select   n create",
        (Focus::List, View::Changes) => "Enter patch   Shift/F4 section",
    }
}

fn draw_footer(f: &mut Frame, footer: Rect, app: &App) {
    let hints = navigation_hints(app);
    let search_hint = if app.view == View::Changes {
        ""
    } else {
        "   s search"
    };
    let edit_hint = if app.view == View::Changes {
        "   e edit file"
    } else {
        ""
    };
    let mut footer_text = match &app.popup {
        Some(Popup::Revert(..)) => " Enter confirm   Esc cancel   ↑↓ review files".into(),
        Some(Popup::StageWarning(..)) => " Enter stage anyway   Esc cancel".into(),
        Some(Popup::DiscardDraft { .. }) => " Enter discard   Esc keep editing".into(),
        Some(Popup::Commit(_)) => " Enter commit   F3 newline   Esc cancel".to_owned(),
        Some(Popup::ChangeError(_)) => " Enter / Esc close".to_owned(),
        Some(Popup::Outgoing(_)) => " ↑↓ scroll   PgUp/PgDn page   Esc close".to_owned(),
        Some(Popup::Actions(..)) => " ↑↓ select   Enter apply   F1 / Esc close".to_owned(),
        Some(Popup::Search(_)) => " Tab next field   Enter search   Esc close".to_owned(),
        Some(Popup::BranchFilter { .. }) => " Type to filter   Enter apply   Esc cancel".to_owned(),
        Some(Popup::BranchAction(dialog))
            if matches!(dialog.operation, BranchOp::Integrate(_)) && dialog.preview.is_none() =>
        {
            " Esc cancel".into()
        }
        Some(Popup::BranchAction(_)) => " Enter confirm   Esc cancel".to_owned(),
        None if matches!(app.focused_view(), View::Branches | View::Changes)
            && let Some(rebase) = app
                .changes
                .status
                .as_ref()
                .and_then(|s| s.pending_rebase.as_ref()) =>
        {
            format!(
                " {}   F1 rebase actions   Tab views{edit_hint}",
                rebase.progress()
            )
        }
        None if matches!(app.focused_view(), View::Branches | View::Changes)
            && app
                .changes
                .status
                .as_ref()
                .is_some_and(|s| s.pending_merge.is_some()) =>
        {
            format!(" Merge in progress   F1 merge actions   Tab views{edit_hint}")
        }
        None if matches!(app.focused_view(), View::Changes | View::Branches)
            && let Some(name) = app.changes.status.as_ref().and_then(|s| s.operation_name()) =>
        {
            format!(" {name} in progress   F1 recovery actions   Tab views{edit_hint}")
        }
        None if app.view == View::Changes => {
            format!(
                " Space stage/unstage   x mark   xx mark all   r revert   e edit   c commit   p push   s pull --rebase\n Tab views   F1 actions   v console   {hints}"
            )
        }
        None if app.view == View::History
            && app.notice.is_none()
            && !panes_side_by_side(footer.width) =>
        {
            let action = if app.focus == Focus::Branches {
                "g tip"
            } else {
                "F1 actions"
            };
            format!(" 1 branches   2 graph   3 details   {action}")
        }
        None if app.view == View::History && app.notice.is_none() => format!(
            " {hints}   b branches   d details   1/2/3 focus   F1 actions   s search   Tab views"
        ),
        None => app.notice.as_ref().map_or_else(
            || format!(" Tab views   F1 actions   v console{search_hint}   {hints}"),
            |message| format!(" {message}"),
        ),
    };
    if app.view == View::Changes && app.popup.is_none() {
        if app
            .changes
            .status
            .as_ref()
            .and_then(|s| s.operation_name())
            .is_some()
        {
            footer_text.push_str(&format!("\n Space stage/unstage   x mark   {hints}"));
        }
        if let Some(message) = &app.notice {
            footer_text.push_str(&format!("\n {message}"));
        }
    }
    f.render_widget(Paragraph::new(footer_text).fg(DIM), footer);
}

fn draw_popup(f: &mut Frame, body: Rect, app: &App) {
    match &app.popup {
        Some(Popup::Revert(review, index)) => revert_dialog(f, body, review, *index),
        Some(Popup::Actions(actions, i)) => {
            let outer = centered(body, 56, actions.len() as u16 + 2);
            f.render_widget(Clear, outer);
            let title = if app.focused_view() == View::Branches {
                app.branches.branch().map_or_else(
                    || "Branch actions".into(),
                    |b| format!("Actions · {}", b.display()),
                )
            } else {
                "Actions".into()
            };
            let inner = content(f, outer, &title, true);
            draw_rows(f, inner, actions.len(), *i, true, |n| {
                Line::from(actions[n].title(app))
            });
        }
        Some(Popup::StageWarning(_, warning)) => {
            let outer = centered(body, 80, 10);
            f.render_widget(Clear, outer);
            let inner = content(f, outer, "Review conflicted files", true);
            note(f, inner, warning, GOLD);
        }
        Some(Popup::DiscardDraft { quit, .. }) => {
            let outer = centered(body, 52, 5);
            f.render_widget(Clear, outer);
            let inner = content(f, outer, "Discard commit draft?", true);
            note(
                f,
                inner,
                if *quit {
                    "Enter discards your message and quits."
                } else {
                    "Enter discards your message."
                },
                FG,
            );
        }
        Some(Popup::Commit(draft)) => commit_dialog(f, body, app, draft),
        Some(Popup::ChangeError(error)) => {
            let outer = centered(body, 80, 14);
            f.render_widget(Clear, outer);
            let inner = content(f, outer, "Could not complete the operation", true);
            error_tail(f, inner, error);
        }
        Some(Popup::Outgoing(index)) => {
            let outer = centered(body, 88, body.height.saturating_sub(2));
            f.render_widget(Clear, outer);
            outgoing(f, outer, app, Some(*index));
        }
        Some(Popup::Search(form)) => search(f, body, form),
        Some(Popup::BranchAction(dialog)) => branch_dialog(f, body, dialog),
        Some(Popup::BranchFilter { .. }) => {}
        None => {}
    }
}

fn revert_dialog(f: &mut Frame, body: Rect, review: &crate::revert::Revert, index: usize) {
    let title = format!("Revert {} changes", review.side.to_string().to_lowercase());
    let message = if review.deletions == review.files.len() {
        "Permanently delete the listed untracked files from disk?"
    } else if review.deletions > 0 {
        "Restore tracked files from the index and permanently delete the files marked Delete?"
    } else if review.side == Side::Staged {
        "Discard the selected staged changes? Separate unstaged edits and newly added files stay on disk."
    } else {
        "Discard the selected unstaged edits and restore their staged versions?"
    };
    let paragraph = Paragraph::new(message).fg(GOLD).wrap(Wrap { trim: false });
    let width = body.width.min(78);
    let lines = paragraph
        .line_count(width.saturating_sub(2))
        .min(body.height as usize) as u16;
    let height = lines
        .saturating_add(3)
        .saturating_add(review.files.len().min(12) as u16);
    let outer = centered(body, width, height);
    f.render_widget(Clear, outer);
    let inner = content(
        f,
        outer,
        &format!("{title} · {}", crate::counted(review.files.len(), "file")),
        true,
    );
    let [msg, files] =
        Layout::vertical([Constraint::Length(lines + 1), Constraint::Fill(1)]).areas(inner);
    f.render_widget(paragraph, msg);
    draw_rows(f, files, review.files.len(), index, true, |i| {
        let file = &review.files[i];
        if file.status == "?" {
            Line::from(vec![text("Delete  ", RED), text(file.name(), FG)])
        } else {
            file_line(file)
        }
    });
}

fn draw_console(
    buffer: &mut Buffer,
    area: Rect,
    console: &Console,
    anchor: Option<u64>,
    offset: usize,
) -> usize {
    use crate::console::Kind;
    let block = panel("Console output", false);
    let block = if area.width >= 56 {
        block.title_top(
            Line::from(" Shift+PgUp/PgDn scroll · End live ")
                .right_aligned()
                .fg(DIM),
        )
    } else {
        block
    };
    let body = block.inner(area);
    block.render(area, buffer);
    let height = body.height as usize;
    if height == 0 || body.width == 0 {
        return 0;
    }
    let rows = console.tail(anchor, height.saturating_add(offset));
    let mut lines = Vec::new();
    let mut total = 0;
    for row in rows.iter().rev() {
        let color = match row.kind {
            Kind::Command => BLUE,
            Kind::Stdout => FG,
            Kind::Stderr => GOLD,
            Kind::Status => DIM,
        };
        let line = Line::from(vec![
            text(format!("[{}] ", row.command), DIM),
            text(
                if row.kind == Kind::Stderr {
                    "stderr  "
                } else {
                    ""
                },
                color,
            ),
            text(row.text(), color),
        ]);
        let paragraph = Paragraph::new(line).wrap(Wrap { trim: false });
        let count = paragraph.line_count(body.width).max(1);
        total += count;
        lines.push((paragraph, count));
        if total >= height.saturating_add(offset) {
            break;
        }
    }
    let mut skip = offset.min(total.saturating_sub(height));
    let offset = skip;
    let mut bottom = body.bottom();
    for (p, count) in lines {
        if count <= skip {
            skip -= count;
            continue;
        }
        let visible = count - skip;
        skip = 0;
        let h = visible.min((bottom - body.y) as usize) as u16;
        bottom -= h;
        p.scroll(((visible - h as usize) as u16, 0))
            .render(Rect::new(body.x, bottom, body.width, h), buffer);
        if bottom == body.y {
            break;
        }
    }
    offset
}

// While Git owns stdin, paint transcript updates inside the same block as the
// normal TUI. Preserve the native cursor so a hook can read and echo a response.
pub struct LiveConsole(Buffer);
impl LiveConsole {
    pub fn new(area: Rect) -> Self {
        Self(Buffer::empty(area))
    }

    pub fn redraw(&mut self, console: &Console) -> std::io::Result<()> {
        use crossterm::cursor::{RestorePosition, SavePosition};
        use std::io::Write;
        let area = self.0.area;
        let mut next = Buffer::empty(area);
        draw_console(&mut next, area, console, None, 0);
        apply_color_preference(&mut next);
        let mut bytes = Vec::new();
        crossterm::queue!(bytes, SavePosition)?;
        CrosstermBackend::new(&mut bytes).draw(self.0.diff_iter(&next))?;
        crossterm::queue!(bytes, RestorePosition)?;
        let mut tty = std::io::stdout().lock();
        tty.write_all(&bytes)?;
        tty.flush()?;
        self.0 = next;
        Ok(())
    }
}

fn branch_list(f: &mut Frame, area: Rect, app: &App) {
    let list = &app.branches;
    let title = if app.view == View::History {
        "Branches · 1"
    } else {
        "Branches"
    };
    let inner = content(f, area, title, app.focused_view() == View::Branches);
    if let Some(e) = &list.error {
        return note(f, inner, e, RED);
    }
    let editing = matches!(app.popup, Some(Popup::BranchFilter { .. }));
    let [filter, rows, status] = Layout::vertical([
        Constraint::Length(u16::from(editing || !list.filter.value.is_empty())),
        Constraint::Fill(1),
        Constraint::Length(u16::from(list.notice.is_some())),
    ])
    .areas(inner);
    if let Some(Popup::BranchFilter { .. }) = &app.popup {
        let (left, right) = list.filter.parts();
        note(f, filter, &format!("Search  {left}▏{right}"), BLUE);
    } else if !list.filter.value.is_empty() {
        note(f, filter, &format!("Filter  {}", list.filter.value), BLUE);
    }
    if let Some(msg) = &list.notice {
        note(f, status, msg, TEAL);
    }
    let Some(data) = &list.data else {
        return note(f, rows, "Reading branches…", DIM);
    };
    if list.rows.is_empty() {
        return note(f, rows, "No matching branches", DIM);
    }
    draw_rows(
        f,
        rows,
        list.rows.len(),
        list.selected,
        app.focused_view() == View::Branches,
        |i| match &list.rows[i] {
            BranchRow::Folder {
                key: (remote, path),
                depth,
                expanded,
                count,
            } => {
                let name = if path.is_empty() {
                    remote.clone().unwrap_or_else(|| "Local branches".into())
                } else {
                    format!(
                        "{}/",
                        label(path.to_string_lossy().rsplit('/').next().unwrap())
                    )
                };
                let marker = if *expanded { "▾" } else { "▸" };
                Line::from(
                    text(
                        format!("{}{marker} {name}  {count}", "  ".repeat(*depth)),
                        TEAL,
                    )
                    .bold(),
                )
            }
            BranchRow::Branch { index, depth } => {
                let b = &data.items[*index];
                let mut line = vec![
                    text("  ".repeat(*depth), DIM),
                    text(if b.current { "* " } else { "  " }, GREEN),
                    text(
                        label(b.name.to_string_lossy().rsplit('/').next().unwrap()),
                        if b.current { GREEN } else { FG },
                    ),
                ];
                if b.current
                    && let Some(s) = &app.changes.status
                    && let Some(track) = &s.tracking
                {
                    line.push(text(
                        format!("  → {track}  {}", s.divergence.as_deref().unwrap_or("")),
                        BLUE,
                    ));
                } else if !b.upstream.is_empty() {
                    let upstream = b.upstream.to_string_lossy();
                    line.push(text(
                        format!(
                            "  → {}",
                            upstream.strip_prefix("refs/remotes/").unwrap_or(&upstream)
                        ),
                        BLUE,
                    ));
                }
                line.push(text(format!("  {}  {}", &b.oid[..8], b.subject), DIM));
                Line::from(line)
            }
        },
    );
}

fn branch_dialog(f: &mut Frame, area: Rect, dialog: &BranchDialog) {
    if let BranchOp::Integrate(op) = &dialog.operation {
        let outer = centered(area, 82, 15);
        f.render_widget(Clear, outer);
        let inner = content(f, outer, &dialog.operation.title(), true);
        let mut lines = vec![
            Line::from(text(op.description(), BLUE).bold()),
            Line::default(),
        ];
        if let Some(error) = &dialog.error {
            lines.push(Line::from(text(error, RED)));
        } else if let Some(preview) = &dialog.preview {
            lines.extend(preview.iter().cloned().map(Line::from));
        } else {
            lines.push(Line::from(text("Reading commits…", DIM)));
        }
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        return;
    }
    let width = area.width.min(76);
    let description = Paragraph::new(dialog.operation.description())
        .fg(FG)
        .wrap(Wrap { trim: false });
    let desc_rows = description
        .line_count(width.saturating_sub(2))
        .min(area.height as usize) as u16;
    let field_rows = if dialog.input.is_some() { 2 } else { 0 };
    let error_rows = if dialog.error.is_some() { 6 } else { 0 };
    let height = desc_rows.saturating_add(2 + field_rows + error_rows);
    let outer = centered(area, width, height.max(7));
    f.render_widget(Clear, outer);
    let inner = content(f, outer, &dialog.operation.title(), true);
    let [desc, field, error] = Layout::vertical([
        Constraint::Length(desc_rows),
        Constraint::Length(field_rows),
        Constraint::Fill(1),
    ])
    .areas(inner);
    f.render_widget(description, desc);
    if let Some(value) = &dialog.input {
        let (left, right) = value.parts();
        note(f, field, &format!("Branch name  {left}▏{right}"), BLUE);
    }
    if let Some(msg) = &dialog.error {
        error_tail(f, error, msg);
    }
}
fn commit_dialog(f: &mut Frame, area: Rect, app: &App, draft: &Draft) {
    let outer = centered(area, 76, if draft.error.is_some() { 17 } else { 12 });
    f.render_widget(Clear, outer);
    let inner = content(f, outer, "Commit staged changes", true);
    let [summary, message, error] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Fill(1),
        Constraint::Length(if draft.error.is_some() { 5 } else { 0 }),
    ])
    .areas(inner);
    if let Some(status) = &app.changes.status {
        let range = status.section(Side::Staged);
        let staged = range.len();
        let mut names = status.files[range]
            .iter()
            .take(staged.min(4))
            .map(|(_, f)| f.name())
            .collect::<Vec<_>>()
            .join(", ");
        if staged > 4 {
            names.push_str(", …");
        }
        note(f, summary, &format!("Staged ({staged})  {names}"), TEAL);
    }
    let field = content(f, message, "Commit message", true);
    let (left, right) = draft.message.parts();
    let row = left.bytes().filter(|b| *b == b'\n').count();
    let col = Line::from(left.rsplit('\n').next().unwrap_or("")).width();
    let scroll = |pos: usize, size: u16| {
        pos.saturating_sub(size.saturating_sub(1) as usize)
            .min(u16::MAX as usize) as u16
    };
    f.render_widget(
        Paragraph::new(format!("{left}▏{right}"))
            .fg(FG)
            .scroll((scroll(row, field.height), scroll(col, field.width))),
        field,
    );
    if let Some(msg) = &draft.error {
        error_tail(f, error, msg);
    }
}

fn outgoing(f: &mut Frame, area: Rect, app: &App, selected: Option<usize>) {
    let data = app.changes.outgoing.as_ref();
    let target = data.and_then(|o| o.target.as_ref()).map(|t| t.display());
    let title = target.map_or_else(|| "Unpushed".into(), |t| format!("Unpushed → {t}"));
    let inner = content(f, area, &title, selected.is_some());
    if let Some(error) = &app.changes.outgoing_error {
        return note(f, inner, error, RED);
    }
    let Some(data) = data else {
        return note(f, inner, "Reading commits…", DIM);
    };
    let [info, rows] = Layout::vertical([
        Constraint::Length(u16::from(data.note.is_some())),
        Constraint::Fill(1),
    ])
    .areas(inner);
    if let Some(msg) = &data.note {
        note(f, info, msg, DIM);
    }
    if data.commits.is_empty() {
        if data.note.is_none() {
            note(f, rows, "No unpushed commits", TEAL);
        }
    } else if let Some(i) = selected {
        draw_rows(f, rows, data.commits.len(), i, true, |n| {
            Line::from(data.commits[n].clone())
        });
    } else {
        let more = data.commits.len() > rows.height as usize || data.more;
        let visible = rows
            .height
            .saturating_sub(u16::from(more && rows.height > 1)) as usize;
        let mut lines: Vec<_> = data
            .commits
            .iter()
            .take(visible)
            .map(|c| Line::from(text(c, FG)))
            .collect();
        if more && rows.height > 1 {
            lines.push(Line::from(text("…  F1 to view all", DIM)));
        }
        f.render_widget(Paragraph::new(lines), rows);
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

fn visible_rows(count: usize, selected: usize, height: u16) -> std::ops::Range<usize> {
    let height = usize::from(height).min(count);
    let first = selected.saturating_sub(height / 2).min(count - height);
    first..first + height
}

fn draw_rows(
    f: &mut Frame,
    area: Rect,
    count: usize,
    selected: usize,
    focused: bool,
    mut render: impl FnMut(usize) -> Line<'static>,
) {
    for (y, n) in visible_rows(count, selected, area.height).enumerate() {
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
            Style::default().reversed()
        } else {
            Style::default()
        };
        f.render_widget(Paragraph::new(line).style(style), row);
    }
}

fn file_line(file: &File) -> Line<'static> {
    let color = match file.status.as_str() {
        "A" | "?" => GREEN,
        "D" => RED,
        code if code.len() == 2 => GOLD,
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
        View::Branches => branch_list(f, area, app),
        View::Changes => changes_list(f, area, app, focused),
        View::History => history_list(f, area, app, focused),
        View::Files => files_list(f, area, app, focused),
    }
}

fn changes_list(f: &mut Frame, area: Rect, app: &App, focused: bool) {
    let count = app.changes.outgoing.as_ref().map_or(1, |o| {
        (o.commits.len() + usize::from(o.note.is_some())).clamp(1, 4)
    });
    let [commits, files] = Layout::vertical([
        Constraint::Length((count as u16 + 2).min(area.height / 2)),
        Constraint::Fill(1),
    ])
    .areas(area);
    outgoing(f, commits, app, None);
    let title = if app.changes.marked.is_empty() {
        "Changes".into()
    } else {
        format!("Changes · {} marked", app.changes.marked.len())
    };
    let inner = content(f, files, &title, focused);
    if let Some(e) = &app.changes.status_error {
        return note(f, inner, e, RED);
    }
    let Some(status) = &app.changes.status else {
        return note(f, inner, "Reading working tree…", DIM);
    };
    if status.files.is_empty() {
        return note(f, inner, "Working tree clean", TEAL);
    }
    let mut headings = Vec::with_capacity(3);
    let mut selected = app.changes.index;
    for (side, color) in [
        (Side::Staged, TEAL),
        (Side::Unstaged, GOLD),
        (Side::Conflicted, RED),
    ] {
        let range = status.section(side);
        if !range.is_empty() {
            headings.push((
                range.start + headings.len(),
                format!("{side}  {}", range.len()),
                color,
            ));
            if app.changes.index >= range.start {
                selected += 1;
            }
        }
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
            let (side, file) = &status.files[row - prior];
            let marked = app
                .changes
                .selected()
                .is_some_and(|(active, _)| active == side)
                && app.changes.marked.contains(&file.path);
            let mut line = file_line(file);
            line.spans.insert(
                0,
                text(
                    if marked { "[x] " } else { "[ ] " },
                    if marked { TEAL } else { DIM },
                ),
            );
            line
        },
    );
}
fn history_list(f: &mut Frame, area: Rect, app: &App, focused: bool) {
    let hist = app.history.active();
    let title = if let Some(q) = &hist.search {
        format!(
            "Search · {}",
            if q.term.is_empty() {
                "filtered history"
            } else {
                &q.term
            }
        )
    } else if app.history.all {
        "History · all branches".into()
    } else {
        "History · HEAD".into()
    };
    let inner = content(f, area, &format!("{title} · 2"), focused);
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
    let widths = [
        Constraint::Fill(1),
        Constraint::Length((inner.width / 5).clamp(6, 24)),
        Constraint::Length(10), // Git's YYYY-MM-DD author date.
        Constraint::Length(8),
    ];
    let columns = match inner.width {
        0..28 => 1,
        28..64 => 3,
        _ => 4,
    };
    let show_header = inner.height > 1;
    let range = visible_rows(
        hist.rows.len(),
        hist.index,
        inner.height - u16::from(show_header),
    );
    let mut state = TableState::default().with_selected(hist.index.saturating_sub(range.start));
    let rows = hist.rows[range].iter().map(|row| {
        let lane = Span::styled(row.lane.replace('*', "●"), TEAL);
        let Some(commit) = &row.commit else {
            return Row::new([Line::from(lane)]);
        };
        let mut summary = Line::from(vec![lane, Span::raw(commit.subject.as_str())]);
        if !commit.refs.is_empty() {
            summary.push_span(text(format!(" ({})", commit.refs), BLUE));
        }
        Row::new([
            summary,
            Line::from(commit.author.as_str()),
            Line::from(commit.date.as_str()),
            Line::from(Span::styled(&commit.id[..8], GOLD)),
        ])
    });
    let mut table = Table::new(rows, widths[..columns].iter().copied())
        .highlight_symbol(text("▸ ", if focused { BLUE } else { DIM }))
        .row_highlight_style(Style::new().reversed());
    if show_header {
        table = table.header(Row::new(["Commit", "Author", "Date", "Hash"]).bold());
    }
    f.render_stateful_widget(table, inner, &mut state);
}
fn files_list(f: &mut Frame, area: Rect, app: &App, focused: bool) {
    let title = if let Some(d) = &app.history.detail {
        if d.parents.len() > 1 {
            format!(
                "Files · parent {}/{} · {}",
                app.files.parent + 1,
                d.parents.len(),
                &d.parents[app.files.parent][..8]
            )
        } else {
            format!("Files · {}", &d.id[..8])
        }
    } else {
        "Files".into()
    };
    let inner = content(f, area, &title, focused);
    if let Some(err) = app
        .history
        .detail_error
        .as_ref()
        .or(app.preview.error.as_ref())
        && app.files.entries.is_none()
    {
        return note(f, inner, err, RED);
    }
    let Some(files) = &app.files.entries else {
        return note(f, inner, "Reading changed files…", DIM);
    };
    if files.is_empty() {
        return note(f, inner, "No changed files in this comparison", DIM);
    }
    draw_rows(f, inner, files.len(), app.files.index, focused, |n| {
        file_line(&files[n])
    });
}

fn preview(f: &mut Frame, area: Rect, app: &App) {
    let focus = app.focus == Focus::Preview;
    if app.view == View::History {
        let inner = content(f, area, "Commit details · 3", focus);
        if let Some(e) = &app.history.detail_error {
            return note(f, inner, e, RED);
        }
        if let Some(d) = &app.history.detail {
            let lines = d
                .text
                .iter()
                .skip(app.preview.scroll)
                .map(|s| Line::from(s.as_str()))
                .collect::<Vec<_>>();
            f.render_widget(
                Paragraph::new(lines)
                    .fg(FG)
                    .scroll((0, app.preview.pan.min(u16::MAX as usize) as u16)),
                inner,
            );
        } else if app.history.active().selected().is_some() {
            note(f, inner, "Reading commit…", DIM);
        }
        return;
    }
    let title = match app.view {
        View::Changes => app
            .changes
            .selected()
            .map(|(side, file)| format!("{side} · {}", file.name())),
        _ => app.current_file().map(File::name),
    };
    let inner = content(f, area, title.as_deref().unwrap_or("Patch"), focus);
    if let Some(e) = &app.preview.error {
        return note(f, inner, e, RED);
    }
    if title.is_none() {
        return;
    }
    let Some(patch) = &app.preview.patch else {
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
        .skip(app.preview.scroll)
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
        Paragraph::new(lines).scroll((0, app.preview.pan.min(u16::MAX as usize) as u16)),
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
    draw_rows(
        f,
        fields,
        Field::ALL.len(),
        form.field as usize,
        true,
        |i| {
            let field = Field::ALL[i];
            let value = match field {
                Field::Mode if form.changes => "‹ Changed lines ›".into(),
                Field::Mode => "‹ Commit message ›".into(),
                Field::Submit => "Run search".into(),
                _ => form.input(field).map_or_else(String::new, |input| {
                    if field == form.field {
                        let (left, right) = input.parts();
                        format!("{left}▏{right}")
                    } else {
                        input.value.clone()
                    }
                }),
            };
            Line::from(vec![
                text(format!("{:<11}", field.label()), DIM),
                text(value, FG),
            ])
        },
    );
    if let Some(error) = &form.error {
        note(f, hint, error, RED);
    } else {
        note(
            f,
            hint,
            " ↑↓ field   ←→ edit   Enter search   Esc back",
            DIM,
        );
    }
}
