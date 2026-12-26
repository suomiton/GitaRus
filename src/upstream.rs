//! Change which remote branch a local branch tracks.
use crate::branches::{Branch, map_ref};
use crate::git::{Repo, label};
use crate::process::{Job, run_write};
use anyhow::{Context, Result, ensure};
use std::ffi::OsString;

#[derive(Clone)]
pub struct Upstream {
    branch: Branch,
    /// None clears the upstream.
    target: Option<Branch>,
    effects: Effects,
}

#[derive(Clone, PartialEq, Eq)]
struct Effects {
    counts: Option<(usize, usize)>,
    push_before: Option<String>,
    push_after: Option<String>,
}

impl Branch {
    /// The configured upstream, including one whose tracking ref is missing.
    pub fn upstream_label(&self) -> Option<String> {
        if let Some((remote, merge)) = &self.tracking {
            let branch = merge.strip_prefix("refs/heads/").unwrap_or(merge);
            return Some(if remote == "." {
                format!("local branch {branch}")
            } else {
                format!("{}/{branch}", crate::url::redact(remote))
            });
        }
        None
    }

    pub fn tracks(&self, target: &Self) -> bool {
        self.upstream == target.reference
            && self
                .tracking
                .as_ref()
                .is_some_and(|(remote, _)| target.remote.as_ref() == Some(remote))
    }
}

fn unchanged(repo: &Repo, job: &Job, expected: &Branch) -> Result<()> {
    ensure!(
        repo.branches(job)?.items.iter().any(|branch| {
            branch.reference == expected.reference
                && branch.remote == expected.remote
                && branch.name == expected.name
                && branch.oid == expected.oid
                && branch.upstream == expected.upstream
                && branch.tracking == expected.tracking
        }),
        "{} changed. Refresh and review its upstream again.",
        expected.display()
    );
    Ok(())
}

// Without a separate push setting, Git pushes to the upstream's remote. Work
// out the destination GitaRus will offer after the change.
fn push_destination(
    repo: &Repo,
    job: &Job,
    branch: &Branch,
    upstream: Option<(&str, &[u8])>,
) -> Result<Option<String>> {
    let settings = repo.config(
        job,
        &[],
        r"^(branch\..*\.pushremote|remote\.pushdefault|remote\..*\.push|push\.default)$",
    )?;
    let last = |key: &[u8]| {
        let mut values = settings.iter().rev();
        values.find(|(k, _)| k == key).map(|(_, v)| v.as_slice())
    };
    let own = [b"branch.", branch.name.as_encoded_bytes(), b".pushremote"].concat();
    let configured = last(&own).or_else(|| last(b"remote.pushdefault"));
    let configured = match configured {
        Some(name) => std::str::from_utf8(name)?,
        None => upstream.map_or("", |(remote, _)| remote),
    };
    let names = repo.remote_names(job)?.join("\n");
    let Some(remote) = crate::changes::push_remote_name(&names, configured) else {
        return Ok(None);
    };
    let reference = branch.reference.as_encoded_bytes();
    let key = format!("remote.{remote}.push");
    let by_refspec = settings
        .iter()
        .filter(|(k, _)| k == key.as_bytes())
        .find_map(|(_, spec)| {
            let spec = spec.strip_prefix(b"+").unwrap_or(spec);
            let colon = spec.iter().position(|&b| b == b':')?;
            map_ref(&spec[..colon], &spec[colon + 1..], reference)
        });
    let follows_upstream = matches!(last(b"push.default"), Some(b"upstream" | b"tracking"));
    let destination = match (by_refspec, upstream) {
        (Some(destination), _) => destination,
        (None, Some((_, merge))) if follows_upstream => merge.to_vec(),
        _ => reference.to_vec(),
    };
    let destination = String::from_utf8_lossy(&destination);
    let destination = destination
        .strip_prefix("refs/heads/")
        .unwrap_or(&destination);
    Ok(Some(format!("{remote}/{}", label(destination))))
}

impl Upstream {
    pub fn review(repo: &Repo, job: &Job, branch: Branch, target: Option<Branch>) -> Result<Self> {
        ensure!(branch.remote.is_none(), "Select a local branch first.");
        unchanged(repo, job, &branch)?;
        let mut counts = None;
        let mut merge = OsString::from("refs/heads/");
        if let Some(target) = &target {
            unchanged(repo, job, target)?;
            ensure!(
                !branch.tracks(target),
                "{} already tracks {}.",
                branch.display(),
                target.display()
            );
            merge.push(&target.name);
            let mut count = repo.cmd(&["rev-list", "--left-right", "--count"]);
            count
                .arg(format!("{}...{}", branch.oid, target.oid))
                .arg("--");
            let output = String::from_utf8(job.bytes(count)?)?;
            let (outgoing, incoming) = output
                .trim()
                .split_once('\t')
                .context("Incomplete Git revision counts")?;
            counts = Some((incoming.parse()?, outgoing.parse()?));
        } else {
            ensure!(
                branch.tracking.is_some(),
                "{} has no upstream.",
                branch.display()
            );
        }
        let before = branch
            .tracking
            .as_ref()
            .map(|(remote, merge)| (remote.as_str(), merge.as_bytes()));
        let after = target
            .as_ref()
            .and_then(|target| Some((target.remote.as_deref()?, merge.as_encoded_bytes())));
        let effects = Effects {
            counts,
            push_before: push_destination(repo, job, &branch, before)?,
            push_after: push_destination(repo, job, &branch, after)?,
        };
        Ok(Self {
            branch,
            target,
            effects,
        })
    }

    pub fn title(&self) -> &'static str {
        match (&self.branch.tracking, &self.target) {
            (_, None) => "Unset upstream",
            (None, _) => "Set upstream",
            (Some(_), _) => "Change upstream",
        }
    }

    pub fn description(&self) -> String {
        let none = || "none".to_owned();
        let mut lines = vec![
            format!("Local branch  {}", self.branch.display()),
            format!(
                "Upstream      {} → {}",
                self.branch.upstream_label().unwrap_or_else(none),
                self.target.as_ref().map_or_else(none, Branch::display)
            ),
        ];
        if let Some((incoming, outgoing)) = self.effects.counts {
            lines.push(format!(
                "Compared to the last fetch: {incoming} incoming, {outgoing} outgoing."
            ));
        }
        let before = self.effects.push_before.clone().unwrap_or_else(none);
        let after = self.effects.push_after.clone().unwrap_or_else(none);
        lines.push(if before == after {
            format!("Push          {after} (unchanged)")
        } else {
            format!("Push          {before} → {after}")
        });
        lines.push("No branch moves and nothing is fetched or pushed.".into());
        lines.join("\n")
    }

    pub fn success_message(&self) -> String {
        match &self.target {
            Some(target) => format!("{} now tracks {}", self.branch.display(), target.display()),
            None => format!("Cleared the upstream of {}", self.branch.display()),
        }
    }

    pub fn run(&self, repo: &Repo) -> Result<()> {
        let job = Job::default();
        let current = Self::review(repo, &job, self.branch.clone(), self.target.clone())?;
        ensure!(
            current.effects == self.effects,
            "The push settings changed. Review the upstream again."
        );
        let mut cmd = repo.cmd(&["branch"]);
        if let Some(target) = &self.target {
            let mut option = OsString::from("--set-upstream-to=");
            option.push(&target.reference);
            cmd.arg(option);
        } else {
            cmd.arg("--unset-upstream");
        }
        cmd.arg("--").arg(&self.branch.name);
        run_write(cmd)
    }
}
