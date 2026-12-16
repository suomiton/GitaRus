use crate::git::{File, Repo};
use crate::process::Job;
use anyhow::{Context, Result, ensure};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

pub struct Ignore {
    pub pattern: String,
    file: File,
    original: Option<Vec<u8>>,
}

impl Ignore {
    pub fn review(repo: &Repo, job: &Job, file: File) -> Result<Self> {
        let path = file
            .path
            .to_str()
            .context("Cannot preview a non-UTF-8 ignore rule.")?;
        ensure!(
            path != ".gitignore",
            "Cannot ignore the destination .gitignore itself."
        );
        ensure!(
            !path.chars().any(char::is_control),
            "Cannot represent this path as a single visible .gitignore rule."
        );
        let mut pattern = String::from("/");
        for ch in path.chars() {
            if "\\*?[] ".contains(ch) {
                pattern.push('\\');
            }
            pattern.push(ch);
        }
        let dest = repo.root.join(".gitignore");
        let original = match fs::symlink_metadata(&dest) {
            Ok(meta) => {
                ensure!(
                    meta.is_file(),
                    "Refusing a symlink or non-file at .gitignore."
                );
                let mut bytes = Vec::new();
                open_existing(&dest, false)?.read_to_end(&mut bytes)?;
                ensure!(
                    !bytes
                        .split(|&b| b == b'\n')
                        .any(|line| line.strip_suffix(b"\r").unwrap_or(line) == pattern.as_bytes()),
                    "This rule already exists in .gitignore. Check for an overriding rule."
                );
                Some(bytes)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let review = Self {
            file,
            pattern,
            original,
        };
        review.check_target(repo, job)?;
        Ok(review)
    }

    fn check_target(&self, repo: &Repo, job: &Job) -> Result<()> {
        let path = &self.file.path;
        let mut tracked = repo.cmd(&["ls-files", "--cached", "-z", "--"]);
        tracked.arg(path);
        ensure!(
            self.file.status == "?" && job.bytes(tracked)?.is_empty(),
            "The path is now tracked. Review Changes again."
        );
        let entries = repo.untracked_files(job, [path.as_path()])?;
        ensure!(
            if self.file.untracked_directory() {
                !entries.is_empty() && repo.root.join(path).symlink_metadata()?.is_dir()
            } else {
                entries.len() == 1 && entries[0].path == *path
            },
            "The untracked path changed. Review Changes again."
        );
        Ok(())
    }

    pub fn append(&self, repo: &Repo) -> Result<String> {
        self.check_target(repo, &Job::default())?;
        let path = repo.root.join(".gitignore");
        let before = self.original.as_deref().unwrap_or_default();
        let crlf = before
            .iter()
            .position(|&b| b == b'\n')
            .is_some_and(|i| i > 0 && before[i - 1] == b'\r');
        let ending = if crlf { "\r\n" } else { "\n" };
        let prefix = if before.is_empty() || before.ends_with(b"\n") {
            ""
        } else {
            ending
        };
        let addition = format!("{prefix}{}{ending}", self.pattern);

        // Compare and append through the same handle. Never truncate the
        // destination or follow a link swapped in after review.
        let mut file = if self.original.is_some() {
            let mut file = open_existing(&path, true)
                .context("Cannot safely open .gitignore. Review Changes again.")?;
            let mut current = Vec::new();
            file.read_to_end(&mut current)?;
            ensure!(
                current == before,
                ".gitignore changed. Review the rule again."
            );
            file
        } else {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .context("Cannot create .gitignore. Review Changes again.")?
        };
        file.write_all(addition.as_bytes())?;
        Ok(format!("Added {} to .gitignore", self.pattern))
    }
}

fn open_existing(path: &Path, append: bool) -> Result<fs::File> {
    let mut options = OpenOptions::new();
    options.read(true).append(append);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    ensure!(
        file.metadata()?.is_file(),
        "Refusing a symlink or non-file at .gitignore."
    );
    Ok(file)
}
