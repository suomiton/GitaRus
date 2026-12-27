//! List every tracked file and rank the names that match a query.
use crate::file_history::FileRevision;
use crate::git::{File, Repo, Side, label, path};
use crate::process::Job;
use anyhow::Result;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub struct Tracked {
    pub path: PathBuf,
    pub name: String,
    lower: String,
}

pub struct Files {
    pub entries: Vec<Tracked>,
    /// None before the first commit.
    pub head: Option<String>,
    staged: BTreeMap<PathBuf, File>,
}

impl Files {
    pub fn read(repo: &Repo, job: &Job) -> Result<Self> {
        let status = repo.read_status(job, &["-uno"])?;
        let staged = status.files[status.section(Side::Staged)]
            .iter()
            .map(|(_, file)| (file.path.clone(), file.clone()))
            .collect();
        let listed = job.bytes(repo.cmd(&["ls-files", "--cached", "-z"]))?;
        let mut entries: Vec<Tracked> = Vec::new();
        for bytes in listed.split(|&b| b == 0).filter(|name| !name.is_empty()) {
            let path = path(bytes);
            // A conflicted file has one entry for each version.
            if entries.last().is_some_and(|last| last.path == path) {
                continue;
            }
            let name = label(&path.to_string_lossy());
            entries.push(Tracked {
                lower: name.to_lowercase(),
                name,
                path,
            });
        }
        Ok(Self {
            entries,
            head: (!status.unborn).then_some(status.oid),
            staged,
        })
    }

    /// The path in HEAD, which differs for a staged rename.
    pub fn history(&self, file: &Tracked) -> Option<FileRevision> {
        let staged = self.staged.get(&file.path);
        if staged.is_some_and(|f| f.status == "A") {
            return None;
        }
        Some(FileRevision {
            path: staged
                .and_then(|f| f.old.clone())
                .unwrap_or_else(|| file.path.clone()),
            revision: Some(self.head.clone()?),
        })
    }

    /// Positions of the matching files, best first. Every word must match.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let query = query.to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        if terms.is_empty() {
            return (0..self.entries.len()).collect();
        }
        let mut found: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, file)| {
                let total: i64 = terms
                    .iter()
                    .map(|term| score(term, &file.lower))
                    .sum::<Option<i64>>()?;
                Some((Reverse(total), file.lower.len(), i))
            })
            .collect();
        found.sort_unstable();
        found.into_iter().map(|(_, _, i)| i).collect()
    }
}

fn score(term: &str, path: &str) -> Option<i64> {
    let base = path.rfind('/').map_or(0, |i| i + 1);
    subsequence(term, &path[base..])
        .map(|score| score + 40)
        .or_else(|| subsequence(term, path))
}

// Accept the characters in order with gaps. Reward neighbors and word starts,
// and put a name containing the whole term first.
fn subsequence(term: &str, text: &str) -> Option<i64> {
    let starts_word = |previous: Option<char>| previous.is_none_or(|c| !c.is_alphanumeric());
    if let Some(at) = text.find(term) {
        let start = starts_word(text[..at].chars().next_back());
        return Some(100 + 8 * term.chars().count() as i64 + 10 * i64::from(start));
    }
    let mut wanted = term.chars().peekable();
    let mut total = 0;
    let mut previous = None;
    let mut adjacent = false;
    for c in text.chars() {
        let Some(&next) = wanted.peek() else {
            break;
        };
        let matched = c == next;
        if matched {
            wanted.next();
            total += 1 + 3 * i64::from(adjacent) + 3 * i64::from(starts_word(previous));
        }
        adjacent = matched;
        previous = Some(c);
    }
    wanted.peek().is_none().then_some(total)
}
