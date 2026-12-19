use crate::file_history::FileRevision;
use crate::git::{PAGE, Repo, label, trim_lf};
use crate::process::Job;
use anyhow::{Context, Result, ensure};
use std::io::{BufRead, Read};

pub struct Line {
    pub number: usize,
    pub author: String,
    pub date: String,
    pub id: Option<String>,
    pub text: String,
}

pub fn read(
    repo: &Repo,
    job: &Job,
    file: &FileRevision,
    mut page: impl FnMut(Vec<Line>, bool) -> bool,
) -> Result<()> {
    let mut cmd = repo.cmd(&[
        "blame",
        "--line-porcelain",
        "--no-textconv",
        "--encoding=UTF-8",
    ]);
    if let Some(id) = &file.revision {
        cmd.arg(id);
    }
    cmd.arg("--").arg(&file.path);
    job.read(cmd, &[0], |mut reader| {
        let mut lines = Vec::new();
        let mut buf = Vec::new();
        while read_line(&mut reader, &mut buf)? {
            let mut fields = std::str::from_utf8(&buf)?.split_ascii_whitespace();
            let id = fields.next().context("Missing blame commit")?;
            ensure!(
                matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit()),
                "Invalid blame commit"
            );
            let id = (!id.bytes().all(|b| b == b'0')).then(|| id.to_owned());
            let number = fields
                .nth(1)
                .context("Missing blame line number")?
                .parse()?;
            let mut author = String::new();
            let mut timestamp = None;
            let mut offset = 0;
            loop {
                ensure!(read_line(&mut reader, &mut buf)?, "Incomplete blame record");
                let field = trim_lf(&buf);
                if let Some(text) = field.strip_prefix(b"\t") {
                    let date = timestamp
                        .and_then(|ts| author_date(ts, offset))
                        .unwrap_or_default();
                    lines.push(Line {
                        number,
                        author,
                        date,
                        id,
                        text: label(
                            &String::from_utf8_lossy(text.strip_suffix(b"\r").unwrap_or(text))
                                .replace('\t', "    "),
                        ),
                    });
                    break;
                }
                if let Some(name) = field.strip_prefix(b"author ") {
                    author = label(&String::from_utf8_lossy(name));
                } else if let Some(ts) = field.strip_prefix(b"author-time ") {
                    timestamp = std::str::from_utf8(ts)?.parse().ok();
                } else if let Some(zone) = field.strip_prefix(b"author-tz ") {
                    let zone: i64 = std::str::from_utf8(zone)?.parse()?;
                    offset = (zone / 100) * 60 + zone % 100;
                }
            }
            if lines.len() == PAGE && !page(std::mem::take(&mut lines), false) {
                return Ok(((), true));
            }
        }
        page(lines, true);
        Ok(((), false))
    })
}

// A minified source file can have a single multi-megabyte line. Consume its
// remainder without retaining it or interpreting it as another record.
fn read_line(reader: &mut impl BufRead, buf: &mut Vec<u8>) -> Result<bool> {
    buf.clear();
    let n = reader.take(16 * 1024).read_until(b'\n', buf)?;
    if n > 0 && !buf.ends_with(b"\n") {
        reader.skip_until(b'\n')?;
        buf.extend_from_slice("…".as_bytes());
    }
    Ok(n != 0)
}

fn author_date(ts: i64, offset: i64) -> Option<String> {
    let date = time::OffsetDateTime::from_unix_timestamp(ts)
        .ok()?
        .checked_add(time::Duration::minutes(offset))?;
    Some(date.date().to_string())
}
