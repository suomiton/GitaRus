use crate::app::{App, Field, Focus, Form, Mode, Popup, View};
use crate::branch_list::{BranchDialog, BranchRow};
use crate::branches::{Branch, BranchOp};
use crate::changes::Draft;
use crate::console::Console;
use crate::git::{Commit, File, Side, label};
use crate::pull::Strategy;
use crate::reset::{BranchReset, ResetMode};
use ratatui::prelude::*;
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, Paragraph, Row, Table, TableState, Wrap,
};
use std::borrow::Cow;

mod blame;
mod finder;
mod form;
mod panel;
mod recover;
mod remotes;
mod selection;
mod startup;
mod stash;
mod window;
use panel::pane;
pub use startup::draw_setup;
pub use window::Window;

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

fn ellipsize(value: &str, width: usize) -> Cow<'_, str> {
    let span = Span::raw(value);
    if span.width() <= width {
        return value.into();
    }
    if width == 0 {
        return "".into();
    }
    let mut result = String::new();
    let mut cells = 1; // Reserve the ellipsis.
    for grapheme in span.styled_graphemes(Style::new()) {
        cells += Span::raw(grapheme.symbol).width();
        if cells > width {
            break;
        }
        result.push_str(grapheme.symbol);
    }
    result.push('…');
    result.into()
}

fn note(f: &mut Frame, area: Rect, msg: &str, color: Color) {
    f.render_widget(
        Paragraph::new(msg).fg(color).wrap(Wrap { trim: false }),
        area,
    );
}

// Give an error up to half of a small form. Its fields scroll instead.
fn error_rows(error: Option<&str>, area: Rect) -> u16 {
    let lines = error.map_or(1, |error| {
        Paragraph::new(error)
            .wrap(Wrap { trim: false })
            .line_count(area.width)
    });
    lines.clamp(1, usize::from(area.height / 2).max(1)) as u16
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
    let console_height = if app.console.open {
        (area.height / 3).max(3).min(area.height.saturating_sub(5))
    } else {
        0
    };
    let height = area.height - console_height;
    let gap = u16::from(height >= 22);
    let logo_height = match (area.width, height) {
        (96.., 26..) => 3,
        (78.., 22..) => 2,
        _ => 1,
    };
    let [header, _, tabs, _, body, console, footer] = Layout::vertical([
        Constraint::Length(logo_height),
        Constraint::Length(gap),
        Constraint::Length(1),
        Constraint::Length(gap),
        Constraint::Fill(1),
        Constraint::Length(console_height),
        Constraint::Length(
            if (app.view == View::Changes && app.popup.is_none())
                || (app.console.open
                    && (app.changes.pending_commit.is_some()
                        || app.changes.pending_stash.is_some()
                        || app.pending_branch.is_some()))
            {
                2 + u16::from(
                    app.notice.is_some() && app.view == View::Changes && app.popup.is_none(),
                )
            } else {
                1
            },
        ),
    ])
    .areas(area);
    [header, tabs, body, console, footer]
}

pub fn draw(f: &mut Frame, app: &App) -> usize {
    let area = f.area();
    let [header, bar, body, console, footer] = regions(area, app);
    let offset = if app.console.open {
        draw_console(
            f.buffer_mut(),
            area,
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
    // On a short terminal let dialogs borrow space from the tabs and
    // console. Keep the checkout and the dialog's key hints in view.
    let popup_area = if body.height < 7 {
        area.inner(Margin {
            horizontal: 0,
            vertical: 1,
        })
    } else {
        body
    };
    draw_popup(f, popup_area, app);
    apply_color_preference(f.buffer_mut());
    offset
}

fn wordmark(height: u16) -> Text<'static> {
    let row = |gita, rus| Line::from(vec![Span::styled(gita, TEAL), Span::styled(rus, BLUE)]);
    match height {
        3 => Text::from(vec![
            row("▄▀▀▀▀ █ ▀▀█▀▀ ▄▀▀▀▄ ", "█▀▀▀▄ █   █ ▄▀▀▀▀"),
            row("█  ▀█ █   █   █▄▄▄█ ", "█▄▄▄▀ █   █ ▀▄▄▄ "),
            row("▀▄▄▄▀ █   █   █   █ ", "█  ▀▄ ▀▄▄▄▀ ▄▄▄▄▀"),
        ]),
        2 => Text::from(vec![
            row("█▀▀ █ ▀█▀ ▄▀█ ", "█▀█ █ █ █▀"),
            row("█▄█ █  █  █▀█ ", "█▀▄ █▄█ ▄█"),
        ]),
        _ => Text::from(text(" ◆ GitaRus ", TEAL).bold().reversed()),
    }
}

fn checkout_line(app: &App, width: u16, wide: bool) -> Line<'_> {
    let status = app.changes.status.as_ref();
    let branch = status.map_or("…", |s| s.branch.as_str());
    let remote = status.map_or("…", |s| s.remote.as_deref().unwrap_or("none"));
    let divider = text(if wide { "  │  " } else { "  " }, BORDER);
    let branch_label = Span::raw("Branch ");
    let remote_label = Span::raw("Remote ");
    let labels = branch_label.width() + divider.width() + remote_label.width();
    let room = usize::from(width).saturating_sub(labels);
    // Split the space evenly, letting either value use space the other doesn't need.
    let remote_limit = (room / 2).max(room.saturating_sub(Span::raw(branch).width()));
    let remote = Span::styled(ellipsize(remote, remote_limit), TEAL).bold();
    let branch = Span::styled(ellipsize(branch, room.saturating_sub(remote.width())), GOLD).bold();
    Line::from(vec![branch_label, branch, divider, remote_label, remote])
}

fn header_bar(f: &mut Frame, area: Rect, bar: Rect, app: &App) {
    let wide = area.width >= 70;
    let margin = Margin::new(if wide { 2 } else { 1 }, 0);
    let mut header = area.inner(margin);
    let logo = wordmark(header.height);
    let logo_width = logo.width() as u16;

    // Group the checkout information on the right, reserving room for the repo.
    let available = if wide {
        header.width - (logo_width + 16).min(header.width / 2)
    } else {
        header.width
    };
    let checkout = checkout_line(app, available, wide);
    let root = &app.repo.root;
    let name = label(
        &root
            .file_name()
            .unwrap_or(root.as_os_str())
            .to_string_lossy(),
    );
    let tabs = tab_line(bar.width, app.view);
    let version = Line::from(concat!("v", env!("CARGO_PKG_VERSION")))
        .fg(DIM)
        .right_aligned();
    let reserved = version.width() + 2;
    // On a single row prefer the tab bar over shortening the checkout or repo.
    let needed = logo.width() + 4 + Span::raw(&name).width() + checkout.width() + reserved;
    if header.height > 1 || usize::from(header.width) >= needed {
        f.render_widget(version, header);
        if header.height == 1 {
            header.width -= reserved as u16;
        }
    } else if usize::from(bar.width) >= tabs.width() + reserved + usize::from(margin.horizontal) {
        f.render_widget(version, bar.inner(margin));
    }
    f.render_widget(tabs, bar);
    let [identity, status] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(checkout.width() as u16),
    ])
    .areas(header);
    let middle = |rect: Rect| {
        Rect::new(
            rect.x,
            rect.y + rect.height / 2,
            rect.width,
            rect.height.min(1),
        )
    };
    f.render_widget(checkout, middle(status));
    if identity.width >= logo_width + 2 {
        let [mark, repo] =
            Layout::horizontal([Constraint::Length(logo_width), Constraint::Fill(1)])
                .areas(identity);
        f.render_widget(logo, mark);
        let repo = middle(repo.inner(Margin::new(2, 0)));
        f.render_widget(
            Span::raw(ellipsize(&name, usize::from(repo.width))).bold(),
            repo,
        );
    }
}

fn tab_line(width: u16, view: View) -> Line<'static> {
    let pad = if width >= 50 { "  " } else { " " };
    let mut tabs = Line::default();
    for (i, title) in ["Changes", "History", "Branches"].into_iter().enumerate() {
        tabs.push_span(pad);
        let title = format!("{pad}{title}{pad}");
        tabs.push_span(if i == view.tab() {
            text(title, BLUE).bold().reversed()
        } else {
            text(title, DIM)
        });
    }
    tabs
}

fn view_body(f: &mut Frame, body: Rect, app: &App) {
    let body = if let Some((from, to)) = app.comparison() {
        let [title, rest] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(body);
        let width = usize::from(title.width.saturating_sub(3)) / 2;
        let label = format!(
            "{} → {}",
            ellipsize(&from.label(), width),
            ellipsize(&to.label(), width)
        );
        f.render_widget(text(label, TEAL).bold(), title);
        rest
    } else {
        body
    };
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
        let [list, detail] = Layout::horizontal([Constraint::Percentage(35), Constraint::Fill(1)])
            .spacing(u16::from(body.width >= 100))
            .areas(body);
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
    let gap = u16::from(body.width >= 100);
    let remaining = if app.history.branches_visible && app.mode().is_none() {
        let [tree, rest] = Layout::horizontal([
            Constraint::Length((body.width / 4).clamp(22, 36)),
            Constraint::Fill(1),
        ])
        .spacing(gap)
        .areas(body);
        branch_list(f, tree, app);
        rest
    } else {
        body
    };
    let graph = if app.history.details_visible {
        let [graph, details] =
            Layout::horizontal([Constraint::Percentage(57), Constraint::Fill(1)])
                .spacing(gap)
                .areas(remaining);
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
        (Focus::Preview, View::Changes) if app.preview.can_select_hunks => {
            "h hunks   Esc list   ↑↓ scroll   Shift+←→ pan"
        }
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
        (Focus::List, View::Changes) if app.preview.can_select_hunks => {
            "h hunks   Enter patch   Shift/F4 section"
        }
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
        Some(Popup::Blame(s)) => blame::hint(s).into(),
        Some(Popup::Selection(s)) => selection::hint(s).into(),
        Some(Popup::Copying) => " Copying to clipboard…".into(),
        Some(Popup::Loading(_)) => " Esc cancel".into(),
        Some(Popup::Ignore(..)) => " Enter append   Esc cancel   ←→ pan rule".into(),
        Some(Popup::Stashes(s)) => stash::hint(&s.page).into(),
        Some(Popup::Remotes(s)) => remotes::hint(s).into(),
        Some(Popup::Tags(s)) => remotes::tags_hint(s).into(),
        Some(Popup::Form(_)) => form::HINT.into(),
        Some(Popup::Pick(_)) => " Enter choose   ↑↓ select   Esc cancel   Type to filter".into(),
        Some(Popup::StashReview(op, _)) => match op.as_ref() {
            crate::stash::Operation::Save { .. } => {
                " Tab untracked   Enter stash   Esc cancel   ↑↓ files".into()
            }
            crate::stash::Operation::Existing { action, .. } => {
                format!(" Enter {} stash   Esc cancel", action.verb())
            }
        },
        Some(Popup::Revert(..)) => " Enter confirm   Esc cancel   ↑↓ review files".into(),
        Some(Popup::StageWarning(..)) => " Enter stage anyway   Esc cancel".into(),
        Some(Popup::DiscardDraft { .. }) => " Enter discard   Esc keep editing".into(),
        Some(Popup::Commit(draft)) if draft.amend.is_some() => {
            " Enter amend   F3 newline   Esc cancel".into()
        }
        Some(Popup::Commit(_)) => " Enter commit   F3 newline   Esc cancel".to_owned(),
        Some(Popup::ChangeError(_)) => " Enter / Esc close".to_owned(),
        Some(Popup::Outgoing(_)) => " ↑↓ scroll   PgUp/PgDn page   Esc close".to_owned(),
        Some(Popup::Actions(..)) => {
            " Type to filter   ↑↓ select   Enter apply   F1 / Esc close".to_owned()
        }
        Some(Popup::Finder(s)) => finder::hint(s).into(),
        Some(Popup::Reflog(s)) => recover::reflog_hint(s).into(),
        Some(Popup::Restore(s)) => recover::restore_hint(s).into(),
        Some(Popup::Search(_)) => " Tab next field   Enter search   Esc close".to_owned(),
        Some(Popup::BranchFilter { .. }) => " Type to filter   Enter apply   Esc cancel".to_owned(),
        Some(Popup::ConfirmHardReset(_)) => " Enter HARD reset   Esc cancel".into(),
        Some(Popup::BranchAction(dialog)) if dialog.revert_message().is_some() => {
            " Enter commit  Esc leave staged  ↑↓ scroll".into()
        }
        Some(Popup::BranchAction(dialog)) if dialog.operation.scrolls() => {
            " Enter confirm  Esc cancel  ↑↓ scroll".into()
        }
        Some(Popup::BranchAction(dialog)) if matches!(dialog.operation, BranchOp::Pull(_)) => {
            " Enter pull  Esc cancel  ↑↓ strategy  Tab other source  PgUp/PgDn scroll".into()
        }
        Some(Popup::BranchAction(dialog)) if matches!(dialog.operation, BranchOp::Reset(_)) => {
            " ↑↓ mode   Enter select   Esc cancel".into()
        }
        Some(Popup::BranchAction(dialog))
            if matches!(dialog.operation, BranchOp::Integrate(_)) && dialog.preview.is_none() =>
        {
            " Esc cancel".into()
        }
        Some(Popup::BranchAction(_)) => " Enter confirm   Esc cancel".to_owned(),
        None if app.mode().is_some() => app.notice.clone().unwrap_or_else(|| {
            if app.focus == Focus::Preview {
                format!(" F1 actions   {hints}")
            } else {
                " Esc back   F1 actions   Enter inspect   ↑↓ select".into()
            }
        }),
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
                " Space stage/unstage   x mark   xx mark all   r revert   e edit   c commit   p push   s pull\n Tab views   F1 actions   v console   {hints}"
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
        Some(Popup::Blame(s)) => blame::draw(f, body, s),
        Some(Popup::Selection(s)) => selection::draw(f, body, s),
        Some(Popup::Copying) => {}
        Some(Popup::Ignore(rule, pan)) => {
            let inner = panel::dialog(f, body, 80, 5, "Append to root .gitignore");
            let [line, info] =
                Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(inner);
            f.render_widget(
                Paragraph::new(rule.pattern.as_str())
                    .fg(TEAL)
                    .scroll((0, *pan as u16)),
                line,
            );
            note(
                f,
                info,
                "The selected path stays on disk. The index stays unchanged.",
                FG,
            );
        }
        Some(Popup::Stashes(s)) => stash::draw(f, body, s),
        Some(Popup::Remotes(s)) => remotes::draw(f, body, s),
        Some(Popup::Tags(s)) => remotes::tags(f, body, s),
        Some(Popup::Form(s)) => form::draw(f, body, s),
        Some(Popup::Pick(s)) => form::picker(f, body, s),
        Some(Popup::StashReview(op, index)) => stash::review(f, body, op, *index),
        Some(Popup::Loading(task)) => {
            let title = match task {
                crate::app::Loading::Review(title) => *title,
                crate::app::Loading::RevertMessage(_) => "Reading revert message…",
            };
            let inner = panel::dialog(f, body, 50, 2, "Review");
            note(f, inner, title, TEAL);
        }
        Some(Popup::Revert(review, index)) => revert_dialog(f, body, review, *index),
        Some(Popup::Actions(palette, i)) => finder::palette(f, body, app, palette, *i),
        Some(Popup::Finder(s)) => finder::draw(f, body, app, s),
        Some(Popup::Reflog(s)) => recover::reflog(f, body, s),
        Some(Popup::Restore(s)) => recover::restore(f, body, s),
        Some(Popup::StageWarning(_, warning)) => {
            let inner = panel::dialog(f, body, 78, 8, "Review conflicted files");
            note(f, inner, warning, GOLD);
        }
        Some(Popup::DiscardDraft { quit, .. }) => {
            let inner = panel::dialog(f, body, 50, 3, "Discard commit draft?");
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
            let inner = panel::dialog(f, body, 78, 12, "Could not complete the operation");
            error_tail(f, inner, error);
        }
        Some(Popup::Outgoing(index)) => {
            let outer = centered(body, 88, body.height.saturating_sub(2));
            f.render_widget(Clear, outer);
            outgoing(f, outer, app, Some(*index));
        }
        Some(Popup::Search(form)) => search(f, body, form),
        Some(Popup::BranchAction(dialog) | Popup::ConfirmHardReset(dialog)) => {
            if let BranchOp::Reset(reset) = &dialog.operation {
                reset_dialog(
                    f,
                    body,
                    reset,
                    matches!(app.popup, Some(Popup::ConfirmHardReset(_))),
                );
            } else {
                branch_dialog(f, body, dialog, app.changes.status.as_ref());
            }
        }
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
    let columns = panel::columns(f.area(), 76);
    let lines = paragraph.line_count(columns).min(body.height as usize) as u16;
    let rows = lines.saturating_add(1 + review.files.len().min(12) as u16);
    let inner = panel::dialog(
        f,
        body,
        columns,
        rows,
        &format!("{title} · {}", crate::counted(review.files.len(), "file")),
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
    screen: Rect,
    area: Rect,
    console: &Console,
    anchor: Option<u64>,
    offset: usize,
) -> usize {
    use crate::console::Kind;
    let block = panel::block(screen, "Console output", false);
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
pub struct LiveConsole {
    buffer: Buffer,
    screen: Rect,
}
impl LiveConsole {
    pub fn new(screen: Rect, area: Rect) -> Self {
        Self {
            buffer: Buffer::empty(area),
            screen,
        }
    }

    pub fn redraw(&mut self, console: &Console) -> std::io::Result<()> {
        use crossterm::cursor::{RestorePosition, SavePosition};
        use std::io::Write;
        let area = self.buffer.area;
        let mut next = Buffer::empty(area);
        draw_console(&mut next, self.screen, area, console, None, 0);
        apply_color_preference(&mut next);
        let mut bytes = Vec::new();
        crossterm::queue!(bytes, SavePosition)?;
        CrosstermBackend::new(&mut bytes).draw(self.buffer.diff_iter(&next))?;
        crossterm::queue!(bytes, RestorePosition)?;
        let mut tty = std::io::stdout().lock();
        tty.write_all(&bytes)?;
        tty.flush()?;
        self.buffer = next;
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
    let inner = pane(f, area, title, app.focused_view() == View::Branches);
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
                // draw_rows reserves two cells for the selection cursor.
                branch_line(
                    &data.items[*index],
                    *depth,
                    usize::from(rows.width.saturating_sub(2)),
                )
            }
        },
    );
}

fn branch_line(branch: &Branch, depth: usize, width: usize) -> Line<'static> {
    let mut line = Line::from(vec![
        text("  ".repeat(depth), DIM),
        text(if branch.current { "* " } else { "  " }, GREEN),
    ]);
    let name = label(branch.name.to_string_lossy().rsplit('/').next().unwrap());
    let mut counts = Line::default();
    if let Some(n) = branch.incoming {
        counts.push_span(text(format!(" ↓{n}"), GOLD));
    }
    if let Some(n) = branch.outgoing {
        counts.push_span(text(format!(" ↑{n}"), TEAL));
    }

    // Keep at least four cells of a long name and never clip a count mid-number.
    let room = width.saturating_sub(line.width());
    let color = if branch.current { GREEN } else { FG };
    let count_width = counts.width();
    if count_width > 0 && count_width + Span::raw(&name).width().min(4) <= room {
        line.push_span(text(ellipsize(&name, room - count_width), color));
        line.spans.extend(counts.spans);
    } else {
        line.push_span(text(ellipsize(&name, room), color));
    }
    if !branch.upstream.is_empty() {
        let upstream = branch.upstream.to_string_lossy();
        let track = upstream.strip_prefix("refs/remotes/").unwrap_or(&upstream);
        let room = width.saturating_sub(line.width() + 4); // "  → "
        if room < 4 {
            return line;
        }
        line.push_span(text(format!("  → {}", ellipsize(track, room)), BLUE));
    }
    if line.width() + 10 <= width {
        line.push_span(text(
            format!("  {}  {}", &branch.oid[..8], branch.subject),
            DIM,
        ));
    }
    line
}

fn reset_dialog(f: &mut Frame, area: Rect, reset: &BranchReset, confirm: bool) {
    let title = if confirm {
        "Confirm hard reset"
    } else {
        "Reset branch to this commit"
    };
    let inner_width = panel::columns(f.area(), 74);
    let compact = area.height < panel::height(f.area(), 8);
    let description = reset.description();
    let heading = if compact {
        ellipsize(&description, inner_width.into())
    } else {
        Cow::Borrowed(description.as_str())
    };
    let mut lines = vec![Line::from(text(heading, BLUE).bold())];
    if !compact || confirm || reset.mode != ResetMode::Hard {
        lines.push(Line::from(ellipsize(
            &reset.target.subject,
            inner_width.into(),
        )));
    }
    if !confirm {
        let mut choices = Line::default();
        for mode in ResetMode::MODES {
            let name = if inner_width < 40 {
                mode.name().trim_end_matches(" reset")
            } else {
                mode.name()
            };
            let color = match mode {
                ResetMode::Soft => TEAL,
                ResetMode::Mixed => GOLD,
                ResetMode::Hard => RED,
            };
            choices.push_span(if reset.mode == mode {
                text(format!("▸ {name} "), color).bold().reversed()
            } else {
                Span::raw(format!("  {name} "))
            });
        }
        lines.push(choices);
    }
    lines.push(Line::from(match reset.mode {
        ResetMode::Soft => text("Keep the index and working files.", FG),
        ResetMode::Mixed => text("Reset the index to this commit. Keep working files. Lose staged-only edits.", GOLD),
        ResetMode::Hard => text("Discard all staged and unstaged edits. Reset the index and tracked files. May delete obstructing untracked files.", RED).bold(),
    }));
    if confirm && !compact {
        lines.push(Line::from(text(
            "Press Enter to run git reset --hard.",
            GOLD,
        )));
    }
    let paragraph = Paragraph::new(lines).wrap(Wrap { trim: false });
    let rows = paragraph.line_count(inner_width).min(area.height as usize) as u16;
    let inner = panel::dialog(f, area, inner_width, rows, title);
    f.render_widget(paragraph, inner);
}

/// Draw wrapped text from a stored position. Clamp the position too, so Up
/// responds immediately at the end.
fn scrolled(f: &mut Frame, area: Rect, paragraph: Paragraph, scroll: &std::cell::Cell<u16>) {
    let max = paragraph
        .line_count(area.width)
        .saturating_sub(area.height as usize)
        .min(u16::MAX as usize) as u16;
    let offset = scroll.get().min(max);
    scroll.set(offset);
    f.render_widget(paragraph.scroll((offset, 0)), area);
}

fn pull_dialog(f: &mut Frame, area: Rect, pull: &crate::pull::Pull, scroll: &std::cell::Cell<u16>) {
    let width = panel::columns(f.area(), 74);
    let mut choices = Line::default();
    for strategy in Strategy::ALL {
        let name = strategy.name();
        choices.push_span(if pull.strategy == strategy {
            text(format!("▸ {name} "), TEAL).bold().reversed()
        } else {
            Span::raw(format!("  {name} "))
        });
    }
    let choices = Paragraph::new(choices).wrap(Wrap { trim: false });
    // The address can be long, so it comes last and the strategy never scrolls.
    let mut lines = vec![
        Line::from(text(pull.description(), BLUE).bold()),
        Line::from(text(pull.effect(), GOLD)),
        Line::from(pull.tracking_note()),
    ];
    lines.extend(pull.address().map(Line::from));
    let details = Paragraph::new(lines).wrap(Wrap { trim: false });
    let pinned = choices.line_count(width) as u16;
    let rows = details.line_count(width).min(area.height as usize) as u16;
    let inner = panel::dialog(f, area, width, rows.saturating_add(pinned), "Pull branch");
    let [top, rest] =
        Layout::vertical([Constraint::Length(pinned), Constraint::Fill(1)]).areas(inner);
    f.render_widget(choices, top);
    scrolled(f, rest, details, scroll);
}

fn input_line(f: &mut Frame, area: Rect, prefix: &str, value: &crate::input::TextInput) {
    let (left, right) = value.parts();
    let cursor = Line::from(format!("{prefix}{left}")).width();
    let offset = cursor.saturating_sub(area.width.saturating_sub(1) as usize);
    f.render_widget(
        Paragraph::new(format!("{prefix}{left}▏{right}"))
            .fg(BLUE)
            .scroll((0, offset.min(u16::MAX as usize) as u16)),
        area,
    );
}

fn branch_dialog(
    f: &mut Frame,
    area: Rect,
    dialog: &BranchDialog,
    status: Option<&crate::git::Status>,
) {
    if let BranchOp::Sequence(step, state) = &dialog.operation {
        let inner = panel::dialog(f, area, 74, 12, &state.title(*step));
        let body = if dialog.revert_message().is_some() {
            let [hint, body] =
                Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(inner);
            f.render_widget(text("After Esc use F1 → Continue or Abort.", GOLD), hint);
            body
        } else {
            inner
        };
        let paragraph = Paragraph::new(state.description(*step)).wrap(Wrap { trim: false });
        return scrolled(f, body, paragraph, &dialog.scroll);
    }
    if let BranchOp::Integrate(op) = &dialog.operation {
        let inner = panel::dialog(f, area, 80, 13, &dialog.operation.title());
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
    if let BranchOp::Pull(pull) = &dialog.operation {
        return pull_dialog(f, area, pull, &dialog.scroll);
    }
    let columns = panel::columns(f.area(), 74);
    let mut description = dialog.operation.description();
    if matches!(
        dialog.operation,
        BranchOp::Checkout { .. } | BranchOp::Create { base: Some(_), .. }
    ) && let Some(status) = status
        && status.local_branch.is_none()
        && !status.unborn
    {
        description.push_str(&format!("\nBefore leaving detached HEAD {:.10}, create a branch there to keep any unreferenced commits.", status.oid));
    }
    let description = Paragraph::new(description)
        .fg(FG)
        .wrap(Wrap { trim: false });
    let desc_rows = description.line_count(columns).min(area.height as usize) as u16;
    let field_rows = u16::from(dialog.input.is_some());
    let error_rows = if dialog.error.is_some() { 6 } else { 0 };
    let rows = desc_rows.saturating_add(field_rows + error_rows);
    let inner = panel::dialog(f, area, columns, rows.max(5), &dialog.operation.title());
    // A scrolling description can give up half of a short dialog to an error.
    let error_rows = dialog.error.as_ref().map_or(0, |error| {
        let lines = Paragraph::new(error.as_str())
            .wrap(Wrap { trim: false })
            .line_count(columns) as u16;
        let most = if dialog.operation.scrolls() {
            inner.height / 2
        } else {
            1
        };
        lines.min(most).max(1)
    });
    let desc_rows = desc_rows.min(inner.height.saturating_sub(field_rows + error_rows));
    let [desc, field, error] = Layout::vertical([
        Constraint::Length(desc_rows),
        Constraint::Length(field_rows),
        Constraint::Fill(1),
    ])
    .areas(inner);
    scrolled(f, desc, description, &dialog.scroll);
    if let Some(value) = &dialog.input {
        input_line(f, field, dialog.operation.input_label(), value);
    }
    if let Some(msg) = &dialog.error {
        error_tail(f, error, msg);
    }
}
fn commit_dialog(f: &mut Frame, area: Rect, app: &App, draft: &Draft) {
    let rows = if draft.error.is_some() { 17 } else { 12 };
    let title = match &draft.amend {
        Some(target) if area.width < 36 => format!("Amend · {:.12}", target.oid),
        Some(target) => format!("Amend last commit · {:.12}", target.oid),
        None => "Commit staged changes".into(),
    };
    let inner = panel::dialog(f, area, 74, rows, &title);
    let compact = inner.height < 9;
    let [warning, summary, message, error] = Layout::vertical([
        Constraint::Length(u16::from(draft.amend.is_some())),
        Constraint::Length(if compact { 1 } else { 2 }),
        Constraint::Fill(1),
        Constraint::Length(if draft.error.is_some() {
            (inner.height / 3).clamp(1, 5)
        } else {
            0
        }),
    ])
    .areas(inner);
    let (staged, mut names) = if let Some(target) = &draft.amend {
        note(f, warning, "Avoid rewriting published history.", GOLD);
        (
            target.staged.len(),
            target
                .staged
                .iter()
                .take(4)
                .map(File::name)
                .collect::<Vec<_>>(),
        )
    } else if let Some(status) = &app.changes.status {
        let range = status.section(Side::Staged);
        (
            range.len(),
            status.files[range]
                .iter()
                .take(4)
                .map(|(_, f)| f.name())
                .collect(),
        )
    } else {
        (0, Vec::new())
    };
    if staged > names.len() {
        names.push("…".into());
    }
    if staged == 0 && draft.amend.is_some() {
        names.push("Message only".into());
    }
    note(
        f,
        summary,
        &format!("Staged ({staged})  {}", names.join(", ")),
        TEAL,
    );
    let field = if message.height < panel::height(f.area(), 2) {
        message
    } else {
        pane(f, message, "Commit message", true)
    };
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
    let inner = pane(f, area, &title, selected.is_some());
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
        Constraint::Length(panel::height(f.area(), count as u16).min(area.height / 2)),
        Constraint::Fill(1),
    ])
    .areas(area);
    outgoing(f, commits, app, None);
    let title = if app.changes.marked.is_empty() {
        "Changes".into()
    } else {
        format!("Changes · {} marked", app.changes.marked.len())
    };
    let inner = pane(f, files, &title, focused);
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

fn ref_label(reference: &str) -> (Cow<'_, str>, Color) {
    if let Some(branch) = reference.strip_prefix("HEAD -> ") {
        (format!("HEAD→{branch}").into(), GOLD)
    } else if reference == "HEAD" {
        ("HEAD".into(), GOLD)
    } else if let Some(tag) = reference.strip_prefix("tag: ") {
        (format!("#{tag}").into(), TEAL)
    } else {
        (reference.into(), BLUE)
    }
}

fn ref_badges(line: &mut Line, refs: &str, mut budget: usize, selected: bool) {
    // Each badge has one cell of padding on either side and a gap after it.
    const PADDING: usize = 3;
    let mut refs = refs.split(", ").enumerate().peekable();
    while let Some((i, reference)) = refs.next() {
        let (mut name, mut color) = ref_label(reference);
        let reserve = if refs.peek().is_some() {
            "+1".len() + PADDING
        } else {
            0
        };
        if Span::raw(name.as_ref()).width() + PADDING + reserve > budget {
            if i > 0 {
                name = format!("+{}", 1 + refs.by_ref().count()).into();
                color = BLUE;
            } else if reference.starts_with("HEAD -> ") {
                name = "HEAD".into();
            } else if reference != "HEAD" && budget >= PADDING + 2 {
                let max = budget.saturating_sub(PADDING + reserve).max(2);
                name = ellipsize(&name, max).into_owned().into();
            }
        }
        let badge = text(format!(" {name} "), color).bold();
        if badge.width() + 1 > budget {
            break;
        }
        budget -= badge.width() + 1;
        // Invert against the row itself so badges also stand out with NO_COLOR.
        line.push_span(if selected {
            badge.not_reversed()
        } else {
            badge.reversed()
        });
        line.push_span(" ");
    }
}

fn commit_line<'a>(lane: Span<'a>, commit: &'a Commit, width: usize, selected: bool) -> Line<'a> {
    let mut line = Line::from(lane);
    if !commit.refs.is_empty() {
        // Keep at least half of a narrow column (up to 24 cells) for the subject.
        let room = width.saturating_sub(line.width());
        let subject = Span::raw(&commit.subject)
            .width()
            .min((room / 2).clamp(8, 24));
        ref_badges(
            &mut line,
            &commit.refs,
            room.saturating_sub(subject),
            selected,
        );
    }
    let remaining = width.saturating_sub(line.width());
    line.push_span(Span::raw(ellipsize(&commit.subject, remaining)));
    line
}

fn history_list(f: &mut Frame, area: Rect, app: &App, focused: bool) {
    let hist = app.history.active();
    let title = if let Some(Mode::File(file)) = app.mode() {
        let path = hist
            .rows
            .get(hist.index)
            .and_then(|row| row.file.as_ref())
            .map_or_else(|| file.title(), File::name);
        format!("File history · {path}")
    } else if let Some(Mode::Origin(_)) = app.mode() {
        "History · blame origin".into()
    } else if let Some(q) = &hist.search {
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
    let inner = pane(f, area, &format!("{title} · 2"), focused);
    if let Some(err) = &hist.error {
        return note(f, inner, err, RED);
    }
    if hist.rows.is_empty() {
        let message = if !hist.done {
            "Reading history…"
        } else if hist.search.is_some() || app.mode().is_some() {
            "No matching commits"
        } else {
            "No commits yet"
        };
        return note(f, inner, message, DIM);
    }
    let marker = text("▸ ", if focused { BLUE } else { DIM });
    let gap = match inner.width {
        0..64 => 1,
        64..100 => 2,
        _ => 3,
    };
    let metadata = [(inner.width / 5).clamp(6, 24), 10, 8]; // Author, YYYY-MM-DD, hash.
    let columns = match inner.width {
        0..36 => &metadata[..0],
        36..64 => &metadata[..2],
        _ => &metadata[..],
    };
    let summary_width = usize::from(inner.width).saturating_sub(
        marker.width() + columns.iter().map(|w| usize::from(w + gap)).sum::<usize>(),
    );
    let widths =
        std::iter::once(Constraint::Fill(1)).chain(columns.iter().copied().map(Constraint::Length));
    let show_header = inner.height > 1;
    let header_gap = u16::from(inner.height >= 18);
    let range = visible_rows(
        hist.rows.len(),
        hist.index,
        inner.height - u16::from(show_header) - header_gap,
    );
    let selected = hist.index.saturating_sub(range.start);
    let mut state = TableState::default().with_selected(selected);
    let rows = hist.rows[range].iter().enumerate().map(|(i, row)| {
        let lane = Span::styled(row.lane.replace('*', "●"), TEAL);
        let Some(commit) = &row.commit else {
            return Row::new([Line::from(lane)]);
        };
        let row = Row::new([
            commit_line(lane, commit, summary_width, i == selected),
            Line::from(ellipsize(&commit.author, usize::from(metadata[0]))),
            Line::from(commit.date.as_str()),
            Line::from(Span::styled(&commit.id[..8], GOLD)),
        ]);
        if i == selected { row.reversed() } else { row }
    });
    let mut table = Table::new(rows, widths)
        .column_spacing(gap)
        .highlight_symbol(marker);
    if show_header {
        table = table.header(
            Row::new(["Commit", "Author", "Date", "Hash"])
                .bold()
                .bottom_margin(header_gap),
        );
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
    let inner = pane(f, area, &title, focused);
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
        let inner = pane(f, area, "Commit details · 3", focus);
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
    let inner = pane(f, area, title.as_deref().unwrap_or("Patch"), focus);
    if let Some(e) = &app.preview.error {
        return note(f, inner, e, RED);
    }
    if title.is_none() {
        return;
    }
    let Some(patch) = &app.preview.patch else {
        return note(f, inner, "Reading patch…", DIM);
    };
    draw_patch(
        f,
        inner,
        patch,
        app.preview.scroll,
        app.preview.pan,
        "F1 · Load more of this patch",
    );
}

fn draw_patch(
    f: &mut Frame,
    inner: Rect,
    patch: &crate::git::Patch,
    scroll: usize,
    pan: usize,
    more: &str,
) {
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
        .skip(scroll)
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
        Paragraph::new(lines).scroll((0, pan.min(u16::MAX as usize) as u16)),
        body,
    );
    if patch.truncated {
        note(f, foot, more, GOLD);
    }
}
fn search(f: &mut Frame, area: Rect, form: &Form) {
    let inner = panel::dialog(f, area, 70, 10, "Search history");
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
