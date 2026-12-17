mod app;
mod branch_list;
mod branches;
mod changes;
mod clipboard;
mod commit_action;
mod console;
mod editor;
mod git;
mod ignore;
mod input;
mod integration;
mod process;
mod rebase;
mod recovery;
mod reset;
mod revert;
mod startup;
mod stash;
mod ui;

use anyhow::{Result, ensure};
use app::{App, Msg};
use console::WriteOutput;
use crossterm::event::{self, Event};
use std::io::{self, IsTerminal, Write};
use std::sync::mpsc;
use std::thread;

static INPUT_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn input_mode(enabled: bool) -> io::Result<()> {
    if INPUT_ACTIVE.swap(enabled, std::sync::atomic::Ordering::SeqCst) == enabled {
        return Ok(());
    }
    use event::{
        DisableBracketedPaste, DisableFocusChange, EnableBracketedPaste, EnableFocusChange,
    };
    #[cfg(unix)]
    {
        use event::{
            KeyboardEnhancementFlags as Flags, PopKeyboardEnhancementFlags,
            PushKeyboardEnhancementFlags,
        };
        if enabled {
            crossterm::execute!(
                io::stdout(),
                PushKeyboardEnhancementFlags(
                    Flags::DISAMBIGUATE_ESCAPE_CODES
                        | Flags::REPORT_EVENT_TYPES
                        | Flags::REPORT_ALTERNATE_KEYS
                        | Flags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
                )
            )?;
        } else {
            crossterm::execute!(io::stdout(), PopKeyboardEnhancementFlags)?;
        }
    }
    let paste = if enabled {
        crossterm::execute!(io::stdout(), EnableFocusChange, EnableBracketedPaste)
    } else {
        crossterm::execute!(io::stdout(), DisableFocusChange, DisableBracketedPaste)
    };
    match paste {
        Err(err) if err.kind() == io::ErrorKind::Unsupported => Ok(()),
        result => result,
    }
}

// Keep Git's real stdin and controlling terminal available to credential helpers
// and hooks. Reserve the footer for direct tty prompts and echoed input.
struct PromptRegion;
impl PromptRegion {
    fn available(body: ratatui::layout::Rect) -> bool {
        #[cfg(windows)]
        if !crossterm::ansi_support::supports_ansi() {
            return false;
        }
        body.height >= 2
    }
    fn enter(body: ratatui::layout::Rect) -> io::Result<Self> {
        let mut tty = io::stdout().lock();
        let bottom = body.bottom();
        let top = body.y + 1;
        write!(tty, "\x1b[{top};{bottom}r\x1b[{top};1H\x1b[J")?;
        tty.flush()?;
        Ok(Self)
    }
}
impl Drop for PromptRegion {
    fn drop(&mut self) {
        let mut tty = io::stdout().lock();
        let _ = tty.write_all(b"\x1b[r");
        let _ = tty.flush();
    }
}

fn run_foreground(app: &mut App, terminal: &mut ratatui::DefaultTerminal) -> Result<()> {
    if app.pending_branch.is_none()
        && app.changes.pending_stash.is_none()
        && app.changes.pending_commit.is_none()
        && app.changes.pending_editor.is_none()
    {
        return Ok(());
    }
    // Stop reading keys until the foreground command releases the terminal.
    let frame = terminal.draw(|f| {
        ui::draw(f, app);
    })?;
    let [_, _, _, panel, footer] = ui::regions(frame.area, app);
    let mut repo = app.repo.clone();
    terminal.show_cursor()?;
    input_mode(false)?;
    let region = if app.changes.pending_editor.is_none()
        && app.console.open
        && panel.height >= 3
        && PromptRegion::available(footer)
    {
        crossterm::terminal::disable_raw_mode()?;
        repo.console.output = WriteOutput::Panel(std::sync::Arc::new(std::sync::Mutex::new(
            ui::LiveConsole::new(panel),
        )));
        Some(PromptRegion::enter(footer)?)
    } else {
        ratatui::try_restore()?;
        repo.console.output = WriteOutput::Terminal;
        None
    };
    if let Some(path) = app.changes.pending_editor.take() {
        if let Err(error) = editor::open(&repo, &path) {
            app.popup = Some(app::Popup::ChangeError(crate::error_message(error)));
        }
        app.read_status();
    } else if let Some(dialog) = app.pending_branch.take() {
        let outcome = dialog.operation.run(&repo);
        app.finish_branch(dialog, outcome);
    } else if let Some(op) = app.changes.pending_stash.take() {
        app.finish_stash(op.run(&repo));
    } else if let Some(op) = app.changes.pending_commit.take() {
        let outcome = op.commit(&repo);
        app.finish_change(op, outcome);
    }
    drop(region);
    crossterm::terminal::enable_raw_mode()?;
    if matches!(repo.console.output, WriteOutput::Terminal) {
        crossterm::execute!(io::stdout(), crossterm::terminal::EnterAlternateScreen)?;
    }
    crossterm::execute!(
        io::stdout(),
        crossterm::terminal::Clear(crossterm::terminal::ClearType::All)
    )?;
    *terminal = ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(io::stdout()))?;
    input_mode(true)?;
    Ok(())
}

fn run() -> Result<()> {
    if let Some(arg) = std::env::args_os().nth(1) {
        if arg == "--help" || arg == "-h" {
            println!(
                "GitaRus · Git terminal client

Usage: gitarus

Open the current Git working tree or set up a new repository in this folder.
Tab switches views, F1 opens actions, and v toggles Console output.
Enter opens a pane or selection and Esc returns.

In Changes, x marks a file, x x marks the section, Space stages or unstages,
and r reviews a revert. Use e to edit, c to commit, p to push, or s to pull
with rebase. Open F1 to amend the last commit, ignore an untracked path,
stash changes or view stashes. Tab toggles untracked files when saving.
In the stash list, Enter inspects files and F1 offers Apply, Pop and Drop.

In History, 1 focuses branches, 2 the graph, and 3 commit details. Use b and
d to toggle the side panels, or g on a branch to go to its tip.
On a commit, F1 offers detached checkout, creating a branch here,
cherry-pick and revert. Review the revert message before committing.
Reset to an earlier commit with Soft, Mixed or Hard. Hard asks twice.
If Git pauses, open F1 in Changes to continue, skip or abort.

Use F1 in either branch tree to rename a local branch. F1 also offers Copy
for the selected branch name, full commit hash or repository-relative path."
            );
            return Ok(());
        }
        anyhow::bail!(
            "Unknown argument {}. Run gitarus --help for usage.",
            arg.to_string_lossy()
        );
    }
    let dir = std::env::current_dir()?;
    let repo = git::Repo::find(&dir)?;
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        if repo.is_some() {
            "GitaRus needs an interactive terminal."
        } else {
            "No Git repository found. Run GitaRus in an interactive terminal to create one."
        }
    );
    let mut terminal = ratatui::try_init()?;
    let restore_terminal = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = input_mode(false);
        restore_terminal(info);
    }));
    let result = (|| -> Result<()> {
        input_mode(true)?;
        let (tx, rx) = mpsc::channel();
        let mut app = if let Some(repo) = repo {
            App::new(repo, tx.clone())
        } else {
            let Some(app) = startup::run(&dir, &mut terminal, &tx)? else {
                return Ok(());
            };
            app
        };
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
            let mut offset = 0;
            terminal.draw(|f| offset = ui::draw(f, &app))?;
            app.console.offset = offset;
            let first = app.next_message(&rx)?;
            for msg in std::iter::once(first).chain(rx.try_iter()).take(128) {
                match msg {
                    Msg::Input(event) => {
                        match event? {
                            Event::Key(key) => app.key(key),
                            Event::Paste(value) => app.paste(&value),
                            Event::FocusGained
                                if app.view == app::View::Changes && app.popup.is_none() =>
                            {
                                app.read_status()
                            }
                            _ => {}
                        }
                        run_foreground(&mut app, &mut terminal)?;
                        if !app.quit && !app.changes.index_busy {
                            read_next.send(())?;
                        }
                        // Paint the result of a key before accepting another confirmation.
                        break;
                    }
                    done @ (Msg::Index(..) | Msg::StageWarning(..) | Msg::RevertReview(..)) => {
                        app.update(done);
                        read_next.send(())?;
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
    let modes = input_mode(false);
    ratatui::try_restore()?;
    modes?;
    result
}

fn error_message(error: anyhow::Error) -> String {
    format!("{error:#}")
}

fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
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
