use crate::app::{App, Focus, Msg, Popup, View};
use crate::branches::BranchOp;
use crate::git::{Comparison, PREVIEW_BYTES, Repo, Search, Side, Source};
use crate::process::Job;
use crate::ui;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Terminal,
    backend::TestBackend,
    buffer::{Buffer, Cell},
    style::Modifier as TextModifier,
};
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
    app.key(KeyEvent::new(code, KeyModifiers::NONE));
}
fn render(app: &App, width: u16, height: u16) -> Buffer {
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|f| {
        ui::draw(f, app);
    })
    .unwrap();
    term.backend().buffer().clone()
}
fn row_text(row: &[Cell]) -> String {
    row.iter().map(|cell| cell.symbol()).collect()
}
fn screen(app: &App, width: u16) -> String {
    render(app, width, 24)
        .content
        .chunks(width as usize)
        .map(row_text)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn header_scales_the_wordmark_and_keeps_the_active_tab_distinct() {
    let f = Fixture::new();
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    key(&mut app, KeyCode::Tab);
    for (width, height, logo) in [(120, 32, "▄▀▀▀▀"), (80, 24, "█▀▀"), (48, 16, "GitaRus")]
    {
        let frame = render(&app, width, height);
        let [header, tabs, body, ..] = ui::regions(frame.area, &app);
        let rows: Vec<_> = frame.content.chunks(width as usize).collect();
        let top = row_text(rows[0]);
        assert!(top.contains(logo));
        let version_row = if width == 48 { tabs.y } else { header.y };
        let version = row_text(rows[version_row as usize]);
        assert!(
            version
                .trim_end()
                .ends_with(concat!("v", env!("CARGO_PKG_VERSION"))),
            "{version}"
        );
        let status = row_text(rows[usize::from(header.height / 2)]);
        assert!(status.contains("Branch main") && status.contains("Remote none"));
        let bar = rows[tabs.y as usize];
        let active = row_text(bar).find("History").unwrap();
        assert!(bar[active].modifier.contains(TextModifier::REVERSED));
        if height >= 24 {
            assert!(header.bottom() < tabs.y && tabs.bottom() < body.y);
        }
    }
}

#[test]
fn header_keeps_the_version_clear_of_long_branch_and_remote_names() {
    let f = Fixture::new();
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    let status = app.changes.status.as_mut().unwrap();
    status.branch = "feature/".repeat(12);
    status.remote = Some("upstream".repeat(12));
    let version = concat!("v", env!("CARGO_PKG_VERSION"));
    for (width, height) in [(60, 16), (80, 24), (120, 32)] {
        let frame = render(&app, width, height);
        let [header, tabs, ..] = ui::regions(frame.area, &app);
        let rows: Vec<_> = frame.content.chunks(width as usize).map(row_text).collect();
        let checkout = &rows[usize::from(header.height / 2)];
        assert!(
            checkout.contains("Branch feat") && checkout.contains("Remote upst"),
            "{checkout}"
        );
        let version_row = if header.height == 1 { tabs.y } else { header.y };
        assert!(rows[usize::from(version_row)].trim_end().ends_with(version));
    }
}

#[test]
fn header_preserves_checkout_and_repository_when_the_version_needs_another_row() {
    let f = Fixture::new();
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    app.repo.root = "demo".into();
    let version = concat!("v", env!("CARGO_PKG_VERSION"));
    for (width, height, branch, version_row) in [
        (80, 24, "feature/login", 0),
        (70, 16, "develop", 0),
        (60, 16, "feature/new-login", 1),
        (60, 16, "main", 0),
    ] {
        let status = app.changes.status.as_mut().unwrap();
        status.branch = branch.into();
        status.remote = Some("origin".into());
        let screen = display(&app, width, height);
        let rows: Vec<_> = screen.lines().collect();
        let checkout = rows[usize::from(height == 24)];
        assert!(
            checkout.contains(&format!("Branch {branch}")) && checkout.contains("Remote origin"),
            "{screen}"
        );
        assert!(checkout.contains("demo"), "{screen}");
        if height == 16 {
            assert!(checkout.contains("GitaRus"), "{screen}");
        }
        assert!(rows[version_row].trim_end().ends_with(version), "{screen}");
    }
}

#[test]
fn actions_and_history_search_keep_keys_inside_the_popup() {
    use KeyCode::*;
    let f = Fixture::new();
    let (mut app, _rx) = f.app();
    let frame = render(&app, 80, 24);
    let [_, tabs, ..] = ui::regions(frame.area, &app);
    let bar = row_text(frame.content.chunks(80).nth(tabs.y as usize).unwrap());
    assert!(bar.contains("Changes") && !bar.contains("Actions"));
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
        matches!(&app.popup, Some(Popup::Search(form)) if form.input(crate::app::Field::Text).unwrap().value == "s" && form.field == crate::app::Field::Author)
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
    until(&mut app, &rx, |a| a.preview.patch.is_some());
    let first = screen(&app, 120);
    assert!(first.contains("Staged  1") && first.contains("Unstaged  1"));
    assert!(first.contains("+in index") && !first.contains("+working copy"));
    key(&mut app, Down);
    until(&mut app, &rx, |a| a.preview.patch.is_some());
    assert!(screen(&app, 120).contains("+working copy"));
    app.key(KeyEvent::from(Right));
    assert!(app.view == View::Changes && app.focus == Focus::List);
    key(&mut app, Enter);
    assert!(screen(&app, 48).contains("+working copy"));
    app.key(KeyEvent::from(Left));
    assert!(app.focus == Focus::Preview);
    key(&mut app, Esc);
    assert!(app.focus == Focus::List);
    key(&mut app, Right);
    assert!(app.focus == Focus::List);
    key(&mut app, Enter);
    key(&mut app, Left);
    assert!(app.focus == Focus::Preview);
    key(&mut app, Esc);
    assert!(app.view == View::Changes && app.focus == Focus::List);
    assert!(
        app.changes
            .selected()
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
    assert_eq!(files[0].status, "A");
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
    until(&mut app, &rx, |a| a.history.detail.is_some());
    assert_eq!(app.history.detail.as_ref().unwrap().parents.len(), 2);
    assert!(screen(&app, 120).contains("Parent 2"));
    assert!(
        app.history
            .active()
            .rows
            .iter()
            .any(|r| r.lane.contains('\\'))
    );
    key(&mut app, Right);
    assert!(app.focus == Focus::List);
    key(&mut app, Enter);
    assert!(app.view == View::History && app.focus == Focus::Preview);
    key(&mut app, Right);
    assert!(app.view == View::History && app.focus == Focus::Preview);
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.preview.patch.is_some());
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
    until(&mut app, &rx, |a| a.preview.patch.is_some());
    assert_eq!(app.current_file().unwrap().path, Path::new("help"));
    key(&mut app, Left);
    assert!(app.view == View::Files && app.focus == Focus::List);
    key(&mut app, Esc);
    key(&mut app, Down);
    let before = app.history.active().selected().unwrap().id.clone();
    key(&mut app, Char('s'));
    for c in "timeout = 30".chars() {
        key(&mut app, Char(c));
    }
    key(&mut app, Enter);
    until(&mut app, &rx, |a| {
        a.history.results.as_ref().is_some_and(|h| h.done)
    });
    if app.history.active().selected().unwrap().id != edited {
        key(&mut app, Down);
    }
    assert_eq!(app.history.active().selected().unwrap().id, edited);
    key(&mut app, Enter);
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.preview.patch.is_some());
    assert_eq!(app.current_file().unwrap().path, Path::new("settings"));
    let patch = app.preview.patch.as_ref().unwrap();
    assert!(patch.lines[patch.match_line].starts_with("@@"));
    assert!(screen(&app, 120).contains("+timeout = 30"));
    key(&mut app, Left);
    assert!(app.focus == Focus::Preview);
    key(&mut app, Esc);
    assert!(app.view == View::Files && app.focus == Focus::List);
    key(&mut app, Esc);
    key(&mut app, Left);
    assert!(app.view == View::History && app.history.results.is_some());
    assert_eq!(app.history.active().selected().unwrap().id, edited);
    key(&mut app, Esc);
    assert!(app.history.results.is_none() && app.focus == Focus::List);
    assert_eq!(app.history.active().selected().unwrap().id, before);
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
    f.git(&["branch", "old-tip", &first]);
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
    until(&mut app, &rx, |a| a.history.active().selected().is_some());
    assert!(!app.history.active().done && app.history.active().rows.len() < 101);
    key(&mut app, Char('/'));
    for ch in "historical-marker".chars() {
        key(&mut app, Char(ch));
    }
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.history.active().done);
    assert_eq!(app.history.active().selected().unwrap().id, first);
    key(&mut app, Esc);
    assert_eq!(app.history.active().selected().unwrap().id, parent);
    for _ in 0..6 {
        key(&mut app, PageDown);
    }
    until(&mut app, &rx, |a| a.history.active().done);
    assert_eq!(app.history.active().rows.len(), 101);
    choose_action(&mut app, |a| matches!(a, crate::app::Action::Refresh));
    until(&mut app, &rx, |a| {
        a.history.graph.selected().is_some() && a.branches.data.is_some()
    });
    key(&mut app, Char('1'));
    key(&mut app, Char('s'));
    type_in(&mut app, "old-tip");
    key(&mut app, Enter);
    key(&mut app, Char('g'));
    key(&mut app, Esc);
    until(&mut app, &rx, |a| a.history.graph.selected().is_some());
    assert_eq!(app.history.graph.selected().unwrap().id, parent);
    key(&mut app, Char('1'));
    key(&mut app, Char('g'));
    until(&mut app, &rx, |a| {
        a.history.detail.as_ref().is_some_and(|d| d.id == first)
    });
    assert_eq!(app.history.graph.selected().unwrap().id, first);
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
    f.write("both", "temporary edit\n");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    assert_eq!(app.changes.selected().unwrap().0, Side::Unstaged);
    f.write("both", "main\n");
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
    assert_eq!(path.status, "UU");
    // Git started the conflict after the last UI refresh.
    key(&mut app, KeyCode::Char(' '));
    until(&mut app, &rx, |a| !a.changes.index_busy);
    assert!(matches!(app.popup, Some(Popup::StageWarning(..))));
    key(&mut app, KeyCode::Esc);
    assert!(!f.git(&["ls-files", "-u"]).is_empty());
    assert!(
        repo.patch(&job, path, &Source::Work(*side), PREVIEW_BYTES, None)
            .unwrap()
            .lines
            .iter()
            .any(|s| s.contains("<<<<<<<"))
    );
    app.read_status();
    until(&mut app, &rx, |a| {
        a.changes.selected().unwrap().0 == Side::Conflicted
    });
    key(&mut app, KeyCode::Char(' '));
    until(&mut app, &rx, |a| !a.changes.index_busy);
    assert!(matches!(app.popup, Some(Popup::StageWarning(..))));
    key(&mut app, KeyCode::Enter);
    until(&mut app, &rx, |a| !a.changes.index_busy);
    assert!(f.git(&["ls-files", "-u"]).is_empty());
}

fn choose_action(app: &mut App, choose: impl Fn(&crate::app::Action) -> bool) {
    use KeyCode::*;
    key(app, F(1));
    let index = app
        .actions()
        .iter()
        .position(choose)
        .expect("missing menu action");
    for _ in 0..index {
        key(app, Down);
    }
    key(app, Enter);
}
fn apply_branch(app: &mut App) {
    key(app, KeyCode::Enter);
    let dialog = app.pending_branch.take().expect("expected an operation");
    let outcome = dialog.operation.run(&app.repo);
    app.finish_branch(dialog, outcome);
}
fn type_in(app: &mut App, input: &str) {
    for ch in input.chars() {
        key(app, KeyCode::Char(ch));
    }
}

#[test]
fn branch_tab_create_checkout_delete_and_header() {
    use crate::app::Action;
    use KeyCode::*;
    let f = Fixture::new();
    f.write("file", "base\n");
    f.commit_all("base");
    let (mut app, rx) = f.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| {
        a.branches.data.is_some() && a.changes.status.is_some()
    });
    assert!(app.view == View::Branches);
    let rendered = screen(&app, 120);
    assert!(rendered.contains("Local branches  1") && rendered.contains("* main"));
    assert!(rendered.lines().nth(1).unwrap().contains("Remote none"));
    key(&mut app, Char('n'));
    type_in(&mut app, "topic/ui");
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.changes
            .status
            .as_ref()
            .is_some_and(|s| s.branch == "topic/ui")
            && a.branches
                .branch()
                .is_some_and(|b| b.current && b.name == "topic/ui")
    });
    assert!(
        screen(&app, 48)
            .lines()
            .next()
            .unwrap()
            .contains("Branch topic/ui")
    );
    assert!(
        !app.actions()
            .iter()
            .any(|a| matches!(a, Action::Branch(BranchOp::Remove(_))))
    );
    key(&mut app, Char('s'));
    type_in(&mut app, "MAIN");
    key(&mut app, Enter);
    assert_eq!(app.branches.branch().unwrap().display(), "main");
    key(&mut app, Enter);
    assert!(screen(&app, 120).contains("Switch working tree to main"));
    key(&mut app, Esc);
    assert_eq!(f.git(&["branch", "--show-current"]), "topic/ui");
    key(&mut app, Enter);
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.branches
            .branch()
            .is_some_and(|b| b.display() == "main" && b.current)
    });
    key(&mut app, Down);
    key(&mut app, Down); // Enter the expanded topic folder’s first leaf.
    choose_action(&mut app, |a| {
        matches!(a, Action::Branch(BranchOp::Remove(_)))
    });
    key(&mut app, Esc);
    assert!(
        f.git(&["branch", "--list", "topic/ui"])
            .contains("topic/ui")
    );
    choose_action(&mut app, |a| {
        matches!(a, Action::Branch(BranchOp::Remove(_)))
    });
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.branches.data.as_ref().is_some_and(|d| d.items.len() == 1)
    });
    key(&mut app, Tab);
    assert!(app.view == View::Changes);
}
#[test]
fn branch_trees_show_only_outstanding_commits_by_direction() {
    use KeyCode::*;
    let f = Fixture::new();
    f.git(&["remote", "add", "origin", "."]);
    f.write("file", "base");
    let base = f.commit_all("Base");
    f.git(&["branch", "behind"]);
    f.git(&["switch", "-qc", "peer"]);
    f.git(&["commit", "--allow-empty", "-qm", "Remote one"]);
    f.git(&["commit", "--allow-empty", "-qm", "Remote two"]);
    f.git(&["switch", "-q", "main"]);
    f.git(&["commit", "--allow-empty", "-qm", "Local"]);
    f.git(&["branch", "ahead"]);
    f.git(&["branch", "even"]);
    f.git(&["branch", "long-branch-name"]);
    for (name, tip) in [
        ("main", "peer"),
        ("ahead", &base),
        ("behind", "peer"),
        ("even", "HEAD"),
        ("long-branch-name", "peer"),
    ] {
        f.git(&["update-ref", &format!("refs/remotes/origin/{name}"), tip]);
        f.git(&["branch", &format!("--set-upstream-to=origin/{name}"), name]);
    }

    let (mut app, rx) = f.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.branches.data.is_some());
    let tree = screen(&app, 120);
    for row in [
        "* main ↓2 ↑1  → origin/main",
        "ahead ↑1  → origin/ahead",
        "behind ↓2  → origin/behind",
        "even  → origin/even",
        "long-branch-name ↓2 ↑1  → origin/long-branch-name",
    ] {
        assert!(tree.contains(row), "{tree}");
    }
    // Neither the untracked local branch nor the remote rows get counts.
    assert_eq!(tree.matches(" ↓2").count(), 3);
    assert_eq!(tree.matches(" ↑1").count(), 3);

    key(&mut app, BackTab);
    let compact = screen(&app, 80);
    assert!(compact.contains("* main ↓2 ↑1"), "{compact}");
    assert!(compact.contains("long-… ↓2 ↑1"), "{compact}");

    f.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    choose_action(&mut app, |action| {
        matches!(action, crate::app::Action::Refresh)
    });
    until(&mut app, &rx, |a| {
        a.branches.current().is_some_and(|b| b.incoming.is_none())
    });
    assert!(screen(&app, 120).contains("* main  → origin/main"));
}

#[test]
fn fetching_from_history_updates_all_remotes_and_keeps_the_graph_scope() {
    use crate::app::Action;
    use KeyCode::*;

    let local = Fixture::new();
    local.write("local", "local");
    let head = local.commit_all("Local history");
    let origin = Fixture::new();
    origin.write("origin", "one");
    origin.commit_all("First commit on origin");
    let upstream = Fixture::new();
    upstream.write("upstream", "one");
    let upstream_tip = upstream.commit_all("Only on upstream");
    for (name, remote) in [("origin", &origin), ("upstream", &upstream)] {
        local.git(&["remote", "add", name, remote.root().to_str().unwrap()]);
    }
    local.git(&["fetch", "origin"]);
    origin.write("origin", "two");
    let origin_tip = origin.commit_all("New on origin");

    let (mut app, rx) = local.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.branches.data.is_some());
    key(&mut app, Down);
    key(&mut app, Down); // Move from the origin group to its main branch.
    assert!(matches!(app.branches.branch(), Some(b) if b.remote.as_deref() == Some("origin")));
    key(&mut app, BackTab);
    choose_action(&mut app, |a| matches!(a, Action::Scope));
    choose_action(&mut app, |a| {
        matches!(a, Action::Branch(BranchOp::Fetch(_)))
    });
    assert!(
        matches!(&app.popup, Some(Popup::BranchAction(dialog)) if matches!(dialog.operation, BranchOp::Fetch(None)))
    );
    apply_branch(&mut app);
    until(&mut app, &rx, |a| a.history.active().done);

    assert!(app.view == View::History && app.history.all && app.popup.is_none());
    assert!(screen(&app, 100).contains("Fetched from all configured remotes"));
    let commits: Vec<_> = app
        .history
        .active()
        .rows
        .iter()
        .filter_map(|row| row.commit.as_ref().map(|c| &c.id))
        .collect();
    for tip in [&origin_tip, &upstream_tip] {
        assert!(commits.contains(&tip));
    }
    assert_eq!(local.git(&["rev-parse", "HEAD"]), head);
}

#[test]
fn branches_grouped_by_remote_checkout_tracking_and_leased_delete() {
    use KeyCode::*;
    let f = Fixture::new();
    f.write("file", "base\n");
    let old = f.commit_all("base");
    let storage = tempdir().unwrap();
    for remote in ["origin", "upstream"] {
        let path = storage.path().join(remote);
        f.git(&["init", "--bare", "-q", path.to_str().unwrap()]);
        f.git(&["remote", "add", remote, path.to_str().unwrap()]);
        f.git(&["push", remote, "HEAD:refs/heads/topic/nested"]);
    }
    f.git(&[
        "config",
        "remote.upstream.fetch",
        "+refs/heads/*:refs/remotes/team/*",
    ]);
    BranchOp::Fetch(Some("upstream".into()))
        .run(&Repo::discover(f.root()).unwrap())
        .unwrap();
    f.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/topic/nested",
    ]);
    let (mut app, rx) = f.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.branches.data.is_some());
    let data = app.branches.data.as_ref().unwrap();
    assert_eq!(
        data.items.iter().map(|b| b.display()).collect::<Vec<_>>(),
        ["main", "origin/topic/nested", "upstream/topic/nested"]
    );
    let upstream = data.items[2].clone();
    let origin = data.items[1].clone();
    key(&mut app, Char('s'));
    type_in(&mut app, "UPSTREAM/topic");
    key(&mut app, Enter);
    assert_eq!(app.branches.branch().unwrap().display(), upstream.display());
    key(&mut app, Enter);
    assert!(screen(&app, 95).contains("Track upstream/topic/nested"));
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.changes
            .status
            .as_ref()
            .is_some_and(|s| s.remote.as_deref() == Some("upstream"))
    });
    assert_eq!(
        f.git(&["rev-parse", "--symbolic-full-name", "@{upstream}"]),
        "refs/remotes/team/topic/nested"
    );
    key(&mut app, Tab);
    key(&mut app, Tab);
    let rendered = screen(&app, 120);
    assert!(
        app.view == View::History && rendered.lines().nth(1).unwrap().contains("Remote upstream")
    );

    let repo = &app.repo;
    assert!(
        BranchOp::Checkout {
            branch: origin.clone(),
            local: "topic/nested".into()
        }
        .run(repo)
        .is_err()
    );
    assert_eq!(f.git(&["branch", "--show-current"]), "topic/nested");
    let checkout = BranchOp::Checkout {
        branch: origin.clone(),
        local: "my-topic".into(),
    };
    checkout.run(repo).unwrap();
    checkout.run(repo).unwrap();
    assert_eq!(f.git(&["branch", "--show-current"]), "my-topic");
    f.write("file", "advanced\n");
    let new = f.commit_all("advanced");
    // Advance the server after selecting the original tip in the branch list.
    f.git(&["push", "origin", "HEAD:refs/heads/topic/nested"]);
    assert_ne!(old, new);
    assert!(BranchOp::Remove(origin).run(repo).is_err());
    assert!(
        f.git(&["ls-remote", "--heads", "origin", "topic/nested"])
            .contains(&new)
    );
    BranchOp::Remove(upstream).run(repo).unwrap();
    assert!(
        f.git(&["ls-remote", "--heads", "upstream", "topic/nested"])
            .is_empty()
    );
    assert!(
        f.git(&["ls-remote", "--heads", "origin", "topic/nested"])
            .contains(&new)
    );
}

#[test]
fn branch_creation_before_first_commit_preserves_the_index() {
    use KeyCode::*;
    let f = Fixture::new();
    f.write("already staged", "keep this\n");
    f.git(&["add", "--", "already staged"]);
    let (mut app, rx) = f.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| {
        a.branches.data.is_some() && a.changes.status.as_ref().is_some_and(|s| s.unborn)
    });
    key(&mut app, Char('n'));
    type_in(&mut app, "first");
    assert!(screen(&app, 100).contains("for the first commit"));
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.changes
            .status
            .as_ref()
            .is_some_and(|s| s.branch == "first")
    });
    assert_eq!(f.git(&["show", ":already staged"]), "keep this");
}

#[test]
fn declined_branch_operations_leave_worktree_and_refs_intact() {
    let f = Fixture::new();
    f.write("shared", "base\n");
    f.commit_all("Base");
    f.git(&["switch", "-qc", "feature"]);
    f.write("shared", "feature\n");
    f.commit_all("Feature");
    f.git(&["switch", "-q", "main"]);
    f.write("shared", "uncommitted\n");
    let repo = Repo::discover(f.root()).unwrap();
    let feature = repo
        .branches(&Job::default())
        .unwrap()
        .items
        .into_iter()
        .find(|b| b.display() == "feature")
        .unwrap();
    let error = BranchOp::Checkout {
        branch: feature.clone(),
        local: "feature".into(),
    }
    .run(&repo)
    .unwrap_err();
    assert!(error.to_string().contains("shared"));
    assert_eq!(
        fs::read_to_string(f.root().join("shared")).unwrap(),
        "uncommitted\n"
    );
    let create = BranchOp::Create {
        base: Some(feature.clone()),
        name: "from-feature".into(),
        unborn: false,
    };
    assert!(create.run(&repo).is_err());
    assert!(f.git(&["branch", "--list", "from-feature"]).is_empty());
    assert!(BranchOp::Remove(feature.clone()).run(&repo).is_err());
    assert_eq!(f.git(&["rev-parse", "refs/heads/feature"]), feature.oid);
    assert_eq!(f.git(&["branch", "--show-current"]), "main");
}

#[test]
fn create_branch_from_a_remote_tip_and_publish_it_on_first_push() {
    use crate::app::Action;
    use KeyCode::*;
    let f = Fixture::new();
    f.write("file", "base\n");
    let base = f.commit_all("Base");
    let storage = tempdir().unwrap();
    f.git(&["init", "--bare", "-q", storage.path().to_str().unwrap()]);
    f.git(&["remote", "add", "team", storage.path().to_str().unwrap()]);
    f.git(&["push", "team", "main:seed"]);
    f.write("file", "advanced\n");
    f.commit_all("Advance main");

    let (mut app, rx) = f.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.branches.data.is_some());
    key(&mut app, Char('s'));
    type_in(&mut app, "team/seed");
    key(&mut app, Enter);
    choose_action(&mut app, |a| {
        matches!(a, Action::Branch(BranchOp::Create { .. }))
    });
    assert!(screen(&app, 120).contains("starting from team/seed"));
    type_in(&mut app, "release/test");
    apply_branch(&mut app);
    assert_eq!(f.git(&["branch", "--show-current"]), "release/test");
    assert_eq!(f.git(&["rev-parse", "HEAD"]), base);
    assert!(
        f.git(&[
            "for-each-ref",
            "--format=%(upstream)",
            "refs/heads/release/test"
        ])
        .is_empty()
    );
    assert!(
        f.git(&["ls-remote", "--heads", "team", "release/test"])
            .is_empty()
    );

    key(&mut app, Tab);
    until(&mut app, &rx, |a| {
        a.changes
            .outgoing
            .as_ref()
            .is_some_and(|o| o.target.is_some())
    });
    key(&mut app, Char('p'));
    assert!(screen(&app, 120).contains("team/release/test"));
    apply_branch(&mut app);
    assert_eq!(
        f.git(&["rev-parse", "--abbrev-ref", "@{u}"]),
        "team/release/test"
    );
    assert_eq!(
        f.git(&["ls-remote", "--heads", "team", "release/test"]),
        format!("{base}\trefs/heads/release/test")
    );
}

mod changes;
mod commit_actions;
mod history_panes;
mod revert;
mod startup;

mod console;

mod merge;
mod rebase;

#[test]
fn search_validates_dates_and_submits_from_the_mode_row() {
    use KeyCode::*;
    let f = Fixture::new();
    let (mut app, _rx) = f.app();
    key(&mut app, Tab);
    key(&mut app, Char('s'));
    key(&mut app, Tab);
    key(&mut app, Tab);
    type_in(&mut app, "2024-02-31");
    key(&mut app, Enter);
    assert!(screen(&app, 120).contains("Invalid Since date"));
    for _ in 0..10 {
        key(&mut app, Backspace);
    }
    type_in(&mut app, "nonsense");
    key(&mut app, Enter);
    assert!(screen(&app, 120).contains("Invalid Since date"));
    for _ in 0..8 {
        key(&mut app, Backspace);
    }
    type_in(&mut app, "2 weeks ago");
    for _ in 0..3 {
        key(&mut app, BackTab);
    }
    key(&mut app, Enter);
    assert!(app.popup.is_none());
    assert_eq!(
        app.history.active().search.as_ref().unwrap().since,
        "2 weeks ago"
    );
}

#[test]
fn long_wrapped_errors_show_the_git_diagnostic_at_the_end() {
    let f = Fixture::new();
    let (mut app, _rx) = f.app();
    app.popup = Some(Popup::ChangeError(format!(
        "{}\nfinal diagnostic",
        "log ".repeat(1200)
    )));
    assert!(screen(&app, 48).contains("final diagnostic"));
}

#[test]
fn draft_vertical_navigation_and_quit_confirmation_preserve_unicode_text() {
    use KeyCode::*;
    let f = Fixture::new();
    let (mut app, _rx) = f.app();
    app.popup = Some(Popup::Commit(Default::default()));
    app.paste("α🙂ω\nxy");
    key(&mut app, Up);
    key(&mut app, Char('!'));
    key(&mut app, Down);
    key(&mut app, Char('?'));
    app.key(KeyEvent::new(Char('c'), KeyModifiers::CONTROL));
    assert!(!app.quit && matches!(app.popup, Some(Popup::DiscardDraft { quit: true, .. })));
    key(&mut app, Esc);
    assert!(matches!(&app.popup, Some(Popup::Commit(d)) if d.message.value == "α🙂!ω\nxy?"));
}

#[test]
fn remote_deletion_requires_the_full_reviewed_name() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    let bare = tempdir().unwrap();
    f.git(&["init", "--bare", "-q", bare.path().to_str().unwrap()]);
    f.git(&["remote", "add", "origin", bare.path().to_str().unwrap()]);
    f.git(&["push", "origin", "main"]);
    let (mut app, rx) = f.app();
    key(&mut app, KeyCode::BackTab);
    until(&mut app, &rx, |a| a.branches.data.is_some());
    key(&mut app, KeyCode::Char('s'));
    type_in(&mut app, "origin/main");
    key(&mut app, KeyCode::Enter);
    choose_action(&mut app, |a| {
        matches!(a, crate::app::Action::Branch(BranchOp::Remove(_)))
    });
    key(&mut app, KeyCode::Enter);
    assert!(app.pending_branch.is_none());
    type_in(&mut app, "main");
    key(&mut app, KeyCode::Enter);
    assert!(app.pending_branch.is_none());
    key(&mut app, KeyCode::Home);
    type_in(&mut app, "origin/");
    key(&mut app, KeyCode::Enter);
    assert!(app.pending_branch.is_some());
}

mod amend;
mod clipboard;
mod everyday;
mod ignore;
mod rename;
mod stash;

fn wait_review(app: &mut App, rx: &Receiver<Msg>) {
    until(app, rx, |a| !matches!(a.popup, Some(Popup::Loading(_))));
}

fn short_screen(app: &App) -> String {
    render(app, 42, 10)
        .content
        .chunks(42)
        .map(row_text)
        .collect::<Vec<_>>()
        .join("\n")
}
mod investigate;
mod layout;
mod partial;

fn display(app: &App, width: u16, height: u16) -> String {
    render(app, width, height)
        .content
        .chunks(width as usize)
        .map(row_text)
        .collect::<Vec<_>>()
        .join("\n")
}
// Create an empty bare repository to use as a remote.
fn bare(storage: &TempDir, name: &str) -> String {
    let path = storage.path().join(name);
    let path = path.to_str().unwrap();
    let init = Command::new("git")
        .args(["init", "--bare", "-qb", "main", path])
        .output()
        .unwrap();
    assert!(init.status.success());
    path.to_owned()
}
fn refs(f: &Fixture, repo: &str) -> String {
    f.git(&["ls-remote", "--refs", repo])
}
fn branches_ready(app: &mut App, rx: &Receiver<Msg>) {
    key(app, KeyCode::BackTab);
    until(app, rx, |a| {
        a.branches.branch().is_some() && a.changes.status.is_some()
    });
}
fn select_branch(app: &mut App, name: &str) {
    key(app, KeyCode::Char('s'));
    for _ in 0..app.branches.filter.value.chars().count() {
        key(app, KeyCode::Backspace);
    }
    app.paste(name);
    key(app, KeyCode::Enter);
    assert_eq!(app.branches.branch().unwrap().display(), name);
}
fn error(app: &App) -> String {
    match &app.popup {
        Some(Popup::ChangeError(error)) => error.clone(),
        Some(Popup::BranchAction(dialog)) => dialog.error.clone().unwrap_or_default(),
        Some(Popup::Form(form)) => form.error.clone().unwrap_or_default(),
        _ => String::new(),
    }
}
mod clone;
mod collaboration;
mod finder;
mod lease;
mod palette;
mod pull;
mod reflog;
mod remotes;
mod restore;
mod tags;
mod upstream;
