use crate::app::{App, Msg, Popup};
use crate::console::Console;
use crate::git::{Repo, trim_lf};
use crate::input::TextInput;
use crate::process::{GitCommand, Job, run_write};
use anyhow::{Context, Result, ensure};
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use std::path::Path;
use std::sync::mpsc::Sender;

pub struct Setup<'a> {
    pub dir: &'a Path,
    pub fields: [TextInput; 4],
    // None is the invitation. The row after the fields submits the form.
    pub selected: Option<usize>,
    pub error: Option<String>,
}

#[derive(PartialEq, Eq, Debug)]
pub enum Action {
    Stay,
    Quit,
    Create,
}

impl<'a> Setup<'a> {
    pub fn new(dir: &'a Path) -> Result<Self> {
        let mut cmd = GitCommand::new(&Console::default());
        cmd.current_dir(dir)
            .args(["config", "--default", "main", "--get", "init.defaultBranch"]);
        let branch = Job::default().bytes(cmd)?;
        let mut fields: [TextInput; 4] = Default::default();
        fields[0] = String::from_utf8_lossy(trim_lf(&branch))
            .into_owned()
            .into();
        Ok(Self {
            dir,
            fields,
            selected: None,
            error: None,
        })
    }

    pub fn handle(&mut self, event: Event) -> Action {
        use KeyCode::*;
        let key = match event {
            Event::Paste(value) => {
                if let Some(input) = self.selected.and_then(|i| self.fields.get_mut(i)) {
                    input.insert(
                        &value
                            .chars()
                            .filter(|c| !c.is_control())
                            .collect::<String>(),
                    );
                    self.error = None;
                }
                return Action::Stay;
            }
            Event::Key(key) if key.kind != KeyEventKind::Release => key,
            _ => return Action::Stay,
        };
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == Char('c') {
            return Action::Quit;
        }
        if key.kind == KeyEventKind::Repeat && matches!(key.code, Enter | Esc | Tab | BackTab) {
            return Action::Stay;
        }
        if matches!(key.code, Char(_)) && !key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
        {
            return Action::Stay;
        }
        let Some(row) = self.selected else {
            match key.code {
                Enter | Char('y' | 'Y') => self.selected = Some(0),
                Esc | Char('n' | 'N' | 'q') => return Action::Quit,
                _ => {}
            }
            return Action::Stay;
        };
        let submit = self.fields.len();
        match key.code {
            Esc => self.selected = None,
            Enter if row == submit => return Action::Create,
            Enter | Tab | Down => self.selected = Some((row + 1) % (submit + 1)),
            BackTab | Up => self.selected = Some(row.checked_sub(1).unwrap_or(submit)),
            code if row < submit => self.fields[row].key(code),
            _ => return Action::Stay,
        }
        self.error = None;
        Action::Stay
    }

    pub fn create(&mut self, tx: Sender<Msg>) -> Result<App> {
        let branch = &self.fields[0].value;
        let console = Console::default();
        let mut check = GitCommand::new(&console);
        check
            .current_dir(self.dir)
            .args(["check-ref-format", "--branch"])
            .arg(branch);
        if branch.is_empty() || Job::default().bytes(check).is_err() {
            self.selected = Some(0);
            anyhow::bail!("Enter a valid initial branch name.");
        }
        // Discovery may have changed while the user was filling out the form.
        ensure!(
            Repo::find(self.dir)?.is_none(),
            "A repository already exists. Restart GitaRus to open it."
        );
        let mut init = GitCommand::new(&console);
        init.current_dir(self.dir)
            .args(["init", "--initial-branch", branch.as_str()]);
        run_write(init).context("Could not initialize the repository")?;
        let mut repo =
            Repo::discover(self.dir).context("Repository created but could not be opened")?;
        repo.console = console;
        let settings = self.configure(&repo);
        let mut app = App::new(repo, tx);
        match settings {
            Ok(message) => app.notice = Some(message.into()),
            Err(error) => {
                app.popup = Some(Popup::ChangeError(format!(
                    "Repository created. Setup stopped while applying local settings.\n{error:#}"
                )));
            }
        }
        Ok(app)
    }

    fn configure(&self, repo: &Repo) -> Result<&'static str> {
        let [_, name, email, origin] = &self.fields;
        for (key, input) in [("user.name", name), ("user.email", email)] {
            let value = input.value.trim();
            if !value.is_empty() {
                run_write(repo.cmd(&["config", "--local", "--", key, value]))
                    .with_context(|| format!("Could not set {key}"))?;
            }
        }
        let url = origin.value.trim();
        if url.is_empty() {
            return Ok("Repository created");
        }
        run_write(repo.cmd(&["remote", "add", "--", "origin", url]))
            .context("Could not add origin")?;
        Ok("Repository created · origin added")
    }
}

// Read startup events before the main app starts its input thread.
pub fn run(
    dir: &Path,
    terminal: &mut ratatui::DefaultTerminal,
    tx: &Sender<Msg>,
) -> Result<Option<App>> {
    let mut setup = Setup::new(dir)?;
    loop {
        let window = crate::ui::Window::draw(terminal, true, |f| crate::ui::draw_setup(f, &setup))?;
        let Some(input) = window.input(window.read()?) else {
            continue;
        };
        match setup.handle(input) {
            Action::Stay => {}
            Action::Quit => return Ok(None),
            Action::Create => match setup.create(tx.clone()) {
                Ok(app) => return Ok(Some(app)),
                Err(error) => setup.error = Some(crate::error_message(error)),
            },
        }
    }
}
