use super::*;
use crate::app::Action;
use crate::pull::Strategy;
use KeyCode::*;

// One local commit on main and one new commit on origin/main.
fn diverged(storage: &TempDir, theirs: &str) -> (Fixture, String, String) {
    let f = Fixture::new();
    f.write("file", "base\n");
    f.commit_all("Base");
    let origin = bare(storage, "origin");
    f.git(&["remote", "add", "origin", &origin]);
    f.git(&["push", "-qu", "origin", "main"]);
    f.git(&["switch", "-qc", "side"]);
    f.write(theirs, "theirs\n");
    let remote = f.commit_all("Theirs");
    f.git(&["push", "-q", "origin", "side:main"]);
    f.git(&["switch", "-q", "main"]);
    f.git(&["update-ref", "refs/remotes/origin/main", "main"]);
    // Do not inherit another strategy from the user's own configuration.
    f.git(&["config", "pull.rebase", "true"]);
    f.git(&["config", "pull.ff", "true"]);
    f.write("file", "ours\n");
    let local = f.commit_all("Ours");
    (f, local, remote)
}

fn open(app: &mut App, rx: &Receiver<Msg>) {
    until(app, rx, |a| a.changes.status.is_some());
    key(app, Char('s'));
}

fn strategy(app: &App) -> Strategy {
    match &app.popup {
        Some(Popup::BranchAction(dialog)) => match &dialog.operation {
            BranchOp::Pull(pull) => pull.strategy,
            _ => panic!("expected a pull"),
        },
        _ => panic!("expected a dialog"),
    }
}

fn choose(app: &mut App, wanted: Strategy) {
    for _ in 0..3 {
        key(app, Up);
    }
    while strategy(app) != wanted {
        key(app, Down);
    }
}

#[test]
fn each_strategy_shapes_history_and_fast_forward_refuses_divergence() {
    for wanted in Strategy::ALL {
        let storage = tempdir().unwrap();
        let (f, local, remote) = diverged(&storage, "other");
        let (mut app, rx) = f.app();
        open(&mut app, &rx);
        assert_eq!(strategy(&app), Strategy::Rebase);
        for shown in [screen(&app, 120), short_screen(&app)] {
            assert!(
                shown.contains("▸ Rebase") && shown.contains("Pull origin/main"),
                "{shown}"
            );
        }
        key(&mut app, Esc);
        assert!(app.pending_branch.is_none() && f.git(&["rev-parse", "HEAD"]) == local);
        open(&mut app, &rx);
        choose(&mut app, wanted);
        assert!(screen(&app, 120).contains("Configured upstream."));
        apply_branch(&mut app);
        let parents = f.git(&["show", "-s", "--format=%P"]);
        match wanted {
            Strategy::Rebase => assert_eq!(parents, remote),
            Strategy::Merge => assert_eq!(parents, format!("{local} {remote}")),
            Strategy::FastForward => {
                assert!(!error(&app).is_empty());
                assert_eq!(f.git(&["rev-parse", "HEAD"]), local);
                assert!(f.git(&["status", "--short"]).is_empty());
                // Without the local commit, the same choice succeeds.
                key(&mut app, Esc);
                f.git(&["reset", "-q", "--hard", "HEAD^"]);
                let (mut app, rx) = f.app();
                open(&mut app, &rx);
                choose(&mut app, wanted);
                apply_branch(&mut app);
                assert_eq!(f.git(&["rev-parse", "HEAD"]), remote);
            }
        }
        assert!(wanted == Strategy::FastForward || app.popup.is_none());
    }
}

#[test]
fn configured_strategies_are_preselected() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.git(&["branch", "source"]);
    f.git(&["branch", "-q", "--set-upstream-to=source"]);
    use crate::pull::Defaults;
    // Rebase stays the default when nothing is configured.
    for (rebase, ff, expected) in [
        (None, None, Strategy::Rebase),
        (None, Some("false"), Strategy::Merge),
        (Some("no"), None, Strategy::Merge),
        (Some("interactive"), Some("true"), Strategy::Rebase),
    ] {
        let bytes = |value: Option<&'static str>| value.map(str::as_bytes);
        let defaults = Defaults::new(bytes(rebase), bytes(ff), None);
        assert_eq!(defaults.strategy, expected, "{rebase:?} {ff:?}");
    }
    for (settings, expected) in [
        (
            vec![("pull.rebase", "false"), ("pull.ff", "true")],
            Strategy::Merge,
        ),
        (
            vec![("pull.rebase", "true"), ("pull.ff", "only")],
            Strategy::FastForward,
        ),
        (
            vec![
                ("pull.rebase", "false"),
                ("pull.ff", "true"),
                ("branch.main.rebase", "merges"),
            ],
            Strategy::Rebase,
        ),
    ] {
        for (key, value) in &settings {
            f.git(&["config", key, value]);
        }
        let (mut app, rx) = f.app();
        open(&mut app, &rx);
        assert_eq!(strategy(&app), expected, "{settings:?}");
        for (key, _) in &settings {
            f.git(&["config", "--unset", key]);
        }
    }
}

#[test]
fn one_time_sources_leave_tracking_alone_and_stop_if_the_remote_changes() {
    let storage = tempdir().unwrap();
    let (f, local, remote) = diverged(&storage, "other");
    f.git(&["fetch", "-q"]);
    f.git(&["branch", "--unset-upstream"]);
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    // No upstream, so the source has to be chosen first.
    wait_review(&mut app, &rx);
    assert!(matches!(app.popup, Some(Popup::Pick(_))));
    key(&mut app, Esc);
    assert!(app.popup.is_none() && app.pending_branch.is_none());
    open(&mut app, &rx);
    wait_review(&mut app, &rx);
    app.paste("origin/main");
    key(&mut app, Enter);
    assert!(screen(&app, 120).contains("One time only. No upstream will be set."));
    let elsewhere = bare(&storage, "elsewhere");
    let origin = f.git(&["config", "remote.origin.url"]);
    f.git(&["remote", "set-url", "origin", &elsewhere]);
    apply_branch(&mut app);
    assert!(error(&app).contains("origin changed or was removed"));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), local);
    f.git(&["remote", "set-url", "origin", &origin]);
    key(&mut app, Esc);
    open(&mut app, &rx);
    wait_review(&mut app, &rx);
    app.paste("origin/main");
    key(&mut app, Enter);
    choose(&mut app, Strategy::Merge);
    apply_branch(&mut app);
    assert!(app.popup.is_none(), "{}", error(&app));
    assert_eq!(f.git(&["rev-parse", "HEAD^2"]), remote);
    assert!(
        !f.git(&["config", "--local", "--list"])
            .contains("branch.main.")
    );
}

#[test]
fn another_source_keeps_the_strategy_and_a_changed_upstream_stops_the_pull() {
    let storage = tempdir().unwrap();
    let (f, local, _) = diverged(&storage, "other");
    f.git(&["fetch", "-q"]);
    f.git(&["update-ref", "refs/remotes/origin/topic", "side"]);
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    choose(&mut app, Strategy::Merge);
    key(&mut app, Tab);
    wait_review(&mut app, &rx);
    // Cancelling the picker returns to the reviewed pull.
    key(&mut app, Esc);
    assert_eq!(strategy(&app), Strategy::Merge);
    key(&mut app, Tab);
    wait_review(&mut app, &rx);
    app.paste("origin/topic");
    key(&mut app, Enter);
    assert_eq!(strategy(&app), Strategy::Merge);
    assert!(screen(&app, 120).contains("The upstream stays origin/main."));
    key(&mut app, Esc);
    for (setting, value) in [
        ("branch.main.merge", "refs/heads/topic"),
        ("remote.origin.url", "/elsewhere"),
    ] {
        let before = f.git(&["config", setting]);
        open(&mut app, &rx);
        f.git(&["config", setting, value]);
        apply_branch(&mut app);
        assert!(error(&app).contains("upstream changed"), "{setting}");
        assert_eq!(f.git(&["rev-parse", "HEAD"]), local);
        key(&mut app, Esc);
        f.git(&["config", setting, &before]);
        let (fresh, receiver) = f.app();
        (app, _) = (fresh, &receiver);
        until(&mut app, &receiver, |a| a.changes.status.is_some());
        key(&mut app, Esc);
    }
}

#[test]
fn a_long_source_url_scrolls_while_the_strategy_stays_visible() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    let parts: Vec<_> = (0..130).map(|i| format!("part{i:03}")).collect();
    f.git(&["remote", "add", "origin", &format!("/{}", parts.join("/"))]);
    f.git(&["update-ref", "refs/remotes/origin/main", "main"]);
    f.git(&["branch", "-q", "--set-upstream-to=origin/main"]);
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    for (width, height) in [(80, 24), (60, 12), (42, 10)] {
        let mut seen = String::new();
        for _ in 0..60 {
            let shown = display(&app, width, height);
            assert!(
                shown.contains("▸ Rebase") && shown.contains("Fast-forward"),
                "{shown}"
            );
            // Join the wrapped rows, which can split a name.
            for line in shown.lines() {
                seen += line.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '/');
            }
            key(&mut app, PageDown);
        }
        for part in parts.iter().step_by(13) {
            assert!(seen.contains(part), "{part} missing at {width}x{height}");
        }
        for _ in 0..60 {
            key(&mut app, PageUp);
        }
        assert!(display(&app, width, height).contains("Pull origin/main"));
    }
}

#[test]
fn conflicts_are_recoverable_after_reopening_and_sync_never_pushes_them() {
    for wanted in [Strategy::Merge, Strategy::Rebase] {
        let storage = tempdir().unwrap();
        let (f, local, remote) = diverged(&storage, "file");
        let origin = f.git(&["config", "remote.origin.url"]);
        let (mut app, rx) = f.app();
        open(&mut app, &rx);
        choose(&mut app, wanted);
        apply_branch(&mut app);
        assert!(!error(&app).is_empty());
        let (mut app, rx) = f.app();
        let continues = |a: &Action| {
            matches!(
                a,
                Action::Branch(BranchOp::ContinueMerge(_))
                    | Action::Branch(BranchOp::RebaseStep(
                        crate::rebase::RebaseAction::Continue,
                        _
                    ))
            )
        };
        let aborts = |a: &Action| {
            matches!(
                a,
                Action::Branch(BranchOp::AbortMerge(_))
                    | Action::Branch(BranchOp::RebaseStep(crate::rebase::RebaseAction::Abort, _))
            )
        };
        until(&mut app, &rx, |a| a.actions().iter().any(aborts));
        assert!(screen(&app, 120).contains("file"));
        // Another pull has to wait.
        key(&mut app, Char('s'));
        assert!(app.popup.is_none() && app.notice.is_some());
        choose_action(&mut app, aborts);
        apply_branch(&mut app);
        assert_eq!(f.git(&["rev-parse", "HEAD"]), local);

        let (mut app, rx) = f.app();
        open(&mut app, &rx);
        choose(&mut app, wanted);
        apply_branch(&mut app);
        f.write("file", "resolved\n");
        f.git(&["add", "file"]);
        let (mut app, rx) = f.app();
        until(&mut app, &rx, |a| a.actions().iter().any(continues));
        choose_action(&mut app, continues);
        apply_branch(&mut app);
        assert!(app.popup.is_none(), "{}", error(&app));
        assert_eq!(f.git(&["show", "HEAD:file"]), "resolved");
        let parents = f.git(&["show", "-s", "--format=%P"]);
        assert!(parents.ends_with(&remote));
        assert!(refs(&f, &origin).contains(&remote));
    }

    let storage = tempdir().unwrap();
    let (f, _, remote) = diverged(&storage, "file");
    let origin = f.git(&["config", "remote.origin.url"]);
    let (mut app, rx) = f.app();
    let sync = |a: &Action| matches!(a, Action::Branch(BranchOp::Sync(_)));
    branches_ready(&mut app, &rx);
    until(&mut app, &rx, |a| a.actions().iter().any(sync));
    choose_action(&mut app, sync);
    apply_branch(&mut app);
    assert!(!error(&app).is_empty());
    assert_eq!(refs(&f, &origin), format!("{remote}\trefs/heads/main"));
}
