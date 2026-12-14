use crate::git::{Repo, Search};
use crate::input::TextInput;
use crate::process::Job;
use crossterm::event::KeyCode;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Field {
    Mode,
    #[default]
    Text,
    Author,
    Since,
    Until,
    Path,
    Submit,
}

impl Field {
    pub const ALL: [Self; 7] = [
        Self::Mode,
        Self::Text,
        Self::Author,
        Self::Since,
        Self::Until,
        Self::Path,
        Self::Submit,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mode => "Search in",
            Self::Text => "Text",
            Self::Author => "Author",
            Self::Since => "Since",
            Self::Until => "Until",
            Self::Path => "Path",
            Self::Submit => "",
        }
    }
    fn input_index(self) -> Option<usize> {
        match self {
            Self::Mode | Self::Submit => None,
            _ => Some(self as usize - 1),
        }
    }
}

#[derive(Default)]
pub struct Form {
    fields: [TextInput; 5],
    pub changes: bool,
    pub field: Field,
    pub error: Option<String>,
}
impl Form {
    pub fn new() -> Self {
        Self {
            changes: true,
            ..Self::default()
        }
    }
    pub fn input(&self, field: Field) -> Option<&TextInput> {
        field.input_index().map(|i| &self.fields[i])
    }
    pub(super) fn query(&mut self, repo: &Repo) -> Option<Search> {
        for field in [Field::Since, Field::Until] {
            let value = &self.input(field)?.value;
            if !value.is_empty() && !valid_date(repo, value) {
                self.error = Some(format!(
                    "Invalid {} date. Try YYYY-MM-DD or “2 weeks ago”.",
                    field.label()
                ));
                self.field = field;
                return None;
            }
        }
        let [term, author, since, until, path] =
            self.fields.each_ref().map(|input| input.value.clone());
        Some(Search {
            changes: self.changes,
            term,
            author,
            since,
            until,
            path,
        })
    }
    pub(super) fn key(&mut self, key: KeyCode) {
        use KeyCode::*;
        self.error = None;
        match key {
            Up | Down | Tab | BackTab => {
                let delta = if matches!(key, Down | Tab) { 1 } else { -1 };
                self.field =
                    Field::ALL[super::shifted(self.field as usize, delta, Field::ALL.len())];
            }
            Left | Right | Char(' ') if self.field == Field::Mode => self.changes = !self.changes,
            _ => {
                if let Some(i) = self.field.input_index() {
                    self.fields[i].key(key);
                }
            }
        }
    }
}

fn valid_date(repo: &Repo, value: &str) -> bool {
    // Git normalizes overflowing calendar dates. Validate an ISO date prefix first.
    let date = value.split(['T', ' ']).next().unwrap_or("");
    if let Some((year, rest)) = date.split_once('-')
        && year.len() == 4
        && year.bytes().all(|b| b.is_ascii_digit())
        && let Some((month, day)) = rest.split_once('-')
    {
        let parsed = year
            .parse()
            .ok()
            .zip(month.parse::<u8>().ok().and_then(|m| m.try_into().ok()))
            .zip(day.parse().ok());
        if !parsed.is_some_and(|((y, m), d)| time::Date::from_calendar_date(y, m, d).is_ok()) {
            return false;
        }
    }
    let mut check = repo.cmd(&["-c"]);
    check.arg(format!("gitarus.date={value}")).args([
        "config",
        "--type=expiry-date",
        "--get",
        "gitarus.date",
    ]);
    Job::default().bytes(check).is_ok()
}
