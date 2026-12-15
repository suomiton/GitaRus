use super::*;
use crate::app::Action;
use crate::branch_list::BranchRow;
use crate::branches::BranchOp;
use crate::integration::{Integration, IntegrationKind};
use KeyCode::*;

fn filter(app: &mut App, query: &str) {
    key(app, Char('s'));
    type_in(app, query);
    key(app, Enter);
}

fn open_merge(app: &mut App, rx: &Receiver<Msg>) {
    choose_action(
        app,
        |a| matches!(a, Action::Branch(BranchOp::Integrate(op)) if op.kind == IntegrationKind::Merge),
    );
    until(
        app,
        rx,
        |a| matches!(&a.popup, Some(Popup::BranchAction(d)) if d.preview.is_some()),
    );
}

fn folder(app: &App, remote: Option<&str>, name: &str, open: bool) -> bool {
    matches!(&app.branches.rows[app.branches.selected], BranchRow::Folder {key, expanded, ..}
        if key.0.as_deref() == remote && key.1 == name && *expanded == open)
}

#[test]
fn branch_tree_expands_each_segment_and_search_preserves_folders() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.git(&["branch", "topic/ui/buttons"]);
    f.git(&["branch", "topic/ui/forms"]);
    f.git(&["branch", "topic/widgets"]);
    let remote = tempdir().unwrap();
    f.git(&["init", "--bare", "-q", remote.path().to_str().unwrap()]);
    f.git(&["remote", "add", "origin", remote.path().to_str().unwrap()]);
    f.git(&["push", "origin", "topic/ui/forms"]);

    let (mut app, rx) = f.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.branches.data.is_some());
    key(&mut app, Down);
    assert!(folder(&app, None, "topic", false));
    assert!(!screen(&app, 120).contains("buttons"));
    key(&mut app, Enter);
    assert!(app.popup.is_none() && folder(&app, None, "topic", false));
    app.key(KeyEvent::from(Right), ui::panes_side_by_side(48));
    assert!(folder(&app, None, "topic", true));
    key(&mut app, Right);
    assert!(folder(&app, None, "topic", true));
    key(&mut app, Down);
    assert!(folder(&app, None, "topic/ui", false));
    key(&mut app, Right);
    key(&mut app, Down);
    key(&mut app, Right);
    assert_eq!(app.branches.branch().unwrap().display(), "topic/ui/buttons");
    assert!(app.popup.is_none());
    key(&mut app, Left);
    assert!(folder(&app, None, "topic/ui", true));
    app.key(KeyEvent::from(Left), ui::panes_side_by_side(48));
    assert!(folder(&app, None, "topic/ui", false));
    key(&mut app, Left);
    assert!(folder(&app, None, "topic", true));
    assert!(!app.actions().iter().any(|a| matches!(
        a,
        Action::Branch(BranchOp::Integrate(_))
            | Action::Branch(BranchOp::Checkout { .. })
            | Action::Branch(BranchOp::Remove(_))
    )));

    filter(&mut app, "origin/topic/ui/forms");
    assert_eq!(
        app.branches.branch().unwrap().display(),
        "origin/topic/ui/forms"
    );
    assert!(screen(&app, 120).contains("▾ ui/"));
    key(&mut app, Left);
    key(&mut app, Left);
    assert!(folder(&app, Some("origin"), "topic/ui", false));
    key(&mut app, Right);
    assert!(folder(&app, Some("origin"), "topic/ui", true));
    key(&mut app, Esc);
    let restored = screen(&app, 120);
    assert!(restored.contains("▸ ui/") && !restored.contains("buttons"));
    assert!(restored.contains("▸ topic/") && restored.contains("▾ topic/"));

    f.git(&["switch", "topic/ui/forms"]);
    let (mut fresh, rx) = f.app();
    key(&mut fresh, BackTab);
    until(&mut fresh, &rx, |a| a.branches.data.is_some());
    assert_eq!(fresh.branches.branch().unwrap().display(), "topic/ui/forms");
    assert!(screen(&fresh, 120).contains("* forms"));
}

#[test]
fn remote_merge_previews_then_fast_forwards_without_a_local_source_branch() {
    let f = Fixture::new();
    f.write("file", "base");
    let base = f.commit_all("Base");
    f.git(&["switch", "-qc", "source"]);
    f.write("new", "work");
    let tip = f.commit_all("Add a remote feature");
    let storage = tempdir().unwrap();
    f.git(&["init", "--bare", "-q", storage.path().to_str().unwrap()]);
    f.git(&[
        "remote",
        "add",
        "upstream",
        storage.path().to_str().unwrap(),
    ]);
    f.git(&["push", "upstream", "HEAD:refs/heads/topic/nested"]);
    f.git(&["switch", "main"]);
    f.git(&["branch", "-D", "source"]);

    let (mut app, rx) = f.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.branches.data.is_some());
    assert!(
        !app.actions()
            .iter()
            .any(|a| matches!(a, Action::Branch(BranchOp::Integrate(_))))
    );
    filter(&mut app, "upstream/topic/nested");
    open_merge(&mut app, &rx);
    let preview = screen(&app, 120);
    assert!(preview.contains("Merge upstream/topic/nested into main"));
    assert!(preview.contains("Fast-forward possible") && preview.contains("Add a remote feature"));
    key(&mut app, Esc);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), base);
    open_merge(&mut app, &rx);
    apply_branch(&mut app);
    assert!(app.popup.is_none());
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(f.git(&["branch", "--show-current"]), "main");
    assert_eq!(f.git(&["branch", "--list", "topic/nested"]), "");
}

#[test]
fn merge_conflicts_can_be_aborted_or_resolved_after_reopening() {
    let f = Fixture::new();
    f.write("file", "base\n");
    f.commit_all("Base");
    f.git(&["switch", "-qc", "feature"]);
    f.write("file", "feature\n");
    let theirs = f.commit_all("Feature changes");
    f.git(&["switch", "main"]);
    f.write("file", "main\n");
    let ours = f.commit_all("Main changes");

    for abort in [true, false] {
        let (mut app, rx) = f.app();
        key(&mut app, BackTab);
        until(&mut app, &rx, |a| a.branches.data.is_some());
        filter(&mut app, "feature");
        open_merge(&mut app, &rx);
        assert!(screen(&app, 120).contains("Branches have diverged"));
        apply_branch(&mut app);
        assert!(matches!(app.popup, Some(Popup::ChangeError(ref e)) if e.contains("Merge paused")));
        drop(app);
        let (mut app, rx) = f.app();
        until(&mut app, &rx, |a| {
            a.changes
                .status
                .as_ref()
                .is_some_and(|s| s.pending_merge.is_some())
        });
        assert!(
            !app.actions()
                .iter()
                .any(|a| matches!(a, Action::Branch(BranchOp::ContinueMerge(_))))
        );
        if abort {
            choose_action(&mut app, |a| {
                matches!(a, Action::Branch(BranchOp::AbortMerge(_)))
            });
            apply_branch(&mut app);
            assert_eq!(fs::read_to_string(f.root().join("file")).unwrap(), "main\n");
            assert_eq!(f.git(&["rev-parse", "HEAD"]), ours);
        } else {
            f.write("file", "resolved\n");
            key(&mut app, Char(' '));
            until(&mut app, &rx, |a| {
                !a.changes.index_busy
                    && a.actions()
                        .iter()
                        .any(|op| matches!(op, Action::Branch(BranchOp::ContinueMerge(_))))
            });
            choose_action(&mut app, |a| {
                matches!(a, Action::Branch(BranchOp::ContinueMerge(_)))
            });
            apply_branch(&mut app);
            assert_eq!(f.git(&["rev-parse", "HEAD^1"]), ours);
            assert_eq!(f.git(&["rev-parse", "HEAD^2"]), theirs);
            assert_eq!(f.git(&["show", "HEAD:file"]), "resolved");
        }
        assert!(app.repo.pending_merge(&Job::default()).unwrap().is_none());
    }
}

#[test]
fn merge_rejects_a_changed_destination_and_preserves_a_blocking_edit() {
    let f = Fixture::new();
    f.write("file", "base");
    f.write("independent", "clean");
    let before = f.commit_all("Base");
    f.git(&["switch", "-qc", "feature"]);
    f.write("file", "feature");
    f.commit_all("Feature");
    f.git(&["switch", "main"]);
    let repo = Repo::discover(f.root()).unwrap();
    let data = repo.branches(&Job::default()).unwrap();
    let op = BranchOp::Integrate(Box::new(Integration {
        kind: IntegrationKind::Merge,
        selected: data
            .items
            .iter()
            .find(|b| b.name == "feature")
            .unwrap()
            .clone(),
        current: data.items.iter().find(|b| b.current).unwrap().clone(),
    }));
    f.git(&["switch", "-qc", "other"]);
    assert!(
        op.run(&repo)
            .unwrap_err()
            .to_string()
            .contains("checked-out branch changed")
    );
    assert_eq!(f.git(&["rev-parse", "HEAD"]), before);
    f.git(&["switch", "main"]);
    f.write("independent", "uncommitted");
    assert!(op.run(&repo).is_err());
    assert_eq!(
        fs::read_to_string(f.root().join("independent")).unwrap(),
        "uncommitted"
    );
    assert_eq!(f.git(&["rev-parse", "HEAD"]), before);
}

#[test]
fn divergent_merge_uses_the_reviewed_tip_and_keeps_both_histories() {
    let f = Fixture::new();
    f.write("base", "base");
    f.commit_all("Base");
    f.git(&["switch", "-qc", "feature"]);
    f.write("feature", "feature");
    let first = f.commit_all("Feature work");
    f.git(&["switch", "main"]);
    f.write("main", "main");
    let destination = f.commit_all("Main work");

    let (mut app, rx) = f.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.branches.data.is_some());
    filter(&mut app, "feature");
    open_merge(&mut app, &rx);
    let next = f.git(&[
        "commit-tree",
        "feature^{tree}",
        "-p",
        &first,
        "-m",
        "New feature tip",
    ]);
    f.git(&["update-ref", "refs/heads/feature", &next, &first]);
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("feature changed")));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), destination);

    key(&mut app, Esc);
    until(&mut app, &rx, |a| {
        a.branches.branch().is_some_and(|b| b.oid == next)
    });
    open_merge(&mut app, &rx);
    assert!(screen(&app, 120).contains("2 incoming commits"));
    apply_branch(&mut app);
    assert!(app.popup.is_none());
    assert_eq!(
        f.git(&["rev-parse", "HEAD^1", "HEAD^2"]),
        format!("{destination}\n{next}")
    );
    assert_eq!(
        f.git(&["ls-tree", "--name-only", "HEAD"]),
        "base\nfeature\nmain"
    );
}

#[test]
fn paused_cherry_pick_revert_and_am_offer_their_own_recovery_steps() {
    use crate::recovery::Step;
    for command in ["cherry-pick", "revert", "am"] {
        let f = Fixture::new();
        f.write("file", "base\n");
        f.commit_all("Base");
        f.git(&["switch", "-qc", "topic"]);
        f.write("file", "topic\n");
        f.commit_all("Topic");
        let patch = f.git(&["format-patch", "-1", "--stdout"]);
        f.git(&["switch", "main"]);
        f.write("file", "main\n");
        let original = f.commit_all("Main");
        let mut git = Command::new("git");
        git.current_dir(f.root()).arg(command);
        if command == "am" {
            let storage = tempdir().unwrap();
            let mail = storage.path().join("message");
            fs::write(&mail, patch + "\n").unwrap();
            let result = git.arg("--3way").arg(mail).output().unwrap();
            assert!(!result.status.success());
        } else {
            assert!(!git.arg("topic").output().unwrap().status.success());
        }
        let (mut app, rx) = f.app();
        until(&mut app, &rx, |a| a.changes.status.is_some());
        assert_eq!(
            app.changes.status.as_ref().unwrap().operation_name(),
            Some(command)
        );
        assert!(!app.actions().iter().any(|a| matches!(
            a,
            Action::Commit | Action::Branch(BranchOp::Sequence(Step::Continue, _))
        )));
        choose_action(&mut app, |a| {
            matches!(a, Action::Branch(BranchOp::Sequence(Step::Abort, _)))
        });
        apply_branch(&mut app);
        assert!(app.popup.is_none());
        assert_eq!(f.git(&["rev-parse", "HEAD"]), original);
        assert_eq!(f.git(&["status", "--porcelain"]), "");
    }
}
