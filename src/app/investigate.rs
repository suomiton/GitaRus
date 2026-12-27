use super::history::Pages;
use super::{
    Action, App, Comparison, Detail, FilesState, Focus, History, Msg, PreviewState, Side, View,
};
use crate::file_history::FileRevision;
use std::mem;

#[derive(Clone)]
pub struct Endpoint {
    pub id: String,
    pub name: String,
}

impl Endpoint {
    pub fn label(&self) -> String {
        format!("{:.8} {}", self.id, self.name)
    }
}

pub enum Mode {
    Compare(Endpoint, Endpoint),
    File(FileRevision),
    Origin(Box<super::blame::Blame>),
}

// A nested read owns its own selection. The graph and search keep their
// paged readers and cursors, including while exploring a file from a search.
pub(super) struct Visit {
    pub(super) mode: Mode,
    pub(super) history: Option<History>,
    view: View,
    focus: Focus,
    files: FilesState,
    preview: PreviewState,
    detail: Option<Detail>,
    error: Option<String>,
}

impl App {
    pub fn mode(&self) -> Option<&Mode> {
        self.history.visits.last().map(|v| &v.mode)
    }

    pub fn comparison(&self) -> Option<(&Endpoint, &Endpoint)> {
        if let Some(Mode::Compare(a, b)) = self.mode() {
            Some((a, b))
        } else {
            None
        }
    }

    pub(super) fn investigation_actions(&self, actions: &mut Vec<Action>) {
        let endpoint = match self.focused_view() {
            View::Branches => self.branches.branch().map(|b| Endpoint {
                id: b.oid.clone(),
                name: b.display(),
            }),
            View::History => self.history.active().selected().map(|c| Endpoint {
                id: c.id.clone(),
                name: c.subject.clone(),
            }),
            _ => None,
        };
        if let Some(target) = endpoint {
            if let Some(base) = &self.base {
                actions.push(Action::Compare(base.clone(), target.clone()));
            }
            actions.push(Action::MarkBase(target));
        }
        if let Some(file) = self.file_revision() {
            actions.push(Action::FileHistory(file));
        }
        if self.view == View::Changes
            && let Some((_, file)) = self.changes.selected()
            && !matches!(file.status.as_str(), "?" | "D")
            && self
                .repo
                .root
                .join(&file.path)
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() || m.is_symlink())
        {
            actions.push(Action::Blame(
                FileRevision {
                    path: file.path.clone(),
                    revision: None,
                },
                false,
            ));
        } else if let Some((file, deleted)) = self.committed_file() {
            if self.view == View::Files {
                actions.push(Action::Blame(file.clone(), deleted));
            }
            actions.push(Action::RestoreFile(file, deleted));
        }
    }

    // Files has both comparison endpoints. A file history row only has the
    // selected commit, so resolve its parent in the restore job for deletions.
    fn committed_file(&self) -> Option<(FileRevision, bool)> {
        let (file, revision) = match self.view {
            View::Files => {
                let file = self.current_file()?;
                let range = self.range()?;
                (
                    file,
                    if file.status == "D" {
                        range.parent?
                    } else {
                        range.id
                    },
                )
            }
            View::History if matches!(self.mode(), Some(Mode::File(_))) => {
                let history = self.history.active();
                let row = history.rows.get(history.index)?;
                (row.file.as_ref()?, row.commit.as_ref()?.id.clone())
            }
            _ => return None,
        };
        let deleted = file.status == "D";
        let file = FileRevision {
            path: file.path.clone(),
            revision: Some(revision),
        };
        Some((file, deleted))
    }

    fn file_revision(&self) -> Option<FileRevision> {
        match self.view {
            View::Changes => {
                let status = self.changes.status.as_ref()?;
                let (_, file) = self.changes.selected()?;
                if status.unborn || file.status == "?" {
                    return None;
                }
                let staged = status.files[status.section(Side::Staged)]
                    .iter()
                    .find(|(_, f)| f.path == file.path);
                if staged.is_some_and(|(_, f)| f.status == "A") {
                    return None;
                }
                let path = staged
                    .and_then(|(_, f)| f.old.clone())
                    .unwrap_or_else(|| file.path.clone());
                Some(FileRevision {
                    path,
                    revision: Some(status.oid.clone()),
                })
            }
            View::Files => Some(FileRevision {
                path: self.current_file()?.path.clone(),
                revision: Some(self.range()?.id),
            }),
            _ => None,
        }
    }

    pub(super) fn visit(&mut self, mode: Mode, history: Option<History>) {
        self.history.detail_due = None;
        self.history.detail_task.invalidate();
        self.files.task.invalidate();
        self.preview.task.invalidate();
        self.notice = None;
        self.history.visits.push(Visit {
            mode,
            history,
            view: self.view,
            focus: self.focus,
            files: mem::take(&mut self.files),
            preview: mem::take(&mut self.preview),
            detail: self.history.detail.take(),
            error: self.history.detail_error.take(),
        });
        self.focus = Focus::List;
    }

    // A restore or editor session in a nested view can change the working
    // copy while its previous patch is still saved in the navigation stack.
    pub(super) fn invalidate_saved_changes(&mut self) {
        for visit in &mut self.history.visits {
            if visit.view == View::Changes {
                visit.preview.patch = None;
            }
        }
    }

    pub(super) fn return_from_visit(&mut self) {
        let Some(saved) = self.history.visits.pop() else {
            return;
        };
        self.history.detail_due = None;
        self.history.detail_task.invalidate();
        self.view = saved.view;
        self.focus = saved.focus;
        self.files = saved.files;
        self.preview = saved.preview;
        self.history.detail = saved.detail;
        self.history.detail_error = saved.error;
        self.notice = None;
        if let Mode::Origin(blame) = saved.mode {
            self.popup = Some(super::Popup::Blame(blame));
        }
        match self.view {
            View::History if self.history.detail.is_none() => self.read_detail(),
            View::Changes | View::Files if self.preview.patch.is_none() => self.read_patch(false),
            _ => {}
        }
    }

    pub(super) fn compare(&mut self, from: Endpoint, to: Endpoint) {
        self.visit(Mode::Compare(from, to), None);
        self.view = View::Files;
        self.read_files();
    }

    pub(super) fn file_history(&mut self, file: FileRevision) {
        self.history.generation += 1;
        let id = self.history.generation;
        let repo = self.repo.clone();
        let source = file.clone();
        let pages = Pages::start(
            id,
            self.tx.clone(),
            move |job, page| source.history(&repo, job, page),
            Msg::Page,
        );
        self.visit(Mode::File(file), Some(History::new(id, pages, None)));
        self.view = View::History;
    }

    pub(super) fn comparison_range(&self) -> Option<Comparison> {
        let (from, to) = self.comparison()?;
        Some(Comparison {
            id: to.id.clone(),
            parent: Some(from.id.clone()),
        })
    }
}
