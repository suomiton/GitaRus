use super::*;
use crossterm::event::Event;

#[test]
fn history_panes_share_padding_across_widths_and_focus_changes() {
    let f = Fixture::new();
    f.write("file", "base");
    let tip = f.commit_all("Base");
    let (mut app, rx) = f.app();
    key(&mut app, KeyCode::Tab);
    until(&mut app, &rx, |a| {
        a.history.detail.is_some() && a.branches.data.is_some()
    });

    for focus in ['1', '2', '3'] {
        key(&mut app, KeyCode::Char(focus));
        for (width, height) in [(78, 18), (80, 24), (120, 32), (160, 32)] {
            let frame = render(&app, width, height);
            let [_, _, body, ..] = ui::regions(frame.area, &app);
            let rows: Vec<_> = frame.content.chunks(width as usize).collect();
            let top = body.y as usize;
            let bottom = body.bottom() as usize - 1;
            let first = top + 1 + usize::from(height >= 22);
            let borders = |symbols: &str| {
                rows[top]
                    .iter()
                    .enumerate()
                    .filter_map(move |(x, cell)| symbols.contains(cell.symbol()).then_some(x))
                    .collect::<Vec<_>>()
            };
            let left = borders("╭╔");
            let right = borders("╮╗");
            assert_eq!((left.len(), right.len()), (3, 3));
            for (&start, end) in left.iter().zip(right) {
                for row in &rows[top + 1..bottom] {
                    assert_eq!(row[start + 1].symbol(), " ");
                    assert_eq!(row[end - 1].symbol(), " ");
                }
                if height >= 22 {
                    for y in [top + 1, bottom - 1] {
                        assert!(row_text(&rows[y][start + 1..end]).trim().is_empty());
                    }
                }
                assert!(!row_text(&rows[first][start + 2..end]).trim().is_empty());
            }
            for x in &left[..2] {
                assert!(
                    rows[first..bottom]
                        .iter()
                        .any(|row| row[x + 2].symbol() == "▸")
                );
            }
            assert!(row_text(&rows[first][left[2] + 2..]).starts_with(&tip[..8]));
        }
    }
}

#[test]
fn action_menu_keeps_the_last_item_visible_with_and_without_vertical_padding() {
    let f = Fixture::new();
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    key(&mut app, KeyCode::F(1));
    let Some(Popup::Actions(actions, _)) = &app.popup else {
        panic!("expected actions menu")
    };
    for _ in 1..actions.len() {
        key(&mut app, KeyCode::Down);
    }
    for (height, gap) in [(12, 0), (32, 1)] {
        let frame = render(&app, 60, height);
        let rows: Vec<_> = frame.content.chunks(60).map(row_text).collect();
        let selected = rows
            .iter()
            .position(|row| row.contains("║ ▸ Quit GitaRus"))
            .unwrap();
        assert!(rows[selected + 1 + gap].contains('╚'));
    }
}

fn window(width: u16, pixels: u16, can_quit: bool) -> (ui::Window, String) {
    let mut term = Terminal::new(TestBackend::new(width, 24)).unwrap();
    let mut window = ui::Window::Content;
    term.draw(|f| {
        window = ui::Window::show(f, pixels, can_quit, |f| {
            f.render_widget("Repository content", f.area());
        });
    })
    .unwrap();
    (window, row_text(&term.backend().buffer().content))
}

#[test]
fn minimum_width_uses_pixels_when_available_and_columns_otherwise() {
    for (columns, pixels, minimum) in [(80, 499, "500 px"), (59, 0, "60 columns")] {
        let (_, screen) = window(columns, pixels, true);
        assert!(screen.contains("Please widen the terminal") && screen.contains(minimum));
        assert!(!screen.contains("Repository content"));
    }
    for (columns, pixels) in [(55, 500), (60, 0)] {
        let (_, screen) = window(columns, pixels, true);
        assert!(screen.contains("Repository content") && !screen.contains("widen"));
    }
}

#[test]
fn resize_prompt_blocks_hidden_commands_and_protects_drafts() {
    let key = |code| Event::Key(KeyEvent::from(code));
    let (prompt, text) = window(59, 0, true);
    assert!(text.contains("q quit"));
    assert!(prompt.input(key(KeyCode::Char(' '))).is_none());
    assert!(prompt.input(key(KeyCode::Enter)).is_none());
    assert!(prompt.input(Event::Paste("message".into())).is_none());
    let quit = Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(prompt.input(key(KeyCode::Char('q'))), Some(quit.clone()));
    let (draft, text) = window(59, 0, false);
    assert!(!text.contains("q quit"));
    assert!(draft.input(key(KeyCode::Char('q'))).is_none());
    assert!(draft.input(quit).is_none());
}
