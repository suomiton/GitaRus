use crate::app::{App, Msg, Popup};
use crate::clone::{CloneForm, Outcome};
use crate::console::{Console, WriteOutput};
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
    /// The clone form, shown instead of the invitation.
    pub clone: Option<CloneForm>,
    pub error: Option<String>,
}

#[derive(PartialEq, Eq, Debug)]
pub enum Action {
    Stay,
    Quit,
    Create,
    Clone,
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
            clone: None,
            error: None,
        })
    }

    pub fn handle(&mut self, event: Event) -> Action {
        use KeyCode::*;
        let key = match event {
            Event::Paste(value) => {
                if let Some(form) = self.clone.as_mut().filter(|form| form.plan.is_none()) {
                    form.paste(&value);
                    self.error = None;
                } else if let Some(input) = self.selected.and_then(|i| self.fields.get_mut(i)) {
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
        if self.clone.is_some() {
            return self.clone_key(key.code);
        }
        let Some(row) = self.selected else {
            match key.code {
                Char('c' | 'C') => self.clone = Some(CloneForm::default()),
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

    fn clone_key(&mut self, code: KeyCode) -> Action {
        use KeyCode::*;
        let Some(form) = &mut self.clone else {
            return Action::Stay;
        };
        if let Some(plan) = &form.plan {
            let step = match code {
                Enter => return Action::Clone,
                Esc => {
                    form.plan = None;
                    return Action::Stay;
                }
                Up => -1,
                Down => 1,
                PageUp => -5,
                PageDown => 5,
                _ => 0,
            };
            let scroll = plan.scroll.get();
            plan.scroll.set(scroll.saturating_add_signed(step));
            return Action::Stay;
        }
        self.error = None;
        match code {
            Esc => self.clone = None,
            Enter if form.selected == crate::clone::FIELDS => {
                self.error = form.review(self.dir).err().map(crate::error_message);
            }
            code => form.key(code),
        }
        Action::Stay
    }

    /// Run the reviewed clone and open it. After a failure, return to the form
    /// with everything the user typed.
    pub fn clone(&mut self, tx: Sender<Msg>, output: WriteOutput) -> Result<App> {
        let plan = self
            .clone
            .as_mut()
            .and_then(|form| form.plan.take())
            .context("Review the clone first.")?;
        let (repo, error) = match plan.run(self.dir, output)? {
            Outcome::Cloned(repo) => (repo, None),
            Outcome::Incomplete(repo, error) => (repo, Some(error)),
        };
        let mut app = App::new(repo, tx);
        match error {
            Some(error) => {
                app.popup = Some(Popup::ChangeError(format!(
                    "Git created the repository but reported a problem.\n{error:#}"
                )));
            }
            None => app.notice = Some("Repository cloned".into()),
        }
        Ok(app)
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
        let origin = self.fields[3].url().and_then(|url| {
            if url.is_empty() {
                return Ok(());
            }
            crate::url::validate(url)
        });
        if let Err(error) = origin {
            self.selected = Some(3);
            return Err(error);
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
            Action::Clone => {
                let cloned = crate::with_terminal(terminal, || {
                    setup.clone(tx.clone(), WriteOutput::Terminal)
                })?;
                match cloned {
                    Ok(app) => return Ok(Some(app)),
                    Err(error) => setup.error = Some(crate::error_message(error)),
                }
            }
        }
    }
}
