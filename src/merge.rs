use crate::branches::Branch;
use crate::git::{Repo, label};
use crate::process::{Job, checked, run_write};
use anyhow::{Context, Result, ensure};

#[derive(Clone)]
pub struct Merge {
    pub source: Branch,
    pub destination: Branch,
}

impl Merge {
    pub fn description(&self) -> String {
        format!(
            "Merge {} into {}",
            self.source.display(),
            self.destination.display()
        )
    }

    pub fn preview(&self, repo: &Repo, job: &Job) -> Result<Vec<String>> {
        let range = format!("{}...{}", self.destination.oid, self.source.oid);
        let mut count = repo.cmd(&["rev-list", "--left-right", "--count"]);
        count.arg(range).arg("--");
        let counts = String::from_utf8(job.bytes(count)?)?;
        let (left, right) = counts
            .trim()
            .split_once('\t')
            .context("Incomplete Git revision counts")?;
        let incoming = right.parse::<usize>()?;
        if incoming == 0 {
            return Ok(vec!["Already up to date".into()]);
        }
        let kind = if left == "0" {
            "Fast-forward possible"
        } else {
            "Branches have diverged"
        };
        let noun = if incoming == 1 { "commit" } else { "commits" };
        let mut lines = vec![format!("{kind} · {incoming} incoming {noun}")];
        let mut log = repo.cmd(&[
            "log",
            "--max-count=5",
            "--format=%h %s",
            "--no-decorate",
            "--no-notes",
        ]);
        log.arg(format!("{}..{}", self.destination.oid, self.source.oid))
            .arg("--");
        let commits = job.bytes(log)?;
        lines.extend(String::from_utf8_lossy(&commits).lines().map(label));
        if incoming > 5 {
            lines.push(format!("… and {} more", incoming - 5));
        }
        Ok(lines)
    }

    pub fn run(&self, repo: &Repo) -> Result<()> {
        let head = checked(repo.cmd(&["symbolic-ref", "--quiet", "HEAD"]))
            .context("Check out a local branch before merging")?;
        ensure!(
            head.strip_suffix(b"\n") == Some(self.destination.reference.as_encoded_bytes()),
            "The checked-out branch changed. Reopen Merge to review the destination."
        );
        for branch in [&self.source, &self.destination] {
            let mut verify = repo.cmd(&["rev-parse", "--verify"]);
            verify.arg(&branch.reference);
            ensure!(
                checked(verify)?.strip_suffix(b"\n") == Some(branch.oid.as_bytes()),
                "{} changed. Reopen Merge to review the new commits.",
                branch.display()
            );
        }
        ensure!(
            repo.pending_merge(&Job::default())?.is_none(),
            "Finish or abort the current merge first."
        );
        let mut cmd = repo.cmd(&["merge", "--no-edit", "-m"]);
        cmd.arg(self.description()).arg("--").arg(&self.source.oid);
        if let Err(error) = run_write(cmd) {
            if repo.pending_merge(&Job::default())?.is_some() {
                return Err(error.context("Merge paused. Resolve conflicted files and stage them in Changes, then choose Continue merge or Abort merge in F1."));
            }
            return Err(error);
        }
        Ok(())
    }
}
