use crate::branches::Branch;
use crate::git::{Repo, label};
use crate::process::{Job, checked, run_write};
use anyhow::{Context, Result, ensure};
use std::io::BufRead;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum IntegrationKind {
    Merge,
    Rebase,
}

#[derive(Clone)]
pub struct Integration {
    pub kind: IntegrationKind,
    pub selected: Branch,
    pub current: Branch,
}

impl Integration {
    pub fn title(&self) -> &'static str {
        match self.kind {
            IntegrationKind::Merge => "Merge branch",
            IntegrationKind::Rebase => "Rebase branch",
        }
    }

    pub fn description(&self) -> String {
        let selected = self.selected.display();
        let current = self.current.display();
        match self.kind {
            IntegrationKind::Merge => format!("Merge {selected} into {current}"),
            IntegrationKind::Rebase => format!("Rebase {current} onto {selected}"),
        }
    }

    pub fn preview(&self, repo: &Repo, job: &Job) -> Result<Vec<String>> {
        let range = format!("{}...{}", self.current.oid, self.selected.oid);
        let mut count = repo.cmd(&["rev-list", "--left-right", "--count"]);
        count.arg(range).arg("--");
        let counts = String::from_utf8(job.bytes(count)?)?;
        let (left, right) = counts
            .trim()
            .split_once('\t')
            .context("Incomplete Git revision counts")?;
        let (local, incoming) = (left.parse::<usize>()?, right.parse::<usize>()?);
        match self.kind {
            IntegrationKind::Merge => self.merge_preview(repo, job, local, incoming),
            IntegrationKind::Rebase => self.rebase_preview(repo, job, local, incoming),
        }
    }

    fn merge_preview(
        &self,
        repo: &Repo,
        job: &Job,
        local: usize,
        incoming: usize,
    ) -> Result<Vec<String>> {
        if incoming == 0 {
            return Ok(vec!["Already up to date".into()]);
        }
        let kind = if local == 0 {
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
        log.arg(format!("{}..{}", self.current.oid, self.selected.oid))
            .arg("--");
        lines.extend(String::from_utf8_lossy(&job.bytes(log)?).lines().map(label));
        if incoming > 5 {
            lines.push(format!("… and {} more", incoming - 5));
        }
        Ok(lines)
    }

    fn rebase_preview(
        &self,
        repo: &Repo,
        job: &Job,
        local: usize,
        incoming: usize,
    ) -> Result<Vec<String>> {
        if local == 0 {
            return Ok(vec![
                if incoming == 0 {
                    "Already up to date"
                } else {
                    "Fast-forward · no commits to replay"
                }
                .into(),
            ]);
        }
        let mut merges = repo.cmd(&["rev-list", "--merges", "--max-count=1"]);
        merges
            .arg(format!("{}..{}", self.selected.oid, self.current.oid))
            .arg("--");
        let flattens_merges = !job.bytes(merges)?.is_empty();
        if incoming == 0 && !flattens_merges {
            return Ok(vec!["Already up to date".into()]);
        }

        // Match a standard linear rebase: omit merge commits and patches already upstream.
        let mut log = repo.cmd(&[
            "log",
            "--right-only",
            "--cherry-pick",
            "--no-merges",
            "--reverse",
            "--topo-order",
            "--format=%h %s",
            "--no-decorate",
            "--no-notes",
        ]);
        log.arg(format!("{}...{}", self.selected.oid, self.current.oid))
            .arg("--");
        let (count, commits) = job.read(log, &[0], |mut reader| {
            let mut commits = Vec::new();
            let mut count = 0;
            let mut row = Vec::new();
            while reader.read_until(b'\n', &mut row)? != 0 {
                if count < 5 {
                    commits.push(label(&String::from_utf8_lossy(
                        row.strip_suffix(b"\n").unwrap_or(&row),
                    )));
                }
                count += 1;
                row.clear();
            }
            Ok(((count, commits), false))
        })?;
        let noun = if count == 1 { "commit" } else { "commits" };
        let mut lines = vec![format!("{count} {noun} expected to replay")];
        if count > 0 {
            lines.push("Replayed commits get new IDs.".into());
        } else {
            lines.push("Your branch will move to the selected base.".into());
        }
        if flattens_merges {
            lines.push("This linear rebase drops merge commits.".into());
        }
        lines.extend(commits);
        if count > 5 {
            lines.push(format!("… and {} more", count - 5));
        }
        Ok(lines)
    }

    pub fn run(&self, repo: &Repo) -> Result<()> {
        let job = Job::default();
        ensure!(
            repo.pending_rebase(&job)?.is_none(),
            "Finish or abort the current rebase first."
        );
        ensure!(
            repo.pending_merge(&job)?.is_none(),
            "Finish or abort the current merge first."
        );
        let head = checked(repo.cmd(&["symbolic-ref", "--quiet", "HEAD"]))
            .context("Check out a local branch first")?;
        ensure!(
            head.strip_suffix(b"\n") == Some(self.current.reference.as_encoded_bytes()),
            "The checked-out branch changed. Review the branches again."
        );
        for branch in [&self.selected, &self.current] {
            let mut verify = repo.cmd(&["rev-parse", "--verify"]);
            verify.arg(&branch.reference);
            ensure!(
                checked(verify)?.strip_suffix(b"\n") == Some(branch.oid.as_bytes()),
                "{} changed. Review the new commits.",
                branch.display()
            );
        }
        match self.kind {
            IntegrationKind::Merge => {
                repo.status(&job)?.require_clean("merging")?;
                let mut cmd = repo.cmd(&["merge", "--no-edit", "-m"]);
                cmd.arg(self.description())
                    .arg("--")
                    .arg(&self.selected.oid);
                if let Err(error) = run_write(cmd) {
                    if repo.pending_merge(&job)?.is_some() {
                        return Err(error.context("Merge paused. Resolve conflicted files and stage them in Changes, then choose Continue merge or Abort merge in F1."));
                    }
                    return Err(error);
                }
                Ok(())
            }
            IntegrationKind::Rebase => {
                let mut cmd = repo.cmd(&[
                    "rebase",
                    "--merge",
                    "--no-autostash",
                    "--no-update-refs",
                    "--no-rebase-merges",
                    "--no-fork-point",
                ]);
                cmd.arg(&self.selected.oid);
                repo.run_rebase_step(cmd)
            }
        }
    }
}
