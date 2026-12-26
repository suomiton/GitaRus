//! Clone a repository from the startup screen, then open it.
use crate::console::{Console, WriteOutput};
use crate::git::{Repo, label};
use crate::input::TextInput;
use crate::process::{GitCommand, run_write};
use crate::remotes::{STORED_CREDENTIALS, display};
use crate::url::{has_credentials, validate};
use anyhow::{Context, Result, bail, ensure};
use crossterm::event::KeyCode;
use std::cell::Cell;
use std::io::ErrorKind::NotFound;
use std::path::{Path, PathBuf};

pub const FIELDS: usize = 2;

#[derive(Default)]
pub struct CloneForm {
    pub source: TextInput,
    pub folder: TextInput,
    // The row after the fields opens the review.
    pub selected: usize,
    /// The reviewed clone. Nothing runs before it is confirmed.
    pub plan: Option<Plan>,
    // Stop suggesting a folder once the user edits it.
    named: bool,
}

#[derive(Clone, Debug)]
pub struct Plan {
    source: String,
    pub destination: PathBuf,
    exists: bool,
    /// Wrapped rows above the visible part of the review.
    pub scroll: Cell<u16>,
}

/// What a finished clone command left behind.
pub enum Outcome {
    Cloned(Repo),
    /// Git fetched the repository but could not finish, for example during
    /// checkout.
    Incomplete(Repo, anyhow::Error),
}

// Use the last part of the address, as git clone does. Parts that could still
// be credentials are covered with bullets and never suggested.
fn suggestion(source: &TextInput) -> String {
    let (left, right) = source.masked_parts(true);
    let shown = left + &right;
    let address = match shown.split_once("://") {
        Some((_, rest)) => match rest.split_once('/') {
            Some((_, path)) => path.split(['?', '#']).next().unwrap_or(""),
            None => "",
        },
        None => &shown,
    };
    let separator = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    let address = address.trim().trim_end_matches(separator);
    let address = address
        .strip_suffix(".git")
        .filter(|rest| rest.ends_with(separator))
        .unwrap_or(address)
        .trim_end_matches(separator);
    let name = address
        .rsplit(|c| separator(c) || c == ':')
        .next()
        .unwrap_or("");
    let name = name
        .strip_suffix(".git")
        .or_else(|| name.strip_suffix(".bundle"))
        .unwrap_or(name);
    if matches!(name, "." | ".." | "~") || name.contains('•') {
        return String::new();
    }
    name.to_owned()
}

// No shell runs, so expand the home folder here.
fn expand(value: &str) -> PathBuf {
    match value.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => std::env::home_dir()
            .map_or_else(
                || value.into(),
                |home| home.join(rest.trim_start_matches(['/', '\\'])),
            ),
        _ => value.into(),
    }
}

// Windows returns \\?\ paths, which Git does not accept as arguments. Convert
// them to the form Git for Windows itself uses.
#[cfg(any(windows, test))]
fn without_verbatim(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    if let Some(share) = rest.strip_prefix(r"UNC\") {
        return Some(format!(r"\\{share}"));
    }
    let drive = rest.starts_with(|c: char| c.is_ascii_alphabetic());
    (drive && rest[1..].starts_with(r":\")).then(|| rest.to_owned())
}

fn canonical(path: &Path) -> std::io::Result<PathBuf> {
    let resolved = path.canonicalize()?;
    #[cfg(windows)]
    let resolved = resolved
        .to_str()
        .and_then(without_verbatim)
        .map(PathBuf::from)
        .ok_or_else(|| std::io::Error::other("Git cannot use this path"))?;
    Ok(resolved)
}

// Follow links in the part that exists and keep the rest, so the review names
// the folder that Git will really use.
fn resolve(path: PathBuf) -> Result<PathBuf> {
    // Windows handles .. before it follows links.
    #[cfg(windows)]
    let path = std::path::absolute(path)?;
    let mut missing = Vec::new();
    let mut existing = path.as_path();
    loop {
        match canonical(existing) {
            Ok(mut resolved) => {
                resolved.extend(missing.iter().rev());
                return Ok(resolved);
            }
            Err(error) if error.kind() == NotFound && existing.symlink_metadata().is_err() => {
                missing.push(existing.file_name().context(
                    "Enter a path that starts in an existing folder, without .. after a missing one.",
                )?);
                existing = existing.parent().context("Enter a valid folder.")?;
            }
            Err(error) => {
                return Err(error).with_context(|| format!("Cannot use {}", existing.display()));
            }
        }
    }
}

// Git accepts a missing or empty folder. Returns whether it exists.
fn available(destination: &Path) -> Result<bool> {
    let name = || label(&destination.to_string_lossy());
    match std::fs::read_dir(destination) {
        Ok(mut entries) => {
            ensure!(
                entries.next().is_none(),
                "{} is not empty. Choose another folder.",
                name()
            );
            Ok(true)
        }
        Err(error) if error.kind() == NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("Cannot use {}", name())),
    }
}

impl CloneForm {
    pub fn paste(&mut self, value: &str) {
        let value: String = value.chars().filter(|c| !c.is_control()).collect();
        self.edit(|input| input.insert(&value));
    }

    fn edit(&mut self, change: impl FnOnce(&mut TextInput)) {
        match self.selected {
            0 => {
                change(&mut self.source);
                if !self.named {
                    self.folder = suggestion(&self.source).into();
                }
            }
            1 => {
                let before = self.folder.value.clone();
                change(&mut self.folder);
                // An emptied field takes suggestions again.
                self.named =
                    !self.folder.value.is_empty() && (self.named || self.folder.value != before);
            }
            _ => {}
        }
    }

    pub fn key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Tab | KeyCode::Down | KeyCode::Enter => {
                self.selected = (self.selected + 1) % (FIELDS + 1);
            }
            KeyCode::BackTab | KeyCode::Up => {
                self.selected = self.selected.checked_sub(1).unwrap_or(FIELDS);
            }
            code => self.edit(|input| input.key(code)),
        }
    }

    /// Check both fields without contacting the source or writing anything.
    pub fn review(&mut self, dir: &Path) -> Result<()> {
        self.selected = 0;
        let source = self.source.url()?;
        validate(source)?;
        let source = if source.starts_with('~') {
            expand(source)
                .into_os_string()
                .into_string()
                .ok()
                .context("Enter the full path of the source.")?
        } else {
            source.to_owned()
        };
        self.selected = 1;
        let folder = self.folder.value.trim();
        ensure!(!folder.is_empty(), "Enter a folder for the new repository.");
        let destination = resolve(dir.join(expand(folder)))?;
        let exists = available(&destination)?;
        self.selected = FIELDS;
        self.plan = Some(Plan {
            source,
            destination,
            exists,
            scroll: Cell::default(),
        });
        Ok(())
    }
}

impl Plan {
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!("Folder  {}", label(&self.destination.to_string_lossy())),
            if self.exists {
                "The folder exists and is empty.".into()
            } else {
                "Git creates this folder.".into()
            },
        ];
        if has_credentials(&self.source) {
            lines.push(STORED_CREDENTIALS.into());
        }
        // The address can be long, so keep it after everything else.
        lines.push(format!("Source  {}", display(&self.source)));
        lines
    }

    // Another program may have used the folder since the review, or replaced it
    // or one of its parents with a link or junction that leads elsewhere.
    fn verify(&self) -> Result<()> {
        let changed = "The destination changed. Review the clone again.";
        ensure!(
            resolve(self.destination.clone())? == self.destination,
            changed
        );
        ensure!(available(&self.destination)? == self.exists, changed);
        Ok(())
    }

    /// Run Git with the terminal, so it can ask for credentials or a host key.
    /// Leave cleanup to Git, which only removes what it created.
    pub fn run(&self, dir: &Path, output: WriteOutput) -> Result<Outcome> {
        self.verify()?;
        let mut console = Console::default();
        console.output = output;
        let mut cmd = GitCommand::new(&console);
        cmd.current_dir(dir)
            .args(["clone", "--progress", "--", &self.source])
            .arg(&self.destination);
        let cloned = run_write(cmd);
        // Transcript only from here on. The app has its own Console panel.
        console.output = WriteOutput::Transcript;
        let mut repo = match self.open() {
            Ok(repo) => repo,
            Err(error) => return Err(cloned.err().unwrap_or(error)),
        };
        repo.console = console;
        Ok(match cloned {
            Ok(()) => Outcome::Cloned(repo),
            Err(error) => Outcome::Incomplete(repo, error),
        })
    }

    // Git searches parent folders. Open only the repository made here.
    fn open(&self) -> Result<Repo> {
        if let Some(repo) = Repo::find(&self.destination)?
            && repo.root.canonicalize()? == self.destination.canonicalize()?
        {
            return Ok(repo);
        }
        bail!(
            "The clone finished, but {} has no working tree to open.",
            label(&self.destination.to_string_lossy())
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_take_the_form_git_accepts() {
        for (path, plain) in [
            (r"\\?\C:\work dir\repo", Some(r"C:\work dir\repo")),
            (r"\\?\C:\", Some(r"C:\")),
            (r"\\?\UNC\server\share\repo", Some(r"\\server\share\repo")),
            (r"\\?\Volume{0a1b}\repo", None),
            (r"\\?\ü:\repo", None),
            (r"\\?\", None),
            (r"C:\already\plain", None),
        ] {
            assert_eq!(without_verbatim(path).as_deref(), plain, "{path}");
        }
    }
}
