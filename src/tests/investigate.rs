use super::*;
use crate::app::{Action, Mode};
use KeyCode::*;

fn branch(app: &mut App, name: &str) {
    if !app.branches.filter.value.is_empty() {
        key(app, Esc);
    }
    key(app, Char('s'));
    app.paste(name);
    key(app, Enter);
    assert_eq!(app.branches.branch().unwrap().display(), name);
}

fn mark(app: &mut App) {
    choose_action(app, |a| matches!(a, Action::MarkBase(_)));
}

fn compare(app: &mut App, rx: &Receiver<Msg>) {
    choose_action(app, |a| matches!(a, Action::Compare(..)));
    until(app, rx, |a| {
        a.files.entries.is_some() || a.preview.error.is_some()
    });
    assert!(app.preview.error.is_none(), "{}", screen(app, 120));
}

fn patch(app: &mut App, rx: &Receiver<Msg>) {
    until(app, rx, |a| {
        a.preview.patch.is_some() || a.preview.error.is_some()
    });
    assert!(app.preview.error.is_none(), "{}", screen(app, 120));
}

fn history(app: &mut App, rx: &Receiver<Msg>) {
    choose_action(app, |a| matches!(a, Action::FileHistory(_)));
    until(app, rx, |a| !a.history.active().waiting);
    assert!(app.history.active().error.is_none(), "{}", screen(app, 120));
    assert!(matches!(app.mode(), Some(Mode::File(_))));
}

fn blame(app: &mut App, rx: &Receiver<Msg>) {
    choose_action(app, |a| matches!(a, Action::Blame(..)));
    until(
        app,
        rx,
        |a| matches!(&a.popup,Some(Popup::Blame(b)) if b.done || !b.lines.is_empty()),
    );
    assert!(
        matches!(&app.popup,Some(Popup::Blame(b)) if b.error.is_none()),
        "{}",
        screen(app, 120)
    );
}

fn open_files(app: &mut App, rx: &Receiver<Msg>) {
    key(app, Enter);
    if app.view == View::History {
        key(app, Enter);
    }
    patch(app, rx);
}

#[test]
fn compare_diverged_tips_both_ways_and_cancel_without_changing_checkout() {
    let f = Fixture::new();
    f.write("old", "content\n");
    f.write("binary", "version\0base");
    f.commit_all("Base");
    f.git(&["branch", "topic"]);
    f.write("gone", "only main\n");
    let main = f.commit_all("Main");
    f.git(&["switch", "topic"]);
    f.git(&["mv", "old", "new"]);
    f.write("binary", "version\0topic");
    let topic = f.commit_all("Other");
    f.write("new", "in index");
    f.git(&["add", "new"]);
    f.write("new", "local edits");
    let (mut app, rx) = f.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.branches.data.is_some());
    for (from, to, change) in [("main", "topic", "D"), ("topic", "main", "A")] {
        branch(&mut app, from);
        mark(&mut app);
        compare(&mut app, &rx);
        assert!(app.files.entries.as_ref().unwrap().is_empty());
        assert!(screen(&app, 48).contains("No changed files"));
        key(&mut app, Esc);
        branch(&mut app, to);
        let cursor = app.branches.selected;
        choose_action(&mut app, |a| matches!(a, Action::Compare(..)));
        key(&mut app, Esc);
        compare(&mut app, &rx);
        let git = f.git(&["diff", "--name-status", "-M", from, to]);
        let mut got = Vec::new();
        for entry in app.files.entries.as_ref().unwrap() {
            let code = &entry.status;
            got.push(if let Some(old) = &entry.old {
                format!("{code}100\t{}\t{}", old.display(), entry.path.display())
            } else {
                format!("{code}\t{}", entry.path.display())
            });
        }
        assert_eq!(got.join("\n"), git);
        assert!(got.contains(&format!("{change}\tgone")));
        patch(&mut app, &rx);
        let display = screen(&app, 120);
        assert!(
            display.contains("Binary files") && display.contains(" → "),
            "{display}"
        );
        assert!(
            short_screen(&app).contains(&main[..8]) && short_screen(&app).contains(&topic[..8])
        );
        key(&mut app, Down);
        key(&mut app, Down);
        patch(&mut app, &rx);
        assert!(
            app.preview
                .patch
                .as_ref()
                .unwrap()
                .lines
                .iter()
                .any(|s| s.starts_with("rename to "))
        );
        key(&mut app, Esc);
        assert!(app.view == View::Branches && app.branches.selected == cursor);
        assert_eq!(app.branches.filter.value, to);
    }
    assert_eq!(f.git(&["rev-parse", "HEAD"]), topic);
    assert_eq!(f.git(&["show", ":new"]), "in index");
    assert_eq!(
        fs::read_to_string(f.root().join("new")).unwrap(),
        "local edits"
    );
}

#[test]
fn compare_distinct_commits_with_identical_trees_returns_an_empty_file_list() {
    let f = Fixture::new();
    f.write("file", "base\n");
    let base = f.commit_all("Base");
    f.git(&["commit", "--allow-empty", "-qm", "No file changes"]);
    let head = f.git(&["rev-parse", "HEAD"]);
    assert_ne!(base, head);
    assert_eq!(
        f.git(&["rev-parse", "HEAD^{tree}"]),
        f.git(&["rev-parse", "HEAD~^{tree}"])
    );
    f.write("file", "staged\n");
    f.git(&["add", "file"]);
    f.write("file", "working\n");

    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    until(&mut app, &rx, |a| a.history.graph.done);
    key(&mut app, Down);
    mark(&mut app);
    key(&mut app, Up);
    compare(&mut app, &rx);
    let (from, to) = app.comparison().unwrap();
    assert_eq!((&from.id, &to.id), (&base, &head));
    assert!(app.files.entries.as_ref().unwrap().is_empty());
    assert!(app.preview.patch.is_none());
    assert!(screen(&app, 120).contains("No changed files"));
    key(&mut app, Esc);
    assert!(app.view == View::History && app.mode().is_none());
    assert_eq!(app.history.active().selected().unwrap().id, head);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(f.git(&["show", ":file"]), "staged");
    assert_eq!(fs::read(f.root().join("file")).unwrap(), b"working\n");
}

#[test]
fn compare_from_search_ignores_pickaxe_and_restores_the_exact_result() {
    let f = Fixture::new();
    f.write("a", "old\n");
    f.commit_all("Base");
    f.write("a", "new\n");
    f.write("b", "needle\n");
    let target = f.commit_all("Result");
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    until(&mut app, &rx, |a| a.history.graph.done);
    key(&mut app, Down);
    mark(&mut app);
    key(&mut app, Char('s'));
    type_in(&mut app, "needle");
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.history.active().done);
    key(&mut app, Enter);
    compare(&mut app, &rx);
    patch(&mut app, &rx);
    assert_eq!(app.files.entries.as_ref().unwrap().len(), 2);
    assert_eq!(app.current_file().unwrap().path, Path::new("a"));
    assert_eq!(app.preview.scroll, 0);
    key(&mut app, Esc);
    assert!(app.view == View::History && app.focus == Focus::Preview);
    assert_eq!(app.history.active().selected().unwrap().id, target);
    key(&mut app, Enter);
    patch(&mut app, &rx);
    assert_eq!(app.current_file().unwrap().path, Path::new("b"));
    let scroll = app.preview.scroll;
    history(&mut app, &rx);
    assert_eq!(app.history.active().rows.len(), 1);
    key(&mut app, Esc);
    assert!(app.view == View::Files && app.focus == Focus::Preview);
    assert_eq!(app.preview.scroll, scroll);
    assert!(app.history.results.is_some() && !app.history.all);
    assert_eq!(app.current_file().unwrap().path, Path::new("b"));
}

#[test]
fn historical_deletion_and_renames_use_literal_paths_at_each_revision() {
    let f = Fixture::new();
    let old = ":(glob) odd [1]\nline";
    let name = "renamed\tλ";
    f.write(old, "base\n");
    f.commit_all("Root");
    f.write(old, "base\noriginal\n");
    let before = f.commit_all("Before rename");
    f.git(&["--literal-pathspecs", "mv", "--", old, name]);
    f.commit_all("Moved");
    f.write(name, "base\noriginal\nafter\n");
    let after = f.commit_all("After rename");
    f.git(&["rm", "--", name]);
    let deletion = f.commit_all("Deleted");
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    until(&mut app, &rx, |a| a.history.graph.done);
    open_files(&mut app, &rx);
    blame(&mut app, &rx);
    assert!(screen(&app, 120).contains("Blame before deletion"));
    assert!(matches!(&app.popup,Some(Popup::Blame(s)) if s.lines[2].id.as_ref()==Some(&after)));
    key(&mut app, Esc);
    history(&mut app, &rx);
    assert_eq!(app.history.active().rows.len(), 5);
    for (n, expected, content) in [
        (0, name, "-after"),
        (1, name, "+after"),
        (2, name, "rename from"),
        (3, old, "+original"),
        (4, old, "+base"),
    ] {
        if n > 0 {
            key(&mut app, Down);
        }
        open_files(&mut app, &rx);
        assert_eq!(app.current_file().unwrap().path, Path::new(expected));
        assert!(
            app.preview
                .patch
                .as_ref()
                .unwrap()
                .lines
                .iter()
                .any(|s| s.starts_with(content)),
            "{}",
            screen(&app, 120)
        );
        if n == 3 {
            blame(&mut app, &rx);
            assert!(
                matches!(&app.popup,Some(Popup::Blame(s)) if s.lines[1].id.as_ref()==Some(&before))
            );
            key(&mut app, Esc);
        }
        key(&mut app, Esc);
    }
    key(&mut app, Esc);
    assert!(app.view == View::Files && app.mode().is_none());
    assert_eq!(app.history.active().selected().unwrap().id, deletion);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), deletion);
}

#[test]
fn paged_file_history_and_working_blame_locate_old_commits_and_cancel() {
    let f = Fixture::new();
    let large = format!("{}\n{}", "x".repeat(PREVIEW_BYTES), "same\n".repeat(150));
    f.write("file", &large);
    let first = f.commit_all("Old");
    let tree1 = f.git(&["rev-parse", "HEAD^{tree}"]);
    f.write("file", &format!("{large}second\n"));
    f.git(&["add", "file"]);
    let tree2 = f.git(&["write-tree"]);
    let mut parent = first.clone();
    for i in 0..79 {
        let tree = if i % 2 == 0 { &tree2 } else { &tree1 };
        parent = f.git(&[
            "commit-tree",
            tree,
            "-p",
            &parent,
            "-m",
            &format!("Later {i}"),
        ]);
    }
    f.git(&["update-ref", "refs/heads/main", &parent]);
    f.write("file", &format!("{large}work\n"));
    let (mut app, rx) = f.app();
    patch(&mut app, &rx);
    key(&mut app, Enter);
    key(&mut app, Down);
    choose_action(&mut app, |a| matches!(a, Action::FileHistory(_)));
    key(&mut app, Esc);
    history(&mut app, &rx);
    assert!(!app.history.active().done);
    for _ in 0..6 {
        key(&mut app, PageDown);
    }
    until(&mut app, &rx, |a| a.history.active().done);
    assert_eq!(app.history.active().rows.len(), 80);
    key(&mut app, Esc);
    assert!(app.view == View::Changes && app.focus == Focus::Preview);
    assert_eq!(app.preview.scroll, 1);
    choose_action(&mut app, |a| matches!(a, Action::Blame(..)));
    key(&mut app, Esc);
    blame(&mut app, &rx);
    assert!(
        matches!(&app.popup,Some(Popup::Blame(s)) if !s.done && s.lines[0].text.len()<PREVIEW_BYTES)
    );
    for _ in 0..2 {
        let len = match app.popup.as_ref().unwrap() {
            Popup::Blame(s) => s.lines.len(),
            _ => unreachable!(),
        };
        for _ in 0..6 {
            key(&mut app, PageDown);
        }
        until(
            &mut app,
            &rx,
            |a| matches!(&a.popup,Some(Popup::Blame(s)) if s.lines.len()>len),
        );
    }
    key(&mut app, PageDown);
    assert!(short_screen(&app).contains("Uncommitted"));
    key(&mut app, Enter);
    assert!(matches!(&app.popup,Some(Popup::Blame(s)) if s.index==151 && s.origin().is_none()));
    key(&mut app, Up);
    key(&mut app, Enter);
    key(&mut app, Esc);
    assert!(matches!(&app.popup,Some(Popup::Blame(s)) if s.index==150));
    key(&mut app, Enter);
    until(&mut app, &rx, |a| {
        a.history.detail.as_ref().is_some_and(|d| d.id == first)
    });
    assert!(app.history.active().index >= 72);
    key(&mut app, Esc);
    assert!(matches!(&app.popup,Some(Popup::Blame(s)) if s.index==150));
    key(&mut app, Esc);
    assert!(app.view == View::Changes && app.focus == Focus::Preview && app.preview.scroll == 1);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), parent);
}

#[test]
fn precise_staging_and_investigation_release_scenario() {
    let f = Fixture::new();
    f.write("before", "from original\nkeep\n");
    f.git(&["add", "before"]);
    f.git(&[
        "commit",
        "--author",
        "First Author <first@example.test>",
        "--date",
        "2022-01-02T00:01:00+0530",
        "-qm",
        "Original",
    ]);
    let original = f.git(&["rev-parse", "HEAD"]);
    f.git(&["switch", "-qc", "feature"]);
    f.git(&["mv", "before", "file"]);
    f.commit_all("Rename");
    f.write("file", "from original\nchosen\nkeep\nlater\n");
    let (mut app, rx) = f.app();
    partial::select(&mut app, &rx);
    key(&mut app, Char('l'));
    partial::submit(&mut app, &rx, Char(' '));
    key(&mut app, Char('c'));
    app.paste("Chosen line");
    amend::submit(&mut app);
    assert!(app.popup.is_none());
    let tip = f.git(&["rev-parse", "HEAD"]);
    assert_eq!(f.git(&["show", "HEAD:file"]), "from original\nchosen\nkeep");
    key(&mut app, Tab);
    until(&mut app, &rx, |a| {
        a.branches.data.is_some() && a.history.graph.done
    });
    key(&mut app, Char('1'));
    branch(&mut app, "main");
    mark(&mut app);
    key(&mut app, Char('2'));
    compare(&mut app, &rx);
    patch(&mut app, &rx);
    assert!(screen(&app, 120).contains("before → file"));
    history(&mut app, &rx);
    assert_eq!(app.history.active().rows.len(), 3);
    key(&mut app, Down);
    open_files(&mut app, &rx);
    assert_eq!(
        app.current_file().unwrap().old.as_deref(),
        Some(Path::new("before"))
    );
    key(&mut app, Esc);
    key(&mut app, Up);
    open_files(&mut app, &rx);
    blame(&mut app, &rx);
    let wide = screen(&app, 120);
    assert!(
        wide.contains("First Author") && wide.contains("2022-01-02") && wide.contains("An Author"),
        "{wide}"
    );
    assert!(
        matches!(&app.popup,Some(Popup::Blame(b)) if b.lines.len()==3 && b.lines[0].id.as_ref()==Some(&original))
    );
    key(&mut app, Down);
    assert!(short_screen(&app).contains(&tip[..8]));
    key(&mut app, F(1));
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.history.detail.is_some());
    assert_eq!(app.history.active().selected().unwrap().id, tip);
    key(&mut app, Esc);
    assert!(matches!(&app.popup,Some(Popup::Blame(b)) if b.index==1));
    for _ in 0..4 {
        key(&mut app, Esc);
    }
    assert!(app.view == View::History && app.mode().is_none());
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(f.git(&["rev-parse", "main"]), original);
    assert_eq!(f.git(&["status", "--short"]), " M file");
    assert!(f.git(&["diff", "--cached"]).is_empty());
    assert!(f.git(&["diff"]).ends_with("+later"));
}

#[test]
fn staged_rename_follows_head_but_blame_reads_the_live_path_and_reports_errors() {
    let f = Fixture::new();
    f.write("old", "long enough to follow the rename\nsecond\n");
    let head = f.commit_all("Original");
    f.git(&["mv", "old", "new"]);
    f.write("new", "long enough to follow the rename\nlocal\n");
    let (mut app, rx) = f.app();
    patch(&mut app, &rx);
    key(&mut app, F(4));
    patch(&mut app, &rx);
    history(&mut app, &rx);
    assert_eq!(app.history.active().selected().unwrap().id, head);
    open_files(&mut app, &rx);
    assert_eq!(app.current_file().unwrap().path, Path::new("old"));
    key(&mut app, Esc);
    key(&mut app, Esc);
    assert_eq!(app.changes.selected().unwrap().0, Side::Unstaged);
    blame(&mut app, &rx);
    let porcelain = f.git(&["blame", "--line-porcelain", "--", "new"]);
    assert!(porcelain.starts_with(&head));
    assert!(
        matches!(&app.popup,Some(Popup::Blame(b)) if b.lines[0].id.as_ref()==Some(&head) && b.lines[1].id.is_none())
    );
    key(&mut app, Esc);
    // Keep the already-open action to exercise a deletion after menu creation.
    let blame_index = app
        .actions()
        .iter()
        .position(|a| matches!(a, Action::Blame(..)))
        .unwrap();
    key(&mut app, F(1));
    for _ in 0..blame_index {
        key(&mut app, Down);
    }
    f.git(&["mv", "new", "moved"]);
    assert!(!app.actions().iter().any(|a| matches!(a, Action::Blame(..))));
    key(&mut app, Enter);
    until(
        &mut app,
        &rx,
        |a| matches!(&a.popup,Some(Popup::Blame(b)) if b.done),
    );
    assert!(matches!(&app.popup,Some(Popup::Blame(b)) if b.error.is_some()));
    key(&mut app, Esc);
    assert!(app.view == View::Changes && app.popup.is_none());
}
