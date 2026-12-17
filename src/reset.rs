use crate::branches::Branch;
use crate::git::{Commit, Repo};
use crate::process::{Job, checked, run_write};
use anyhow::{Context, Result, ensure};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

impl ResetMode {
    pub const MODES: [Self; 3] = [Self::Soft, Self::Mixed, Self::Hard];

    pub fn name(self) -> &'static str {
        match self {
            Self::Soft => "Soft reset",
            Self::Mixed => "Mixed reset",
            Self::Hard => "Hard reset",
        }
    }
}

#[derive(Clone)]
pub struct BranchReset {
    pub current: Branch,
    pub target: Commit,
    pub mode: ResetMode,
}

impl BranchReset {
    pub fn description(&self) -> String {
        format!(
            "Move HEAD {} → {} · {}",
            &self.current.oid[..8],
            &self.target.id[..8],
            self.current.display()
        )
    }

    pub fn run(&self, repo: &Repo) -> Result<()> {
        let status = repo.status(&Job::default())?;
        status.require_idle()?;
        ensure!(
            self.current.remote.is_none()
                && status.local_branch.as_ref() == Some(&self.current.name)
                && !status.unborn
                && checked(repo.cmd(&["rev-parse", "--verify", "HEAD"]))?.strip_suffix(b"\n")
                    == Some(self.current.oid.as_bytes()),
            "The checked-out branch or its tip changed. Review History again."
        );
        ensure!(
            self.current.oid != self.target.id,
            "The selected commit is already the branch tip."
        );
        let mut ancestor = repo.cmd(&["merge-base", "--is-ancestor"]);
        ancestor.args([&self.target.id, &self.current.oid]);
        checked(ancestor).context("The selected commit must be an ancestor of the branch tip")?;
        let mode = match self.mode {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        };
        let mut command = repo.cmd(&["reset", mode]);
        command.arg(&self.target.id).arg("--");
        run_write(command)
    }
}
