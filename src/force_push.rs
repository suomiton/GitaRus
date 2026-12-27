//! Replace one remote branch, only while it still has the reviewed tip.
//! The expected tip is the last one fetched. Asking the server for it here
//! would also accept commits that nobody has seen.
use crate::changes::{Outgoing, PushTarget};
use crate::git::{Repo, label, trim_lf};
use crate::process::{Job, run_write};
use anyhow::{Context, Result, ensure};
use std::ffi::OsString;

const LISTED: usize = 8;

#[derive(Clone, PartialEq, Eq)]
struct Tip {
    oid: String,
    subject: String,
}

impl Tip {
    fn read(repo: &Repo, job: &Job, oid: String) -> Result<Self> {
        let subject =
            job.bytes(repo.cmd(&["show", "-s", "--no-notes", "--format=%s", &oid, "--"]))?;
        Ok(Self {
            subject: label(&String::from_utf8_lossy(trim_lf(&subject))),
            oid,
        })
    }
}

#[derive(Clone)]
pub struct ForcePush {
    local: OsString,
    target: PushTarget,
    source: Tip,
    expected: Tip,
    /// The newest commits the remote branch loses, and their total.
    removed: Vec<String>,
    count: usize,
}

impl ForcePush {
    /// Review a full local ref, such as refs/heads/main.
    pub fn review(repo: &Repo, job: &Job, local: OsString) -> Result<Self> {
        repo.read_status(job, &["-uno"])?.require_idle()?;
        let Outgoing { target, note, .. } =
            repo.branch_outgoing(job, local.as_encoded_bytes(), 0)?;
        let target = target.with_context(|| {
            note.unwrap_or_else(|| "This branch has no push destination.".into())
        })?;
        // A mirror push forces every ref, whatever the lease says.
        let key = format!("remote.{}.mirror", target.remote);
        let mirror = repo
            .config(job, &[], r"^remote\..*\.mirror$")?
            .into_iter()
            .rfind(|(name, _)| name == key.as_bytes())
            .is_some_and(|(_, value)| {
                !["false", "no", "off", "0", ""]
                    .iter()
                    .any(|off| value.eq_ignore_ascii_case(off.as_bytes()))
            });
        ensure!(
            !mirror,
            "Remote {} is a mirror and would replace every ref. Push it with Git.",
            target.remote
        );
        let expected = repo.last_push_tip(job, &target)?.with_context(|| {
            format!(
                "No fetched tip for {}. Fetch it first, or use Push to publish a new branch.",
                target.display()
            )
        })?;
        let source = repo
            .ref_tip(job, local.as_encoded_bytes())?
            .context("The local branch no longer exists. Refresh the repository.")?;
        ensure!(
            source != expected,
            "{} already has this tip. There is nothing to push.",
            target.display()
        );
        let exclude = format!("^{source}");
        let count = job.bytes(repo.cmd(&["rev-list", "--count", &expected, &exclude, "--"]))?;
        let count = String::from_utf8(count)?.trim().parse()?;
        ensure!(
            count > 0,
            "{} has no commits to replace. Use the ordinary Push.",
            target.display()
        );
        let mut log = repo.cmd(&["log", "--no-decorate", "--no-notes", "--format=%h %s"]);
        log.arg(format!("--max-count={LISTED}"))
            .args([&expected, &exclude])
            .arg("--");
        let removed = String::from_utf8_lossy(&job.bytes(log)?)
            .lines()
            .map(label)
            .collect();
        Ok(Self {
            source: Tip::read(repo, job, source)?,
            expected: Tip::read(repo, job, expected)?,
            local,
            target,
            removed,
            count,
        })
    }

    /// Replacing commits on a server requires typing its remote/branch name.
    pub fn typed_name(&self) -> String {
        self.target.display()
    }

    fn local_name(&self) -> String {
        let local = self.local.to_string_lossy();
        label(local.strip_prefix("refs/heads/").unwrap_or(&local))
    }

    pub fn description(&self) -> String {
        let destination = self.target.display();
        let mut lines = vec![
            format!(
                "Type {destination} to replace it with {}.",
                self.local_name()
            ),
            format!("Local source  {}", self.source.oid),
            format!("              {:.256}", self.source.subject),
            format!("Expected tip  {}", self.expected.oid),
            format!("              {:.256}", self.expected.subject),
        ];
        lines.extend(
            self.target
                .urls
                .iter()
                .map(|url| format!("Destination   {}", crate::remotes::display(url))),
        );
        if self.target.urls.len() > 1 {
            lines.push(
                "Git updates each destination separately. If one refuses, others may still change."
                    .into(),
            );
        }
        lines.push(format!(
            "Removes {} from {destination}:",
            crate::counted(self.count, "commit")
        ));
        lines.extend(self.removed.iter().map(|commit| format!("  {commit}")));
        if self.count > self.removed.len() {
            lines.push(format!("  … and {} more", self.count - self.removed.len()));
        }
        lines.push(
            "Git refuses the push if the remote tip differs from the expected one. No other branch or tag is sent."
                .into(),
        );
        lines.join("\n")
    }

    pub fn success_message(&self) -> String {
        format!(
            "Force pushed {} to {}",
            self.local_name(),
            self.target.display()
        )
    }

    pub fn run(&self, repo: &Repo) -> Result<()> {
        let current = Self::review(repo, &Job::default(), self.local.clone())?;
        ensure!(
            current.target == self.target
                && current.source == self.source
                && current.expected == self.expected,
            "The local branch, its push destination or the last fetched tip changed. Review the force push again."
        );
        let destination = &self.target.destination;
        let mut lease = OsString::from("--force-with-lease=");
        lease.push(destination);
        lease.push(":");
        lease.push(&self.expected.oid);
        // Send the reviewed object, even if the branch moves right now. A bare
        // --force or a + in the refspec would override the lease.
        let mut spec = OsString::from(&self.source.oid);
        spec.push(":");
        spec.push(destination);
        let mut cmd = repo.cmd(&["push", "--no-follow-tags", "--recurse-submodules=no"]);
        cmd.arg(lease).arg("--").arg(&self.target.remote).arg(spec);
        run_write(cmd).map_err(|error| {
            if self.target.urls.len() > 1 {
                error.context(format!(
                    "The force push failed for at least one destination of {}. Others may have changed. Check each one.",
                    self.target.remote
                ))
            } else if error.to_string().contains("stale info") {
                error.context(format!(
                    "Git refused the force push. {} no longer has the expected tip. Fetch and review the new commits.",
                    self.target.display()
                ))
            } else {
                error
            }
        })
    }
}
