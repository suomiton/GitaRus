//! A short form collects names and URLs, then opens a separate review.
use super::{App, BranchDialog, BranchOp, KeyCode, Popup};
use crate::git::Commit;
use crate::input::TextInput;
use crate::remotes::{self, Remote};
use crate::tags;
use std::sync::Arc;

#[derive(Clone)]
pub enum Purpose {
    AddRemote,
    EditRemote(Remote),
    RenameRemote(Remote),
    CreateTag(Arc<Commit>),
}

pub struct FormField {
    pub label: &'static str,
    pub help: &'static str,
    pub input: TextInput,
    pub url: bool,
}

pub struct EntryForm {
    pub purpose: Purpose,
    pub fields: Vec<FormField>,
    // The row after the fields opens the review.
    pub selected: usize,
    pub error: Option<String>,
}

impl EntryForm {
    pub fn new(purpose: Purpose) -> Self {
        let field = |label, help, value: String| FormField {
            label,
            help,
            input: value.into(),
            url: false,
        };
        let url = |label, help, value: Option<&String>| FormField {
            url: true,
            ..field(label, help, value.cloned().unwrap_or_default())
        };
        const FETCH: &str = "A URL or local path to fetch from.";
        const PUSH: &str = "Optional. Leave blank for Git's default, normally the fetch URL.";
        let fields = match &purpose {
            Purpose::AddRemote => vec![
                field(
                    "Name",
                    "A short name, such as origin or upstream.",
                    String::new(),
                ),
                url("Fetch URL", FETCH, None),
                url("Push URL", PUSH, None),
            ],
            Purpose::EditRemote(remote) => vec![
                url("Fetch URL", FETCH, remote.urls.first()),
                url("Push URL", PUSH, remote.push_urls.first()),
            ],
            Purpose::RenameRemote(remote) => vec![field(
                "Name",
                "The new name for this remote.",
                remote.name.clone(),
            )],
            Purpose::CreateTag(_) => vec![
                field("Name", "A name, such as v1.0.", String::new()),
                field(
                    "Message",
                    "Optional. A message creates an annotated tag. F3 adds a line.",
                    String::new(),
                ),
            ],
        };
        Self {
            purpose,
            fields,
            selected: 0,
            error: None,
        }
    }

    pub fn title(&self) -> String {
        match &self.purpose {
            Purpose::AddRemote => "Add remote".into(),
            Purpose::EditRemote(remote) => format!("Edit URLs · {}", remote.name),
            Purpose::RenameRemote(remote) => format!("Rename remote · {}", remote.name),
            Purpose::CreateTag(commit) => {
                format!("Create tag · {:.8} {}", commit.id, commit.subject)
            }
        }
    }

    fn message_field(&self) -> bool {
        matches!(self.purpose, Purpose::CreateTag(_)) && self.selected == 1
    }

    pub fn paste(&mut self, value: &str) {
        let lines = self.message_field();
        let value: String = value
            .replace("\r\n", "\n")
            .chars()
            .filter(|c| !c.is_control() || (lines && *c == '\n'))
            .collect();
        if let Some(field) = self.fields.get_mut(self.selected) {
            field.input.insert(&value);
            self.error = None;
        }
    }

    fn operation(&self, repo: &crate::git::Repo, job: &crate::process::Job) -> Result {
        let value = |i: usize| self.fields[i].input.value.trim().to_owned();
        let optional = |i: usize| Some(value(i)).filter(|value| !value.is_empty());
        let change = match &self.purpose {
            Purpose::AddRemote => remotes::Change::Add {
                name: value(0),
                fetch: value(1),
                push: optional(2),
            },
            Purpose::EditRemote(remote) => remotes::Change::Edit {
                remote: remote.clone(),
                fetch: value(0),
                push: optional(1),
            },
            Purpose::RenameRemote(remote) => remotes::Change::Rename {
                remote: remote.clone(),
                name: value(0),
            },
            Purpose::CreateTag(commit) => {
                let change = tags::Change::Create {
                    commit: commit.clone(),
                    name: value(0),
                    message: optional(1),
                };
                let op = tags::Operation::review(repo, job, change)?;
                return Ok(BranchOp::Tag(Box::new(op)));
            }
        };
        let op = remotes::Operation::review(repo, job, change)?;
        Ok(BranchOp::Remote(Box::new(op)))
    }
}

type Result = anyhow::Result<BranchOp>;

impl App {
    pub(super) fn open_form(&mut self, purpose: Purpose) {
        self.popup = Some(Popup::Form(Box::new(EntryForm::new(purpose))));
    }

    pub(super) fn form_key(&mut self, mut form: Box<EntryForm>, code: KeyCode) {
        use KeyCode::*;
        let rows = form.fields.len() + 1;
        match code {
            Esc => return,
            Enter if form.selected + 1 == rows => {
                // Return to a URL that needs correcting.
                let invalid = form.fields.iter().enumerate().find_map(|(i, field)| {
                    let checked = field.input.url().and_then(|url| match url {
                        "" => Ok(()),
                        url => crate::url::validate(url),
                    });
                    Some((i, checked.err().filter(|_| field.url)?))
                });
                if let Some((field, error)) = invalid {
                    form.selected = field;
                    form.error = Some(crate::error_message(error));
                    self.popup = Some(Popup::Form(form));
                    return;
                }
                // Keep everything the user typed if the review finds a problem.
                return self.review("Checking the repository…", move |repo, job| {
                    Ok(match form.operation(&repo, job) {
                        Ok(op) => Popup::BranchAction(BranchDialog::new(op)),
                        Err(error) => {
                            form.error = Some(crate::error_message(error));
                            Popup::Form(form)
                        }
                    })
                });
            }
            Enter | Tab | Down => form.selected = (form.selected + 1) % rows,
            BackTab | Up => form.selected = form.selected.checked_sub(1).unwrap_or(rows - 1),
            F(3) if form.message_field() => form.fields[1].input.insert("\n"),
            _ => {
                if let Some(field) = form.fields.get_mut(form.selected) {
                    field.input.key(code);
                    form.error = None;
                }
            }
        }
        self.popup = Some(Popup::Form(form));
    }
}
