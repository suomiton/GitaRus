use crate::git::{File, Repo, Side};
use crate::process::{Job, run_write};
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

pub struct Revert {
    pub side: Side,
    pub files: Vec<File>,
    pub deletions: usize,
    patch: Vec<u8>,
    branch: Option<OsString>,
}

// Use Git's binary patch format for contents, modes, symlinks, and rename pairs.
// Explicit prefixes keep personal diff presentation settings out of the patch.
fn diff(repo: &Repo, args: &[&str]) -> crate::process::GitCommand {
    let mut cmd = repo.cmd(&[
        "diff",
        "--binary",
        "--full-index",
        "--no-ext-diff",
        "--no-textconv",
        "--no-relative",
        "--no-color",
        "--submodule=short",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--find-renames",
    ]);
    cmd.args(args);
    cmd
}

fn reverse_patch(repo: &Repo, side: Side, files: &[&File]) -> Result<Vec<u8>> {
    let mut patch = Vec::new();
    for batch in files.chunks(16) {
        let mut cmd = diff(repo, &["-R"]);
        if side == Side::Staged {
            cmd.arg("--cached");
        }
        cmd.arg("--")
            .args(batch.iter().flat_map(|f| f.index_paths()));
        patch.extend(Job::default().bytes(cmd)?);
    }
    Ok(patch)
}

pub(crate) fn patch_file(bytes: &[u8]) -> Result<tempfile::NamedTempFile> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(bytes)?;
    Ok(file)
}

pub(crate) fn apply(repo: &Repo, patch: &Path, args: &[&str]) -> Result<()> {
    let mut cmd = repo.cmd(&["apply", "--whitespace=nowarn"]);
    cmd.args(args).arg("--").arg(patch);
    if args.contains(&"--check") {
        Job::default().bytes(cmd).map(|_| ())
    } else {
        run_write(cmd)
    }
}

impl Revert {
    pub fn review(repo: &Repo, side: Side, files: Vec<File>) -> Result<Self> {
        ensure!(
            side != Side::Conflicted,
            "Resolve conflicted files before reverting them."
        );
        let (mut files, untracked): (Vec<_>, Vec<_>) =
            files.into_iter().partition(|f| f.status != "?");
        let tracked: Vec<_> = files.iter().collect();
        let branch = check_paths(repo, side, &tracked)?;
        let mut patch = reverse_patch(repo, side, &tracked)?;
        ensure!(
            !patch
                .split(|b| *b == b'\n')
                .any(|line| line.ends_with(b" 160000")
                    && (line.starts_with(b"index ")
                        || line.starts_with(b"new file mode ")
                        || line.starts_with(b"deleted file mode "))),
            "Open the submodule to revert changes in its own working tree."
        );
        ensure!(
            tracked.is_empty() || !patch.is_empty(),
            "There are no tracked edits to revert. Refresh Changes to review the selection."
        );
        let deletions = untracked_deletions(repo, &untracked)?;
        let deletion_count = deletions.len();
        if !deletions.is_empty() {
            patch.extend(deletion_patch(repo, &deletions)?);
        }
        files.extend(deletions);
        ensure!(!files.is_empty(), "Select a file to revert.");
        Ok(Self {
            files,
            side,
            patch,
            branch,
            deletions: deletion_count,
        })
    }

    pub fn run(&self, repo: &Repo) -> Result<()> {
        self.verify(repo)?;
        let delta = patch_file(&self.patch)?;
        if self.side == Side::Unstaged {
            return apply(repo, delta.path(), &[]);
        }
        let work = self.staged_work_patch(repo)?;
        let work = (!work.is_empty()).then(|| patch_file(&work)).transpose()?;
        if let Some(work) = &work {
            apply(repo, work.path(), &["--check"])?;
        }
        apply(repo, delta.path(), &["--cached"])?;
        if let Some(work) = work
            && let Err(error) = apply(repo, work.path(), &[])
        {
            apply(repo, delta.path(), &["--cached", "--reverse"])
                .with_context(|| format!("Working copy update failed ({error:#}) and Git could not restore the staged changes"))?;
            return Err(error);
        }
        Ok(())
    }

    fn verify(&self, repo: &Repo) -> Result<()> {
        let live = Self::review(repo, self.side, self.files.clone())?;
        ensure!(
            live.branch == self.branch && live.files == self.files && live.patch == self.patch,
            "The checkout or selected changes changed during review. Open the confirmation again."
        );
        Ok(())
    }

    pub fn success_message(&self) -> String {
        let restored = self.files.len() - self.deletions;
        match (restored, self.deletions) {
            (_, 0) => format!("Reverted {}", crate::counted(restored, "file")),
            (0, n) => format!("Deleted {}", crate::counted(n, "untracked file")),
            (_, n) => format!(
                "Reverted {} and deleted {}",
                crate::counted(restored, "file"),
                crate::counted(n, "untracked file")
            ),
        }
    }

    fn staged_work_patch(&self, repo: &Repo) -> Result<Vec<u8>> {
        let mut work = Vec::new();
        for file in &self.files {
            let exists = match repo.root.join(&file.path).symlink_metadata() {
                Ok(_) => true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(e) => return Err(e.into()),
            };
            // Staged additions become untracked. Preserve an independent deletion or
            // a replacement created on disk after a staged deletion.
            if matches!(file.status.as_str(), "A" | "C")
                || (file.status == "D" && exists)
                || (!matches!(file.status.as_str(), "D" | "R") && !exists)
            {
                continue;
            }
            work.push(file);
        }
        let patch = reverse_patch(repo, Side::Staged, &work)?;
        if patch.is_empty() {
            return Ok(patch);
        }
        let delta = patch_file(&patch)?;
        if apply(repo, delta.path(), &["--check"]).is_ok() {
            return Ok(patch);
        }
        let mut merged = Vec::new();
        for file in work {
            let patch = reverse_patch(repo, Side::Staged, &[file])?;
            if patch.is_empty() {
                continue;
            }
            let delta = patch_file(&patch)?;
            if apply(repo, delta.path(), &["--check"]).is_ok() {
                merged.extend(patch);
            } else {
                merged.extend(merge_unstaged(repo, file, delta.path()).with_context(|| format!(
                    "Git could not separate the staged and unstaged edits to {}. Both versions were kept", file.name()
                ))?);
            }
        }
        Ok(merged)
    }
}

// An isolated index lets Git produce one deletion patch for the exact paths,
// including empty files, binary data and symlinks. The real index stays intact.
fn deletion_patch(repo: &Repo, files: &[File]) -> Result<Vec<u8>> {
    let temp = tempfile::tempdir()?;
    let index = temp.path().join("index");
    let paths = temp.path().join("paths");
    let mut names = Vec::new();
    for file in files {
        names.extend_from_slice(file.path.as_os_str().as_encoded_bytes());
        names.push(0);
    }
    std::fs::write(&paths, &names)?;
    let mut add = repo.cmd(&[
        "-c",
        "core.hooksPath=/dev/null",
        "add",
        "--intent-to-add",
        "--pathspec-file-nul",
        "--pathspec-from-file",
    ]);
    add.env("GIT_INDEX_FILE", &index).arg(&paths);
    let job = Job::default();
    job.bytes(add)?;
    // A selected file could have become a directory while Git resolved its pathspec.
    let mut list = repo.cmd(&["ls-files", "-z"]);
    list.env("GIT_INDEX_FILE", &index);
    ensure!(
        job.bytes(list)? == names,
        "The selected paths changed. Review Changes again."
    );
    let mut cmd = diff(repo, &["--ita-invisible-in-index", "-R", "--"]);
    cmd.env("GIT_INDEX_FILE", &index);
    let patch = job.bytes(cmd)?;
    ensure!(
        !patch.is_empty(),
        "The untracked files changed. Review Changes again."
    );
    Ok(patch)
}

fn untracked_deletions(repo: &Repo, selected: &[File]) -> Result<Vec<File>> {
    let mut files = Vec::new();
    for batch in selected.chunks(16) {
        let entries =
            repo.untracked_files(&Job::default(), batch.iter().map(|f| f.path.as_path()))?;
        for selected in batch {
            let present = entries.iter().any(|f| {
                f.path == selected.path
                    || (selected.untracked_directory() && f.path.starts_with(&selected.path))
            });
            ensure!(
                present,
                "{} is no longer an untracked selection. Review Changes again.",
                selected.name()
            );
        }
        files.extend(entries);
    }
    files.sort_by(|a, b| {
        a.path
            .as_os_str()
            .as_encoded_bytes()
            .cmp(b.path.as_os_str().as_encoded_bytes())
    });
    files.dedup_by(|a, b| a.path == b.path);
    for file in &files {
        let kind = repo.root.join(&file.path).symlink_metadata()?.file_type();
        ensure!(
            kind.is_file() || kind.is_symlink(),
            "{} is not a regular file or symlink. Select individual files to delete.",
            file.name()
        );
    }
    Ok(files)
}

fn check_paths(repo: &Repo, side: Side, files: &[&File]) -> Result<Option<OsString>> {
    let status = repo.status(&Job::default())?;
    let current: BTreeMap<_, _> = status.files[status.section(side)]
        .iter()
        .map(|(_, f)| (&f.path, f))
        .collect();
    let selected: BTreeSet<_> = files.iter().flat_map(|f| f.index_paths()).collect();
    for &file in files {
        ensure!(
            current.get(&file.path) == Some(&file),
            "The status of {} changed. Review Changes again.",
            file.name()
        );
    }
    // Git recursively matches a pathspec for a former file that is now a directory.
    for path in current
        .values()
        .filter(|f| f.status != "?")
        .flat_map(|f| f.index_paths())
    {
        ensure!(
            selected.contains(path) || !path.ancestors().skip(1).any(|p| selected.contains(p)),
            "The selection also covers {}. Review and mark the affected files together.",
            path.display()
        );
    }
    Ok(status.local_branch)
}

// Reconcile partially staged files in an isolated index. A conflict here leaves
// the real index and working copy intact. Only the resulting clean patch is used.
fn merge_unstaged(repo: &Repo, file: &File, delta: &Path) -> Result<Vec<u8>> {
    let temp = tempfile::tempdir()?;
    let index = temp.path().join("index");
    let read = |mut cmd: crate::process::GitCommand| {
        cmd.env("GIT_INDEX_FILE", &index);
        Job::default().bytes(cmd)
    };
    let mut paths = Vec::new();
    for path in file.index_paths() {
        match repo.root.join(path).symlink_metadata() {
            Ok(meta) => {
                ensure!(
                    !meta.is_dir(),
                    "Cannot merge a directory at {}",
                    path.display()
                );
                paths.push(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    if !paths.is_empty() {
        let mut cmd = repo.cmd(&["add", "-f", "--"]);
        cmd.args(paths);
        read(cmd)?;
    }
    let before = String::from_utf8(read(repo.cmd(&["write-tree"]))?)?;
    let try_apply = |options: &[&str]| {
        let mut cmd = repo.cmd(&["apply", "--cached", "--whitespace=nowarn"]);
        cmd.args(options).arg("--").arg(delta);
        read(cmd)
    };
    if let Err(conflict) = try_apply(&["--3way"]) {
        // An unstaged append beside a staged append can conflict in a three-way
        // merge. For removal-only hunks, keep all context and relax EOF matching.
        let mut stat = repo.cmd(&["diff", "--cached", "--numstat", "-z", "--"]);
        stat.args(file.index_paths());
        let counts = Job::default().bytes(stat)?;
        if file.status != "M" || counts.split(|b| *b == b'\t').nth(1) != Some(b"0") {
            return Err(conflict);
        }
        read(repo.cmd(&["read-tree", before.trim()]))?;
        try_apply(&["--unidiff-zero"])?;
    }
    read(diff(repo, &["--cached", before.trim(), "--"]))
}
