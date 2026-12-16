use crate::changes::IndexReview;
use crate::git::{Comparison, File, Repo, Side, label, path, trim_lf};
use crate::input::TextInput;
use crate::process::{Job, run_write};
use anyhow::{Context, Result, ensure};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path};

#[derive(Clone)]
pub struct Entry {
    pub reference: String,
    pub oid: String,
    pub subject: String,
}

pub struct StashedFile {
    pub section: &'static str,
    pub file: File,
    pub range: Comparison,
}

impl Entry {
    pub fn list(repo: &Repo, job: &Job) -> Result<Vec<Self>> {
        let data = job.bytes(repo.cmd(&["stash", "list", "--format=%H%x00%gs"]))?;
        data.split(|b| *b == b'\n')
            .filter(|line| !line.is_empty())
            .enumerate()
            .map(|(index, line)| {
                let mut fields = line.splitn(2, |b| *b == 0);
                let oid = std::str::from_utf8(fields.next().unwrap())?.to_owned();
                let subject = fields.next().context("Incomplete Git stash record")?;
                Ok(Self {
                    reference: format!("stash@{{{index}}}"),
                    oid,
                    subject: label(&String::from_utf8_lossy(subject)),
                })
            })
            .collect()
    }

    fn verify(&self, repo: &Repo, job: &Job) -> Result<()> {
        let current = job.bytes_with_codes(
            repo.cmd(&[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/{}", self.reference),
            ]),
            &[0, 1],
        )?;
        ensure!(
            trim_lf(&current) == self.oid.as_bytes(),
            "{} changed or disappeared. Reopen Stashes to review the list.",
            self.reference
        );
        Ok(())
    }

    fn parents(&self, repo: &Repo, job: &Job) -> Result<Vec<String>> {
        let parents = String::from_utf8(job.bytes(repo.cmd(&[
            "show",
            "-s",
            "--format=%P",
            "--no-notes",
            &self.oid,
            "--",
        ]))?)?;
        let parents: Vec<_> = parents.split_whitespace().map(str::to_owned).collect();
        ensure!(matches!(parents.len(), 2 | 3), "Unexpected stash parents.");
        Ok(parents)
    }

    // Git restores the third parent *after* applying tracked changes. Check
    // every destination first, including ignored files and dangling links.
    fn check_untracked(&self, repo: &Repo, job: &Job) -> Result<()> {
        let parents = self.parents(repo, job)?;
        let Some(untracked) = parents.get(2) else {
            return Ok(());
        };
        let names =
            job.bytes(repo.cmd(&["ls-tree", "-r", "-z", "--name-only", untracked, "--"]))?;
        for name in names.split(|&b| b == 0).filter(|name| !name.is_empty()) {
            ensure!(!job.cancelled(), "Cancelled");
            let file = path(name);
            ensure!(
                destination(repo, &file)?.is_none(),
                "Cannot restore untracked file {}. The path already exists. Move it aside and review the stash again.",
                label(&file.to_string_lossy())
            );
        }
        Ok(())
    }

    pub fn files(&self, repo: &Repo, job: &Job) -> Result<Vec<StashedFile>> {
        self.verify(repo, job)?;
        // Compare both versions separately. A net diff can hide a staged
        // change undone in the working copy.
        let parents = self.parents(repo, job)?;
        let mut files = Vec::new();
        let mut add = |section, id: &str, parent: Option<&str>| -> Result<()> {
            let range = Comparison {
                id: id.into(),
                parent: parent.map(str::to_owned),
            };
            files.extend(
                repo.files(job, &range, None)?
                    .into_iter()
                    .map(|file| StashedFile {
                        section,
                        file,
                        range: range.clone(),
                    }),
            );
            Ok(())
        };
        add("Staged", &parents[1], Some(&parents[0]))?;
        add("Unstaged", &self.oid, Some(&parents[1]))?;
        if let Some(id) = parents.get(2) {
            add("Untracked", id, None)?;
        }
        Ok(files)
    }
}

// Check each component in order so an obstructing file or symlink cannot
// masquerade as a missing child. Git's reset during stash push can remove
// the obstruction, including an entire directory of untracked files.
fn destination(repo: &Repo, relative: &Path) -> Result<Option<std::fs::FileType>> {
    let mut full = repo.root.clone();
    let mut components = relative.components().peekable();
    while let Some(part) = components.next() {
        ensure!(matches!(part, Component::Normal(_)), "Invalid stash path.");
        full.push(part);
        let kind = match full.symlink_metadata() {
            Ok(meta) => meta.file_type(),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if components.peek().is_none() {
            return Ok(Some(kind));
        }
        ensure!(
            kind.is_dir(),
            "A file or symlink blocks {}. Move it aside before stashing or restoring files.",
            label(&relative.to_string_lossy())
        );
    }
    anyhow::bail!("Empty stash path.")
}

#[derive(PartialEq, Eq)]
pub struct Work {
    pub index: IndexReview,
    pub unstaged: Vec<File>,
    replacements: Vec<File>,
    versions: Vec<u64>,
}

impl Work {
    fn read(repo: &Repo, job: &Job, include: bool) -> Result<Self> {
        let mode = if include { "-uall" } else { "-uno" };
        let status = repo.read_status(job, &[mode, "--ignore-submodules=none"])?;
        let index = IndexReview::read(repo, job, &status)?;
        let unstaged: Vec<_> = status
            .files
            .into_iter()
            .filter_map(|(side, file)| {
                (side == Side::Unstaged && !status.working_gitlinks.contains(&file.path))
                    .then_some(file)
            })
            .collect();
        let versions = unstaged
            .iter()
            .map(|file| version(repo, job, file))
            .collect::<Result<_>>()?;
        Ok(Self {
            index,
            unstaged,
            replacements: Vec::new(),
            versions,
        })
    }

    fn for_save(repo: &Repo, job: &Job, include: bool) -> Result<Self> {
        let mut work = Self::read(repo, job, include)?;
        // A missing tracked path may actually be a directory, or still
        // exist on disk after rm --cached or a staged rename. Git resets
        // those paths to HEAD even without --include-untracked.
        for file in work.index.staged.iter().chain(&work.unstaged) {
            let removed = match file.status.as_str() {
                "D" | "T" => &file.path,
                "R" => file.old.as_ref().context("Missing rename source")?,
                _ => continue,
            };
            ensure!(!job.cancelled(), "Cancelled");
            let Some(kind) = destination(repo, removed)? else {
                continue;
            };
            let name = label(&removed.to_string_lossy());
            ensure!(
                !kind.is_dir(),
                "Stashing could delete the directory {name} and its contents. Move it aside and review Changes again."
            );
            if file.status == "T" {
                continue;
            }
            ensure!(
                kind.is_file() || kind.is_symlink(),
                "Move the special file {name} aside before stashing."
            );
            ensure!(
                !include
                    || !work
                        .unstaged
                        .iter()
                        .any(|f| f.status == "?" && f.path == *removed),
                "Git would save {name} twice and could not restore it cleanly. Stash without including untracked files first."
            );
            let replacement = File {
                path: removed.clone(),
                status: "?".into(),
                old: None,
            };
            work.versions.push(version(repo, job, &replacement)?);
            work.replacements.push(replacement);
        }
        Ok(work)
    }

    pub fn replaces_files(&self) -> bool {
        !self.replacements.is_empty()
    }

    pub fn len(&self) -> usize {
        self.index.staged.len() + self.unstaged.len() + self.replacements.len()
    }

    pub fn row(&self, i: usize) -> (&'static str, &File) {
        if let Some(file) = self.index.staged.get(i) {
            return ("Staged", file);
        }
        let i = i - self.index.staged.len();
        if i >= self.unstaged.len() {
            return ("Replaced", &self.replacements[i - self.unstaged.len()]);
        }
        let file = &self.unstaged[i];
        (
            if file.status == "?" {
                "Untracked"
            } else {
                "Unstaged"
            },
            file,
        )
    }
}

// Git status alone won't notice a second edit to a modified file. Stream
// working bytes without following symlinks or retaining whole files in memory.
fn version(repo: &Repo, job: &Job, file: &File) -> Result<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if file.status == "D" {
        return Ok(0);
    }
    let path = repo.root.join(&file.path);
    let meta = path.symlink_metadata()?;
    let mut hash = DefaultHasher::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode().hash(&mut hash);
    }
    if meta.is_symlink() {
        path.read_link()?.hash(&mut hash);
    } else {
        ensure!(
            meta.is_file(),
            "Cannot stash {}. Review nested repositories or special files separately.",
            file.name()
        );
        let mut reader = std::fs::File::open(path)?;
        let mut buf = [0; 32 * 1024];
        loop {
            ensure!(!job.cancelled(), "Cancelled");
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.write(&buf[..n]);
        }
    }
    Ok(hash.finish())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Apply,
    Pop,
    Drop,
}

impl Action {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Apply => "Apply",
            Self::Pop => "Pop",
            Self::Drop => "Drop",
        }
    }
    pub fn effect(self) -> &'static str {
        match self {
            Self::Apply => "Restore staged and unstaged edits and keep this stash.",
            Self::Pop => {
                "Restore staged and unstaged edits and remove this stash on success. Conflicts keep it."
            }
            Self::Drop => {
                "Permanently remove this stash and its saved edits without applying them."
            }
        }
    }
}

pub enum Operation {
    Save {
        work: Work,
        include: bool,
        message: TextInput,
    },
    Existing {
        entry: Entry,
        action: Action,
        work: Option<Work>,
    },
}

impl Operation {
    pub fn save(repo: &Repo, job: &Job, include: bool, message: TextInput) -> Result<Self> {
        Ok(Self::Save {
            work: Work::for_save(repo, job, include)?,
            include,
            message,
        })
    }

    pub fn existing(repo: &Repo, job: &Job, entry: Entry, action: Action) -> Result<Self> {
        entry.verify(repo, job)?;
        let work = if action == Action::Drop {
            None
        } else {
            entry.check_untracked(repo, job)?;
            Some(Work::read(repo, job, false)?)
        };
        Ok(Self::Existing {
            entry,
            action,
            work,
        })
    }

    pub fn run(&self, repo: &Repo) -> Result<String> {
        let job = Job::default();
        match self {
            Self::Save {
                work,
                include,
                message,
            } => {
                ensure!(work.len() > 0, "There are no selected changes to stash.");
                let tip = || {
                    job.bytes_with_codes(
                        repo.cmd(&["rev-parse", "--verify", "--quiet", "refs/stash"]),
                        &[0, 1],
                    )
                };
                let before = tip()?;
                ensure!(
                    *work == Work::for_save(repo, &job, *include)?,
                    "The checkout or files changed. Review Stash changes again."
                );
                // No path arguments here. Git's internal clean uses its own
                // pathspecs, which --literal-pathspecs would break with -u.
                let mut cmd = repo.cmd(&[
                    "--no-literal-pathspecs",
                    "-c",
                    "submodule.recurse=false",
                    "stash",
                    "push",
                ]);
                if *include {
                    cmd.arg("--include-untracked");
                }
                if !message.value.is_empty() {
                    cmd.arg("-m").arg(&message.value);
                }
                run_write(cmd)?;
                // Git can exit successfully without creating a stash, e.g.
                // when only the recorded submodule commit changed.
                let after = tip()?;
                ensure!(
                    !after.is_empty() && after != before,
                    "Git created no new stash. Check Changes and the stash list. Submodule-only edits may need to be saved separately."
                );
                Ok("Stashed changes".into())
            }
            Self::Existing {
                entry,
                action,
                work,
            } => {
                if let Some(work) = work {
                    ensure!(
                        *work == Work::read(repo, &job, false)?,
                        "The checkout or files changed. Review Stashes again."
                    );
                    entry.check_untracked(repo, &job)?;
                }
                entry.verify(repo, &job)?;
                let reference = format!("refs/{}", entry.reference);
                let cmd = match action {
                    Action::Apply => repo.cmd(&["stash", "apply", "--index", &entry.oid]),
                    Action::Pop => repo.cmd(&["stash", "pop", "--index", &reference]),
                    Action::Drop => repo.cmd(&["stash", "drop", &reference]),
                };
                run_write(cmd).map_err(|error| {
                    if *action == Action::Drop {
                        error
                    } else if job
                        .bytes(repo.cmd(&["ls-files", "-u", "-z"]))
                        .is_ok_and(|bytes| !bytes.is_empty())
                    {
                        error.context("Stash kept. Resolve the conflicted files in Changes.")
                    } else {
                        error.context("Stash kept. Review Changes and the console before retrying.")
                    }
                })?;
                let verb = match action {
                    Action::Apply => "Applied",
                    Action::Pop => "Popped",
                    Action::Drop => "Dropped",
                };
                Ok(format!("{verb} {}", entry.reference))
            }
        }
    }
}
