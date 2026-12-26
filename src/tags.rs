//! Tags are identified by their full ref and object. An annotated tag is an
//! object of its own, separate from the commit it points to.
use crate::git::{Commit, Repo, label, path, trim_lf};
use crate::process::{Job, run_write};
use crate::remotes::Remote;
use anyhow::{Result, ensure};
use std::ffi::OsString;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub reference: OsString,
    /// The tag object, or the tagged object for a lightweight tag.
    pub oid: String,
    pub annotated: bool,
    /// The tagged object and its type.
    pub target: String,
    pub kind: String,
    pub date: String,
    pub subject: String,
}

impl Tag {
    pub fn list(repo: &Repo, job: &Job) -> Result<Vec<Self>> {
        let bytes = job.bytes(repo.cmd(&[
            "for-each-ref",
            "--sort=refname",
            "--sort=-creatordate",
            "--format=%(refname)%00%(objectname)%00%(objecttype)%00%(*objectname)%00%(*objecttype)%00%(creatordate:short)%00%(contents:subject)",
            "refs/tags",
        ]))?;
        bytes
            .split(|&b| b == b'\n')
            .filter(|row| !row.is_empty())
            .map(|row| {
                let fields: Vec<_> = row.splitn(7, |&b| b == 0).collect();
                ensure!(fields.len() == 7, "Incomplete Git tag record");
                let text = |i: usize| String::from_utf8_lossy(fields[i]).into_owned();
                let annotated = fields[2] == b"tag";
                Ok(Self {
                    reference: path(fields[0]).into_os_string(),
                    oid: text(1),
                    annotated,
                    target: text(if annotated { 3 } else { 1 }),
                    kind: text(if annotated { 4 } else { 2 }),
                    date: text(5),
                    subject: label(&text(6)),
                })
            })
            .collect()
    }

    pub fn name(&self) -> String {
        let reference = self.reference.to_string_lossy();
        label(reference.strip_prefix("refs/tags/").unwrap_or(&reference))
    }

    pub fn is_commit(&self) -> bool {
        self.kind == "commit"
    }

    fn verify(&self, repo: &Repo, job: &Job) -> Result<()> {
        ensure!(
            local_oid(repo, job, &self.reference)?.as_deref() == Some(&self.oid),
            "Tag {} changed or disappeared. Review the tags again.",
            self.name()
        );
        Ok(())
    }

    fn summary(&self) -> String {
        if self.annotated {
            format!(
                "Annotated tag object {:.10} → {} {:.10}",
                self.oid, self.kind, self.target
            )
        } else {
            format!("Lightweight tag → {} {:.10}", self.kind, self.target)
        }
    }

    pub fn inspect(&self, repo: &Repo, job: &Job) -> Result<Vec<String>> {
        self.verify(repo, job)?;
        let mut lines = vec![format!(
            "Ref        {}",
            label(&self.reference.to_string_lossy())
        )];
        if self.annotated {
            // The object also holds the message and any signature.
            const LIMIT: u64 = 64 * 1024;
            let text = job.read(repo.cmd(&["cat-file", "tag", &self.oid]), &[0], |reader| {
                use std::io::Read;
                let mut bytes = Vec::new();
                reader.take(LIMIT).read_to_end(&mut bytes)?;
                let full = bytes.len() as u64 == LIMIT;
                Ok((String::from_utf8_lossy(&bytes).into_owned(), full))
            })?;
            let (headers, message) = text.split_once("\n\n").unwrap_or((&text, ""));
            lines.push("Type       Annotated".into());
            lines.push(format!("Tag object {}", self.oid));
            if let Some(tagger) = headers
                .lines()
                .find_map(|line| line.strip_prefix("tagger "))
            {
                let name = tagger.rsplitn(3, ' ').last().unwrap_or(tagger);
                lines.push(format!("Tagger     {}", label(name)));
                lines.push(format!("Date       {}", self.date));
            }
            lines.push(String::new());
            lines.extend(message.trim_end().lines().map(label));
            lines.push(String::new());
        } else {
            lines.push("Type       Lightweight".into());
        }
        lines.push(format!("Target     {} {}", self.kind, self.target));
        if self.is_commit() {
            let bytes = job.bytes(repo.cmd(&[
                "show",
                "-s",
                "--no-notes",
                "--format=%an, %as%n%s",
                &self.target,
                "--",
            ]))?;
            lines.extend(String::from_utf8_lossy(&bytes).lines().map(label));
        }
        Ok(lines)
    }
}

fn local_oid(repo: &Repo, job: &Job, reference: &OsString) -> Result<Option<String>> {
    let mut query = repo.cmd(&["rev-parse", "--verify", "--quiet"]);
    query.arg(reference);
    let oid = String::from_utf8(job.bytes_with_codes(query, &[0, 1])?)?;
    Ok((!oid.is_empty()).then(|| oid.trim().to_owned()))
}

#[derive(Clone)]
pub enum Change {
    Create {
        commit: Arc<Commit>,
        name: String,
        /// None creates a lightweight tag.
        message: Option<String>,
    },
    DeleteLocal(Tag),
    Push(Tag, Remote),
    DeleteRemote(Tag, Remote),
}

#[derive(Clone)]
pub struct Operation(Change);

impl Operation {
    pub fn review(repo: &Repo, job: &Job, change: Change) -> Result<Self> {
        match &change {
            Change::Create { commit, name, .. } => {
                let mut reference = OsString::from("refs/tags/");
                reference.push(name);
                let mut check = repo.cmd(&["check-ref-format"]);
                check.arg(&reference);
                ensure!(
                    !name.is_empty() && !name.starts_with('-') && job.bytes(check).is_ok(),
                    "Enter a valid tag name, such as v1.0."
                );
                ensure!(
                    local_oid(repo, job, &reference)?.is_none(),
                    "Tag {name} already exists. Choose another name."
                );
                let object = job.bytes(repo.cmd(&["cat-file", "-t", &commit.id]));
                ensure!(
                    object.is_ok_and(|kind| trim_lf(&kind) == b"commit"),
                    "The selected commit is no longer available. Refresh History."
                );
            }
            Change::DeleteLocal(tag) => tag.verify(repo, job)?,
            Change::Push(tag, remote) | Change::DeleteRemote(tag, remote) => {
                tag.verify(repo, job)?;
                remote.verify(repo, job)?;
                ensure!(
                    !remote.push.is_empty(),
                    "Remote {} has no push URL.",
                    remote.name
                );
            }
        }
        Ok(Self(change))
    }

    /// Deleting from a server requires typing the full target.
    pub fn typed_name(&self) -> Option<String> {
        match &self.0 {
            Change::DeleteRemote(tag, remote) => Some(format!("{}/{}", remote.name, tag.name())),
            _ => None,
        }
    }

    pub fn title(&self) -> &'static str {
        match &self.0 {
            Change::Create {
                message: Some(_), ..
            } => "Create annotated tag",
            Change::Create { .. } => "Create lightweight tag",
            Change::DeleteLocal(_) => "Delete local tag",
            Change::Push(..) => "Push tag",
            Change::DeleteRemote(..) => "Delete tag on remote",
        }
    }

    pub fn description(&self) -> String {
        let destination = |remote: &Remote| {
            let mut lines: Vec<_> = remote
                .push
                .iter()
                .map(|url| format!("Destination  {}", crate::remotes::display(url)))
                .collect();
            if lines.len() > 1 {
                lines.push(format!(
                    "Git updates these {} destinations separately. If one fails, others may still change.",
                    lines.len()
                ));
            }
            lines.join("\n")
        };
        match &self.0 {
            Change::Create {
                commit,
                name,
                message,
            } => {
                let target = format!("{:.10}  {:.256}", commit.id, commit.subject);
                let message = message.as_ref().map_or_else(String::new, |message| {
                    let text = message.lines().map(label).collect::<Vec<_>>();
                    format!("\nMessage\n{}", text.join("\n"))
                });
                format!("Tag {name} at\n{target}\nThe tag stays local until you push it.{message}")
            }
            Change::DeleteLocal(tag) => format!(
                "Delete {} from this repository. Copies on remotes stay.\n{}\n{}",
                label(&tag.reference.to_string_lossy()),
                tag.summary(),
                tag.subject
            ),
            Change::Push(tag, remote) => format!(
                "Push {} to {}. No branch or other tag is sent.\n{}\n{}",
                label(&tag.reference.to_string_lossy()),
                remote.name,
                destination(remote),
                tag.summary()
            ),
            Change::DeleteRemote(tag, remote) => format!(
                "Type {}/{} to delete the tag from {}. The local tag stays.\n{}\n{}\nGit deletes it only if the remote tag is still {:.10}.",
                remote.name,
                tag.name(),
                remote.name,
                destination(remote),
                tag.summary(),
                tag.oid
            ),
        }
    }

    pub fn success_message(&self) -> String {
        match &self.0 {
            Change::Create { name, .. } => format!("Created tag {name}"),
            Change::DeleteLocal(tag) => format!("Deleted local tag {}", tag.name()),
            Change::Push(tag, remote) => format!("Pushed tag {} to {}", tag.name(), remote.name),
            Change::DeleteRemote(tag, remote) => {
                format!("Deleted tag {} from {}", tag.name(), remote.name)
            }
        }
    }

    pub fn run(&self, repo: &Repo) -> Result<()> {
        Self::review(repo, &Job::default(), self.0.clone())?;
        // Ignore push settings that would send submodules or more tags.
        const PUSH: [&str; 3] = ["push", "--no-follow-tags", "--recurse-submodules=no"];
        let cmd = match &self.0 {
            Change::Create {
                commit,
                name,
                message,
            } => {
                let mut cmd = repo.cmd(&["tag"]);
                match message {
                    // Keep message lines that start with #.
                    Some(message) => cmd
                        .args(["--annotate", "--cleanup=whitespace", "-m"])
                        .arg(message),
                    // tag.gpgSign would turn this into a tag object.
                    None => cmd.arg("--no-sign"),
                };
                cmd.args(["--", name, &commit.id]);
                cmd
            }
            Change::DeleteLocal(tag) => {
                let mut cmd = repo.cmd(&["update-ref", "--no-deref", "-d"]);
                cmd.arg(&tag.reference).arg(&tag.oid);
                cmd
            }
            Change::Push(tag, remote) => {
                let mut spec = OsString::from(&tag.oid);
                spec.push(":");
                spec.push(&tag.reference);
                let mut cmd = repo.cmd(&PUSH);
                cmd.arg("--").arg(&remote.name).arg(spec);
                cmd
            }
            Change::DeleteRemote(tag, remote) => {
                let mut lease = OsString::from("--force-with-lease=");
                lease.push(&tag.reference);
                lease.push(":");
                lease.push(&tag.oid);
                let mut cmd = repo.cmd(&PUSH);
                cmd.arg(lease)
                    .args(["--delete", "--"])
                    .arg(&remote.name)
                    .arg(&tag.reference);
                cmd
            }
        };
        // Git updates each push URL on its own, so a failure at one of them does
        // not undo or prevent the change at another.
        run_write(cmd).map_err(|error| match &self.0 {
            Change::Push(_, remote) if remote.push.len() > 1 => error.context(format!(
                "Push failed for at least one destination of {}. Others may have received the tag. Check each one before trying again.",
                remote.name
            )),
            Change::DeleteRemote(_, remote) if remote.push.len() > 1 => error.context(format!(
                "Deletion failed for at least one destination of {}. Others may have deleted the tag. Check each one before trying again.",
                remote.name
            )),
            Change::DeleteRemote(_, remote) if error.to_string().contains("stale info") => error
                .context(format!(
                    "Git refused the deletion. The tag on {} is missing or differs from the one you reviewed.",
                    remote.name
                )),
            _ => error,
        })
    }
}
