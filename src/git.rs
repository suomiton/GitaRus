use crate::console::Console;
use crate::process::{GitCommand, Job};
use anyhow::{Context, Result, bail, ensure};
use std::ffi::OsString;
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone)]
pub struct Repo {
    pub root: PathBuf,
    pub(crate) git_dir: PathBuf,
    pub console: Console,
}

#[cfg(unix)]
pub(crate) fn path(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(bytes.to_vec()).into()
}
#[cfg(not(unix))]
pub(crate) fn path(bytes: &[u8]) -> PathBuf {
    OsString::from(String::from_utf8_lossy(bytes).into_owned()).into()
}

pub fn label(input: &str) -> String {
    input
        .chars()
        .map(|c| if c.is_control() { '�' } else { c })
        .collect()
}

pub fn trim_lf(bytes: &[u8]) -> &[u8] {
    bytes.strip_suffix(b"\n").unwrap_or(bytes)
}

fn string(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub status: String,
    pub path: PathBuf,
    pub old: Option<PathBuf>,
}

impl File {
    pub fn name(&self) -> String {
        let name = label(&self.path.to_string_lossy());
        match &self.old {
            Some(old) => format!("{} → {name}", label(&old.to_string_lossy())),
            None => name,
        }
    }

    pub fn untracked_directory(&self) -> bool {
        self.status == "?" && self.path.as_os_str().as_encoded_bytes().ends_with(b"/")
    }

    fn paths(&self, command: &mut Command) {
        command.arg("--");
        if let Some(old) = &self.old {
            command.arg(old);
        }
        command.arg(&self.path);
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    Staged,
    Unstaged,
    Conflicted,
}

impl std::fmt::Display for Side {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Staged => "Staged",
            Self::Unstaged => "Unstaged",
            Self::Conflicted => "Conflicted",
        })
    }
}

/// Configuration keys and values in the order Git reads them.
pub type Settings = Vec<(Vec<u8>, Vec<u8>)>;

#[derive(Clone, PartialEq, Eq)]
pub struct PendingMerge {
    source_heads: String,
    destination: Vec<u8>,
}

#[derive(Default)]
pub struct Status {
    pub branch: String,
    pub oid: String,
    pub local_branch: Option<OsString>,
    pub remote: Option<String>,
    pub tracking: Option<String>,
    pub pull_source: Option<crate::changes::PullSource>,
    pub pull_defaults: crate::pull::Defaults,
    /// The effective fetch URL of each remote.
    pub fetch_urls: std::collections::BTreeMap<String, String>,
    pub unborn: bool,
    pub sequence: Option<crate::recovery::Sequence>,
    pub pending_merge: Option<PendingMerge>,
    pub pending_rebase: Option<crate::rebase::PendingRebase>,
    pub files: Vec<(Side, File)>,
    pub working_gitlinks: std::collections::BTreeSet<PathBuf>,
}

impl Status {
    // parse_status groups the flat cursor list in Side order.
    pub fn section(&self, side: Side) -> std::ops::Range<usize> {
        self.files.partition_point(|(s, _)| *s < side)
            ..self.files.partition_point(|(s, _)| *s <= side)
    }

    pub fn next_section(&self, side: Side) -> Option<usize> {
        let end = self.section(side).end;
        if end < self.files.len() {
            Some(end)
        } else {
            self.files.first().filter(|(s, _)| *s != side).map(|_| 0)
        }
    }

    pub fn require_clean(&self, operation: &str) -> Result<()> {
        if let Some((_, file)) = self.files.iter().find(|(_, f)| f.status != "?") {
            bail!(
                "Commit or stash changes to {} before {operation}.",
                file.name()
            );
        }
        Ok(())
    }
}

fn parse_status(bytes: &[u8]) -> Result<Status> {
    let mut records = bytes.split(|&b| b == 0).filter(|r| !r.is_empty());
    let mut result = Status::default();
    let mut unstaged = Vec::new();
    let mut conflicts = Vec::new();
    while let Some(record) = records.next() {
        if let Some(name) = record.strip_prefix(b"# branch.head ") {
            result.branch = label(&string(name));
            if name != b"(detached)" {
                result.local_branch = Some(path(name).into_os_string());
            }
            continue;
        }
        if let Some(upstream) = record.strip_prefix(b"# branch.upstream ") {
            result.tracking = Some(label(&string(upstream)));
            continue;
        }
        if let Some(hash) = record.strip_prefix(b"# branch.oid ") {
            result.unborn = hash == b"(initial)";
            result.oid = string(hash);
            continue;
        }
        let count = match record[0] {
            b'#' | b'!' => continue,
            b'?' => {
                unstaged.push((
                    Side::Unstaged,
                    File {
                        status: "?".into(),
                        path: path(&record[2..]),
                        old: None,
                    },
                ));
                continue;
            }
            b'1' => 9,
            b'2' => 10,
            b'u' => 11,
            other => bail!("Unknown Git status record {other}"),
        };
        let fields: Vec<_> = record.splitn(count, |&b| b == b' ').collect();
        ensure!(
            fields.len() == count && fields[1].len() == 2,
            "Incomplete Git status record"
        );
        let name = path(fields[count - 1]);
        if record[0] == b'u' {
            conflicts.push((
                Side::Conflicted,
                File {
                    status: string(fields[1]),
                    path: name,
                    old: None,
                },
            ));
            continue;
        }
        // Check the index and working modes. A new embedded repository
        // replacing an ordinary file is a type change, not a dirty submodule.
        if fields[4] == b"160000" && fields[5] == b"160000" {
            result.working_gitlinks.insert(name.clone());
        }
        let old = if record[0] == b'2' {
            Some(path(records.next().context("Missing rename source")?))
        } else {
            None
        };
        for (index, side) in [(0, Side::Staged), (1, Side::Unstaged)] {
            let code = fields[1][index] as char;
            if code == '.' {
                continue;
            }
            let file = File {
                status: code.to_string(),
                path: name.clone(),
                old: if matches!(code, 'R' | 'C') {
                    old.clone()
                } else {
                    None
                },
            };
            if side == Side::Staged {
                result.files.push((side, file));
            } else {
                unstaged.push((side, file));
            }
        }
    }
    result.files.extend(unstaged);
    result.files.extend(conflicts);
    if result.branch == "(detached)" {
        result.branch = format!("detached {:.10}", result.oid);
    }
    Ok(result)
}

#[derive(Default, Clone, Debug)]
pub struct Search {
    pub changes: bool,
    pub term: String,
    pub author: String,
    pub since: String,
    pub until: String,
    pub path: String,
}

impl Search {
    fn pickaxe(&self) -> String {
        let mut pattern = String::from("-G");
        for ch in self.term.chars() {
            if r"\.^$|?*+()[]{}".contains(ch) {
                pattern.push('\\');
            }
            pattern.push(ch);
        }
        pattern
    }
}

#[derive(Clone, Debug)]
pub struct Commit {
    pub id: String,
    pub subject: String,
    pub refs: String,
    pub author: String,
    pub date: String,
}

pub struct Row {
    pub lane: String,
    pub commit: Option<Commit>,
    pub file: Option<File>,
}

#[derive(Clone, Debug)]
pub struct Detail {
    pub id: String,
    pub parents: Vec<String>,
    pub text: Vec<String>,
}

#[derive(Clone)]
pub struct Comparison {
    pub id: String,
    pub parent: Option<String>,
}

pub struct Patch {
    pub lines: Vec<String>,
    pub raw: Vec<u8>,
    pub truncated: bool,
    pub match_line: usize,
}

pub const PREVIEW_BYTES: usize = 96 * 1024;
pub(crate) const PAGE: usize = 72;

impl Repo {
    pub fn discover(dir: &Path) -> Result<Self> {
        Self::find(dir)?.context("No Git repository found")
    }

    pub fn find(dir: &Path) -> Result<Option<Self>> {
        let console = Console::default();
        let mut cmd = GitCommand::new(&console);
        cmd.current_dir(dir)
            .env("LC_ALL", "C")
            .args(["rev-parse", "--show-toplevel"]);
        // Git also exits 128 for bare repositories, unsafe ownership and broken
        // worktrees. Only its normal discovery miss should offer initialization.
        let out = match Job::default().bytes(cmd) {
            Ok(out) => out,
            Err(error)
                if error
                    .to_string()
                    .starts_with("fatal: not a git repository (or any ") =>
            {
                // Git searches the parents. Protect the exact path that init
                // would write, including a dangling .git symlink.
                let marker = dir.join(".git");
                match std::fs::symlink_metadata(&marker) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                    Err(e) => return Err(e.into()),
                    Ok(_) => bail!("Git could not open the existing {}", marker.display()),
                }
            }
            Err(error) => return Err(error.context("Could not open the Git working tree")),
        };
        let root = crate::git::trim_lf(&out);
        let root = path(root);
        let mut location = GitCommand::new(&console);
        location
            .current_dir(&root)
            .args(["rev-parse", "--absolute-git-dir"]);
        let file = Job::default().bytes(location)?;
        let git_dir = path(crate::git::trim_lf(&file));
        Ok(Some(Self {
            root,
            console,
            git_dir,
        }))
    }

    pub fn pending_merge(&self, job: &Job) -> Result<Option<PendingMerge>> {
        let source_heads = match std::fs::read_to_string(self.git_dir.join("MERGE_HEAD")) {
            Ok(heads) => heads,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        // Include both the destination commit and ref in the confirmation so an
        // abort cannot apply to a different branch merging the same source.
        let destination =
            job.bytes(self.cmd(&["rev-parse", "HEAD", "--symbolic-full-name", "HEAD"]))?;
        Ok(Some(PendingMerge {
            source_heads,
            destination,
        }))
    }

    pub(crate) fn cmd(&self, args: &[&str]) -> GitCommand {
        let mut cmd = GitCommand::new(&self.console);
        cmd.current_dir(&self.root)
            .args([
                "--no-pager",
                "--no-optional-locks",
                "--literal-pathspecs",
                "-c",
                "color.ui=false",
                "-c",
                "log.showSignature=false",
                "-c",
                "i18n.logOutputEncoding=UTF-8",
                "-c",
                "diff.noprefix=false",
                "-c",
                "diff.mnemonicPrefix=false",
            ])
            .args(args);
        cmd
    }

    /// Read settings as raw bytes. Branch names and URLs need not be UTF-8.
    pub(crate) fn config(&self, job: &Job, options: &[&str], pattern: &str) -> Result<Settings> {
        let mut cmd = self.cmd(&["config"]);
        cmd.args(options).args(["--null", "--get-regexp", pattern]);
        Ok(job
            .bytes_with_codes(cmd, &[0, 1])?
            .split(|&b| b == 0)
            .filter(|record| !record.is_empty())
            .map(|record| match record.iter().position(|&b| b == b'\n') {
                Some(end) => (record[..end].to_vec(), record[end + 1..].to_vec()),
                None => (record.to_vec(), b"true".to_vec()), // [pull] rebase
            })
            .collect())
    }

    pub fn status(&self, job: &Job) -> Result<Status> {
        self.read_status(job, &["-unormal"])
    }

    pub(crate) fn read_status(&self, job: &Job, options: &[&str]) -> Result<Status> {
        let mut cmd = self.cmd(&[
            "status",
            "--porcelain=v2",
            "--branch",
            "--no-ahead-behind",
            "-z",
        ]);
        cmd.args(options);
        let mut status = parse_status(&job.bytes(cmd)?)?;
        status.pending_rebase = self.pending_rebase(job)?;
        if let Some(branch) = status
            .pending_rebase
            .as_ref()
            .and_then(|r| r.local_branch())
        {
            status.branch = format!("{} (rebasing)", label(&branch.to_string_lossy()));
            status.local_branch = Some(branch.to_owned());
        }
        if let Some(branch) = &status.local_branch {
            let settings = self.config(
                job,
                &[],
                r"^(branch\..*\.(remote|rebase)|pull\.(rebase|ff)|merge\.ff|remote\..*\.url|url\..*\.insteadof)$",
            )?;
            let last = |key: &[u8]| {
                let mut values = settings.iter().rev();
                values.find(|(k, _)| k == key).map(|(_, v)| v.as_slice())
            };
            let of_branch =
                |variable: &[u8]| last(&[b"branch.", branch.as_encoded_bytes(), variable].concat());
            status.pull_defaults = crate::pull::Defaults::new(
                of_branch(b".rebase").or_else(|| last(b"pull.rebase")),
                last(b"pull.ff"),
                last(b"merge.ff"),
            );
            status.fetch_urls = crate::remotes::fetch_urls(&settings);
            let name = of_branch(b".remote").unwrap_or_default();
            if status.tracking.is_some() && !name.is_empty() {
                let mut reference = OsString::from("refs/heads/");
                reference.push(branch);
                let mut query = self.cmd(&["for-each-ref", "--format=%(upstream:remoteref)"]);
                query.arg(reference);
                let upstream = job.bytes(query)?;
                let upstream = crate::git::trim_lf(&upstream);
                if !upstream.is_empty() {
                    status.pull_source = Some(crate::changes::PullSource {
                        local: branch.clone(),
                        remote: path(name).into(),
                        reference: path(upstream).into(),
                        url: status
                            .fetch_urls
                            .get(&*String::from_utf8_lossy(name))
                            .cloned(),
                    });
                }
            }
            if !name.is_empty() && name != b"." {
                // branch.<name>.remote can also hold a URL.
                status.remote = Some(label(&crate::url::redact(&string(name))));
            }
        }
        if status.pending_rebase.is_none() {
            status.sequence = self.pending_sequence(job)?;
        }
        status.pending_merge = self.pending_merge(job)?;
        Ok(status)
    }

    pub fn expanded_status(
        &self,
        job: &Job,
        expanded: &std::collections::BTreeSet<PathBuf>,
    ) -> Result<Status> {
        let mut status = self.status(job)?;
        if expanded.is_empty() {
            return Ok(status);
        }
        let mut files = Vec::new();
        for (side, file) in status.files {
            if file.untracked_directory() && expanded.contains(&file.path) {
                let entries = self.untracked_files(job, [file.path.as_path()])?;
                files.extend(entries.into_iter().map(|f| (side, f)));
            } else {
                files.push((side, file));
            }
        }
        status.files = files;
        Ok(status)
    }

    pub fn untracked_files<'a>(
        &self,
        job: &Job,
        paths: impl IntoIterator<Item = &'a Path>,
    ) -> Result<Vec<File>> {
        let mut cmd = self.cmd(&["ls-files", "--others", "--exclude-standard", "-z", "--"]);
        cmd.args(paths);
        Ok(job
            .bytes(cmd)?
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| File {
                // ls-files treats an embedded repository as a single entry.
                path: path(p.strip_suffix(b"/").unwrap_or(p)),
                status: "?".into(),
                old: None,
            })
            .collect())
    }

    pub fn history(
        &self,
        job: &Job,
        all: bool,
        search: Option<&Search>,
        page: impl FnMut(Vec<Row>, bool) -> bool,
    ) -> Result<()> {
        self.history_including(job, all, search, None, page)
    }

    pub fn history_including(
        &self,
        job: &Job,
        all: bool,
        search: Option<&Search>,
        extra: Option<&str>,
        mut page: impl FnMut(Vec<Row>, bool) -> bool,
    ) -> Result<()> {
        // An unborn branch is a valid, empty history. --all can still have other refs.
        if !all
            && job
                .bytes(self.cmd(&["rev-parse", "--revs-only", "HEAD"]))?
                .is_empty()
        {
            if !job.cancelled() {
                page(Vec::new(), true);
            }
            return Ok(());
        }
        let mut cmd = self.cmd(&[
            "log",
            "--topo-order",
            "--decorate=short",
            "--no-notes",
            "--no-patch",
            "--format=tformat:%x00%H%x00%an%x00%as%x00%D%x00%s",
        ]);
        if all {
            cmd.arg("--all");
        }
        if let Some(id) = extra {
            cmd.arg(id);
        }
        if let Some(q) = search {
            if !q.term.is_empty() {
                if q.changes {
                    cmd.args(["--diff-merges=first-parent", "--no-patch"])
                        .arg(q.pickaxe());
                } else {
                    cmd.arg("--fixed-strings").arg(format!("--grep={}", q.term));
                }
            }
            for (key, value) in [
                ("author", &q.author),
                ("since", &q.since),
                ("until", &q.until),
            ] {
                if !value.is_empty() {
                    cmd.arg(format!("--{key}={value}"));
                }
            }
            cmd.arg("--");
            if !q.path.is_empty() {
                cmd.arg(&q.path);
            }
        } else {
            cmd.args(["--graph", "--"]);
        }
        job.read(cmd, &[0], |reader| {
            let mut rows = Vec::new();
            let mut first_hit = search.is_some();
            for line in reader.split(b'\n') {
                let line = string(&line?);
                if let Some((lane, record)) = line.split_once('\0') {
                    let cols: Vec<_> = record.splitn(5, '\0').collect();
                    ensure!(cols.len() == 5, "Incomplete Git history record");
                    rows.push(Row {
                        lane: lane.to_owned(),
                        file: None,
                        commit: Some(Commit {
                            id: cols[0].into(),
                            author: label(cols[1]),
                            date: label(cols[2]),
                            refs: label(cols[3]),
                            subject: label(cols[4]),
                        }),
                    });
                } else if !line.is_empty() {
                    rows.push(Row {
                        lane: label(&line),
                        commit: None,
                        file: None,
                    });
                }
                if rows.len() >= PAGE || (first_hit && !rows.is_empty()) {
                    first_hit = false;
                    if !page(std::mem::take(&mut rows), false) {
                        return Ok(((), true));
                    }
                }
            }
            page(rows, true);
            Ok(((), false))
        })
    }

    pub fn detail(&self, job: &Job, id: &str) -> Result<Detail> {
        let mut cmd = self.cmd(&[
            "show",
            "-s",
            "--no-notes",
            "--format=%P%x00%an <%ae>%x00%aI%x00%cn <%ce>%x00%cI%x00%B",
        ]);
        cmd.args([id, "--"]);
        let bytes = job.bytes(cmd)?;
        let data = string(&bytes);
        let fields: Vec<_> = data.splitn(6, '\0').collect();
        ensure!(fields.len() == 6, "Incomplete commit metadata");
        let parents = fields[0]
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut text = vec![id.to_owned(), String::new()];
        text.extend(fields[5].trim_end().lines().map(label));
        text.extend([
            String::new(),
            format!("Author     {}", label(fields[1])),
            format!("Authored   {}", fields[2]),
            format!("Committer  {}", label(fields[3])),
            format!("Committed  {}", fields[4]),
            String::new(),
        ]);
        if parents.is_empty() {
            text.push("Root commit".into());
        }
        for (i, p) in parents.iter().enumerate() {
            text.push(format!("Parent {}   {p}", i + 1));
        }
        Ok(Detail {
            id: id.into(),
            parents,
            text,
        })
    }

    fn compare(&self, range: &Comparison, output: &[&str]) -> GitCommand {
        let mut cmd = self.cmd(&[
            "diff-tree",
            "--no-commit-id",
            "--root",
            "-r",
            "-M",
            "--no-ext-diff",
            "--no-textconv",
        ]);
        cmd.args(output);
        if let Some(parent) = &range.parent {
            cmd.arg(parent);
        }
        cmd.arg(&range.id);
        cmd
    }

    pub fn files(
        &self,
        job: &Job,
        range: &Comparison,
        search: Option<&Search>,
    ) -> Result<Vec<File>> {
        let mut cmd = self.compare(range, &["--name-status", "-z"]);
        if let Some(q) = search.filter(|q| q.changes && !q.term.is_empty()) {
            cmd.arg(q.pickaxe()).arg("--");
            if !q.path.is_empty() {
                cmd.arg(&q.path);
            }
        } else {
            cmd.arg("--");
        }
        let bytes = job.bytes(cmd)?;
        let mut parts = bytes.split(|&b| b == 0).filter(|s| !s.is_empty());
        let mut files = Vec::new();
        while let Some(status) = parts.next() {
            let code = *status.first().context("Missing file status")? as char;
            let first = path(parts.next().context("Missing file name")?);
            let (old, name) = if matches!(code, 'R' | 'C') {
                (
                    Some(first),
                    path(parts.next().context("Missing rename destination")?),
                )
            } else {
                (None, first)
            };
            files.push(File {
                status: code.to_string(),
                path: name,
                old,
            });
        }
        Ok(files)
    }

    pub fn patch(
        &self,
        job: &Job,
        file: &File,
        source: &Source,
        limit: usize,
        needle: Option<&str>,
    ) -> Result<Patch> {
        let options = [
            "-p",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ];
        let mut codes = vec![0];
        let mut cmd = match source {
            Source::Commit(range) => self.compare(range, &options),
            Source::Work(Side::Unstaged) if file.status == "?" => {
                let metadata = self.root.join(&file.path).symlink_metadata()?;
                if !(metadata.is_file() || metadata.is_symlink()) {
                    return Ok(Patch {
                        raw: Vec::new(),
                        lines: vec![
                            if file.untracked_directory() {
                                "Enter to list files in this directory"
                            } else if metadata.is_dir() {
                                "Embedded Git repository"
                            } else {
                                "Untracked special file"
                            }
                            .into(),
                        ],
                        truncated: false,
                        match_line: 0,
                    });
                }
                let mut cmd = self.cmd(&["diff", "--no-index"]);
                cmd.args(options).args(["--", "/dev/null"]).arg(&file.path);
                codes.push(1);
                return read_patch(job, cmd, &codes, limit, needle);
            }
            Source::Work(side) => {
                let mut cmd = self.cmd(&[
                    "-c",
                    "diff.suppressBlankEmpty=false",
                    "diff",
                    "-M",
                    "--full-index",
                    "--unified=3",
                    "--submodule=short",
                ]);
                cmd.env("LC_ALL", "C");
                cmd.args(options);
                if *side == Side::Staged {
                    cmd.arg("--cached");
                }
                cmd
            }
        };
        file.paths(&mut cmd);
        read_patch(job, cmd, &codes, limit, needle)
    }
}

#[derive(Clone)]
pub enum Source {
    Work(Side),
    Commit(Comparison),
}

pub(crate) fn read_patch(
    job: &Job,
    cmd: GitCommand,
    codes: &[i32],
    limit: usize,
    needle: Option<&str>,
) -> Result<Patch> {
    job.read(cmd, codes, |mut reader| {
        let mut bytes = Vec::new();
        let (match_line, excerpt) = match needle.filter(|s| !s.is_empty()) {
            Some(term) => seek_changed_line(&mut reader, term.as_bytes(), limit, &mut bytes)?,
            None => (0, false),
        };
        let remaining = (limit + 1).saturating_sub(bytes.len());
        reader.take(remaining as u64).read_to_end(&mut bytes)?;
        let truncated = bytes.len() > limit || excerpt;
        bytes.truncate(limit);
        let lines = string(&bytes)
            .lines()
            .map(|s| label(&s.replace('\t', "    ")))
            .collect();
        Ok((
            Patch {
                lines,
                raw: bytes,
                truncated,
                match_line,
            },
            truncated,
        ))
    })
}

// Retain the start of the patch while looking for the changed line. For a match
// outside the preview, return its hunk header and an excerpt around the match.
// Overlap adjacent chunks so even a single very long line remains searchable.
fn seek_changed_line(
    reader: &mut impl BufRead,
    term: &[u8],
    limit: usize,
    prefix: &mut Vec<u8>,
) -> std::io::Result<(usize, bool)> {
    let mut chunk = Vec::new();
    let mut overlap = Vec::new();
    let mut hunk = Vec::new();
    let mut line_start = true;
    let mut sign = None;
    let mut position = 0;
    loop {
        chunk.clear();
        if reader.take(8192).read_until(b'\n', &mut chunk)? == 0 {
            return Ok((0, false));
        }
        let keep = (limit + 1).saturating_sub(prefix.len()).min(chunk.len());
        prefix.extend_from_slice(&chunk[..keep]);
        if line_start {
            overlap.clear();
            if chunk.starts_with(b"@@") {
                hunk.clone_from(&chunk);
            }
            sign = chunk
                .first()
                .copied()
                .filter(|b| matches!(b, b'+' | b'-') && !hunk.is_empty());
        }
        if let Some(sign) = sign {
            let previous = overlap.len();
            let skip = usize::from(line_start); // the +/- indicator is outside the file contents
            overlap.extend_from_slice(&chunk[skip..]);
            if let Some(at) = overlap.windows(term.len()).position(|w| w == term) {
                let absolute = position + skip - previous + at;
                if absolute + term.len() <= limit {
                    let row = prefix[..absolute].iter().filter(|&&b| b == b'\n').count();
                    return Ok((row.saturating_sub(2), false));
                }
                prefix.clear();
                prefix.extend_from_slice(&hunk);
                prefix.push(sign);
                let from = at.saturating_sub(40);
                if from > 0 || !line_start {
                    prefix.extend_from_slice(b"...");
                }
                prefix.extend_from_slice(&overlap[from..]);
                return Ok((0, true));
            }
            let keep_from = overlap.len().saturating_sub(term.len() - 1);
            overlap.drain(..keep_from);
        }
        line_start = chunk.ends_with(b"\n");
        position += chunk.len();
    }
}
