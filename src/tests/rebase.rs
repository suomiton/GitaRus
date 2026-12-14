use super::*;
use crate::app::Action;
use crate::integration::IntegrationKind;
use crate::rebase::RebaseAction;
use KeyCode::*;

fn select_base(app: &mut App, rx: &Receiver<Msg>, name: &str) {
    key(app, BackTab);
    until(app, rx, |a| a.branches.data.is_some() && a.status.is_some());
    key(app, Char('s'));
    type_in(app, name);
    key(app, Enter);
    assert_eq!(app.branches.branch().unwrap().display(), name);
}

fn open_rebase(app: &mut App, rx: &Receiver<Msg>) {
    key(app, Enter);
    let Some(Popup::Actions(actions, _)) = &app.popup else {
        panic!("Expected branch actions")
    };
    let i = actions
        .iter()
        .position(|a| matches!(a, Action::Branch(crate::branches::BranchOp::Integrate(op)) if op.kind == IntegrationKind::Rebase))
        .unwrap();
    assert!(
        matches!(&actions[i - 1], Action::Branch(crate::branches::BranchOp::Integrate(op)) if op.kind == IntegrationKind::Merge)
    );
    for _ in 0..i {
        key(app, Down);
    }
    key(app, Enter);
    key(app, Enter);
    assert!(app.pending_branch.is_none(), "must wait for the review");
    until(
        app,
        rx,
        |a| matches!(&a.popup, Some(Popup::BranchAction(d)) if d.preview.is_some()),
    );
}

#[test]
fn remote_rebase_previews_only_local_patches_and_replays_onto_the_fetched_tip() {
    let f = Fixture::new();
    f.write("base", "base");
    f.commit_all("Base");
    f.git(&["switch", "-qc", "feature/login"]);
    f.write("shared", "shared");
    let shared = f.commit_all("Common patch");
    f.write("login", "local");
    let local = f.commit_all("Implement login");
    f.git(&["branch", "keep-tip"]);
    f.git(&["switch", "main"]);
    f.write("new", "upstream");
    f.commit_all("Upstream changes");
    f.git(&["cherry-pick", &shared]);
    let remote = tempdir().unwrap();
    f.git(&["init", "--bare", "-q", remote.path().to_str().unwrap()]);
    f.git(&["remote", "add", "upstream", remote.path().to_str().unwrap()]);
    f.git(&["push", "upstream", "main"]);
    let upstream = f.git(&["rev-parse", "upstream/main"]);
    f.git(&["switch", "feature/login"]);
    f.git(&["config", "rebase.updateRefs", "true"]);

    let (mut app, rx) = f.app();
    select_base(&mut app, &rx, "upstream/main");
    open_rebase(&mut app, &rx);
    let preview = screen(&app, 120);
    assert!(preview.contains("Rebase feature/login onto upstream/main"));
    assert!(preview.contains("1 commit expected to replay") && preview.contains("Implement login"));
    assert!(preview.contains("get new IDs") && !preview.contains("Common patch"));
    key(&mut app, Esc);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), local);
    open_rebase(&mut app, &rx);
    apply_branch(&mut app);
    assert!(app.popup.is_none());
    assert_eq!(f.git(&["branch", "--show-current"]), "feature/login");
    assert_ne!(f.git(&["rev-parse", "HEAD"]), local);
    assert_eq!(
        f.git(&["rev-parse", "HEAD^", "upstream/main", "keep-tip"]),
        format!("{upstream}\n{upstream}\n{local}")
    );
    assert_eq!(f.git(&["log", "-1", "--format=%s"]), "Implement login");
}

#[test]
fn rebase_handles_fast_forward_stale_refs_and_dirty_files() {
    let f = Fixture::new();
    f.write("base", "original");
    let original = f.commit_all("Base");
    f.git(&["switch", "-qc", "target"]);
    f.write("new", "target");
    let first = f.commit_all("Target work");
    f.git(&["switch", "main"]);
    let (mut app, rx) = f.app();
    select_base(&mut app, &rx, "target");
    open_rebase(&mut app, &rx);
    assert!(screen(&app, 120).contains("Fast-forward"));
    let next = f.git(&[
        "commit-tree",
        "target^{tree}",
        "-p",
        &first,
        "-m",
        "New target",
    ]);
    f.git(&["update-ref", "refs/heads/target", &next, &first]);
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("target changed")));
    key(&mut app, Esc);
    until(&mut app, &rx, |a| {
        a.branches.branch().is_some_and(|b| b.oid == next)
    });
    f.git(&["config", "rebase.autoStash", "true"]);
    f.write("base", "local edits");
    open_rebase(&mut app, &rx);
    apply_branch(&mut app);
    assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), original);
    assert_eq!(
        fs::read_to_string(f.root().join("base")).unwrap(),
        "local edits"
    );
    key(&mut app, Esc);
    f.write("base", "original");
    open_rebase(&mut app, &rx);
    apply_branch(&mut app);
    assert!(app.popup.is_none());
    assert_eq!(f.git(&["rev-parse", "HEAD"]), next);
    until(&mut app, &rx, |a| {
        a.branches.current().is_some_and(|b| b.oid == next)
    });
    open_rebase(&mut app, &rx);
    assert!(screen(&app, 120).contains("Already up to date"));
}

#[test]
fn paused_rebase_can_abort_skip_or_continue_after_reopening() {
    let f = Fixture::new();
    f.write("file", "base\n");
    f.commit_all("Base");
    f.git(&["switch", "-qc", "topic"]);
    f.write("file", "topic\n");
    let conflicting = f.commit_all("Change file on topic");
    f.write("second", "after conflict");
    let original = f.commit_all("Second local commit");
    f.git(&["switch", "main"]);
    f.write("file", "main\n");
    let main = f.commit_all("Change file on main");

    for action in [
        RebaseAction::Abort,
        RebaseAction::Skip,
        RebaseAction::Continue,
    ] {
        let name = action.title().split_whitespace().next().unwrap();
        f.git(&["switch", "-qc", name, "topic"]);
        f.git(&["config", &format!("branch.{name}.remote"), "upstream"]);
        let (mut app, rx) = f.app();
        select_base(&mut app, &rx, "main");
        open_rebase(&mut app, &rx);
        apply_branch(&mut app);
        assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("Rebase paused")));
        drop(app);
        let (mut app, rx) = f.app();
        until(&mut app, &rx, |a| {
            a.status
                .as_ref()
                .is_some_and(|s| s.pending_rebase.is_some())
        });
        assert!(screen(&app, 120).contains(&format!("Branch {name} (rebasing)")));
        assert!(screen(&app, 120).contains("Remote upstream"));
        assert!(screen(&app, 120).contains(&format!("Rebasing {name} · {}", &conflicting[..8])));
        assert!(!app.actions().iter().any(|a| matches!(
            a,
            Action::Branch(crate::branches::BranchOp::RebaseStep(
                RebaseAction::Continue,
                _
            ))
        )));
        match action {
            RebaseAction::Abort => choose_action(&mut app, |a| {
                matches!(
                    a,
                    Action::Branch(crate::branches::BranchOp::RebaseStep(
                        RebaseAction::Abort,
                        _
                    ))
                )
            }),
            RebaseAction::Skip => {
                choose_action(&mut app, |a| {
                    matches!(
                        a,
                        Action::Branch(crate::branches::BranchOp::RebaseStep(
                            RebaseAction::Skip,
                            _
                        ))
                    )
                });
                assert!(screen(&app, 120).contains(&format!("Skip {}", &conflicting[..8])));
                key(&mut app, Esc);
                assert!(app.repo.pending_rebase(&Job::default()).unwrap().is_some());
                choose_action(&mut app, |a| {
                    matches!(
                        a,
                        Action::Branch(crate::branches::BranchOp::RebaseStep(
                            RebaseAction::Skip,
                            _
                        ))
                    )
                });
            }
            RebaseAction::Continue => {
                f.write("file", "resolved\n");
                key(&mut app, Char(' '));
                until(&mut app, &rx, |a| {
                    !a.index_busy
                        && a.actions().iter().any(|op| {
                            matches!(
                                op,
                                Action::Branch(crate::branches::BranchOp::RebaseStep(
                                    RebaseAction::Continue,
                                    _
                                ))
                            )
                        })
                });
                assert!(!app.actions().iter().any(|a| matches!(a, Action::Commit)));
                key(&mut app, Char('c'));
                assert!(app.popup.is_none() && app.pending_change.is_none());
                assert!(app.notice.as_deref().unwrap().contains("Continue rebase"));
                f.git(&["config", "user.name", "Resolving Committer"]);
                choose_action(&mut app, |a| {
                    matches!(
                        a,
                        Action::Branch(crate::branches::BranchOp::RebaseStep(
                            RebaseAction::Continue,
                            _
                        ))
                    )
                });
            }
        }
        apply_branch(&mut app);
        assert!(app.popup.is_none());
        assert!(app.repo.pending_rebase(&Job::default()).unwrap().is_none());
        assert_eq!(f.git(&["branch", "--show-current"]), name);
        match action {
            RebaseAction::Abort => assert_eq!(f.git(&["rev-parse", "HEAD"]), original),
            RebaseAction::Skip => {
                assert_eq!(f.git(&["rev-parse", "HEAD^"]), main);
                assert_eq!(f.git(&["show", "HEAD:file"]), "main");
            }
            RebaseAction::Continue => {
                assert_eq!(
                    f.git(&["show", "-s", "--format=%an %s", "HEAD^"]),
                    "An Author Change file on topic"
                );
                assert_eq!(f.git(&["rev-parse", "HEAD~2"]), main);
                assert_eq!(f.git(&["show", "HEAD:file"]), "resolved");
            }
        }
        assert_eq!(f.git(&["show", "HEAD:second"]), "after conflict");
    }
}

#[test]
fn pull_rebase_recovery_tracks_the_current_commit_in_its_linked_worktree() {
    let f = Fixture::new();
    f.write("first", "base\n");
    f.write("second", "base\n");
    f.commit_all("Base");
    let linked = Fixture(tempdir().unwrap());
    f.git(&[
        "worktree",
        "add",
        "-qb",
        "topic",
        linked.root().to_str().unwrap(),
    ]);
    linked.git(&["branch", "--set-upstream-to=main"]);
    linked.git(&["config", "rebase.backend", "apply"]);
    linked.write("first", "local\n");
    linked.commit_all("Local first");
    linked.write("second", "local\n");
    let topic = linked.commit_all("Local second");
    f.write("first", "upstream\n");
    f.write("second", "upstream\n");
    f.commit_all("Upstream edits");

    let (mut app, rx) = linked.app();
    until(&mut app, &rx, |a| a.status.is_some());
    key(&mut app, Char('s'));
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("Rebase paused")));
    assert!(
        Repo::discover(f.root())
            .unwrap()
            .pending_rebase(&Job::default())
            .unwrap()
            .is_none()
    );

    key(&mut app, Esc);
    until(&mut app, &rx, |a| {
        a.status
            .as_ref()
            .is_some_and(|s| s.pending_rebase.is_some())
    });
    choose_action(&mut app, |a| {
        matches!(
            a,
            Action::Branch(crate::branches::BranchOp::RebaseStep(RebaseAction::Skip, _))
        )
    });
    // A shell advances to the next conflicting patch while the confirmation is open.
    assert!(
        !Command::new("git")
            .current_dir(linked.root())
            .args(["rebase", "--skip"])
            .output()
            .unwrap()
            .status
            .success()
    );
    apply_branch(&mut app);
    assert!(
        matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("pending rebase changed"))
    );
    assert_eq!(linked.git(&["rev-parse", "REBASE_HEAD"]), topic);
    key(&mut app, Esc);
    until(&mut app, &rx, |a| {
        a.status
            .as_ref()
            .and_then(|s| s.pending_rebase.as_ref())
            .and_then(|r| r.commit.as_ref())
            == Some(&topic)
    });
    choose_action(&mut app, |a| {
        matches!(
            a,
            Action::Branch(crate::branches::BranchOp::RebaseStep(
                RebaseAction::Abort,
                _
            ))
        )
    });
    apply_branch(&mut app);
    assert!(app.popup.is_none());
    assert_eq!(linked.git(&["branch", "--show-current"]), "topic");
    assert_eq!(linked.git(&["rev-parse", "HEAD"]), topic);
}
