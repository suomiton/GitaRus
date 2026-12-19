use super::*;
use ratatui::widgets::Padding;

// Choose the spacing from the whole terminal, before splitting it into panes.
// Leave 40 columns for compact dialogs and use the same height breakpoint
// as the header. Focus changes only the border and title.
fn padding(screen: Rect) -> Padding {
    Padding::symmetric(
        u16::from(screen.width >= 44),
        u16::from(screen.height >= 22),
    )
}

pub(super) fn block(screen: Rect, title: &str, focus: bool) -> Block<'static> {
    Block::new()
        .borders(Borders::ALL)
        .padding(padding(screen))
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

pub(super) fn pane(f: &mut Frame, area: Rect, title: &str, focused: bool) -> Rect {
    let block = block(f.area(), title, focused);
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}

pub(super) fn height(screen: Rect, rows: u16) -> u16 {
    let pad = padding(screen);
    rows.saturating_add(2 + pad.top + pad.bottom)
}

// Measure wrapped text using the same width that the dialog will render.
pub(super) fn columns(screen: Rect, preferred: u16) -> u16 {
    let pad = padding(screen);
    preferred.min(screen.width.saturating_sub(2 + pad.left + pad.right))
}

// Dialog sizes specify usable content cells. Reserve borders and padding
// outside those dimensions so adding space never hides the final menu row.
pub(super) fn dialog(f: &mut Frame, area: Rect, columns: u16, rows: u16, title: &str) -> Rect {
    let pad = padding(f.area());
    let width = columns.saturating_add(2 + pad.left + pad.right);
    let outer = centered(area, width, height(f.area(), rows));
    f.render_widget(Clear, outer);
    pane(f, outer, title, true)
}
