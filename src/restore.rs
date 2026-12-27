//! Restore one file from a commit into the working tree. An isolated index
//! supplies the preview and the converted contents. The real index is only read.
use crate::file_history::FileRevision;
use crate::git::{Patch, Repo, Side, label, path, read_patch, trim_lf};
use crate::process::{GitCommand, Job, run_write};
use anyhow::{Context, Result, bail, ensure};
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use tempfile::{TempDir, TempPath};

/// The version in the selected commit.
struct Source {
    mode: String,
    oid: String,
}

#[derive(PartialEq, Eq)]
enum Disk {
    Missing,
    File { oid: Vec<u8>, mode: u32 },
    Link(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    Create,
    Recreate,
    Replace,
    DiscardEdits,
    ReplaceUntracked,
}

/// Everything the review depends on in the checkout.
#[derive(PartialEq, Eq)]
struct Target {
    branch: Option<OsString>,
    head: String,
    disk: Disk,
    effect: Effect,
}

pub struct Restore {
    pub file: FileRevision,
    pub subject: String,
    pub patch: Patch,
    pub limit: usize,
    pub scroll: usize,
    pub pan: usize,
    source: Source,
    target: Target,
}

fn name(file: &Path) -> String {
    label(&file.to_string_lossy())
}

// Git checks the path again when it enters the isolated index, including
// names that a file system would resolve to .git.
fn require_safe(file: &Path) -> Result<()> {
    let mut parts = file.components().peekable();
    ensure!(
        parts.peek().is_some()
            && parts.all(
                |part| matches!(part, Component::Normal(name) if !name.eq_ignore_ascii_case(".git"))
            ),
        "Refusing the unsafe path {}.",
        name(file)
    );
    Ok(())
}

// Never write through a link, over a file used as a directory or into
// another repository. Missing directories are created later.
fn check_parents(repo: &Repo, job: &Job, file: &Path) -> Result<()> {
    let mut parent = PathBuf::new();
    for component in file.parent().unwrap_or(Path::new("")).components() {
        parent.push(component);
        let mut entry = OsString::from(":0:");
        entry.push(&parent);
        let mut query = repo.cmd(&["rev-parse", "--verify", "--quiet"]);
        query.arg(entry);
        ensure!(
            job.bytes_with_codes(query, &[0, 1])?.is_empty(),
            "The index has a file or submodule at {}. Cannot restore a file inside it.",
            name(&parent)
        );
        let directory = repo.root.join(&parent);
        match directory.symlink_metadata() {
            Ok(meta) => ensure!(
                meta.is_dir(),
                "{} is a symlink or a file. Refusing to restore through it.",
                name(&parent)
            ),
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        }
        ensure!(
            matches!(directory.join(".git").symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound),
            "{} is another Git repository. Restore the file there.",
            name(&parent)
        );
    }
    Ok(())
}

#[cfg(unix)]
fn permissions(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode()
}
#[cfg(not(unix))]
fn permissions(meta: &fs::Metadata) -> u32 {
    u32::from(meta.permissions().readonly())
}

impl Disk {
    fn read(repo: &Repo, job: &Job, file: &Path) -> Result<Self> {
        let disk = repo.root.join(file);
        let meta = match disk.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::Missing),
            Err(e) => return Err(e.into()),
        };
        if meta.is_symlink() {
            return Ok(Self::Link(fs::read_link(disk)?));
        }
        ensure!(
            meta.is_file(),
            "{} is a directory or special file on disk. Move it aside first.",
            name(file)
        );
        let mut hash = repo.cmd(&["hash-object", "--no-filters", "--"]);
        hash.arg(file);
        Ok(Self::File {
            oid: job.bytes(hash)?,
            mode: permissions(&meta),
        })
    }
}

impl Target {
    fn read(repo: &Repo, job: &Job, file: &Path) -> Result<Self> {
        let status = repo.read_status(job, &["-uno"])?;
        let listed = |side| {
            status.files[status.section(side)]
                .iter()
                .any(|(_, f)| f.path == file)
        };
        ensure!(
            !listed(Side::Conflicted),
            "Resolve the conflict in {} before restoring another version.",
            name(file)
        );
        check_parents(repo, job, file)?;
        let disk = Disk::read(repo, job, file)?;
        // -v marks assume-unchanged and sparse entries, whose edits Git hides.
        let mut query = repo.cmd(&["ls-files", "--cached", "-v", "-z", "--"]);
        query.arg(file);
        let entries = job.bytes(query)?;
        let flag = entries
            .split(|&b| b == 0)
            .filter(|entry| entry.len() > 2)
            .find(|entry| path(&entry[2..]) == file)
            .map(|entry| entry[0]);
        let effect = match (&disk, flag) {
            (Disk::Missing, None) => Effect::Create,
            (Disk::Missing, Some(_)) => Effect::Recreate,
            (_, None) => Effect::ReplaceUntracked,
            (_, Some(b'H')) if !listed(Side::Unstaged) => Effect::Replace,
            _ => Effect::DiscardEdits,
        };
        Ok(Self {
            branch: status.local_branch,
            head: status.oid,
            disk,
            effect,
        })
    }
}

fn isolated(repo: &Repo, index: &TempDir, args: &[&str]) -> GitCommand {
    let mut cmd = repo.cmd(&[
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "diff.autoRefreshIndex=true",
        "-c",
        "diff.suppressBlankEmpty=false",
    ]);
    cmd.args(args)
        .env("GIT_INDEX_FILE", index.path().join("index"));
    cmd
}

impl Source {
    fn find(repo: &Repo, job: &Job, revision: &str, file: &Path) -> Result<Self> {
        let mut list = repo.cmd(&["ls-tree", "-z", revision, "--"]);
        list.arg(file);
        let entries = job.bytes(list)?;
        let meta = entries
            .split(|&b| b == 0)
            .find_map(|entry| {
                let tab = entry.iter().position(|&b| b == b'\t')?;
                (path(&entry[tab + 1..]) == file)
                    .then(|| String::from_utf8_lossy(&entry[..tab]).into_owned())
            })
            .with_context(|| format!("{} is not in commit {revision:.10}.", name(file)))?;
        let fields: Vec<_> = meta.split(' ').collect();
        let [mode, kind, oid] = fields[..] else {
            bail!("Incomplete Git tree entry");
        };
        ensure!(
            kind == "blob",
            "{} is a submodule or directory in that commit. Select a file.",
            name(file)
        );
        Ok(Self {
            mode: mode.into(),
            oid: oid.into(),
        })
    }

    // Copy the .gitattributes entries that apply too. Git falls back to them
    // when they are missing on disk.
    fn index(&self, repo: &Repo, job: &Job, file: &Path) -> Result<TempDir> {
        let index = tempfile::tempdir()?;
        let mut attributes = repo.cmd(&["ls-files", "--stage", "-z", "--"]);
        attributes.args(
            file.ancestors()
                .skip(1)
                .map(|dir| dir.join(".gitattributes")),
        );
        let mut entries = job.bytes(attributes)?;
        entries.extend(format!("{} {} 0\t", self.mode, self.oid).bytes());
        entries.extend_from_slice(file.as_os_str().as_encoded_bytes());
        entries.push(0);
        let add = isolated(
            repo,
            &index,
            &["update-index", "--add", "-z", "--index-info"],
        );
        job.bytes_with_input(add, &entries)
            .with_context(|| format!("Git refuses to restore {}", name(file)))?;
        Ok(index)
    }
}

impl Restore {
    pub fn review(repo: &Repo, job: &Job, file: FileRevision, limit: usize) -> Result<Self> {
        let revision = file
            .revision
            .as_deref()
            .context("Select a file in a commit to restore.")?;
        require_safe(&file.path)?;
        let source = Source::find(repo, job, revision, &file.path)?;
        // Read the target before the preview. An edit in between then fails
        // the check on confirmation.
        let target = Target::read(repo, job, &file.path)?;
        let index = source.index(repo, job, &file.path)?;
        // The reverse of the unstaged diff leads from the disk to the source.
        let mut diff = isolated(
            repo,
            &index,
            &[
                "diff",
                "-R",
                "-p",
                "--no-renames",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-relative",
                "--src-prefix=b/",
                "--dst-prefix=a/",
                "--",
            ],
        );
        diff.arg(&file.path);
        let patch = read_patch(job, diff, &[0], limit, None)?;
        ensure!(
            !patch.raw.is_empty(),
            "{} on disk already matches commit {revision:.10}.",
            name(&file.path)
        );
        let subject =
            job.bytes(repo.cmd(&["show", "-s", "--no-notes", "--format=%s", revision, "--"]))?;
        Ok(Self {
            subject: label(&String::from_utf8_lossy(trim_lf(&subject))),
            file,
            patch,
            limit,
            scroll: 0,
            pan: 0,
            source,
            target,
        })
    }

    pub fn name(&self) -> String {
        name(&self.file.path)
    }

    pub fn revision(&self) -> &str {
        self.file.revision.as_deref().unwrap_or_default()
    }

    pub fn effect(&self) -> &'static str {
        match self.target.effect {
            Effect::Create => "Create this file on disk. It stays untracked.",
            Effect::Recreate => "Recreate this file on disk.",
            Effect::Replace => "Replace this file on disk.",
            Effect::DiscardEdits => {
                "Replace this file on disk. Its unstaged edits are permanently lost."
            }
            Effect::ReplaceUntracked => {
                "Replace this untracked file. Git has no copy of its current contents."
            }
        }
    }

    fn verify(&self, repo: &Repo, job: &Job) -> Result<()> {
        ensure!(
            Target::read(repo, job, &self.file.path)? == self.target,
            "The checkout or {} changed. Review the restore again.",
            self.name()
        );
        Ok(())
    }

    pub fn run(&self, repo: &Repo) -> Result<String> {
        let job = Job::default();
        let file = &self.file.path;
        self.verify(repo, &job)?;
        let index = self.source.index(repo, &job, file)?;
        // Let Git convert the contents beside the destination. The current file
        // stays in place until the new one is complete, even if a filter fails.
        let mut nearest = file.parent().unwrap_or(Path::new(""));
        while !repo.root.join(nearest).is_dir() {
            nearest = nearest.parent().context("The working tree is missing.")?;
        }
        let staging = tempfile::Builder::new()
            .prefix(".gitarus-")
            .tempdir_in(repo.root.join(nearest))?;
        let mut prefix = OsString::from("--prefix=");
        prefix.push(staging.path());
        prefix.push("/");
        let mut checkout = isolated(repo, &index, &["checkout-index"]);
        checkout.arg(prefix).arg("--").arg(file);
        run_write(checkout)?;

        // A filter can take a while. Check the destination again right before
        // the rename, and never replace a file that was absent in the review.
        self.verify(repo, &job)?;
        let destination = repo.root.join(file);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        let ready = TempPath::try_from_path(staging.path().join(file))?;
        let moved = if self.target.disk == Disk::Missing {
            ready.persist_noclobber(&destination)
        } else {
            ready.persist(&destination)
        };
        moved
            .map_err(|e| e.error)
            .with_context(|| format!("Could not write {}", self.name()))?;
        Ok(format!(
            "Restored {} from {:.10}",
            self.name(),
            self.revision()
        ))
    }
}
