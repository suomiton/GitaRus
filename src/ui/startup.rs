use super::*;
use crate::startup::Setup;

pub fn draw_setup(f: &mut Frame, setup: &Setup) {
    let area = f.area();
    let (title, height) = if setup.selected.is_some() {
        ("New repository", 15)
    } else {
        ("No Git repository found", 9)
    };
    let logo = match area.height.saturating_sub(height) {
        0..=1 => 0,
        2..=3 => 1,
        _ if area.width >= 40 => 3,
        _ => 1,
    };
    let outer = centered(area, 64, height + logo + u16::from(logo > 0));
    let [brand, body] = Layout::vertical([Constraint::Length(logo), Constraint::Fill(1)])
        .spacing(u16::from(logo > 0))
        .areas(outer);
    if logo > 0 {
        f.render_widget(wordmark(logo).centered(), brand);
    }
    let inner = content(f, body, title, true);
    let inner = inner.inner(Margin::new(
        if inner.width >= 46 { 2 } else { 0 },
        u16::from(body.height >= height),
    ));
    let [path, rest] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(inner);
    let folder = label(&setup.dir.to_string_lossy());
    f.render_widget(
        Line::from(text(tail(&folder, path.width.into()), TEAL).bold()).centered(),
        path,
    );
    if let Some(selected) = setup.selected {
        form(f, rest, setup, selected);
    } else {
        let [question, actions] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(rest);
        let prompt = Paragraph::new("Create a Git repository in this folder?")
            .centered()
            .wrap(Wrap { trim: true });
        let height = prompt.line_count(question.width) as u16;
        f.render_widget(prompt, centered(question, question.width, height));
        let keys = if actions.width >= 32 {
            vec![
                text(" Enter ", BLUE).bold().reversed(),
                text(" Set up     ", FG),
                text(" Esc ", DIM).reversed(),
                text(" Quit", FG),
            ]
        } else {
            vec![text("Y  Set up    N  Quit", FG)]
        };
        f.render_widget(Line::from(keys).centered(), actions);
    }
    apply_color_preference(f.buffer_mut());
}

fn form(f: &mut Frame, area: Rect, setup: &Setup, selected: usize) {
    let gap = u16::from(area.height >= 9);
    let [_, rows, _, message, hints] = Layout::vertical([
        Constraint::Length(u16::from(area.height >= 10)),
        Constraint::Length(5),
        Constraint::Length(gap),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let labels = if rows.width >= 36 {
        [
            "Initial branch",
            "Author name",
            "Author email",
            "Origin URL",
        ]
    } else {
        ["Branch", "Name", "Email", "Origin"]
    };
    let label_width = labels[0].len() + 2;
    let room = usize::from(rows.width).saturating_sub(2 + label_width);
    draw_rows(f, rows, setup.fields.len() + 1, selected, true, |i| {
        let Some(input) = setup.fields.get(i) else {
            return Line::from(text("Create repository", GREEN).bold());
        };
        let value = if i == selected {
            let (left, right) = input.parts();
            text(
                format!("{}▏{right}", tail(left, room.saturating_sub(1))),
                FG,
            )
        } else if input.value.is_empty() {
            text(["Required", "Git default", "Git default", "None"][i], DIM).dim()
        } else {
            text(ellipsize(&input.value, room), FG)
        };
        Line::from(vec![
            text(format!("{:<label_width$}", labels[i]), FG),
            value,
        ])
    });
    if let Some(error) = &setup.error {
        error_tail(f, message, error);
    } else {
        let help = [
            "Choose a name for the first branch.",
            "Optional. Set the commit author for this repository.",
            "Optional. Set the commit email for this repository.",
            "Optional. Add origin without connecting to it.",
            "Existing files will stay untouched and unstaged.",
        ];
        note(f, message, help[selected], DIM);
    }
    let hint = if hints.width >= 40 {
        if selected == setup.fields.len() {
            "Tab / ↑↓  Move   Enter  Create   Esc  Back"
        } else {
            "Tab / ↑↓  Move   Enter  Next   Esc  Back"
        }
    } else {
        "↑↓ Move   Enter   Esc Back"
    };
    f.render_widget(Line::from(hint).centered(), hints);
}

// Keep the end of long paths and the editing cursor visible.
fn tail(value: &str, width: usize) -> Cow<'_, str> {
    let span = Span::raw(value);
    let mut remaining = span.width();
    if remaining <= width {
        return value.into();
    }
    if width == 0 {
        return "".into();
    }
    let mut start = 0;
    for grapheme in span.styled_graphemes(Style::new()) {
        start += grapheme.symbol.len();
        remaining = remaining.saturating_sub(Span::raw(grapheme.symbol).width());
        if remaining < width {
            break;
        }
    }
    format!("…{}", &value[start..]).into()
}
