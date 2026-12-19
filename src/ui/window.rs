use super::*;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal;
use std::io;
use std::time::Duration;

const MIN_PIXELS: u16 = 500;
// PTYs, multiplexers and the Windows console may only report a character grid.
const MIN_COLUMNS: u16 = 60;

fn too_narrow(columns: u16, pixels: u16) -> Option<(u16, &'static str)> {
    if pixels == 0 {
        (columns < MIN_COLUMNS).then_some((MIN_COLUMNS, "columns"))
    } else {
        (pixels < MIN_PIXELS).then_some((MIN_PIXELS, "px"))
    }
}

#[derive(Clone, Copy)]
pub enum Window {
    Content,
    Resize { can_quit: bool },
}

impl Window {
    pub fn draw(
        terminal: &mut ratatui::DefaultTerminal,
        can_quit: bool,
        render: impl FnOnce(&mut Frame),
    ) -> io::Result<Self> {
        let pixels = terminal::window_size().map_or(0, |size| size.width);
        let mut window = Self::Content;
        terminal.draw(|f| {
            window = Self::show(f, pixels, can_quit, render);
        })?;
        Ok(window)
    }

    pub(crate) fn show(
        f: &mut Frame,
        pixels: u16,
        can_quit: bool,
        render: impl FnOnce(&mut Frame),
    ) -> Self {
        let area = f.area();
        let Some((minimum, unit)) = too_narrow(area.width, pixels) else {
            render(f);
            return Self::Content;
        };

        let mut lines = Vec::new();
        if area.height >= 8 && area.width >= 12 {
            lines.extend(wordmark(1).lines);
            lines.push(Line::default());
        }
        let prompt = if area.width >= 25 {
            "Please widen the terminal"
        } else {
            "Widen window"
        };
        lines.push(Line::from(text(prompt, GOLD).bold()));
        lines.push(Line::from(format!("Minimum {minimum} {unit}")));
        if area.height >= 5 {
            lines.push(Line::default());
            lines.push(Line::from(if can_quit { "q quit" } else { "Draft open" }));
        }
        let message = Paragraph::new(lines).centered().wrap(Wrap { trim: true });
        let height = message.line_count(area.width) as u16;
        f.render_widget(message, centered(area, area.width, height));
        apply_color_preference(f.buffer_mut());
        Self::Resize { can_quit }
    }

    // A pixel-only resize may not generate a terminal resize event. Check
    // the threshold while idle and before dispatching a key to the old view.
    pub fn read(self) -> io::Result<Event> {
        loop {
            let ready = event::poll(Duration::from_millis(250))?;
            let input = ready.then(event::read).transpose()?;
            let (cols, rows, pixels) = match terminal::window_size() {
                Ok(size) => (size.columns, size.rows, size.width),
                Err(_) => {
                    let (cols, rows) = terminal::size()?;
                    (cols, rows, 0)
                }
            };
            if too_narrow(cols, pixels).is_some() != matches!(self, Self::Resize { .. }) {
                return Ok(Event::Resize(cols, rows));
            }
            if let Some(input) = input {
                return Ok(input);
            }
        }
    }

    // Only the visible screen can receive input. Route an explicit quit
    // through the normal Ctrl+C path, including during repository setup.
    pub fn input(self, event: Event) -> Option<Event> {
        match self {
            Self::Content => Some(event),
            Self::Resize { can_quit: true }
                if let Event::Key(mut key) = event
                    && key.kind == KeyEventKind::Press
                    && ((key.code == KeyCode::Char('q') && key.modifiers.is_empty())
                        || (key.code == KeyCode::Char('c')
                            && key.modifiers == KeyModifiers::CONTROL)) =>
            {
                key.code = KeyCode::Char('c');
                key.modifiers = KeyModifiers::CONTROL;
                Some(Event::Key(key))
            }
            Self::Resize { .. } => None,
        }
    }
}
