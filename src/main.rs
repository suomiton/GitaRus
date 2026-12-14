mod app;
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
                "GitaRus · Git working tree and history browser\n\nUsage: gitarus\n\nRun inside a Git working tree. Tab switches views, F1 opens actions, and s searches History."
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
        thread::spawn(move || {
            loop {
                let input = event::read();
                let failed = input.is_err();
                if tx.send(Msg::Input(input)).is_err() || failed {
                    break;
                }
            }
        });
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
