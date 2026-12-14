mod app;
mod branch_list;
mod branches;
mod git;
mod process;
mod ui;

use anyhow::{Result, ensure};
use app::{App, Msg};
use crossterm::event::{self, Event, KeyEventKind};
use std::io::{self, IsTerminal};
use std::sync::mpsc;
use std::thread;

fn run() -> Result<()> {
    if let Some(arg) = std::env::args_os().nth(1) {
        if arg == "--help" || arg == "-h" {
            println!(
                "GitaRus · Git working tree and history browser\n\nUsage: gitarus\n\nRun inside a Git working tree. Tab switches views, F1 opens actions, and s searches History or Branches."
            );
            return Ok(());
        }
        anyhow::bail!(
            "Unknown argument {}. Run gitarus --help for usage.",
            arg.to_string_lossy()
        );
    }
    let repo = git::Repo::discover(&std::env::current_dir()?)?;
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "GitaRus needs an interactive terminal."
    );
    let mut terminal = ratatui::try_init()?;
    let result = (|| -> Result<()> {
        let (tx, rx) = mpsc::channel();
        let mut app = App::new(repo, tx.clone());
        let (read_next, permits) = mpsc::channel::<()>();
        thread::spawn(move || {
            while permits.recv().is_ok() {
                let input = event::read();
                let failed = input.is_err();
                if tx.send(Msg::Input(input)).is_err() || failed {
                    break;
                }
            }
        });
        read_next.send(())?;
        while !app.quit {
            let frame = terminal.draw(|f| ui::draw(f, &app))?;
            let split = ui::panes_side_by_side(frame.area.width);
            let first = rx.recv()?;
            for msg in std::iter::once(first).chain(rx.try_iter()).take(128) {
                match msg {
                    Msg::Input(event) => {
                        if let Event::Key(key) = event?
                            && key.kind != KeyEventKind::Release
                        {
                            app.key(key, split);
                        }
                        if let Some(dialog) = app.pending_branch.take() {
                            // Git and its credential helpers or checkout hooks may need the tty.
                            // The input worker waits for its next permit throughout the handoff.
                            terminal.show_cursor()?;
                            ratatui::try_restore()?;
                            let outcome = dialog.operation.run(&app.repo);
                            crossterm::terminal::enable_raw_mode()?;
                            crossterm::execute!(
                                io::stdout(),
                                crossterm::terminal::EnterAlternateScreen,
                                crossterm::terminal::Clear(crossterm::terminal::ClearType::All)
                            )?;
                            terminal = ratatui::Terminal::new(
                                ratatui::backend::CrosstermBackend::new(io::stdout()),
                            )?;
                            app.finish_branch(dialog, outcome);
                        }
                        if !app.quit {
                            read_next.send(())?;
                        }
                    }
                    msg => app.update(msg),
                }
                if app.quit {
                    break;
                }
            }
        }
        Ok(())
    })();
    ratatui::try_restore()?;
    result
}

fn main() -> std::process::ExitCode {
    if let Err(e) = run() {
        eprintln!("gitarus: {e:#}");
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests;
