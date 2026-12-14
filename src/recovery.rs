use crate::git::{Repo, Status};
use crate::process::{GitCommand, Job, run_write};
use anyhow::{Result, ensure};
use std::fs;
use std::path::Path;

#[derive(Clone, PartialEq, Eq)]
pub struct Sequence {
    command: &'static str,
    head: Vec<u8>,
    step: Vec<u8>,
}

fn read_optional(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

impl Repo {
    pub fn pending_sequence(&self, job: &Job) -> Result<Option<Sequence>> {
        let dir = &self.git_dir;
        let (command, step) = if let Some(oid) = read_optional(&dir.join("CHERRY_PICK_HEAD"))? {
            ("cherry-pick", oid)
        } else if let Some(oid) = read_optional(&dir.join("REVERT_HEAD"))? {
            ("revert", oid)
        } else if dir.join("rebase-apply/applying").try_exists()? {
            let next = fs::read(dir.join("rebase-apply/next"))?;
            let mut hash = self.cmd(&["hash-object", "--"]);
            hash.arg(dir.join("rebase-apply/patch"));
            ("am", [next, job.bytes(hash)?].concat())
        } else if let Some(todo) = read_optional(&dir.join("sequencer/todo"))? {
            let command = match todo.split(|b| b.is_ascii_whitespace()).next() {
                Some(b"pick") => "cherry-pick",
                Some(b"revert") => "revert",
                _ => return Ok(None),
            };
            (command, todo)
        } else {
            return Ok(None);
        };
        let head = job.bytes(self.cmd(&["rev-parse", "--revs-only", "HEAD"]))?;
        let branch = job.bytes_with_codes(self.cmd(&["symbolic-ref", "-q", "HEAD"]), &[0, 1])?;
        Ok(Some(Sequence {
            command,
            head: [head, branch].concat(),
            step,
        }))
    }

    pub fn run_integration_step(&self, cmd: GitCommand) -> Result<()> {
        run_write(cmd).map_err(|error| {
            if let Ok(status) = self.status(&Job::default())
                && let Some(name) = status.operation_name()
            {
                return error.context(format!("{} paused. Resolve conflicts and stage the files in Changes. Press F1 for recovery actions.", match name {
                    "rebase" => "Rebase", "merge" => "Merge", other => other
                }));
            }
            error
        })
    }
}

impl Status {
    pub fn operation_name(&self) -> Option<&'static str> {
        if self.pending_rebase.is_some() {
            Some("rebase")
        } else if self.pending_merge.is_some() {
            Some("merge")
        } else {
            self.sequence.as_ref().map(|s| s.command)
        }
    }

    pub fn require_idle(&self) -> Result<()> {
        if let Some(name) = self.operation_name() {
            anyhow::bail!("Use F1 → Continue {name} or abort the current operation first.");
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub enum Step {
    Continue,
    Skip,
    Abort,
}

impl Step {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Continue => "Continue",
            Self::Skip => "Skip",
            Self::Abort => "Abort",
        }
    }
}

impl Sequence {
    pub fn title(&self, step: Step) -> String {
        format!("{} {}", step.verb(), self.command)
    }

    pub fn description(&self, step: Step) -> String {
        match step {
            Step::Continue => format!(
                "Continue {} with the staged resolution and prepared message?",
                self.command
            ),
            Step::Skip => format!(
                "Skip this {} step and discard its conflict resolutions?",
                self.command
            ),
            Step::Abort => format!(
                "Abort {} and discard its conflict resolutions?",
                self.command
            ),
        }
    }

    pub fn run(&self, repo: &Repo, step: Step) -> Result<()> {
        ensure!(
            repo.pending_sequence(&Job::default())?.as_ref() == Some(self),
            "The pending {} changed. Review the current step again.",
            self.command
        );
        let flag = match step {
            Step::Continue => "--continue",
            Step::Skip => "--skip",
            Step::Abort => "--abort",
        };
        let mut cmd = repo.cmd(&[self.command, flag]);
        cmd.env("GIT_EDITOR", ":");
        repo.run_integration_step(cmd)
    }
}
