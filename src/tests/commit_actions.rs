mod recovery;
mod safety;

use super::*;
use crate::app::Action;
use crate::commit_action::Kind;
use crate::recovery::Step;
use KeyCode::*;

fn history(f: &Fixture) -> (App, Receiver<Msg>) {
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    until(&mut app, &rx, |a| {
        a.history.active().done && a.changes.status.is_some() && a.branches.data.is_some()
    });
    (app, rx)
}

fn search(app: &mut App, rx: &Receiver<Msg>, term: &str, oid: &str) {
    key(app, Char('s'));
    key(app, Up);
    key(app, Left);
    key(app, Down);
    type_in(app, term);
    key(app, Enter);
    until(app, rx, |a| a.history.active().done);
    assert_eq!(app.history.active().selected().unwrap().id, oid);
}

fn select(app: &mut App, rx: &Receiver<Msg>, oid: &str) {
    until(app, rx, |a| a.history.active().done);
    while app.history.active().selected().unwrap().id != oid {
        let old = app.history.active().index;
        key(app, Down);
        assert!(app.history.active().index > old, "commit {oid} missing");
    }
}

fn review(app: &mut App, rx: &Receiver<Msg>, title: &str) {
    choose_action(
        app,
        |a| matches!(a, Action::OnCommit(kind, _) if kind.title() == title),
    );
    wait_review(app, rx);
}

fn open(app: &mut App, rx: &Receiver<Msg>, title: &str) {
    review(app, rx, title);
    assert!(
        matches!(app.popup, Some(Popup::BranchAction(_))),
        "{}",
        screen(app, 120)
    );
}

fn step(app: &mut App, step: Step) {
    choose_action(
        app,
        |a| matches!(a, Action::Branch(BranchOp::Sequence(s, _)) if *s == step),
    );
    apply_branch(app);
    assert!(app.popup.is_none(), "{}", screen(app, 120));
}

#[test]
fn individual_commits_release_scenario() {
    let f = Fixture::new();
    f.write("file", "base\n");
    let base = f.commit_all("Base");
    f.write("later", "only on main");
    f.commit_all("Unrelated");
    f.write("file", "changed\n");
    let source = f.commit_all("Useful change");

    let (mut app, rx) = history(&f);
    select(&mut app, &rx, &base);
    open(&mut app, &rx, "Check out this commit");
    assert!(short_screen(&app).contains("detached HEAD"));
    assert!(screen(&app, 120).contains(&base[..10]));
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.changes
            .status
            .as_ref()
            .is_some_and(|s| s.local_branch.is_none())
            && a.history.graph.done
    });
    assert!(screen(&app, 120).contains(&format!("detached {}", &base[..10])));
    assert_eq!(f.git(&["branch", "--show-current"]), "");
    assert_eq!(f.git(&["rev-parse", "HEAD"]), base);
    assert_eq!(f.git(&["rev-parse", "main"]), source);

    open(&mut app, &rx, "Create branch here");
    type_in(&mut app, "test/disposable");
    apply_branch(&mut app);
    assert_eq!(f.git(&["branch", "--show-current"]), "test/disposable");
    assert_eq!(f.git(&["rev-parse", "HEAD"]), base);
    assert!(
        f.git(&[
            "for-each-ref",
            "--format=%(upstream)",
            "refs/heads/test/disposable"
        ])
        .is_empty()
    );

    choose_action(&mut app, |a| matches!(a, Action::Scope));
    select(&mut app, &rx, &source);
    open(&mut app, &rx, "Cherry-pick onto current branch");
    let preview = screen(&app, 120);
    assert!(preview.contains("test/disposable") && preview.contains(&base[..10]));
    assert!(preview.contains(&source[..10]) && preview.contains("Useful change"));
    apply_branch(&mut app);
    assert!(app.popup.is_none(), "{}", screen(&app, 120));
    let picked = f.git(&["rev-parse", "HEAD"]);
    assert_eq!(f.git(&["rev-parse", "HEAD^"]), base);
    assert_eq!(f.git(&["show", "HEAD:file"]), "changed");
    assert!(!f.root().join("later").exists());

    choose_action(&mut app, |a| matches!(a, Action::Scope));
    select(&mut app, &rx, &picked);
    open(&mut app, &rx, "Revert this commit");
    assert!(screen(&app, 120).contains("Stage the inverse on test/disposable"));
    apply_branch(&mut app);
    wait_review(&mut app, &rx);
    assert!(screen(&app, 120).contains("Revert \"Useful change\""));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), picked);
    apply_branch(&mut app);
    let reverted = f.git(&["rev-parse", "HEAD"]);
    assert_eq!(f.git(&["rev-parse", "HEAD^"]), picked);
    assert_eq!(
        f.git(&["rev-parse", "HEAD^{tree}"]),
        f.git(&["rev-parse", "main~2^{tree}"])
    );
    assert_eq!(f.git(&["rev-parse", "main"]), source);

    assert!(app.view == View::History);
    until(&mut app, &rx, |a| {
        a.branches.current().is_some_and(|b| b.oid == reverted)
            && a.changes.status.as_ref().is_some_and(|s| s.oid == reverted)
    });
    select(&mut app, &rx, &picked);
    key(&mut app, F(1));
    let menu = screen(&app, 120);
    assert!(menu.contains("Reset branch to this commit") && menu.contains("Revert this commit"));
    key(&mut app, Esc);
    choose_action(&mut app, |a| {
        matches!(a, Action::Branch(BranchOp::Reset(_)))
    });
    key(&mut app, Down);
    assert!(short_screen(&app).contains("▸ Mixed reset"));
    apply_branch(&mut app);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), picked);
    assert_eq!(f.git(&["show", ":file"]), "changed");
    assert_eq!(fs::read_to_string(f.root().join("file")).unwrap(), "base\n");
    assert_eq!(f.git(&["status", "--short"]), " M file");
}

#[test]
fn checkout_search_result_or_tip_and_return_to_an_attached_branch() {
    let f = Fixture::new();
    f.write("file", "base");
    let main = f.commit_all("Main");
    f.git(&["switch", "-qc", "topic"]);
    f.write("file", "one");
    let older = f.commit_all("Earlier work");
    f.write("file", "two");
    let tip = f.commit_all("Topic tip");
    f.git(&["switch", "main"]);
    let refs = f.git(&["show-ref"]);
    let (mut app, rx) = history(&f);
    choose_action(&mut app, |a| matches!(a, Action::Scope));
    for (term, oid) in [("Earlier work", &older), ("Topic tip", &tip)] {
        search(&mut app, &rx, term, oid);
        open(&mut app, &rx, "Check out this commit");
        assert!(short_screen(&app).contains(term));
        apply_branch(&mut app);
        assert_eq!(f.git(&["rev-parse", "HEAD"]), *oid);
        assert_eq!(f.git(&["branch", "--show-current"]), "");
        assert_eq!(f.git(&["show-ref"]), refs);
        until(&mut app, &rx, |a| a.history.active().done);
    }

    key(&mut app, Tab);
    until(&mut app, &rx, |a| a.branches.current().is_none());
    key(&mut app, Char('s'));
    type_in(&mut app, "main");
    key(&mut app, Enter);
    key(&mut app, Enter);
    apply_branch(&mut app);
    assert_eq!(f.git(&["branch", "--show-current"]), "main");
    assert_eq!(f.git(&["rev-parse", "HEAD"]), main);
}

#[test]
fn branch_from_older_search_hit_is_local_and_handles_bad_names_and_blocking_edits() {
    let f = Fixture::new();
    f.write("file", "base");
    let main = f.commit_all("Main");
    f.git(&["switch", "-qc", "topic"]);
    f.write("file", "one");
    let older = f.commit_all("Earlier work");
    f.write("file", "two");
    let tip = f.commit_all("Topic tip");
    f.git(&["switch", "main"]);
    let remote = tempdir().unwrap();
    let bare = remote.path().to_str().unwrap();
    f.git(&["init", "--bare", "-q", bare]);
    f.git(&["remote", "add", "origin", bare]);
    let (mut app, rx) = history(&f);
    choose_action(&mut app, |a| matches!(a, Action::Scope));
    search(&mut app, &rx, "Earlier work", &older);

    for name in ["bad name", "topic"] {
        open(&mut app, &rx, "Create branch here");
        type_in(&mut app, name);
        apply_branch(&mut app);
        assert!(matches!(&app.popup, Some(Popup::BranchAction(d)) if d.error.is_some()));
        key(&mut app, Esc);
        until(&mut app, &rx, |a| a.history.active().done);
        assert_eq!(f.git(&["rev-parse", "HEAD"]), main);
    }

    f.write("file", "uncommitted");
    for title in ["Check out this commit", "Create branch here"] {
        open(&mut app, &rx, title);
        if title == "Create branch here" {
            type_in(&mut app, "new");
        }
        apply_branch(&mut app);
        assert!(screen(&app, 120).contains("file"));
        key(&mut app, Esc);
        until(&mut app, &rx, |a| a.history.active().done);
        assert_eq!(f.git(&["branch", "--show-current"]), "main");
        assert_eq!(f.git(&["branch", "--list", "new"]), "");
        assert_eq!(
            fs::read_to_string(f.root().join("file")).unwrap(),
            "uncommitted"
        );
    }
    f.write("file", "base");
    open(&mut app, &rx, "Create branch here");
    assert!(short_screen(&app).contains(&older[..10]));
    app.paste("nested/new");
    apply_branch(&mut app);
    assert_eq!(f.git(&["branch", "--show-current"]), "nested/new");
    assert_eq!(f.git(&["rev-parse", "HEAD"]), older);
    assert_eq!(f.git(&["rev-parse", "main"]), main);
    assert_eq!(f.git(&["rev-parse", "topic"]), tip);
    assert!(f.git(&["ls-remote", "--heads", "origin"]).is_empty());
}

#[test]
fn commit_reviews_cancel_without_writing_and_recheck_the_checkout() {
    let f = Fixture::new();
    f.write("file", "base\n");
    let base = f.commit_all("Base");
    f.write("file", "tip\n");
    let tip = f.commit_all("Tip");
    let (mut app, rx) = history(&f);
    select(&mut app, &rx, &base);
    for title in [
        "Check out this commit",
        "Create branch here",
        "Cherry-pick onto current branch",
        "Revert this commit",
    ] {
        open(&mut app, &rx, title);
        key(&mut app, Esc);
        assert!(app.pending_branch.is_none() && app.popup.is_none());
        assert_eq!(f.git(&["branch", "--show-current"]), "main");
        assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
        assert_eq!(f.git(&["status", "--short"]), "");
    }
    choose_action(&mut app, |a| {
        matches!(a, Action::OnCommit(Kind::Checkout, _))
    });
    assert!(matches!(app.popup, Some(Popup::Loading(_))));
    key(&mut app, Esc);
    open(&mut app, &rx, "Cherry-pick onto current branch");
    f.git(&["switch", "-qc", "other"]);
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("changed")));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);

    let (mut app, rx) = history(&f);
    open(&mut app, &rx, "Revert this commit");
    f.write("new", "unrelated");
    let moved = f.commit_all("Advance branch");
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("changed")));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), moved);
    assert_eq!(f.git(&["status", "--short"]), "");
}

#[test]
fn cherry_pick_refuses_a_dirty_index_worktree_or_pending_operation() {
    let f = Fixture::new();
    f.write("file", "base\n");
    let tip = f.commit_all("Base");
    let (mut app, rx) = history(&f);
    f.write("file", "dirty\n");
    review(&mut app, &rx, "Cherry-pick onto current branch");
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("file")));
    key(&mut app, Esc);
    f.write("file", "base\n");
    open(&mut app, &rx, "Cherry-pick onto current branch");
    f.write("file", "staged\n");
    f.git(&["add", "file"]);
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("clean")));
    assert_eq!(f.git(&["show", ":file"]), "staged");
    f.git(&["restore", "--staged", "--worktree", "file"]);

    let (mut app, rx) = history(&f);
    open(&mut app, &rx, "Cherry-pick onto current branch");
    f.write(".git/REVERT_HEAD", &format!("{tip}\n"));
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("Continue revert")));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    assert!(!f.root().join(".git/CHERRY_PICK_HEAD").exists());
}

#[test]
fn merge_commits_require_a_mainline_for_both_actions() {
    let f = Fixture::new();
    f.write("base", "base");
    f.commit_all("Base");
    f.git(&["switch", "-qc", "topic"]);
    f.write("other", "other");
    f.commit_all("Topic");
    f.git(&["switch", "main"]);
    f.git(&["merge", "--no-ff", "-m", "Merge topic", "topic"]);
    let tip = f.git(&["rev-parse", "HEAD"]);
    let (mut app, rx) = history(&f);
    key(&mut app, Char('d'));
    for title in ["Cherry-pick onto current branch", "Revert this commit"] {
        review(&mut app, &rx, title);
        assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("mainline parent")));
        key(&mut app, Esc);
    }
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(f.git(&["status", "--short"]), "");
}

fn paused(f: &Fixture, command: &str) -> (App, Receiver<Msg>) {
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    assert_eq!(
        app.changes.status.as_ref().unwrap().operation_name(),
        Some(command)
    );
    assert!(short_screen(&app).contains("in progress"));
    (app, rx)
}

#[test]
fn empty_pick_is_recoverable_without_creating_a_commit() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.write("file", "new");
    let tip = f.commit_all("Already here");
    let (mut app, rx) = history(&f);
    open(&mut app, &rx, "Cherry-pick onto current branch");
    apply_branch(&mut app);
    assert!(
        matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("Nothing is staged") && e.contains("skip"))
    );
    drop(app);
    let (mut app, _) = paused(&f, "cherry-pick");
    step(&mut app, Step::Skip);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(f.git(&["status", "--short"]), "");
    assert!(
        app.repo
            .pending_sequence(&Job::default())
            .unwrap()
            .is_none()
    );
}

#[test]
fn cherry_pick_and_revert_conflicts_resume_skip_and_abort_after_restart() {
    for (command, title) in [
        ("cherry-pick", "Cherry-pick onto current branch"),
        ("revert", "Revert this commit"),
    ] {
        for recovery in [Step::Continue, Step::Skip, Step::Abort] {
            let f = Fixture::new();
            f.write("file", "base\n");
            f.commit_all("Base");
            if command == "cherry-pick" {
                f.git(&["switch", "-qc", "topic"]);
            }
            f.write("file", "selected\n");
            let source = f.commit_all("Selected change");
            if command == "cherry-pick" {
                f.git(&["switch", "main"]);
            }
            f.write("file", "destination\n");
            let tip = f.commit_all("Destination");

            let (mut app, rx) = history(&f);
            if command == "cherry-pick" {
                choose_action(&mut app, |a| matches!(a, Action::Scope));
            }
            select(&mut app, &rx, &source);
            open(&mut app, &rx, title);
            apply_branch(&mut app);
            assert!(app.view == View::Changes);
            assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("paused")));
            assert_eq!(f.git(&["status", "--short"]), "UU file");
            drop(app);

            let (mut app, rx) = paused(&f, command);
            assert!(
                !app.actions()
                    .iter()
                    .any(|a| matches!(a, Action::Branch(BranchOp::Sequence(Step::Continue, _))))
            );
            if matches!(recovery, Step::Continue) {
                f.write("file", "resolved\n");
                key(&mut app, Char(' '));
                until(&mut app, &rx, |a| !a.changes.index_busy);
                if command == "revert" {
                    choose_action(&mut app, |a| {
                        matches!(a, Action::Branch(BranchOp::Sequence(Step::Continue, _)))
                    });
                    assert!(screen(&app, 120).contains("Revert \"Selected change\""));
                    key(&mut app, Esc);
                }
                step(&mut app, recovery);
                assert_eq!(f.git(&["rev-parse", "HEAD^"]), tip);
                assert_eq!(f.git(&["show", "HEAD:file"]), "resolved");
            } else {
                step(&mut app, recovery);
                assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
                assert_eq!(
                    fs::read_to_string(f.root().join("file")).unwrap(),
                    "destination\n"
                );
            }
            assert!(
                app.repo
                    .pending_sequence(&Job::default())
                    .unwrap()
                    .is_none()
            );
            assert_eq!(f.git(&["status", "--short"]), "");
        }
    }
}

#[test]
fn revert_keeps_later_work_and_rechecks_the_prepared_message_and_index() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.write("file", "some change");
    let source = f.commit_all("Earlier edit");
    f.write("later", "keep this");
    let tip = f.commit_all("Later work");
    let (mut app, rx) = history(&f);
    select(&mut app, &rx, &source);
    open(&mut app, &rx, "Revert this commit");
    let preview = screen(&app, 120);
    assert!(preview.contains(&source[..10]) && preview.contains(&tip[..10]));
    apply_branch(&mut app);
    wait_review(&mut app, &rx);
    assert!(short_screen(&app).contains("Revert \"Earlier edit\""));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(f.git(&["show", ":file"]), "base");

    f.write(".git/MERGE_MSG", "Revised revert message\n");
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("changed")));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    drop(app);
    let (mut app, _) = paused(&f, "revert");
    choose_action(&mut app, |a| {
        matches!(a, Action::Branch(BranchOp::Sequence(Step::Continue, _)))
    });
    assert!(screen(&app, 120).contains("Revised revert message"));
    f.write("file", "different resolution");
    f.git(&["add", "file"]);
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("changed")));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    f.write("file", "base");
    f.git(&["add", "file"]);
    let (mut app, _) = paused(&f, "revert");
    step(&mut app, Step::Continue);
    assert_eq!(
        f.git(&["log", "-1", "--format=%B"]),
        "Revised revert message"
    );
    assert_eq!(f.git(&["rev-parse", "HEAD^"]), tip);
    assert_eq!(f.git(&["show", "HEAD:file"]), "base");
    assert_eq!(f.git(&["show", "HEAD:later"]), "keep this");
    assert_eq!(f.git(&["status", "--short"]), "");
}

#[test]
fn closing_the_revert_message_leaves_an_abortable_operation() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.write("file", "new");
    let tip = f.commit_all("New");
    let (mut app, rx) = history(&f);
    open(&mut app, &rx, "Revert this commit");
    apply_branch(&mut app);
    wait_review(&mut app, &rx);
    key(&mut app, Esc);
    until(&mut app, &rx, |a| {
        a.changes
            .status
            .as_ref()
            .is_some_and(|s| s.operation_name() == Some("revert"))
    });
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(f.git(&["show", ":file"]), "base");
    step(&mut app, Step::Abort);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(f.git(&["status", "--short"]), "");
}
