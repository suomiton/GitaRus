use crate::git::{Commit, File, PAGE, Repo, Row, label, path};
use crate::process::Job;
use anyhow::{Context, Result, ensure};
use std::io::BufRead;
use std::path::PathBuf;

#[derive(Clone)]
pub struct FileRevision {
    pub path: PathBuf,
    // None means Git should read the working copy for blame.
    pub revision: Option<String>,
}

impl FileRevision {
    pub fn title(&self) -> String {
        let version = self
            .revision
            .as_deref()
            .map_or_else(|| "working copy".into(), |id| format!("{id:.10}"));
        format!("{} · {version}", label(&self.path.to_string_lossy()))
    }

    pub fn history(
        &self,
        repo: &Repo,
        job: &Job,
        mut page: impl FnMut(Vec<Row>, bool) -> bool,
    ) -> Result<()> {
        let mut cmd = repo.cmd(&[
            "log",
            "--follow",
            "-M",
            "--no-notes",
            "--no-ext-diff",
            "--no-textconv",
            "--name-status",
            "-z",
            "--format=%H%x00%an%x00%as%x00%s",
        ]);
        cmd.arg(
            self.revision
                .as_deref()
                .context("File history needs a starting commit")?,
        )
        .arg("--")
        .arg(&self.path);
        job.read(cmd, &[0], |reader| {
            let mut rows = Vec::new();
            // --follow reports one change per revision. Read both paths on
            // rename records, without ever splitting names on tabs or newlines.
            let mut fields = reader.split(0);
            while let Some(id) = fields.next() {
                let id = String::from_utf8(id?)?;
                ensure!(
                    id.len() >= 40 && id.bytes().all(|b| b.is_ascii_hexdigit()),
                    "Invalid file history record"
                );
                let mut next = || {
                    fields
                        .next()
                        .context("Incomplete file history record")?
                        .map_err(anyhow::Error::from)
                };
                let mut text = || next().map(|bytes| label(&String::from_utf8_lossy(&bytes)));
                let commit = Commit {
                    id,
                    author: text()?,
                    date: text()?,
                    subject: text()?,
                    refs: String::new(),
                };
                let status = next()?;
                let code = *status
                    .strip_prefix(b"\n")
                    .unwrap_or(&status)
                    .first()
                    .context("Missing file status")?;
                let first = path(&next()?);
                let (old, name) = if matches!(code, b'R' | b'C') {
                    (Some(first), path(&next()?))
                } else {
                    (None, first)
                };
                let file = File {
                    status: (code as char).to_string(),
                    path: name,
                    old,
                };
                rows.push(Row {
                    lane: format!("{} ", file.status),
                    commit: Some(commit),
                    file: Some(file),
                });
                if rows.len() == PAGE && !page(std::mem::take(&mut rows), false) {
                    return Ok(((), true));
                }
            }
            page(rows, true);
            Ok(((), false))
        })
    }
}
