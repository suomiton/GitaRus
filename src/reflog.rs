//! Browse where HEAD has been. Recovery only adds a branch at an old commit.
use crate::branches::{BranchKey, valid_name};
use crate::git::{Repo, label};
use crate::process::{Job, checked, run_write};
use anyhow::{Context, Result, ensure};

#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    pub oid: String,
    /// When HEAD moved, not when the commit was written.
    pub date: String,
    pub action: String,
    pub subject: String,
}

#[derive(Default)]
pub struct Page {
    pub entries: Vec<Entry>,
    pub more: bool,
}

pub const PAGE: usize = 200;

pub fn read(repo: &Repo, job: &Job, limit: usize) -> Result<Page> {
    if job
        .bytes(repo.cmd(&["rev-parse", "--revs-only", "HEAD"]))?
        .is_empty()
    {
        return Ok(Page::default());
    }
    // An explicit date format makes %gd show the time of the entry.
    let mut cmd = repo.cmd(&[
        "log",
        "--walk-reflogs",
        "--no-notes",
        "--no-patch",
        "--no-decorate",
        "--date=iso",
        "--format=tformat:%H%x00%gd%x00%gs%x00%s",
    ]);
    cmd.arg(format!("--max-count={}", limit.saturating_add(1)))
        .args(["HEAD", "--"]);
    let output = job.bytes(cmd)?;
    let mut entries = output
        .split(|&b| b == b'\n')
        .filter(|row| !row.is_empty())
        .map(|row| {
            let text = String::from_utf8_lossy(row);
            let fields: Vec<_> = text.splitn(4, '\0').collect();
            ensure!(fields.len() == 4, "Incomplete Git reflog record");
            let date = fields[1].split_once("@{").map_or(fields[1], |(_, d)| d);
            Ok(Entry {
                oid: fields[0].into(),
                date: label(date.trim_end_matches('}')),
                // Clone and pull can record the original URL in the reflog.
                action: label(&crate::url::redact(fields[2])),
                subject: label(&crate::url::redact(fields[3])),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let more = entries.len() > limit;
    entries.truncate(limit);
    Ok(Page { entries, more })
}

impl Entry {
    pub fn inspect(&self, repo: &Repo, job: &Job) -> Result<Vec<String>> {
        const SHOWN: usize = 5;
        let detail = repo.detail(job, &self.oid)?;
        let mut query = repo.cmd(&["for-each-ref", "--format=%(refname)"]);
        query
            .arg(format!("--count={}", SHOWN + 1))
            .args(["--contains", &self.oid])
            .args(["refs/heads", "refs/remotes", "refs/tags"]);
        let refs = job.bytes(query)?;
        let refs = String::from_utf8_lossy(&refs);
        let mut names: Vec<_> = refs
            .lines()
            .map(|name| {
                let short = ["refs/heads/", "refs/remotes/", "refs/"]
                    .iter()
                    .find_map(|prefix| name.strip_prefix(prefix));
                label(short.unwrap_or(name))
            })
            .collect();
        if names.len() > SHOWN {
            names.truncate(SHOWN);
            names.push("…".into());
        }
        let mut lines = vec![
            format!("HEAD moved  {}", self.date),
            format!("Action      {}", self.action),
            if names.is_empty() {
                "No branch or tag contains this commit. Git can delete it later.".into()
            } else {
                format!("Kept by     {}", names.join(", "))
            },
            String::new(),
        ];
        lines.extend(detail.text.iter().map(|line| crate::url::redact(line)));
        Ok(lines)
    }
}

/// Create a branch without switching to it.
#[derive(Clone)]
pub struct Recover {
    pub entry: Entry,
    pub name: String,
}

impl Recover {
    pub fn description(&self) -> String {
        format!(
            "Create a local branch at {:.10} without switching to it. HEAD, the index and your files stay unchanged.\n{:.256}",
            self.entry.oid, self.entry.subject
        )
    }

    pub fn success_message(&self) -> String {
        format!(
            "Recovered {:.10} into {}. The checkout is unchanged.",
            self.entry.oid, self.name
        )
    }

    pub fn run(&self, repo: &Repo) -> Result<BranchKey> {
        valid_name(repo, self.name.as_ref())?;
        let object = format!("{}^{{commit}}", self.entry.oid);
        checked(repo.cmd(&["cat-file", "-e", &object]))
            .context("This commit is no longer available. Open the reflog again")?;
        // Without -f Git refuses a name that is already taken.
        run_write(repo.cmd(&["branch", "--no-track", "--", &self.name, &self.entry.oid]))?;
        Ok((None, self.name.clone().into()))
    }
}
