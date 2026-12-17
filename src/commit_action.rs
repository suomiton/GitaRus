//! History actions use the selected object, independently of any containing ref.
use crate::branches::{BranchKey, create_branch};
use crate::git::{Commit, Repo, label, path, trim_lf};
use crate::process::{Job, run_write};
use crate::recovery::Sequence;
use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::BufRead;
use std::sync::Arc;

#[derive(Clone)]
pub enum Kind {
    Checkout,
    Create(String),
    CherryPick,
    Revert,
}

impl Kind {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Checkout => "Check out this commit",
            Self::Create(_) => "Create branch here",
            Self::CherryPick => "Cherry-pick onto current branch",
            Self::Revert => "Revert this commit",
        }
    }

    pub fn applies_change(&self) -> bool {
        matches!(self, Self::CherryPick | Self::Revert)
    }
}

#[derive(Clone)]
pub struct CommitAction {
    pub kind: Kind,
    source: Arc<Commit>,
    branch: Option<OsString>,
    tip: String,
    leaves_detached: bool,
}

// Git hides the parents of a shallow boundary in log/show, even though
// the commit object records them. A true root can still be picked or reverted.
fn require_root(repo: &Repo, job: &Job, id: &str) -> Result<()> {
    let has_parent = job.read(repo.cmd(&["cat-file", "commit", id]), &[0], |reader| {
        let line = reader
            .split(b'\n')
            .nth(1)
            .transpose()?
            .context("Missing commit headers")?;
        Ok((line.starts_with(b"parent "), true))
    })?;
    ensure!(
        !has_parent,
        "This commit is at a shallow history boundary. Fetch its parents before cherry-picking or reverting it."
    );
    Ok(())
}

// Unlike switch, cherry-pick and revert have no --no-overwrite-ignore.
// Compare the paths on both sides of renames against untracked entries,
// deliberately omitting --exclude-standard so Git includes ignored files.
fn protect_ignored(repo: &Repo, job: &Job, id: &str) -> Result<()> {
    let others = job.bytes(repo.cmd(&[
        "ls-files",
        "--others",
        "--directory",
        "--no-empty-directory",
        "-z",
    ]))?;
    if others.is_empty() {
        return Ok(());
    }
    let names = job.bytes(repo.cmd(&[
        "diff-tree",
        "--root",
        "--no-commit-id",
        "-r",
        "--no-renames",
        "--name-only",
        "-z",
        id,
        "--",
    ]))?;
    let touched: BTreeSet<_> = names
        .split(|&b| b == 0)
        .filter(|n| !n.is_empty())
        .map(path)
        .collect();
    for name in others.split(|&b| b == 0).filter(|n| !n.is_empty()) {
        ensure!(!job.cancelled(), "Cancelled");
        let entry = path(name);
        let blocked = |p: &std::path::Path| {
            anyhow::anyhow!(
                "An ignored file or directory could be overwritten at {}. Move it aside and review the commit again.",
                label(&p.to_string_lossy())
            )
        };
        if entry.ancestors().any(|parent| touched.contains(parent)) {
            return Err(blocked(&entry));
        }
        for file in touched
            .range(entry.clone()..)
            .take_while(|p| p.starts_with(&entry))
        {
            // --directory collapses untracked subtrees. Inspect only the
            // affected descendants, stopping before any symlink.
            let mut dest = entry.clone();
            for part in file.strip_prefix(&entry)?.components() {
                if !repo.root.join(&dest).symlink_metadata()?.is_dir() {
                    return Err(blocked(&dest));
                }
                dest.push(part);
                match repo.root.join(&dest).symlink_metadata() {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                    Err(e) => return Err(e.into()),
                    Ok(_) if &dest == file => return Err(blocked(&dest)),
                    Ok(_) => {}
                }
            }
        }
    }
    Ok(())
}

impl CommitAction {
    pub fn review(repo: &Repo, job: &Job, kind: Kind, source: Arc<Commit>) -> Result<Self> {
        let mut show = repo.cmd(&["show", "-s", "--no-notes", "--format=%H%x00%P%x00%s"]);
        show.args([&source.id, "--"]);
        let output = job.bytes(show)?;
        let mut fields = trim_lf(&output).splitn(3, |&b| b == 0);
        let id = fields.next();
        let parents = fields.next();
        let subject = fields.next();
        ensure!(
            id == Some(source.id.as_bytes())
                && subject.is_some_and(|s| label(&String::from_utf8_lossy(s)) == source.subject),
            "The selected commit changed. Refresh History and review it again."
        );
        let status = repo.status(job)?;
        status.require_idle()?;
        if kind.applies_change() {
            ensure!(
                !parents.is_some_and(|p| p.contains(&b' ')),
                "A merge commit requires a mainline parent. Choose a non-merge commit or specify the parent using Git."
            );
            if parents == Some(b"") {
                require_root(repo, job, &source.id)?;
            }
            ensure!(
                status.local_branch.is_some() && !status.unborn,
                "Check out a local branch with a commit first."
            );
            if let Some((_, file)) = status.files.first() {
                anyhow::bail!(
                    "A clean working tree and index are required. Commit, stash or move {} first.",
                    file.name()
                );
            }
            protect_ignored(repo, job, &source.id)?;
        }
        let leaves_detached = status.local_branch.is_none()
            && !status.unborn
            && status.oid != source.id
            && !job
                .bytes(repo.cmd(&[
                    "rev-list",
                    "--max-count=1",
                    &status.oid,
                    "--not",
                    &source.id,
                    "--branches",
                    "--remotes",
                    "--tags",
                    "--",
                ]))?
                .is_empty();
        Ok(Self {
            kind,
            source,
            branch: status.local_branch,
            tip: status.oid,
            leaves_detached,
        })
    }

    pub fn description(&self) -> String {
        let target = format!("{:.10}  {:.256}", self.source.id, self.source.subject);
        if self.leaves_detached {
            return format!(
                "No branch holds detached HEAD {:.10}. Switching away may hide your commits. Create a branch at that tip first to keep them.\n{target}",
                self.tip
            );
        }
        let destination = || {
            let branch = self.branch.as_ref().expect("reviewed local branch");
            format!("{} at {:.10}", label(&branch.to_string_lossy()), self.tip)
        };
        match self.kind {
            Kind::Checkout => format!(
                "Switch to detached HEAD. No branch moves. Create a branch to keep new commits.\n{target}"
            ),
            Kind::Create(_) => format!("Create and switch to a local branch at\n{target}"),
            Kind::CherryPick => format!("Apply as a new commit on {}.\n{target}", destination()),
            Kind::Revert => format!(
                "Stage the inverse on {}. Review Git’s message before committing.\n{target}",
                destination()
            ),
        }
    }

    pub fn success_message(&self) -> String {
        let id = &self.source.id[..10];
        match &self.kind {
            Kind::Checkout => format!("Checked out {id} with detached HEAD"),
            Kind::Create(name) => format!("Created and checked out {name}"),
            Kind::CherryPick => format!("Cherry-picked {id}"),
            Kind::Revert => format!("Staged revert of {id}"),
        }
    }

    pub fn prepared_revert(&self, status: &crate::git::Status) -> Result<Sequence> {
        status
            .sequence
            .as_ref()
            .filter(|state| {
                state.reverts(&self.source.id)
                    && state.revert_message().is_some()
                    && status.local_branch == self.branch
                    && status.oid == self.tip
            })
            .cloned()
            .context("The staged revert changed. Review Changes and use F1 for recovery actions.")
    }

    pub fn run(&self, repo: &Repo) -> Result<Option<BranchKey>> {
        let current = Self::review(
            repo,
            &Job::default(),
            self.kind.clone(),
            self.source.clone(),
        )?;
        ensure!(
            current.branch == self.branch
                && current.tip == self.tip
                && current.leaves_detached == self.leaves_detached,
            "The checked-out branch or its tip changed. Review History again."
        );
        let id = &self.source.id;
        let mut cmd = match &self.kind {
            Kind::Checkout => {
                let mut cmd = repo.cmd(&["switch", "--detach", "--no-overwrite-ignore", "--"]);
                cmd.arg(id);
                return run_write(cmd).map(|()| None);
            }
            Kind::Create(name) => return create_branch(repo, name, Some(id)),
            Kind::CherryPick => repo.cmd(&["cherry-pick", "--no-edit", "--"]),
            Kind::Revert => repo.cmd(&["revert", "--no-commit", "--"]),
        };
        cmd.arg(id);
        repo.run_integration_step(cmd)?;
        if matches!(self.kind, Kind::Revert) {
            // --no-commit leaves REVERT_HEAD even for a no-op. Forget just
            // this empty operation, without resetting any working files.
            let status = repo.status(&Job::default())?;
            if status.oid == self.tip
                && status.local_branch == self.branch
                && status.sequence.as_ref().is_some_and(|s| s.empty_revert(id))
            {
                run_write(repo.cmd(&["revert", "--quit"]))?;
                anyhow::bail!(
                    "Nothing to revert. The selected change has no effect on this branch."
                );
            }
        }
        Ok(None)
    }
}
