use crate::app::{App, Focus, Msg, Popup, View};
use crate::git::{Comparison, PREVIEW_BYTES, Repo, Search, Side, Source};
use crate::process::Job;
use crate::ui;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use tempfile::{TempDir, tempdir};

struct Fixture(TempDir);
impl Fixture {
    fn new() -> Self {
        let f = Self(tempdir().unwrap());
        f.git(&["init", "-qb", "main"]);
        for (key, value) in [
            ("user.email", "author@example.test"),
            ("user.name", "An Author"),
            ("commit.gpgSign", "false"),
            ("core.hooksPath", "unused-hooks"),
            ("core.autocrlf", "false"),
        ] {
            f.git(&["config", key, value]);
        }
        f
    }
    fn root(&self) -> &Path {
        self.0.path()
    }
    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(self.root())
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
    }
    fn write(&self, name: &str, data: &str) {
        fs::write(self.root().join(name), data).unwrap();
    }
    fn commit_all(&self, msg: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", msg]);
        self.git(&["rev-parse", "HEAD"])
    }
    fn app(&self) -> (App, Receiver<Msg>) {
        let (tx, rx) = mpsc::channel();
        (App::new(Repo::discover(self.root()).unwrap(), tx), rx)
    }
}
fn until(app: &mut App, rx: &Receiver<Msg>, ready: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(8);
    while !ready(app) {
        let msg = rx
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .expect("timed out waiting for Git");
        app.update(msg);
    }
}
fn key(app: &mut App, code: KeyCode) {
    app.key(
        KeyEvent::new(code, KeyModifiers::NONE),
        ui::panes_side_by_side(120),
    );
}
fn screen(app: &App, width: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(width, 24)).unwrap();
    term.draw(|f| ui::draw(f, app)).unwrap();
    let buffer = term.backend().buffer();
    buffer
        .content
        .chunks(width as usize)
        .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn actions_and_history_search_keep_keys_inside_the_popup() {
    use KeyCode::*;
    let f = Fixture::new();
    let (mut app, _rx) = f.app();
    assert!(!screen(&app, 80).lines().nth(1).unwrap().contains("Actions"));
    key(&mut app, Char('s'));
    assert!(app.popup.is_none());
    key(&mut app, F(1));
    assert!(matches!(app.popup, Some(Popup::Actions(..))));
    key(&mut app, Left);
    assert!(matches!(app.popup, Some(Popup::Actions(..))));
    key(&mut app, Down);
    key(&mut app, Right);
    assert!(matches!(app.popup, Some(Popup::Actions(_, 1))) && !app.quit);
    key(&mut app, Tab);
    assert!(app.view == View::Changes && matches!(app.popup, Some(Popup::Actions(..))));
    key(&mut app, F(1));
    assert!(app.popup.is_none());
    key(&mut app, Tab);
    key(&mut app, Char('s'));
    key(&mut app, Char('s'));
    key(&mut app, Tab);
    assert!(
        matches!(&app.popup, Some(Popup::Search(form)) if form.fields[0] == "s" && form.row == 2)
    );
    key(&mut app, Esc);
    assert!(app.view == View::History && app.focus == Focus::List && app.popup.is_none());
    key(&mut app, BackTab);
    assert!(app.view == View::Changes);
}

#[test]
fn nested_launch_and_partially_staged_literal_path() {
    use KeyCode::*;
    let f = Fixture::new();
    fs::create_dir(f.root().join("nested")).unwrap();
    let name = ":(glob) odd [1].txt";
    f.write(name, "before\n");
    f.commit_all("First version");
    f.write(name, "in index\n");
    f.git(&["--literal-pathspecs", "add", "--", name]);
    f.write(name, "working copy\n");
    let (tx, rx) = mpsc::channel();
    let mut app = App::new(Repo::discover(&f.root().join("nested")).unwrap(), tx);
    until(&mut app, &rx, |a| a.patch.is_some());
    let first = screen(&app, 120);
    assert!(first.contains("Staged  1") && first.contains("Unstaged  1"));
    assert!(first.contains("+in index") && !first.contains("+working copy"));
    key(&mut app, Down);
    until(&mut app, &rx, |a| a.patch.is_some());
    assert!(screen(&app, 120).contains("+working copy"));
    app.key(KeyEvent::from(Right), ui::panes_side_by_side(48));
    assert!(app.view == View::Changes && app.focus == Focus::List);
    key(&mut app, Enter);
    assert!(screen(&app, 48).contains("+working copy"));
    app.key(KeyEvent::from(Left), ui::panes_side_by_side(48));
    assert!(app.focus == Focus::Preview);
    key(&mut app, Esc);
    assert!(app.focus == Focus::List);
    key(&mut app, Right);
    assert!(app.focus == Focus::Preview);
    key(&mut app, Left);
    assert!(app.view == View::Changes && app.focus == Focus::List);
    assert!(
        app.working()
            .is_some_and(|(side, _)| *side == Side::Unstaged)
    );
}

#[test]
fn root_rename_binary_unborn_and_worktree() {
    let f = Fixture::new();
    let repo = Repo::discover(f.root()).unwrap();
    let job = Job::default();
    let name = "start [one]";
    f.write(name, "original\n");
    let status = repo.status(&job).unwrap();
    assert_eq!(status.branch, "main");
    let preview = repo
        .patch(
            &job,
            &status.files[0].1,
            &Source::Work(Side::Unstaged),
            PREVIEW_BYTES,
            None,
        )
        .unwrap();
    assert!(preview.lines.iter().any(|l| l == "+original"));
    f.git(&["add", "-A"]);
    let status = repo.status(&job).unwrap();
    assert_eq!(status.files[0].0, Side::Staged);
    let preview = repo
        .patch(
            &job,
            &status.files[0].1,
            &Source::Work(Side::Staged),
            PREVIEW_BYTES,
            None,
        )
        .unwrap();
    assert!(preview.lines.iter().any(|l| l == "+original"));
    let root = f.commit_all("root");
    let files = repo
        .files(
            &job,
            &Comparison {
                id: root.clone(),
                parent: None,
            },
            None,
        )
        .unwrap();
    assert_eq!(files[0].status, 'A');
    f.git(&["mv", name, "renamed file"]);
    let status = repo.status(&job).unwrap();
    let file = &status.files[0].1;
    assert_eq!(file.old.as_deref(), Some(Path::new(name)));
    let patch = repo
        .patch(&job, file, &Source::Work(Side::Staged), PREVIEW_BYTES, None)
        .unwrap();
    assert!(patch.lines.iter().any(|l| l.contains("rename from")));
    fs::write(f.root().join("image"), b"a\0b").unwrap();
    let status = repo.status(&job).unwrap();
    let (_, file) = status
        .files
        .iter()
        .find(|(_, f)| f.path == Path::new("image"))
        .unwrap();
    assert!(
        repo.patch(
            &job,
            file,
            &Source::Work(Side::Unstaged),
            PREVIEW_BYTES,
            None
        )
        .unwrap()
        .lines
        .iter()
        .any(|l| l.contains("Binary files"))
    );
    let worktree = tempdir().unwrap();
    f.git(&[
        "worktree",
        "add",
        "--detach",
        worktree.path().to_str().unwrap(),
        &root,
    ]);
    let linked = Repo::discover(worktree.path()).unwrap();
    assert!(linked.status(&job).unwrap().branch.starts_with("detached "));
}

#[test]
fn review_merge_parents_and_return_from_search_with_escape() {
    use KeyCode::*;
    let f = Fixture::new();
    f.write("settings", "timeout = 10\n");
    f.commit_all("Initial settings");
    f.git(&["switch", "-qc", "feature"]);
    f.write("settings", "timeout = 30\n");
    let edited = f.commit_all("Allow slower requests");
    f.git(&["switch", "-q", "main"]);
    f.write("help", "help\n");
    f.commit_all("Add help");
    f.git(&["merge", "--no-ff", "-qm", "Merge configuration", "feature"]);
    let (mut app, rx) = f.app();
    key(&mut app, Left);
    assert!(app.view == View::Changes && app.focus == Focus::List);
    key(&mut app, Tab);
    until(&mut app, &rx, |a| a.detail.is_some());
    assert_eq!(app.detail.as_ref().unwrap().parents.len(), 2);
    assert!(screen(&app, 120).contains("Parent 2"));
    assert!(app.history().rows.iter().any(|r| r.lane.contains('\\')));
    key(&mut app, Right);
    assert!(app.view == View::History && app.focus == Focus::Preview);
    key(&mut app, Right);
    assert!(app.view == View::History && app.focus == Focus::Preview);
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.patch.is_some());
    assert_eq!(app.current_file().unwrap().path, Path::new("settings"));
    key(&mut app, F(1));
    for _ in 0..app.actions().len() {
        if screen(&app, 120).contains("▸ Compare with parent 2") {
            break;
        }
        key(&mut app, Down);
    }
    assert!(screen(&app, 120).contains("▸ Compare with parent 2"));
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.patch.is_some());
    assert_eq!(app.current_file().unwrap().path, Path::new("help"));
    key(&mut app, Left);
    assert!(app.view == View::Files && app.focus == Focus::List);
    key(&mut app, Esc);
    key(&mut app, Down);
    let before = app.history().selected().unwrap().id.clone();
    key(&mut app, Char('s'));
    for c in "timeout = 30".chars() {
        key(&mut app, Char(c));
    }
    key(&mut app, Enter);
    until(&mut app, &rx, |a| {
        a.results.as_ref().is_some_and(|h| h.done)
    });
    if app.history().selected().unwrap().id != edited {
        key(&mut app, Down);
    }
    assert_eq!(app.history().selected().unwrap().id, edited);
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.patch.is_some());
    assert_eq!(app.current_file().unwrap().path, Path::new("settings"));
    let patch = app.patch.as_ref().unwrap();
    assert!(patch.lines[patch.match_line].starts_with("@@"));
    assert!(screen(&app, 120).contains("+timeout = 30"));
    key(&mut app, Left);
    assert!(app.view == View::Files && app.focus == Focus::List);
    key(&mut app, Esc);
    key(&mut app, Left);
    assert!(app.view == View::History && app.results.is_some());
    assert_eq!(app.history().selected().unwrap().id, edited);
    key(&mut app, Esc);
    assert!(app.results.is_none() && app.focus == Focus::List);
    assert_eq!(app.history().selected().unwrap().id, before);
}

#[test]
fn query_filters_and_large_patch() {
    let f = Fixture::new();
    f.write(
        "settings",
        &format!("{}needle[1]\n", "abcdefgh\n".repeat(3000)),
    );
    let id = f.commit_all("settings");
    let repo = Repo::discover(f.root()).unwrap();
    let job = Job::default();
    let range = Comparison {
        id: id.clone(),
        parent: None,
    };
    let mut q = Search {
        changes: true,
        term: "needle[1]".into(),
        path: "settings".into(),
        author: "An Author".into(),
        ..Search::default()
    };
    let hits = |q: &Search| {
        let mut ids = Vec::new();
        repo.history(&job, false, Some(q), |rows, _| {
            ids.extend(rows.into_iter().filter_map(|r| r.commit.map(|c| c.id)));
            true
        })
        .unwrap();
        ids
    };
    assert_eq!(hits(&q), vec![id]);
    q.path = "other".into();
    assert!(hits(&q).is_empty());
    let file = repo.files(&job, &range, None).unwrap().remove(0);
    let source = Source::Commit(range);
    let preview = repo.patch(&job, &file, &source, 512, None).unwrap();
    assert!(preview.truncated);
    let preview = repo
        .patch(&job, &file, &source, 512, Some(&q.term))
        .unwrap();
    assert!(preview.lines.iter().any(|l| l == "+needle[1]"));
}

#[test]
fn paged_history_and_search_beyond_first_page() {
    use KeyCode::*;
    let f = Fixture::new();
    f.write("old", "historical-marker\n");
    let first = f.commit_all("Oldest change");
    let tree = f.git(&["rev-parse", "HEAD^{tree}"]);
    let mut parent = first.clone();
    for i in 0..100 {
        parent = f.git(&[
            "commit-tree",
            &tree,
            "-p",
            &parent,
            "-m",
            &format!("Later commit {i}"),
        ]);
    }
    f.git(&["update-ref", "refs/heads/main", &parent]);
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    until(&mut app, &rx, |a| a.history().selected().is_some());
    assert!(!app.history().done && app.history().rows.len() < 101);
    key(&mut app, Char('/'));
    for ch in "historical-marker".chars() {
        key(&mut app, Char(ch));
    }
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.history().done);
    assert_eq!(app.history().selected().unwrap().id, first);
    key(&mut app, Esc);
    assert_eq!(app.history().selected().unwrap().id, parent);
    for _ in 0..6 {
        key(&mut app, PageDown);
    }
    until(&mut app, &rx, |a| a.history().done);
    assert_eq!(app.history().rows.len(), 101);
}

#[test]
fn conflicting_path_has_one_review_entry() {
    let f = Fixture::new();
    f.write("both", "base\n");
    f.commit_all("base");
    f.git(&["switch", "-qc", "feature"]);
    f.write("both", "feature\n");
    f.commit_all("feature");
    f.git(&["switch", "-q", "main"]);
    f.write("both", "main\n");
    f.commit_all("main");
    let conflict = Command::new("git")
        .current_dir(f.root())
        .args(["merge", "feature"])
        .output()
        .unwrap();
    assert_eq!(conflict.status.code(), Some(1));
    let repo = Repo::discover(f.root()).unwrap();
    let job = Job::default();
    let status = repo.status(&job).unwrap();
    assert_eq!(status.files.len(), 1);
    let (side, path) = &status.files[0];
    assert_eq!(*side, Side::Conflicted);
    assert!(
        repo.patch(&job, path, &Source::Work(*side), PREVIEW_BYTES, None)
            .unwrap()
            .lines
            .iter()
            .any(|s| s.contains("<<<<<<<"))
    );
}
