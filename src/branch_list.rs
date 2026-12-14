use crate::branches::{Branch, BranchKey, BranchOp, Branches};
use crate::git::path;
use std::collections::{BTreeMap, BTreeSet};

pub enum BranchRow {
    Folder {
        key: BranchKey,
        depth: usize,
        expanded: bool,
        count: usize,
    },
    Branch {
        index: usize,
        depth: usize,
    },
}
impl BranchRow {
    fn depth(&self) -> usize {
        match self {
            Self::Folder { depth, .. } | Self::Branch { depth, .. } => *depth,
        }
    }
}

#[derive(Default)]
pub struct BranchList {
    pub data: Option<Branches>,
    pub rows: Vec<BranchRow>,
    pub selected: usize,
    pub filter: crate::input::TextInput,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub select_after: Option<BranchKey>,
    folders: BTreeMap<BranchKey, bool>,
    search_closed: BTreeSet<BranchKey>,
}

impl BranchList {
    pub fn branch(&self) -> Option<&Branch> {
        if self.error.is_some() {
            return None;
        }
        let BranchRow::Branch { index, .. } = self.rows.get(self.selected)? else {
            return None;
        };
        self.data.as_ref()?.items.get(*index)
    }

    pub fn checkout(&self, branch: Branch) -> BranchOp {
        let mut local = branch.name.clone();
        if branch.remote.is_some()
            && let Some(data) = &self.data
        {
            // Prefer a same-named tracking branch. A differently named tracking
            // branch is also a useful default when the suggested name is taken.
            if let Some(tracking) = data
                .items
                .iter()
                .filter(|b| b.remote.is_none() && b.upstream == branch.reference)
                .min_by_key(|b| (b.name != branch.name, !b.current))
            {
                local = tracking.name.clone();
            }
        }
        BranchOp::Checkout { branch, local }
    }

    pub fn current(&self) -> Option<&Branch> {
        self.data.as_ref()?.items.iter().find(|b| b.current)
    }

    pub fn selected_remote(&self) -> Option<&String> {
        match self.rows.get(self.selected)? {
            BranchRow::Folder { key, .. } => key.0.as_ref(),
            BranchRow::Branch { index, .. } => self.data.as_ref()?.items[*index].remote.as_ref(),
        }
    }

    pub fn replace(&mut self, data: Branches) {
        let folder = match self.rows.get(self.selected) {
            Some(BranchRow::Folder { key, .. }) => Some(key.clone()),
            _ => None,
        };
        let old = self.branch().map(|b| (b.remote.clone(), b.name.clone()));
        let wanted = self.select_after.take().or(old);
        let target = wanted
            .and_then(|(remote, name)| {
                data.items
                    .iter()
                    .position(|b| b.remote == remote && b.name == name)
            })
            .or_else(|| {
                if folder.is_some() {
                    None
                } else {
                    data.items.iter().position(|b| b.current)
                }
            });
        if let Some(index) = target {
            let branch = &data.items[index];
            let bytes = branch.name.as_encoded_bytes();
            for end in std::iter::once(0).chain(slash_positions(bytes)) {
                let key = (branch.remote.clone(), path(&bytes[..end]).into_os_string());
                if self.filter.value.is_empty() {
                    self.folders.insert(key, true);
                } else {
                    self.search_closed.remove(&key);
                }
            }
        }
        self.data = Some(data);
        self.error = None;
        self.rebuild();
        if let Some(i) = self.rows.iter().position(|row| match row {
            BranchRow::Folder { key, .. } => target.is_none() && Some(key) == folder.as_ref(),
            BranchRow::Branch { index, .. } => Some(*index) == target,
        }) {
            self.selected = i;
        }
    }

    pub fn filter_changed(&mut self) {
        self.search_closed.clear();
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let mut rows = Vec::new();
        if let Some(data) = &self.data {
            let query = self.filter.value.to_lowercase();
            let mut start = 0;
            for remote in std::iter::once(None).chain(data.remotes.iter().map(Some)) {
                let end =
                    start + data.items[start..].partition_point(|b| b.remote.as_ref() == remote);
                let matches: Vec<_> = (start..end)
                    .filter(|&i| {
                        query.is_empty() || data.items[i].display().to_lowercase().contains(&query)
                    })
                    .collect();
                if !matches.is_empty() || query.is_empty() {
                    self.append_group(&mut rows, &data.items, remote, &matches);
                }
                start = end;
            }
        }
        self.selected = rows
            .iter()
            .position(|r| matches!(r, BranchRow::Branch { .. }))
            .unwrap_or(0);
        self.rows = rows;
    }

    fn append_group(
        &self,
        rows: &mut Vec<BranchRow>,
        items: &[Branch],
        remote: Option<&String>,
        matches: &[usize],
    ) {
        let folder = |rows: &mut Vec<BranchRow>, prefix: &[u8], depth, count| {
            let key = (remote.cloned(), path(prefix).into_os_string());
            let expanded = if self.filter.value.is_empty() {
                self.folders.get(&key).copied().unwrap_or(prefix.is_empty())
            } else {
                !self.search_closed.contains(&key)
            };
            rows.push(BranchRow::Folder {
                key,
                depth,
                expanded,
                count,
            });
            expanded
        };
        if !folder(rows, b"", 0, matches.len()) {
            return;
        }
        // Sorted refs sharing a slash-terminated prefix form one subtree.
        // Visit its children before its siblings and skip closed subtrees at once.
        let mut stack = vec![(matches, 0, 1)];
        while let Some((siblings, offset, depth)) = stack.pop() {
            let Some((&index, rest)) = siblings.split_first() else {
                continue;
            };
            let name = items[index].name.as_encoded_bytes();
            if let Some(slash) = name[offset..].iter().position(|&b| b == b'/') {
                let end = offset + slash + 1;
                let prefix = &name[..end];
                let count = 1 + rest
                    .partition_point(|&i| items[i].name.as_encoded_bytes().starts_with(prefix));
                let (children, others) = siblings.split_at(count);
                stack.push((others, offset, depth));
                if folder(rows, &name[..end - 1], depth, count) {
                    stack.push((children, end, depth + 1));
                }
            } else {
                rows.push(BranchRow::Branch { index, depth });
                stack.push((rest, offset, depth));
            }
        }
    }

    pub fn toggle_folder(&mut self) -> bool {
        let Some(BranchRow::Folder { key, expanded, .. }) = self.rows.get(self.selected) else {
            return false;
        };
        let index = self.selected;
        if self.filter.value.is_empty() {
            self.folders.insert(key.clone(), !expanded);
        } else if *expanded {
            self.search_closed.insert(key.clone());
        } else {
            self.search_closed.remove(key);
        }
        self.rebuild();
        self.selected = index;
        true
    }

    pub fn parent(&mut self) {
        let Some(row) = self.rows.get(self.selected) else {
            return;
        };
        if let Some(depth) = row.depth().checked_sub(1)
            && let Some(i) = self.rows[..self.selected]
                .iter()
                .rposition(|r| r.depth() == depth)
        {
            self.selected = i;
        }
    }

    pub fn move_by(&mut self, delta: isize) {
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.rows.len().saturating_sub(1));
    }
}

fn slash_positions(name: &[u8]) -> impl Iterator<Item = usize> + '_ {
    name.iter()
        .enumerate()
        .filter_map(|(i, &b)| (b == b'/').then_some(i))
}

pub struct BranchDialog {
    pub operation: BranchOp,
    pub input: Option<crate::input::TextInput>,
    pub error: Option<String>,
    pub preview: Option<Vec<String>>,
}

impl BranchDialog {
    pub fn new(operation: BranchOp) -> Self {
        let input = match &operation {
            BranchOp::Create { name, .. } | BranchOp::Publish { name, .. } => Some(name.clone()),
            BranchOp::Checkout { branch, local } if branch.remote.is_some() => {
                Some(local.to_string_lossy().into_owned())
            }
            BranchOp::Remove(branch) if branch.remote.is_some() => Some(String::new()),
            _ => None,
        };

        Self {
            operation,
            input: input.map(Into::into),
            error: None,
            preview: None,
        }
    }

    pub fn apply_input(&mut self) -> Result<(), &'static str> {
        match (
            &mut self.operation,
            self.input.as_ref().map(|input| &input.value),
        ) {
            (BranchOp::Create { name, .. } | BranchOp::Publish { name, .. }, Some(value)) => {
                name.clone_from(value)
            }
            (BranchOp::Checkout { local, .. }, Some(value))
                if local.to_string_lossy() != value.as_str() =>
            {
                *local = value.into()
            }
            (BranchOp::Remove(branch), Some(value)) if value != &branch.display() => {
                return Err("Enter the full remote/branch name shown above.");
            }
            _ => {}
        }
        Ok(())
    }
}
