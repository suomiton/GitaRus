use crate::git::{Repo, label, path};
use crate::process::{GitCommand, Job, run_write};
use anyhow::{Result, ensure};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

#[derive(Clone, PartialEq, Eq)]
pub struct PendingRebase {
    branch: OsString,
    original: String,
    onto: String,
    head: Vec<u8>,
    step: String,
    pub commit: Option<String>,
}

impl PendingRebase {
    pub fn local_branch(&self) -> Option<&OsStr> {
        Path::new(&self.branch)
            .strip_prefix("refs/heads")
            .ok()
            .map(Path::as_os_str)
    }

    pub fn progress(&self) -> String {
        let branch = self
            .local_branch()
            .map_or_else(|| "detached HEAD".into(), |b| label(&b.to_string_lossy()));
        match &self.commit {
            Some(commit) => format!("Rebasing {branch} · {}", &commit[..8]),
            None => format!("Rebasing {branch}"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RebaseAction {
    Continue,
    Skip,
    Abort,
}

impl RebaseAction {
    pub fn title(self) -> &'static str {
        match self {
            Self::Continue => "Continue rebase",
            Self::Skip => "Skip this commit",
            Self::Abort => "Abort rebase",
        }
    }
    pub fn description(self, state: &PendingRebase) -> String {
        match self {
            Self::Continue => {
                "Continue rebasing with the staged resolution and prepared commit message?".into()
            }
            Self::Skip => format!(
                "Skip {} and discard its changes and conflict resolutions?",
                state
                    .commit
                    .as_deref()
                    .and_then(|s| s.get(..8))
                    .unwrap_or("this commit")
            ),
            Self::Abort => {
                "Return to the pre-rebase branch and discard the rebase resolutions?".into()
            }
        }
    }
    pub fn run(self, repo: &Repo, expected: &PendingRebase) -> Result<()> {
        ensure!(
            repo.pending_rebase(&Job::default())?.as_ref() == Some(expected),
            "The pending rebase changed. Review the current step again."
        );
        let flag = match self {
            Self::Continue => "--continue",
            Self::Skip => "--skip",
            Self::Abort => "--abort",
        };
        let mut cmd = repo.cmd(&["rebase", flag]);
        cmd.env("GIT_EDITOR", ":");
        repo.run_rebase_step(cmd)
    }
}

impl Repo {
    pub fn pending_rebase(&self, job: &Job) -> Result<Option<PendingRebase>> {
        let merge_dir = self.git_dir.join("rebase-merge");
        let apply_dir = self.git_dir.join("rebase-apply");
        let (dir, step_file) = if merge_dir.join("head-name").try_exists()? {
            (merge_dir, "msgnum")
        } else if apply_dir.join("rebasing").try_exists()? {
            // git am also uses rebase-apply, but only a rebase writes "rebasing".
            (apply_dir, "next")
        } else {
            return Ok(None);
        };
        let branch = fs::read(dir.join("head-name"))?;
        let branch = path(branch.strip_suffix(b"\n").unwrap_or(&branch)).into_os_string();
        let head = job.bytes(self.cmd(&["rev-parse", "--verify", "HEAD"]))?;
        let stopped = job.bytes_with_codes(
            self.cmd(&["rev-parse", "--verify", "--quiet", "REBASE_HEAD"]),
            &[0, 1],
        )?;
        let commit = String::from_utf8(stopped)?.trim().to_owned();
        Ok(Some(PendingRebase {
            branch,
            original: fs::read_to_string(dir.join("orig-head"))?,
            onto: fs::read_to_string(dir.join("onto"))?,
            head,
            step: fs::read_to_string(dir.join(step_file))?,
            commit: (!commit.is_empty()).then_some(commit),
        }))
    }

    pub fn run_rebase_step(&self, cmd: GitCommand) -> Result<()> {
        if let Err(error) = run_write(cmd) {
            if self.pending_rebase(&Job::default())?.is_some() {
                return Err(error.context("Rebase paused. Resolve conflicts and stage the files in Changes. Press F1 to continue, skip this commit, or abort."));
            }
            return Err(error);
        }
        Ok(())
    }
}
