use crate::branches::{Branch, BranchKey, BranchOp, Branches};

pub enum BranchRow {
    Heading(String, usize),
    Branch(usize),
}

#[derive(Default)]
pub struct BranchList {
    pub data: Option<Branches>,
    pub rows: Vec<BranchRow>,
    pub selected: usize,
    pub filter: String,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub select_after: Option<BranchKey>,
}

impl BranchList {
    pub fn branch(&self) -> Option<&Branch> {
        if self.error.is_some() {
            return None;
        }
        let BranchRow::Branch(i) = self.rows.get(self.selected)? else {
            return None;
        };
        self.data.as_ref()?.items.get(*i)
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

    pub fn replace(&mut self, data: Branches) {
        let old = self.branch().map(|b| (b.remote.clone(), b.name.clone()));
        self.data = Some(data);
        self.error = None;
        self.rebuild();
        let wanted = self.select_after.take().or(old);
        let items = &self.data.as_ref().unwrap().items;
        let locate = |predicate: &dyn Fn(&Branch) -> bool| {
            self.rows
                .iter()
                .position(|row| matches!(row,BranchRow::Branch(i) if predicate(&items[*i])))
        };
        if let Some(i) = wanted
            .and_then(|(r, n)| locate(&|b| b.remote == r && b.name == n))
            .or_else(|| locate(&|b| b.current))
        {
            self.selected = i;
        }
    }

    pub fn rebuild(&mut self) {
        self.rows.clear();
        self.selected = 0;
        let Some(data) = &self.data else { return };
        let query = self.filter.to_lowercase();
        let mut rest = data.items.as_slice();
        let mut start = 0;
        for remote in std::iter::once(None).chain(data.remotes.iter().map(Some)) {
            let count = rest.partition_point(|b| b.remote.as_ref() == remote);
            let heading = self.rows.len();
            self.rows.push(BranchRow::Heading(
                remote.cloned().unwrap_or_else(|| "Local branches".into()),
                0,
            ));
            for (i, b) in rest[..count].iter().enumerate() {
                if query.is_empty() || b.display().to_lowercase().contains(&query) {
                    self.rows.push(BranchRow::Branch(start + i));
                }
            }
            let hits = self.rows.len() - heading - 1;
            if hits == 0 && !query.is_empty() {
                self.rows.pop();
            } else if let BranchRow::Heading(_, n) = &mut self.rows[heading] {
                *n = hits;
            }
            start += count;
            rest = &rest[count..];
        }
        self.selected = self
            .rows
            .iter()
            .position(|r| matches!(r, BranchRow::Branch(_)))
            .unwrap_or(0);
    }

    pub fn move_by(&mut self, delta: isize) {
        for _ in 0..delta.unsigned_abs() {
            let next = if delta < 0 {
                (0..self.selected)
                    .rev()
                    .find(|&i| matches!(self.rows[i], BranchRow::Branch(_)))
            } else {
                (self.selected + 1..self.rows.len())
                    .find(|&i| matches!(self.rows[i], BranchRow::Branch(_)))
            };
            let Some(i) = next else { break };
            self.selected = i;
        }
    }
}

pub struct BranchDialog {
    pub operation: BranchOp,
    pub input: Option<String>,
    pub cursor: usize,
    pub error: Option<String>,
}

impl BranchDialog {
    pub fn new(operation: BranchOp) -> Self {
        let input = match &operation {
            BranchOp::Create { name, .. } | BranchOp::Publish { name, .. } => Some(name.clone()),
            BranchOp::Checkout { branch, local } if branch.remote.is_some() => {
                Some(local.to_string_lossy().into_owned())
            }
            _ => None,
        };
        let cursor = input.as_ref().map_or(0, String::len);
        Self {
            operation,
            input,
            cursor,
            error: None,
        }
    }

    pub fn apply_input(&mut self) {
        match (&mut self.operation, &self.input) {
            (BranchOp::Create { name, .. } | BranchOp::Publish { name, .. }, Some(value)) => {
                name.clone_from(value)
            }
            (BranchOp::Checkout { local, .. }, Some(value))
                if local.to_string_lossy() != value.as_str() =>
            {
                *local = value.into()
            }
            _ => {}
        }
    }
}
