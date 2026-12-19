//! Partial operations use complete, byte-exact diffs. Display lines are never
//! fed back to Git, even for an apparently plain text file.
use crate::git::{File, Patch, Repo, Side, Source, Status, trim_lf};
use crate::process::Job;
use crate::revert::{apply, patch_file};
use anyhow::{Context, Result, ensure};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, ErrorKind};
use std::ops::Range;

const UNSUPPORTED: &str = "Select hunks in a modified regular text file. Use file actions for renames, additions, deletions, conflicts, binary or mode changes.";
const STALE: &str = "The checkout, index or working file changed. Review Changes again.";
const OVERLAP: &str =
    "Cannot safely separate these staged and unstaged edits. Unstage the selection first.";

fn modified_file(status: &Status, side: Side, file: &File) -> bool {
    side != Side::Conflicted
        && file.status == "M"
        && !status
            .files
            .iter()
            .any(|(_, f)| f.old.is_some() && f.path == file.path)
}

pub fn available(status: &Status, side: Side, file: &File, patch: &Patch) -> bool {
    modified_file(status, side, file) && !patch.truncated && text_patch(&patch.raw)
}

#[derive(PartialEq)]
struct Version {
    branch: Option<OsString>,
    head: String,
    disk: Option<Vec<u8>>,
    diff: Vec<u8>,
}

impl Version {
    fn read(repo: &Repo, job: &Job, side: Side, file: &File, limit: usize) -> Result<Self> {
        let status = repo.status(job)?;
        ensure!(modified_file(&status, side, file), UNSUPPORTED);
        ensure!(
            status.files[status.section(side)]
                .iter()
                .any(|(_, f)| f == file),
            STALE
        );
        let disk = match repo.root.join(&file.path).symlink_metadata() {
            Ok(meta) => {
                ensure!(meta.is_file(), UNSUPPORTED);
                let mut hash = repo.cmd(&["hash-object", "--no-filters", "--"]);
                hash.arg(&file.path);
                Some(job.bytes(hash)?)
            }
            // An unstaged deletion is independent of the patch in the index.
            Err(e) if side == Side::Staged && e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let patch = repo.patch(job, file, &Source::Work(side), limit, None)?;
        ensure!(
            !patch.truncated,
            "Incomplete patch. Load more of this patch through F1, then review it again."
        );
        Ok(Self {
            branch: status.local_branch,
            head: status.oid,
            disk,
            diff: patch.raw,
        })
    }
}

struct Hunk {
    old: Range<usize>,
    new: Range<usize>,
    rows: Range<usize>,
    changes: Vec<usize>,
}

// Convert Git's one-based lines (or insertion point for a zero count) to
// zero-based half-open spans. Each @@ header has independent coordinates.
fn span(field: &str) -> Result<Range<usize>> {
    let (start, count) = field.split_once(',').unwrap_or((field, "1"));
    let count: usize = count.parse()?;
    let start = start
        .parse::<usize>()?
        .checked_sub(usize::from(count > 0))
        .context(UNSUPPORTED)?;
    Ok(start..start.checked_add(count).context(UNSUPPORTED)?)
}

// Inspect Git's patch header, not the filename or the sanitized preview.
// Binary, mode-only and type changes do not have this regular-file layout.
fn text_patch(diff: &[u8]) -> bool {
    let mut lines = diff.split_inclusive(|&b| b == b'\n');
    lines.next().is_some_and(|s| s.starts_with(b"diff --git "))
        && lines.next().is_some_and(|s| {
            s.starts_with(b"index ") && (s.ends_with(b" 100644\n") || s.ends_with(b" 100755\n"))
        })
        && lines.next().is_some_and(|s| s.starts_with(b"--- "))
        && lines.next().is_some_and(|s| s.starts_with(b"+++ "))
        && lines.next().is_some_and(|s| s.starts_with(b"@@ -"))
        && !diff.contains(&0)
}

fn parse(diff: &[u8]) -> Result<Vec<Hunk>> {
    ensure!(text_patch(diff), UNSUPPORTED);
    let lines = raw_lines(diff);
    let mut hunks = Vec::new();
    let mut row = 4;
    while row < lines.len() {
        let header = lines[row].strip_prefix(b"@@ -").context(UNSUPPORTED)?;
        let mut fields = header.split(|b| *b == b' ');
        let old = span(std::str::from_utf8(fields.next().context(UNSUPPORTED)?)?)?;
        let new = span(std::str::from_utf8(
            fields
                .next()
                .and_then(|v| v.strip_prefix(b"+"))
                .context(UNSUPPORTED)?,
        )?)?;
        let start = row;
        row += 1;
        let mut changes = Vec::new();
        let (mut removed, mut added) = (0, 0);
        while row < lines.len() && !lines[row].starts_with(b"@@ ") {
            match lines[row][0] {
                b'-' | b'+' => {
                    changes.push(row);
                    if lines[row][0] == b'-' {
                        removed += 1
                    } else {
                        added += 1
                    }
                }
                b' ' => {
                    removed += 1;
                    added += 1;
                }
                b'\\' if lines[row] == b"\\ No newline at end of file\n" => {}
                _ => anyhow::bail!(UNSUPPORTED),
            }
            row += 1;
        }
        ensure!(
            !changes.is_empty() && removed == old.len() && added == new.len(),
            UNSUPPORTED
        );
        hunks.push(Hunk {
            old,
            new,
            rows: start..row,
            changes,
        });
    }
    Ok(hunks)
}

pub struct Selection {
    pub side: Side,
    pub file: File,
    version: Version,
    hunks: Vec<Hunk>,
    pub hunk: usize,
    pub line: Option<usize>,
    pub anchor: Option<usize>,
    pub scroll: usize,
    pub pan: usize,
    pub menu: Option<usize>,
    pub confirm: bool,
}

impl Selection {
    pub fn review(
        repo: &Repo,
        job: &Job,
        side: Side,
        file: File,
        preview: Option<Vec<u8>>,
        limit: usize,
    ) -> Result<Self> {
        let version = Version::read(repo, job, side, &file, limit)?;
        if let Some(raw) = preview {
            ensure!(version.diff == raw, STALE);
        }
        let hunks = parse(&version.diff)?;
        let scroll = hunks[0].rows.start;
        Ok(Self {
            side,
            file,
            version,
            hunks,
            hunk: 0,
            line: None,
            anchor: None,
            scroll,
            pan: 0,
            menu: None,
            confirm: false,
        })
    }

    pub fn rows(&self) -> impl Iterator<Item = (usize, &[u8])> {
        self.version
            .diff
            .split_inclusive(|&b| b == b'\n')
            .enumerate()
    }

    pub fn count(&self) -> usize {
        self.hunks.len()
    }

    pub fn changes(&self) -> &[usize] {
        &self.hunks[self.hunk].changes
    }

    pub fn selected(&self) -> &[usize] {
        let Some(line) = self.line else {
            return self.changes();
        };
        let anchor = self.anchor.unwrap_or(line);
        &self.changes()[line.min(anchor)..=line.max(anchor)]
    }

    pub fn focus(&mut self) {
        self.scroll = match self.line {
            None => self.hunks[self.hunk].rows.start,
            Some(i) => self.changes()[i].saturating_sub(1),
        };
    }

    // Work in the coordinates of the file receiving the patch. Unselected
    // source lines become context, unselected destination lines disappear.
    // Reverse operations therefore retain '+' lines instead of '-' lines.
    fn delta(&self, reverse: bool, offset: isize) -> Result<Vec<u8>> {
        let lines = raw_lines(&self.version.diff);
        let hunk = &self.hunks[self.hunk];
        let source = if reverse { &hunk.new } else { &hunk.old };
        let start = source.start.checked_add_signed(offset).context(OVERLAP)?;
        let mut body = Vec::new();
        let mut kept = false;
        let mut sign = b' ';
        let mut no_newline = false;
        let mut count = 0;
        for (row, bytes) in lines
            .iter()
            .enumerate()
            .take(hunk.rows.end)
            .skip(hunk.rows.start + 1)
        {
            if bytes[0] == b'\\' {
                if kept {
                    no_newline |= sign != b'-';
                    body.extend_from_slice(bytes);
                }
                continue;
            }
            let input = if reverse { b'+' } else { b'-' };
            kept = true;
            sign = if bytes[0] == b' ' {
                b' '
            } else if self.selected().binary_search(&row).is_ok() {
                if bytes[0] == input { b'-' } else { b'+' }
            } else if bytes[0] == input {
                b' '
            } else {
                kept = false;
                continue;
            };
            if sign != b'-' {
                ensure!(
                    !no_newline,
                    "This selection would join lines at the end of the file. Select both sides of the change."
                );
                count += 1;
            }
            body.push(sign);
            body.extend_from_slice(&bytes[1..]);
        }
        // Omit the full-file blob IDs. They no longer describe the new file.
        let mut delta = [lines[0], lines[2], lines[3]].concat();
        let old = start + usize::from(!source.is_empty());
        let new = start + usize::from(count != 0);
        delta.extend(format!("@@ -{old},{} +{new},{count} @@\n", source.len()).bytes());
        delta.extend(body);
        Ok(delta)
    }

    // Do not let git apply search for similar text elsewhere in the working
    // file. Account for preceding edits and reject overlapping context.
    fn work_offset(&self, repo: &Repo) -> Result<Option<isize>> {
        let patch = repo.patch(
            &Job::default(),
            &self.file,
            &Source::Work(Side::Unstaged),
            crate::git::PREVIEW_BYTES,
            None,
        )?;
        if patch.raw.is_empty() {
            return Ok(None);
        }
        ensure!(!patch.truncated, OVERLAP);
        let target = &self.hunks[self.hunk].new;
        let mut offset = 0;
        for other in parse(&patch.raw)? {
            if other.old.end < target.start {
                offset += other.new.len() as isize - other.old.len() as isize;
            } else {
                ensure!(other.old.start > target.end, OVERLAP);
            }
        }
        Ok(Some(offset))
    }

    // git apply rewrites the entire file. Check that the unpatched contents
    // survive Git's conversion to working-tree bytes, including both EOFs.
    fn check_conversion(&self, repo: &Repo, from_index: bool) -> Result<()> {
        let path = &self.file.path;
        let disk = repo.root.join(path);
        ensure!(disk.symlink_metadata().is_ok_and(|m| m.is_file()), STALE);
        let job = Job::default();
        let mut checkout = repo.cmd(&["cat-file", "--filters"]);
        let objects;
        if from_index {
            // Like apply --index, read the indexed blob with the index loaded
            // so Git can fall back to an indexed .gitattributes.
            let mut entry = OsString::from(":0:");
            entry.push(path);
            checkout.arg(entry);
        } else {
            // Clean unstaged bytes into a temporary object store. The check
            // must not put an unrequested copy of local edits in .git.
            objects = tempfile::tempdir()?;
            let mut clean = repo.cmd(&["hash-object", "-w", "--"]);
            clean.env("GIT_OBJECT_DIRECTORY", objects.path()).arg(path);
            let oid = job.bytes(clean)?;
            let mut attr_path = OsString::from("--path=");
            attr_path.push(path);
            checkout
                .env("GIT_OBJECT_DIRECTORY", objects.path())
                .arg(attr_path)
                .arg(std::str::from_utf8(trim_lf(&oid))?);
        }
        let mut original = BufReader::new(std::fs::File::open(disk)?);
        job.read(checkout, &[0], |mut converted| {
            loop {
                let a = original.fill_buf()?;
                let b = converted.fill_buf()?;
                let n = a.len().min(b.len());
                ensure!(
                    a[..n] == b[..n] && a.is_empty() == b.is_empty(),
                    "Git would change line endings or other bytes outside the selection. Edit the working file directly."
                );
                if n == 0 {
                    return Ok(((), false));
                }
                original.consume(n);
                converted.consume(n);
            }
        })
    }

    pub fn run(&self, repo: &Repo, discard: bool) -> Result<String> {
        ensure!(
            !discard || self.version.disk.is_some(),
            "The working file was deleted. Unstage the selection instead of discarding it."
        );
        let both = discard && self.side == Side::Staged;
        let delta = patch_file(&self.delta(discard || self.side == Side::Staged, 0)?)?;
        // A clean working file lets Git update both copies in one command.
        // With separate edits, check both deltas before touching either copy.
        let work = if both && let Some(offset) = self.work_offset(repo)? {
            Some(patch_file(&self.delta(true, offset)?)?)
        } else {
            None
        };
        let apply_index = both && work.is_none();
        if discard {
            self.check_conversion(repo, apply_index)?;
        }
        let mut args = vec!["--no-ignore-whitespace"];
        if apply_index {
            args.push("--index");
        } else if !discard || both {
            args.push("--cached");
        }
        let mut check = args.clone();
        check.push("--check");
        apply(repo, delta.path(), &check)
            .context("Cannot apply this selection. Review Changes again.")?;
        if let Some(work) = &work {
            apply(repo, work.path(), &["--no-ignore-whitespace", "--check"]).context(OVERLAP)?;
        }
        let live = Version::read(
            repo,
            &Job::default(),
            self.side,
            &self.file,
            self.version.diff.len(),
        )
        .context(STALE)?;
        ensure!(live == self.version, STALE);
        apply(repo, delta.path(), &args)?;
        if let Some(work) = work
            && let Err(error) = apply(repo, work.path(), &["--no-ignore-whitespace"])
        {
            args.push("--reverse");
            apply(repo, delta.path(), &args).with_context(|| format!("Working file update failed ({error:#}) and Git could not restore the staged selection"))?;
            return Err(error);
        }
        let verb = if discard {
            "Discarded"
        } else if self.side == Side::Staged {
            "Unstaged"
        } else {
            "Staged"
        };
        Ok(format!(
            "{verb} {}",
            crate::counted(self.selected().len(), "changed line")
        ))
    }
}

fn raw_lines(bytes: &[u8]) -> Vec<&[u8]> {
    bytes.split_inclusive(|&b| b == b'\n').collect()
}
