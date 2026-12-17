use crate::git::{Repo, Side, Status, label, path, trim_lf};
use crate::process::{GitCommand, Job, run_write};
use anyhow::{Result, ensure};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, PartialEq, Eq)]
pub struct Sequence {
    command: &'static str,
    head: Vec<u8>,
    step: Vec<u8>,
    todo: Option<Arc<[u8]>>,
    delta: Arc<[u8]>,
    prepared: Option<Arc<PreparedMessage>>,
}

#[derive(PartialEq, Eq)]
struct PreparedMessage {
    message: String,
    message_id: Vec<u8>,
}

impl PreparedMessage {
    fn read(repo: &Repo, job: &Job) -> Result<Option<Self>> {
        let path = repo.git_dir.join("MERGE_MSG");
        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        // Bound what we show, but also detect edits beyond the preview.
        const LIMIT: usize = 4096;
        let mut bytes = Vec::new();
        file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
        let mut preview = &bytes[..bytes.len().min(LIMIT)];
        if bytes.len() > LIMIT
            && let Err(error) = std::str::from_utf8(preview)
            && error.error_len().is_none()
        {
            preview = &preview[..error.valid_up_to()];
        }
        let mut message = String::from_utf8_lossy(preview)
            .trim_end()
            .lines()
            .map(|line| label(&line.replace('\t', "    ")))
            .collect::<Vec<_>>()
            .join("\n");
        let message_id = if bytes.len() > LIMIT {
            message.push_str("\n… Message preview truncated");
            let mut hash = repo.cmd(&["hash-object", "--"]);
            hash.arg(path);
            job.bytes(hash)?
        } else {
            bytes
        };
        Ok(Some(Self {
            message,
            message_id,
        }))
    }
}

fn read_optional(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

impl Repo {
    // Pseudorefs may live in reftable. Check the exact name so a branch
    // called REVERT_HEAD cannot masquerade as an interrupted operation.
    fn sequence_ref(&self, job: &Job, name: &str) -> Result<Option<Vec<u8>>> {
        let reference = job.bytes_with_codes(
            self.cmd(&[
                "rev-parse",
                "--verify",
                "--quiet",
                "--symbolic-full-name",
                name,
            ]),
            &[0, 1],
        )?;
        if trim_lf(&reference) != name.as_bytes() {
            return Ok(None);
        }
        Ok(Some(job.bytes(self.cmd(&[
            "rev-parse",
            "--verify",
            name,
        ]))?))
    }

    pub fn pending_sequence(&self, job: &Job) -> Result<Option<Sequence>> {
        let dir = &self.git_dir;
        let todo = read_optional(&dir.join("sequencer/todo"))?;
        let (command, step) = if let Some(oid) = self.sequence_ref(job, "CHERRY_PICK_HEAD")? {
            ("cherry-pick", oid)
        } else if let Some(oid) = self.sequence_ref(job, "REVERT_HEAD")? {
            ("revert", oid)
        } else if dir.join("rebase-apply/applying").try_exists()? {
            let next = fs::read(dir.join("rebase-apply/next"))?;
            let mut hash = self.cmd(&["hash-object", "--"]);
            hash.arg(dir.join("rebase-apply/patch"));
            ("am", [next, job.bytes(hash)?].concat())
        } else if let Some(todo) = &todo {
            let command = match todo.split(|b| b.is_ascii_whitespace()).next() {
                Some(b"pick") => "cherry-pick",
                Some(b"revert") => "revert",
                _ => return Ok(None),
            };
            (command, Vec::new())
        } else {
            return Ok(None);
        };
        let head = job.bytes(self.cmd(&["rev-parse", "--revs-only", "HEAD"]))?;
        let branch = job.bytes_with_codes(self.cmd(&["symbolic-ref", "-q", "HEAD"]), &[0, 1])?;
        let prepared = if !step.is_empty() && command != "am" {
            PreparedMessage::read(self, job)?.map(Arc::new)
        } else {
            None
        };
        Ok(Some(Sequence {
            command,
            head: [head, branch].concat(),
            step,
            todo: todo.map(Arc::from),
            delta: self.staged_delta(job, None)?.into(),
            prepared,
        }))
    }

    pub fn run_integration_step(&self, cmd: GitCommand) -> Result<()> {
        run_write(cmd).map_err(|error| {
            if let Ok(status) = self.status(&Job::default())
                && let Some(name) = status.operation_name()
            {
                let title = match name {
                    "rebase" => "Rebase",
                    "merge" => "Merge",
                    "cherry-pick" => "Cherry-pick",
                    "revert" => "Revert",
                    other => other,
                };
                let hint = if !status.section(Side::Conflicted).is_empty() {
                    "Resolve conflicts and stage the files in Changes. Press F1 for recovery actions."
                } else if status.sequence.as_ref().is_some_and(Sequence::between_steps) {
                    "Git stopped between steps. Save local edits and review the remaining commits before resuming the series."
                } else if status.sequence.as_ref().is_some_and(Sequence::empty_single_pick)
                    && status.files.is_empty() {
                    "Nothing is staged. Use F1 in Changes to skip this step or abort."
                } else {
                    "Review Changes and press F1 for recovery actions."
                };
                return error.context(Paused(format!("{title} paused. {hint}")));
            }
            error
        })
    }
}

#[derive(Debug)]
pub struct Paused(String);

impl std::fmt::Display for Paused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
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

#[derive(Clone, Copy, PartialEq, Eq)]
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
    fn between_steps(&self) -> bool {
        self.todo.is_some() && self.step.is_empty()
    }

    pub fn empty_revert(&self, id: &str) -> bool {
        self.reverts(id) && self.todo.is_none() && self.delta.is_empty()
    }

    fn empty_single_pick(&self) -> bool {
        self.command == "cherry-pick"
            && self.todo.is_none()
            && !self.step.is_empty()
            && self.delta.is_empty()
    }

    pub fn reverts(&self, oid: &str) -> bool {
        self.command == "revert" && trim_lf(&self.step) == oid.as_bytes()
    }

    pub fn revert_message(&self) -> Option<&str> {
        if self.command != "revert" {
            return None;
        }
        Some(&self.prepared.as_ref()?.message)
    }

    pub fn title(&self, step: Step) -> String {
        format!("{} {}", step.verb(), self.command)
    }

    pub fn description(&self, step: Step) -> String {
        let mut lines = Vec::new();
        if let Some(todo) = &self.todo {
            lines.push(
                match step {
                    Step::Continue if self.between_steps() => {
                        "No active commit. Continue could drop the first listed step. Save your changes and inspect the series with Git."
                    }
                    Step::Continue => {
                        "Git will continue the whole series and may commit all remaining steps."
                    }
                    Step::Skip => "Git will drop the current step and run the rest of the series.",
                    Step::Abort => "Git will undo the entire series, including completed steps.",
                }
                .into(),
            );
            lines.extend(String::from_utf8_lossy(todo).lines().map(label));
            lines.push(String::new());
        }
        if step == Step::Continue {
            if let Some(message) = self.revert_message() {
                lines.push(message.to_owned());
            } else if self.todo.is_none() {
                lines.push(format!(
                    "Continue {} with the staged resolution and prepared message?",
                    self.command
                ));
            }
        } else {
            lines.push(format!(
                "{} {} and discard all staged changes and conflict resolutions?",
                step.verb(),
                self.command
            ));
        }

        // --raw -z --no-renames gives one metadata record and one literal
        // path per change. A staged addition can be removed from disk.
        if !self.delta.is_empty() {
            lines.push(String::new());
            let mut fields = self.delta.split(|&b| b == 0);
            while let (Some(meta), Some(name)) = (fields.next(), fields.next()) {
                let effect = match (step, meta.last()) {
                    (Step::Continue, _) => "Commit",
                    (_, Some(b'A')) => "Delete from disk",
                    (_, Some(b'D')) => "Restore",
                    _ => "Discard edits",
                };
                lines.push(format!(
                    "{effect}  {}",
                    label(&path(name).to_string_lossy())
                ));
            }
        }
        lines.join("\n")
    }

    // --continue strips every line starting with '#', including ticket
    // numbers. Use the prepared message (including edits and -x trailers)
    // without Git's appended conflict list. CHERRY_PICK_HEAD supplies the
    // original author to git commit. Keep stdin available to hooks.
    fn pick_message(&self, repo: &Repo, job: &Job) -> Result<Option<tempfile::NamedTempFile>> {
        if self.command != "cherry-pick" || self.step.is_empty() || self.prepared.is_none() {
            return Ok(None);
        }
        let prepared = fs::read(repo.git_dir.join("MERGE_MSG"))?;
        let mut message = prepared.as_slice();
        const CONFLICTS: &[u8] = b"\n\n# Conflicts:\n";
        if let Some(pos) = message
            .windows(CONFLICTS.len())
            .rposition(|w| w == CONFLICTS)
            && message[pos + CONFLICTS.len()..]
                .split(|&b| b == b'\n')
                .all(|line| line.is_empty() || line.starts_with(b"#\t"))
        {
            message = &message[..pos + 1];
        }
        if !message
            .split(|&b| b == b'\n')
            .any(|line| line.starts_with(b"#"))
        {
            return Ok(None);
        }
        let comment =
            job.bytes(repo.cmd(&["config", "--default", "#", "--get", "core.commentChar"]))?;
        if trim_lf(&comment) != b"#" {
            return Ok(None);
        }
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(message)?;
        Ok(Some(file))
    }

    pub fn run(&self, repo: &Repo, step: Step) -> Result<()> {
        let job = Job::default();
        ensure!(
            step != Step::Continue || !self.between_steps(),
            "Git stopped between steps. Continue could drop the first queued commit. Save local edits and inspect the series with Git."
        );
        let message = if step == Step::Continue {
            self.pick_message(repo, &job)?
        } else {
            None
        };
        ensure!(
            repo.pending_sequence(&job)?.as_ref() == Some(self),
            "The pending {} changed. Review the current step again.",
            self.command
        );
        if let Some(file) = message {
            let mut cmd = repo.cmd(&["commit", "--cleanup=verbatim", "-F"]);
            cmd.arg(file.path());
            repo.run_integration_step(cmd)?;
            if self.todo.is_none() {
                return Ok(());
            }
            // A commit hook may have changed the plan or staged more work.
            // Only advance the exact series whose first step we just committed.
            ensure!(
                repo.pending_sequence(&job)?.is_some_and(|next| {
                    next.command == self.command
                        && next.todo == self.todo
                        && next.between_steps()
                        && next.delta.is_empty()
                }),
                "The pick was committed, but the queue or index changed. Review Changes before resuming."
            );
        }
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
