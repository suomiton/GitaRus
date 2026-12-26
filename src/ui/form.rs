use super::*;
use crate::app::form::EntryForm;
use crate::app::picker::Picker;
use crate::input::TextInput;

pub(super) const HINT: &str = " Enter next   Esc cancel   Tab / ↑↓ move";

/// One editable row. Credentials stay covered whether or not it has focus.
pub(super) fn value(
    input: &TextInput,
    url: bool,
    focused: bool,
    room: usize,
    blank: &str,
) -> Span<'static> {
    let line = |part: String| part.replace('\n', "⏎");
    let (left, right) = input.masked_parts(url);
    let (left, right) = (line(left), line(right));
    if focused {
        let left = startup::tail(&left, room.saturating_sub(1));
        text(format!("{left}▏{right}"), FG)
    } else if input.value.is_empty() {
        text(blank, DIM).dim()
    } else {
        text(ellipsize(&(left + &right), room), FG)
    }
}

pub(super) fn draw(f: &mut Frame, area: Rect, form: &EntryForm) {
    let count = form.fields.len() + 1;
    let help_rows = if form.error.is_some() { 4 } else { 2 };
    let inner = panel::dialog(f, area, 74, count as u16 + 1 + help_rows, &form.title());
    let gap = u16::from(inner.height > count as u16 + 1);
    let message_rows = error_rows(form.error.as_deref(), inner);
    let [rows, _, message] = Layout::vertical([
        Constraint::Length((count as u16).min(inner.height.saturating_sub(message_rows))),
        Constraint::Length(gap),
        Constraint::Fill(1),
    ])
    .areas(inner);
    const LABEL: usize = 11;
    let room = usize::from(rows.width).saturating_sub(2 + LABEL);
    draw_rows(f, rows, count, form.selected, true, |i| {
        let Some(field) = form.fields.get(i) else {
            return Line::from(text("Review", GREEN).bold());
        };
        let blank = if field.help.starts_with("Optional") {
            "Optional"
        } else {
            "Required"
        };
        Line::from(vec![
            text(format!("{:<LABEL$}", field.label), FG),
            value(&field.input, field.url, i == form.selected, room, blank),
        ])
    });
    if let Some(error) = &form.error {
        error_tail(f, message, error);
    } else {
        let help = form
            .fields
            .get(form.selected)
            .map_or("Check the details before anything changes.", |f| f.help);
        note(f, message, help, DIM);
    }
}

pub(super) fn picker(f: &mut Frame, area: Rect, picker: &Picker) {
    let matches = picker.matches();
    let count = matches.len().clamp(2, 14) as u16;
    let inner = panel::dialog(f, area, 80, count + 1, &picker.title());
    let [filter, rows] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(inner);
    input_line(f, filter, "Search  ", &picker.filter);
    if matches.is_empty() {
        return note(f, rows, picker.empty_message(), DIM);
    }
    draw_rows(f, rows, matches.len(), picker.index, true, |i| {
        Line::from(vec![
            text(label(&matches[i].name()), TEAL),
            text(format!("  {}", matches[i].detail()), FG),
        ])
    });
}
