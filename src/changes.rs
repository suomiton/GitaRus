use crate::git::{File, Repo, Side, Status, label, path};
use crate::process::{Job, run_with_input, run_write};
use anyhow::{Context, Result, ensure};
use std::ffi::OsString;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushTarget {
    local: OsString,
    remote: String,
    destination: OsString,
    set_upstream: bool,
}

impl PushTarget {
    pub fn display(&self) -> String {
        let destination = self.destination.to_string_lossy();
        format!(
            "{}/{}",
            self.remote,
            label(destination.trim_start_matches("refs/heads/"))
        )
    }
}

#[derive(Default)]
pub struct Outgoing {
    pub target: Option<PushTarget>,
    pub commits: Vec<String>,
    pub more: bool,
    pub note: Option<String>,
}

#[derive(Default)]
pub struct Draft {
    pub message: crate::input::TextInput,
    pub error: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PullSource {
    pub local: OsString,
    pub remote: OsString,
    pub reference: OsString,
}

impl PullSource {
    pub fn description(&self) -> String {
        format!(
            "Rebase {} onto {} from {}?",
            self.local.to_string_lossy(),
            self.reference.to_string_lossy(),
            self.remote.to_string_lossy()
        )
    }

    pub fn pull(&self, repo: &Repo) -> Result<()> {
        let status = repo.status(&Job::default())?;
        ensure!(
            status.pull_source.as_ref() == Some(self),
            "Pull source or local branch changed. Review Changes again."
        );
        status.require_idle()?;
        status.require_clean("pulling with rebase")?;
        let mut cmd = repo.cmd(&["pull", "--rebase", "--no-autostash", "--"]);
        cmd.arg(&self.remote).arg(&self.reference);
        repo.run_integration_step(cmd)
    }
}

impl PushTarget {
    pub fn description(&self) -> String {
        format!(
            "Push {} to {}?",
            self.local.to_string_lossy(),
            self.display()
        )
    }

    fn verify(&self, repo: &Repo) -> Result<()> {
        let current = repo.outgoing(&Job::default(), 0)?;
        ensure!(
            current.target.as_ref() == Some(self),
            "Push destination changed. Review Changes and try again."
        );
        Ok(())
    }

    pub fn push(&self, repo: &Repo) -> Result<()> {
        self.verify(repo)?;
        let mut cmd = repo.cmd(&["push", "--no-follow-tags"]);
        if self.set_upstream {
            cmd.arg("--set-upstream");
        }
        let mut spec = self.local.clone();
        spec.push(":");
        spec.push(&self.destination);
        cmd.arg("--").arg(&self.remote).arg(spec);
        run_write(cmd)
    }
}

#[derive(Clone)]
pub struct BranchSync {
    pull: Option<PullSource>,
    push: PushTarget,
}

impl BranchSync {
    pub fn review(status: &Status, push: &PushTarget) -> Option<Self> {
        let branch = status.local_branch.as_ref()?;
        if status.operation_name().is_some()
            || push.local.as_encoded_bytes().strip_prefix(b"refs/heads/")
                != Some(branch.as_encoded_bytes())
        {
            return None;
        }
        match &status.pull_source {
            Some(_) if !push.set_upstream => {}
            None if push.set_upstream && status.tracking.is_none() => {}
            _ => return None,
        }
        Some(Self {
            pull: status.pull_source.clone(),
            push: push.clone(),
        })
    }

    pub fn local_ref(&self) -> &std::ffi::OsStr {
        &self.push.local
    }

    pub fn description(&self) -> String {
        let destination = self.push.display();
        match &self.pull {
            Some(source) => format!(
                "Pull {} from {} and rebase {}.\nThen push to {destination}.",
                source.reference.to_string_lossy(),
                source.remote.to_string_lossy(),
                source.local.to_string_lossy()
            ),
            None => format!(
                "Publish {} to {destination} and set it as the upstream.",
                self.push.local.to_string_lossy()
            ),
        }
    }

    pub fn success_message(&self) -> String {
        format!(
            "Synced {} to {}",
            self.push.local.to_string_lossy(),
            self.push.display()
        )
    }

    pub fn run(&self, repo: &Repo) -> Result<()> {
        if let Some(source) = &self.pull {
            self.push.verify(repo)?;
            source.pull(repo)?;
            self.push
                .push(repo)
                .context("Pull completed, but the push failed")
        } else {
            let status = repo.status(&Job::default())?;
            status.require_idle()?;
            ensure!(
                status.tracking.is_none() && status.pull_source.is_none(),
                "The upstream changed. Review Sync branch again."
            );
            self.push.push(repo)
        }
    }
}

impl Draft {
    pub fn commit(&self, repo: &Repo) -> Result<String> {
        ensure!(
            !self.message.value.trim().is_empty(),
            "Enter a commit message"
        );
        repo.status(&Job::default())?.require_idle()?;
        let mut cmd = repo.cmd(&["commit", "-m"]);
        cmd.arg(&self.message.value);
        run_write(cmd)?;
        Ok("Committed staged changes".into())
    }
}

impl File {
    pub(crate) fn index_paths(&self) -> impl Iterator<Item = &std::path::Path> {
        self.old
            .as_deref()
            .filter(|_| self.status == "R")
            .into_iter()
            .chain(std::iter::once(self.path.as_path()))
    }
}

impl Repo {
    pub fn conflict_warning(&self, files: &[File]) -> Result<Option<String>> {
        let job = Job::default();
        let unmerged =
            job.bytes(self.cmd(&["diff", "--name-only", "--diff-filter=U", "-z", "--"]))?;
        if unmerged.is_empty() {
            return Ok(None);
        }
        let paths: std::collections::BTreeSet<_> = unmerged.split(|b| *b == 0).collect();
        for path in files
            .iter()
            .flat_map(File::index_paths)
            .filter(|p| paths.contains(p.as_os_str().as_encoded_bytes()))
        {
            let mut cmd = self.cmd(&["diff", "--check", "--no-ext-diff", "--"]);
            cmd.arg(path);
            let warnings = job.read(cmd, &[0, 2], |reader| {
                use std::io::Read;
                let mut bytes = Vec::new();
                reader.take(4096).read_to_end(&mut bytes)?;
                let enough = bytes.len() == 4096;
                Ok((bytes, enough))
            })?;
            if !warnings.is_empty() {
                let detail = String::from_utf8_lossy(&warnings);
                return Ok(Some(format!(
                    "{}\nStage the selected files as resolved anyway?",
                    detail.lines().take(3).collect::<Vec<_>>().join("\n")
                )));
            }
        }
        Ok(None)
    }
    pub fn change_index(&self, side: Side, files: &[File]) -> Result<()> {
        ensure!(!files.is_empty(), "Select a file first");
        let mut paths = Vec::new();
        for path in files.iter().flat_map(File::index_paths) {
            paths.extend_from_slice(path.as_os_str().as_encoded_bytes());
            paths.push(0);
        }
        let mut cmd = match side {
            Side::Staged => self.cmd(&["reset", "-q"]),
            Side::Unstaged | Side::Conflicted => self.cmd(&["add", "-A"]),
        };
        cmd.args(["--pathspec-from-file=-", "--pathspec-file-nul"]);
        run_with_input(cmd, Some(paths))
    }

    // Use Git's push and upstream atoms, including any configured push refspec.
    // Read only local refs here. The push itself performs the server-side check.
    pub fn outgoing(&self, job: &Job, limit: usize) -> Result<Outgoing> {
        let mut outgoing = Outgoing::default();
        let head = job.bytes_with_codes(self.cmd(&["symbolic-ref", "-q", "HEAD"]), &[0, 1])?;
        let head = crate::git::trim_lf(&head);
        if head.is_empty() {
            outgoing.note = Some("Detached HEAD".into());
            return Ok(outgoing);
        }
        let local = path(head).into_os_string();
        let mut cmd = self.cmd(&["for-each-ref", "--count=1",
            "--format=%(refname)%00%(push)%00%(push:remotename)%00%(push:remoteref)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)"]);
        cmd.arg(&local);
        let info = job.bytes(cmd)?;
        let record = crate::git::trim_lf(&info);
        let fields: Vec<_> = record.split(|&b| b == 0).collect();
        if fields[0] != head {
            outgoing.note = Some("No commits yet".into());
            return Ok(outgoing);
        }
        let [
            _,
            push_ref,
            push_remote,
            push_dest,
            upstream_ref,
            upstream_remote,
            upstream_dest,
        ] = fields[..]
        else {
            anyhow::bail!("Incomplete Git push destination")
        };
        let remotes = String::from_utf8(job.bytes(self.cmd(&["remote"]))?)?;
        let configured = if push_remote.is_empty() {
            upstream_remote
        } else {
            push_remote
        };
        let remote = push_remote_name(&remotes, std::str::from_utf8(configured)?);
        let mut exclude = None;
        if let Some(remote) = remote {
            let dest = if !push_dest.is_empty() {
                push_dest
            } else if !push_ref.is_empty() && push_ref == upstream_ref && !upstream_dest.is_empty()
            {
                upstream_dest
            } else {
                head
            };
            ensure!(
                dest.starts_with(b"refs/heads/"),
                "Push destination is outside refs/heads"
            );
            let destination = path(dest).into_os_string();
            if limit > 0 {
                exclude =
                    self.last_push_tip(job, push_ref, remote, &dest[b"refs/heads/".len()..])?;
            }
            outgoing.target = Some(PushTarget {
                local: local.clone(),
                remote: remote.to_owned(),
                destination,
                set_upstream: upstream_remote.is_empty(),
            });
        } else {
            outgoing.note = Some(
                if remotes.is_empty() {
                    "No remote configured"
                } else {
                    "Configure a push remote"
                }
                .into(),
            );
        }
        if limit == 0 {
            return Ok(outgoing);
        }
        outgoing.commits = self.outgoing_commits(job, &local, remote, exclude, limit)?;
        outgoing.more = outgoing.commits.len() > limit;
        outgoing.commits.truncate(limit);
        Ok(outgoing)
    }

    fn last_push_tip(
        &self,
        job: &Job,
        reference: &[u8],
        remote: &str,
        branch: &[u8],
    ) -> Result<Option<String>> {
        if reference.is_empty() {
            let mut query = self.cmd(&["config", "--null", "--get-all"]);
            query.arg(format!("remote.{remote}.fetch"));
            let specs = job.bytes_with_codes(query, &[0, 1])?;
            let source = [b"refs/heads/".as_slice(), branch].concat();
            for spec in specs.split(|b| *b == 0) {
                let Some(colon) = spec.iter().position(|b| *b == b':') else {
                    continue;
                };
                let from = spec[..colon].strip_prefix(b"+").unwrap_or(&spec[..colon]);
                let to = &spec[colon + 1..];
                if let Some(mapped) = crate::branches::map_ref(from, to, &source)
                    && let Some(tip) = self.ref_tip(job, &mapped)?
                {
                    return Ok(Some(tip));
                }
            }
            return Ok(None);
        }
        self.ref_tip(job, reference)
    }

    fn ref_tip(&self, job: &Job, reference: &[u8]) -> Result<Option<String>> {
        let mut verify = self.cmd(&["rev-parse", "--verify", "--quiet"]);
        verify.arg(path(reference));
        let oid = String::from_utf8(job.bytes_with_codes(verify, &[0, 1])?)?;
        Ok((!oid.is_empty()).then(|| oid.trim().to_owned()))
    }

    fn outgoing_commits(
        &self,
        job: &Job,
        head: &std::ffi::OsStr,
        remote: Option<&str>,
        exclude: Option<String>,
        limit: usize,
    ) -> Result<Vec<String>> {
        let mut cmd = self.cmd(&[
            "log",
            "--no-decorate",
            "--no-show-signature",
            "--format=%h %s",
        ]);
        cmd.arg(format!("--max-count={}", limit.saturating_add(1)))
            .arg(head);
        if let Some(oid) = exclude {
            cmd.arg(format!("^{oid}"));
        } else if let Some(remote) = remote {
            cmd.arg("--not").arg(format!("--remotes={remote}"));
        } else {
            cmd.args(["--not", "--remotes"]);
        }
        cmd.arg("--");
        let data = job.bytes(cmd).context("Could not read unpushed commits")?;
        Ok(String::from_utf8_lossy(&data).lines().map(label).collect())
    }
}

fn push_remote_name<'a>(remotes: &'a str, configured: &'a str) -> Option<&'a str> {
    if !configured.is_empty() {
        return remotes.lines().find(|name| *name == configured);
    }
    if remotes.lines().any(|name| name == "origin") {
        return Some("origin");
    }
    let mut names = remotes.lines();
    let first = names.next()?;
    names.next().is_none().then_some(first)
}
