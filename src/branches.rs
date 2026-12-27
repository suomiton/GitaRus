use crate::commit_action::{CommitAction, Kind};
use crate::git::{Repo, label, path};
use crate::process::{Job, checked, run_write};
use crate::rebase::{PendingRebase, RebaseAction};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};

#[derive(Clone, Debug)]
pub struct Branch {
    pub reference: OsString,
    pub name: OsString,
    pub remote: Option<String>,
    pub oid: String,
    pub current: bool,
    pub upstream: OsString,
    /// The configured remote and its branch, even if no tracking ref exists.
    pub tracking: Option<(String, String)>,
    pub incoming: Option<usize>,
    pub outgoing: Option<usize>,
    pub subject: String,
}

impl Branch {
    pub fn display(&self) -> String {
        let name = label(&self.name.to_string_lossy());
        match &self.remote {
            Some(remote) => format!("{remote}/{name}"),
            None => name,
        }
    }
}

pub type BranchKey = (Option<String>, OsString);

#[derive(Default)]
pub struct Branches {
    pub remotes: Vec<String>,
    pub items: Vec<Branch>,
}

// Git omits zero counts and reports a missing tracking ref as "gone".
fn track_count(track: &[u8], direction: &str) -> Option<usize> {
    std::str::from_utf8(track)
        .ok()?
        .split(", ")
        .find_map(|part| part.strip_prefix(direction)?.parse().ok())
}

// Invert the configured fetch mapping so the displayed remote and the branch
// being checked out or deleted also agree for nonstandard tracking namespaces.
struct FetchSpec {
    remote: String,
    source: String,
    destination: String,
}

impl FetchSpec {
    fn branch_name(&self, reference: &[u8]) -> Option<OsString> {
        let source = self.source.strip_prefix("refs/heads/")?;
        map_ref(self.destination.as_bytes(), source.as_bytes(), reference)
            .map(|name| path(&name).into_os_string())
    }
}

pub fn map_ref(pattern: &[u8], destination: &[u8], reference: &[u8]) -> Option<Vec<u8>> {
    if let Some(i) = pattern.iter().position(|b| *b == b'*') {
        let matched = reference
            .strip_prefix(&pattern[..i])?
            .strip_suffix(&pattern[i + 1..])?;
        let j = destination.iter().position(|b| *b == b'*')?;
        Some([&destination[..j], matched, &destination[j + 1..]].concat())
    } else {
        (pattern == reference).then(|| destination.to_vec())
    }
}

impl Repo {
    pub fn remote_names(&self, job: &Job) -> Result<Vec<String>> {
        let mut remotes = String::from_utf8(job.bytes(self.cmd(&["remote"]))?)?
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        remotes.sort();
        Ok(remotes)
    }

    pub fn branches(&self, job: &Job) -> Result<Branches> {
        self.read_branches(job, None)
    }

    pub fn read_branches(&self, job: &Job, containing: Option<&str>) -> Result<Branches> {
        let remotes = self.remote_names(job)?;
        let mut specs = Vec::new();
        let mut tracking = BTreeMap::<Vec<u8>, (String, String)>::new();
        let config = self.config(
            job,
            &[],
            r"^(remote\..*\.fetch|push\.default|branch\..*\.(remote|merge))$",
        )?;
        let mut prefixes = vec!["refs/heads".to_owned()];
        let mut push_upstream = false;
        for (key, value) in config {
            if let Some(name) = key.strip_prefix(b"branch.") {
                let value = label(&String::from_utf8_lossy(&value));
                if let Some(name) = name.strip_suffix(b".remote") {
                    tracking.entry(name.to_vec()).or_default().0 = value;
                } else if let Some(name) = name.strip_suffix(b".merge") {
                    tracking.entry(name.to_vec()).or_default().1 = value;
                }
                continue;
            }
            let (key, value) = (String::from_utf8(key)?, String::from_utf8(value)?);
            if key == "push.default" {
                push_upstream = matches!(value.as_str(), "upstream" | "tracking");
                continue;
            }
            let Some((src, dst)) = value.trim_start_matches('+').split_once(':') else {
                continue;
            };
            if !src.starts_with("refs/heads/") || !dst.starts_with("refs/") {
                continue;
            }
            let fixed = dst.split('*').next().unwrap();
            let prefix = if fixed == dst {
                fixed
            } else {
                fixed.rsplit_once('/').map_or("refs", |(p, _)| p)
            };
            prefixes.push(prefix.to_owned());
            specs.push(FetchSpec {
                remote: key["remote.".len()..key.len() - ".fetch".len()].into(),
                source: src.into(),
                destination: dst.into(),
            });
        }
        prefixes.sort();
        prefixes.dedup();
        let mut cmd = self.cmd(&[]);
        // Match outgoing()'s same-name fallback when Git's default "simple"
        // leaves %(push) empty, e.g. when pushing to a fork. Explicit push
        // refspecs still take precedence over push.default.
        if !push_upstream {
            cmd.args(["-c", "push.default=current"]);
        }
        let counts = if containing.is_none() {
            "%(upstream:track,nobracket)%00%(push:track,nobracket)"
        } else {
            "%00" // The commit checkout menu only needs branch identities.
        };
        cmd.env("LC_ALL", "C")
            .args(["for-each-ref", "--sort=refname"])
            .arg(format!(
                "--format=%(refname)%00%(symref)%00%(objectname)%00%(HEAD)%00%(upstream)%00{counts}%00%(subject)"
            ));
        if let Some(oid) = containing {
            cmd.arg("--contains").arg(oid);
        }
        cmd.args(prefixes);
        let mut items = Vec::new();
        for row in job
            .bytes(cmd)?
            .split(|&b| b == b'\n')
            .filter(|r| !r.is_empty())
        {
            let fields: Vec<_> = row.splitn(8, |&b| b == 0).collect();
            let [
                reference,
                symref,
                oid,
                head,
                upstream,
                pull_track,
                push_track,
                subject,
            ] = fields[..]
            else {
                anyhow::bail!("Incomplete Git branch record");
            };
            if !symref.is_empty() {
                continue;
            } // e.g. origin/HEAD
            let entry = |name, remote| Branch {
                name,
                remote,
                reference: path(reference).into_os_string(),
                oid: String::from_utf8_lossy(oid).into_owned(),
                current: head == b"*",
                upstream: path(upstream).into_os_string(),
                tracking: None,
                incoming: track_count(pull_track, "behind "),
                outgoing: track_count(push_track, "ahead "),
                subject: label(&String::from_utf8_lossy(subject)),
            };
            if let Some(name) = reference.strip_prefix(b"refs/heads/") {
                let mut branch = entry(path(name).into_os_string(), None);
                branch.tracking = tracking
                    .remove(name)
                    .filter(|(remote, merge)| !remote.is_empty() && !merge.is_empty());
                items.push(branch);
            } else {
                for spec in &specs {
                    if let Some(name) = spec.branch_name(reference) {
                        items.push(entry(name, Some(spec.remote.clone())));
                    }
                }
            }
        }
        items.sort_by(|a, b| (&a.remote, &a.name).cmp(&(&b.remote, &b.name)));
        items.dedup_by(|a, b| {
            a.reference == b.reference && a.remote == b.remote && a.name == b.name
        });
        Ok(Branches { remotes, items })
    }
}

#[derive(Clone)]
pub enum BranchOp {
    Remote(Box<crate::remotes::Operation>),
    Upstream(Box<crate::upstream::Upstream>),
    Tag(Box<crate::tags::Operation>),
    Push(crate::changes::PushTarget),
    ForcePush(Box<crate::force_push::ForcePush>),
    Recover(Box<crate::reflog::Recover>),
    Pull(Box<crate::pull::Pull>),
    Sync(crate::changes::BranchSync),
    Fetch(Option<String>),
    Create {
        base: Option<Branch>,
        name: String,
        unborn: bool,
    },
    Rename {
        branch: Branch,
        name: String,
    },
    Checkout {
        branch: Branch,
        local: OsString,
    },
    OnCommit(Box<CommitAction>),
    Reset(Box<crate::reset::BranchReset>),
    Integrate(Box<crate::integration::Integration>),
    RebaseStep(RebaseAction, Box<PendingRebase>),
    Sequence(crate::recovery::Step, crate::recovery::Sequence),
    ContinueMerge(crate::git::PendingMerge),
    AbortMerge(crate::git::PendingMerge),
    Remove(Branch),
}

impl BranchOp {
    pub fn initial_input(&self) -> Option<String> {
        match self {
            BranchOp::Create { name, .. } | BranchOp::Rename { name, .. } => Some(name.clone()),
            BranchOp::OnCommit(op) if let Kind::Create(name) = &op.kind => Some(name.clone()),
            BranchOp::Checkout { branch, local } if branch.remote.is_some() => {
                Some(local.to_string_lossy().into_owned())
            }
            BranchOp::Remove(branch) if branch.remote.is_some() => Some(String::new()),
            BranchOp::Tag(op) => op.typed_name().map(|_| String::new()),
            BranchOp::ForcePush(_) => Some(String::new()),
            BranchOp::Recover(op) => Some(op.name.clone()),
            _ => None,
        }
    }
    pub fn input_label(&self) -> &'static str {
        match self {
            Self::Tag(_) => "Remote tag  ",
            Self::ForcePush(_) => "Remote branch  ",
            _ => "Branch name  ",
        }
    }
    /// These reviews can list more than fits on the screen.
    pub fn scrolls(&self) -> bool {
        matches!(
            self,
            Self::Sequence(..)
                | Self::Remote(_)
                | Self::Upstream(_)
                | Self::Tag(_)
                | Self::ForcePush(_)
                | Self::Recover(_)
        )
    }
    pub fn apply_input(&mut self, value: Option<&str>) -> Result<(), &'static str> {
        match (self, value) {
            (BranchOp::OnCommit(op), Some(value)) => {
                if let Kind::Create(name) = &mut op.kind {
                    value.clone_into(name);
                }
            }
            (BranchOp::Create { name, .. } | BranchOp::Rename { name, .. }, Some(value)) => {
                value.clone_into(name)
            }
            (BranchOp::Checkout { local, .. }, Some(value)) if local.to_string_lossy() != value => {
                *local = value.into()
            }
            (BranchOp::Remove(branch), value)
                if branch.remote.is_some() && value != Some(branch.display().as_str()) =>
            {
                return Err("Enter the full remote/branch name shown above.");
            }
            (BranchOp::Tag(op), value) if op.typed_name().as_deref() != value => {
                return Err("Enter the full remote/tag name shown above.");
            }
            (BranchOp::ForcePush(op), value) if value != Some(op.typed_name().as_str()) => {
                return Err("Enter the full remote/branch name shown above.");
            }
            (BranchOp::Recover(op), Some(value)) => value.clone_into(&mut op.name),
            _ => {}
        }
        Ok(())
    }

    pub fn success_message(&self) -> String {
        match self {
            Self::Remote(op) => op.success_message(),
            Self::Upstream(op) => op.success_message(),
            Self::Tag(op) => op.success_message(),
            Self::Push(target) => format!("Pushed to {}", target.display()),
            Self::ForcePush(op) => op.success_message(),
            Self::Recover(op) => op.success_message(),
            Self::Pull(pull) => pull.success_message(),
            Self::Sync(sync) => sync.success_message(),
            Self::Fetch(remote) => format!(
                "Fetched from {}",
                remote.as_deref().unwrap_or("all configured remotes")
            ),
            Self::Create { name, .. } => format!("Created and checked out {name}"),
            Self::OnCommit(op) => op.success_message(),
            Self::Rename { branch, name } => format!("Renamed {} to {name}", branch.display()),
            Self::Checkout { local, .. } => {
                format!("Checked out {}", local.to_string_lossy())
            }
            Self::Reset(reset) => format!(
                "Reset {} to {}",
                reset.current.display(),
                &reset.target.id[..8]
            ),
            Self::Integrate(op) => match op.kind {
                crate::integration::IntegrationKind::Merge => format!(
                    "Merged {} into {}",
                    op.selected.display(),
                    op.current.display()
                ),
                crate::integration::IntegrationKind::Rebase => format!(
                    "Rebased {} onto {}",
                    op.current.display(),
                    op.selected.display()
                ),
            },
            Self::RebaseStep(action, _) => match action {
                RebaseAction::Continue => "Continued rebase",
                RebaseAction::Skip => "Skipped rebase commit",
                RebaseAction::Abort => "Rebase aborted",
            }
            .into(),
            Self::Sequence(step, state) => format!("{} completed", state.title(*step)),
            Self::ContinueMerge(_) => "Merge completed".into(),
            Self::AbortMerge(_) => "Merge aborted".into(),
            Self::Remove(b) => format!("Deleted {}", b.display()),
        }
    }
    pub fn show_error_popup(&self) -> bool {
        if let Self::OnCommit(op) = self {
            return !matches!(op.kind, Kind::Create(_));
        }
        matches!(
            self,
            Self::Push(_)
                | Self::ForcePush(_)
                | Self::Pull(_)
                | Self::Sync(_)
                | Self::Reset(_)
                | Self::Integrate(_)
                | Self::RebaseStep(..)
                | Self::Sequence(..)
                | Self::ContinueMerge(_)
                | Self::AbortMerge(_)
        )
    }
    pub fn title(&self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Remote(op) => op.title(),
            Self::Upstream(op) => op.title(),
            Self::Tag(op) => op.title(),
            Self::Push(_) => "Push branch",
            Self::ForcePush(_) => "Force push with lease",
            Self::Recover(_) => "Create branch from reflog",
            Self::Pull(_) => "Pull branch",
            Self::Sync(_) => "Sync branch",
            Self::Fetch(_) => "Fetch branches",
            Self::Create { .. } => "Create branch",
            Self::Rename { .. } => "Rename local branch",
            Self::Checkout { .. } => "Check out branch",
            Self::OnCommit(op) => op.kind.title(),
            Self::Reset(_) => "Reset branch to this commit",
            Self::Integrate(op) => op.title(),
            Self::RebaseStep(action, _) => action.title(),
            Self::Sequence(step, state) => return state.title(*step).into(),
            Self::ContinueMerge(_) => "Continue merge",
            Self::AbortMerge(_) => "Abort merge",
            Self::Remove(b) if b.remote.is_some() => "Delete branch on remote",
            Self::Remove(_) => "Delete local branch",
        }
        .into()
    }
    pub fn description(&self) -> String {
        match self {
            Self::Remote(op) => op.description(),
            Self::Upstream(op) => op.description(),
            Self::Tag(op) => op.description(),
            Self::Push(target) => target.description(),
            Self::ForcePush(op) => op.description(),
            Self::Recover(op) => op.description(),
            Self::Pull(pull) => pull.description(),
            Self::Sync(sync) => sync.description(),
            Self::Fetch(remote) => format!(
                "Fetch from {} to update the remote-tracking branches.",
                remote.as_deref().unwrap_or("all configured remotes")
            ),
            Self::Create { unborn: true, .. } => {
                "Check out a new local branch for the first commit.".into()
            }
            Self::Create { base, .. } => format!(
                "Check out a new local branch starting from {}.",
                base.as_ref().map_or_else(|| "HEAD".into(), Branch::display)
            ),
            Self::Rename { branch, .. } => format!(
                "Rename {} at {:.10} locally. Published branches stay unchanged.",
                branch.display(),
                branch.oid
            ),
            Self::Checkout { branch, .. } if branch.remote.is_some() => {
                format!("Track {} in a local branch", branch.display())
            }
            Self::Checkout { branch, .. } => format!("Switch working tree to {}", branch.display()),
            Self::OnCommit(op) => op.description(),
            Self::Reset(reset) => reset.description(),
            Self::Integrate(op) => op.description(),
            Self::RebaseStep(action, state) => action.description(state),
            Self::Sequence(step, state) => state.description(*step),
            Self::ContinueMerge(_) => {
                "Commit the staged merge result using the prepared merge message?".into()
            }
            Self::AbortMerge(_) => "Abort this merge and discard its conflict resolutions?".into(),
            Self::Remove(b) => match &b.remote {
                Some(r) => format!("Type {} to delete it from {r}.", b.display()),
                None => format!("Delete local branch {}?", b.display()),
            },
        }
    }
    pub fn run(&self, repo: &Repo) -> Result<Option<BranchKey>> {
        match self {
            Self::Remote(op) => op.run(repo).map(|()| None),
            Self::Upstream(op) => op.run(repo).map(|()| None),
            Self::Tag(op) => op.run(repo).map(|()| None),
            Self::Push(target) => target.push(repo).map(|()| None),
            Self::ForcePush(op) => op.run(repo).map(|()| None),
            Self::Recover(op) => op.run(repo).map(Some),
            Self::Pull(pull) => pull.run(repo).map(|()| None),
            Self::Sync(sync) => sync.run(repo).map(|()| None),
            Self::Fetch(remote) => {
                let mut cmd = repo.cmd(&["fetch"]);
                if let Some(name) = remote {
                    cmd.arg("--").arg(name);
                } else {
                    cmd.arg("--all");
                }
                run_write(cmd)?;
                Ok(None)
            }
            Self::Create { base, name, unborn } => {
                let start = (!unborn).then(|| base.as_ref().map_or("HEAD", |b| b.oid.as_str()));
                create_branch(repo, name, start)
            }
            Self::Rename { branch, name } => {
                ensure!(branch.remote.is_none(), "Select a local branch to rename.");
                ensure!(
                    branch.name != OsStr::new(name),
                    "Enter a different branch name."
                );
                valid_name(repo, name.as_ref())?;
                let job = Job::default();
                repo.status(&job)?.require_idle()?;
                ensure!(
                    repo.branches(&job)?.items.iter().any(|b| {
                        b.remote.is_none()
                            && b.reference == branch.reference
                            && b.oid == branch.oid
                            && b.current == branch.current
                            && b.upstream == branch.upstream
                    }),
                    "The selected branch changed. Refresh and review it again."
                );
                let mut cmd = repo.cmd(&["branch", "-m", "--"]);
                cmd.arg(&branch.name).arg(name);
                run_write(cmd)?;
                Ok(Some((None, name.into())))
            }
            Self::Checkout { branch, local } => checkout(repo, branch, local),
            Self::OnCommit(op) => op.run(repo),
            Self::Reset(reset) => reset.run(repo).map(|()| None),
            Self::Sequence(step, state) => state.run(repo, *step).map(|()| None),
            Self::RebaseStep(action, state) => {
                action.run(repo, state)?;
                Ok(None)
            }
            Self::Integrate(op) => {
                op.run(repo)?;
                Ok(None)
            }
            Self::ContinueMerge(expected) | Self::AbortMerge(expected) => {
                ensure!(
                    repo.pending_merge(&Job::default())?.as_ref() == Some(expected),
                    "The pending merge changed. Refresh and review it again."
                );
                let cmd = if matches!(self, Self::AbortMerge(_)) {
                    repo.cmd(&["merge", "--abort"])
                } else {
                    // The dialog confirms use of Git's prepared merge message.
                    let mut cmd = repo.cmd(&["merge", "--continue"]);
                    cmd.env("GIT_EDITOR", ":");
                    cmd
                };
                run_write(cmd)?;
                Ok(None)
            }
            Self::Remove(branch) => {
                let cmd = if let Some(remote) = &branch.remote {
                    let mut target = OsString::from("refs/heads/");
                    target.push(&branch.name);
                    let mut lease = OsString::from("--force-with-lease=");
                    lease.push(&target);
                    lease.push(":");
                    lease.push(&branch.oid);
                    let mut cmd = repo.cmd(&["push", "--no-follow-tags"]);
                    cmd.arg(lease)
                        .args(["--delete", "--"])
                        .arg(remote)
                        .arg(target);
                    cmd
                } else {
                    let mut cmd = repo.cmd(&["branch", "-d", "--"]);
                    cmd.arg(&branch.name);
                    cmd
                };
                run_write(cmd)?;
                Ok(None)
            }
        }
    }
}

pub(crate) fn create_branch(
    repo: &Repo,
    name: &str,
    start: Option<&str>,
) -> Result<Option<BranchKey>> {
    valid_name(repo, name.as_ref())?;
    let mut cmd = repo.cmd(&["switch", "--no-track", "-c"]);
    cmd.arg(name).arg("--no-overwrite-ignore");
    if let Some(start) = start {
        cmd.arg("--").arg(start);
    } else {
        ensure!(
            checked(repo.cmd(&["rev-parse", "--revs-only", "HEAD"]))?.is_empty(),
            "HEAD now has a commit. Reopen Create branch to choose its starting point."
        );
    }
    run_write(cmd)?;
    Ok(Some((None, name.into())))
}

fn checkout(repo: &Repo, branch: &Branch, local: &OsStr) -> Result<Option<BranchKey>> {
    valid_name(repo, local)?;
    let mut cmd = repo.cmd(&["switch", "--no-guess", "--no-overwrite-ignore"]);
    if branch.remote.is_some() {
        let mut local_ref = OsString::from("refs/heads/");
        local_ref.push(local);
        let mut query = repo.cmd(&["for-each-ref", "--format=%(refname)%00%(upstream)"]);
        query.arg(&local_ref);
        let refs = checked(query)?;
        let existing = refs
            .split(|&b| b == b'\n')
            .filter_map(|line| {
                let mut parts = line.splitn(2, |&b| b == 0);
                Some((parts.next()?, parts.next()?))
            })
            .find(|(name, _)| *name == local_ref.as_encoded_bytes());
        if let Some((_, upstream)) = existing {
            ensure!(
                upstream == branch.reference.as_encoded_bytes(),
                "Local branch {} already exists with different tracking. Choose another local name.",
                local.to_string_lossy()
            );
            cmd.arg("--").arg(local);
        } else {
            cmd.args(["--track", "-c"])
                .arg(local)
                .arg("--")
                .arg(&branch.reference);
        }
    } else {
        cmd.arg("--").arg(&branch.name);
    }
    run_write(cmd)?;
    Ok(Some((None, local.to_owned())))
}

pub(crate) fn valid_name(repo: &Repo, name: &OsStr) -> Result<()> {
    ensure!(
        !name.is_empty() && !name.as_encoded_bytes().starts_with(b"-"),
        "Enter a valid local branch name"
    );
    let mut reference = OsString::from("refs/heads/");
    reference.push(name);
    let mut cmd = repo.cmd(&["check-ref-format"]);
    cmd.arg(reference);
    checked(cmd).context("Invalid local branch name")?;
    Ok(())
}
