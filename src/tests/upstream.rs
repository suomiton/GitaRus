use super::*;
use crate::app::Action;
use KeyCode::*;

pub(super) fn choose(app: &mut App, rx: &Receiver<Msg>, target: &str) {
    choose_action(app, |a| matches!(a, Action::SetUpstream(_)));
    wait_review(app, rx);
    assert!(matches!(app.popup, Some(Popup::Pick(_))));
    app.paste(target);
    key(app, Enter);
    wait_review(app, rx);
}

// The upstream of the selected branch, once the list was read again.
fn label(app: &App) -> Option<String> {
    app.branches.branch()?.upstream_label()
}

fn tracking(app: &App) -> Option<&str> {
    app.changes.status.as_ref()?.tracking.as_deref()
}

// A fork to push to and an upstream one commit ahead of main.
fn fork(storage: &TempDir) -> (Fixture, String, String) {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    let (origin, upstream) = (bare(storage, "origin"), bare(storage, "upstream"));
    f.git(&["remote", "add", "origin", &origin]);
    f.git(&["remote", "add", "upstream", &upstream]);
    f.git(&["push", "-qu", "origin", "main"]);
    f.write("file", "newer");
    f.commit_all("Newer");
    f.git(&["push", "-q", "upstream", "main:trunk"]);
    f.git(&["reset", "-q", "--hard", "origin/main"]);
    (f, origin, upstream)
}

#[test]
fn replace_clear_and_set_from_both_trees_update_counts_and_destinations() {
    let storage = tempdir().unwrap();
    let (f, origin, upstream) = fork(&storage);
    let before = (refs(&f, &origin), refs(&f, &upstream));
    let (mut app, rx) = f.app();
    branches_ready(&mut app, &rx);
    select_branch(&mut app, "main");
    choose(&mut app, &rx, "upstream/tr");
    let review = screen(&app, 120);
    for text in [
        "Change upstream",
        "origin/main → upstream/trunk",
        "1 incoming, 0 outgoing",
        "origin/main → upstream/main",
    ] {
        assert!(review.contains(text), "{text}\n{review}");
    }
    key(&mut app, Esc);
    assert!(app.pending_branch.is_none());
    assert_eq!(f.git(&["rev-parse", "--abbrev-ref", "@{u}"]), "origin/main");

    // With an explicit push remote, only the upstream changes.
    f.git(&["config", "branch.main.pushRemote", "origin"]);
    choose(&mut app, &rx, "upstream/trunk");
    assert!(screen(&app, 120).contains("origin/main (unchanged)"));
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        tracking(a) == Some("upstream/trunk")
            && label(a).as_deref() == Some("upstream/trunk")
            && a.changes.outgoing.is_some()
    });
    let branch = app.branches.branch().unwrap();
    assert_eq!((branch.incoming, branch.outgoing), (Some(1), None));
    let shown = screen(&app, 120);
    assert!(shown.contains("Remote upstream") && shown.contains("main now tracks upstream/trunk"));
    let target = app.changes.outgoing.as_ref().unwrap().target.as_ref();
    assert_eq!(target.unwrap().display(), "origin/main");
    assert_eq!(f.git(&["config", "branch.main.pushRemote"]), "origin");

    choose_action(&mut app, |a| matches!(a, Action::Upstream(_, None)));
    wait_review(&mut app, &rx);
    assert!(screen(&app, 120).contains("upstream/trunk → none"));
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        tracking(a).is_none() && a.branches.branch().is_some() && label(a).is_none()
    });
    assert_eq!(f.git(&["config", "branch.main.pushRemote"]), "origin");
    let actions = app.actions();
    assert!(
        !actions
            .iter()
            .any(|a| matches!(a, Action::Upstream(_, None)))
    );

    // Setting it also works from the fetched branch itself.
    select_branch(&mut app, "upstream/trunk");
    choose_action(&mut app, |a| matches!(a, Action::Upstream(_, Some(_))));
    wait_review(&mut app, &rx);
    assert!(screen(&app, 120).contains("none → upstream/trunk"));
    apply_branch(&mut app);
    until(&mut app, &rx, |a| tracking(a) == Some("upstream/trunk"));
    assert_eq!((refs(&f, &origin), refs(&f, &upstream)), before);

    // The History branch pane offers the same actions.
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.branches.branch().is_some());
    key(&mut app, Char('1'));
    select_branch(&mut app, "main");
    let actions = app.actions();
    assert!(actions.iter().any(|a| matches!(a, Action::SetUpstream(_))));
}

#[test]
fn a_removed_remote_ref_can_be_replaced_and_stale_reviews_write_nothing() {
    let storage = tempdir().unwrap();
    let (f, ..) = fork(&storage);
    f.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let (mut app, rx) = f.app();
    branches_ready(&mut app, &rx);
    select_branch(&mut app, "main");
    choose(&mut app, &rx, "upstream/trunk");
    // The missing upstream is still named.
    assert!(screen(&app, 120).contains("origin/main → upstream/trunk"));
    let dialog = app.popup.take();
    f.git(&["config", "branch.main.merge", "refs/heads/other"]);
    app.popup = dialog;
    apply_branch(&mut app);
    assert!(error(&app).contains("changed"));
    assert_eq!(f.git(&["config", "branch.main.merge"]), "refs/heads/other");
    assert_eq!(f.git(&["config", "branch.main.remote"]), "origin");

    key(&mut app, Esc);
    until(&mut app, &rx, |a| {
        label(a).as_deref() == Some("origin/other")
    });
    f.git(&["config", "branch.main.merge", "refs/heads/main"]);
    choose_action(&mut app, |a| matches!(a, Action::SetUpstream(_)));
    wait_review(&mut app, &rx);
    app.paste("upstream/trunk");
    key(&mut app, Enter);
    wait_review(&mut app, &rx);
    // The list was read before the change above, so the review refuses it.
    assert!(error(&app).contains("changed"), "{}", screen(&app, 120));
    key(&mut app, Esc);
    choose_action(&mut app, |a| matches!(a, Action::Refresh));
    until(&mut app, &rx, |a| {
        label(a).as_deref() == Some("origin/main")
    });
    choose(&mut app, &rx, "upstream/trunk");
    // The target was deleted after the review.
    let oid = f.git(&["rev-parse", "upstream/trunk"]);
    f.git(&["update-ref", "-d", "refs/remotes/upstream/trunk"]);
    apply_branch(&mut app);
    assert!(error(&app).contains("upstream/trunk changed"));
    f.git(&["update-ref", "refs/remotes/upstream/trunk", &oid]);
    apply_branch(&mut app);
    assert!(app.popup.is_none(), "{}", error(&app));
    assert_eq!(
        f.git(&["rev-parse", "--abbrev-ref", "@{u}"]),
        "upstream/trunk"
    );
}

#[test]
fn the_predicted_push_destination_matches_the_one_offered_afterwards() {
    let storage = tempdir().unwrap();
    for settings in [
        vec![],
        vec![("push.default", "upstream")],
        vec![("remote.pushDefault", "origin")],
        vec![("remote.upstream.push", "refs/heads/*:refs/heads/team/*")],
        vec![
            ("push.default", "tracking"),
            ("branch.main.pushRemote", "origin"),
        ],
    ] {
        let storage = tempfile::tempdir_in(storage.path()).unwrap();
        let (f, ..) = fork(&storage);
        for (key, value) in &settings {
            f.git(&["config", key, value]);
        }
        let repo = Repo::discover(f.root()).unwrap();
        let job = Job::default();
        let items = repo.branches(&job).unwrap().items;
        let find = |name: &str| items.iter().find(|b| b.display() == name).unwrap().clone();
        let target = Some(find("upstream/trunk"));
        let op = crate::upstream::Upstream::review(&repo, &job, find("main"), target).unwrap();
        op.run(&repo).unwrap();
        let destination = repo.outgoing(&job, 1).unwrap().target.unwrap().display();
        let description = op.description();
        let line = description.lines().find(|l| l.starts_with("Push")).unwrap();
        assert!(
            line.trim_end_matches(" (unchanged)")
                .ends_with(&destination),
            "{settings:?}: {line} but {destination}"
        );
    }
}

#[test]
fn an_empty_picker_explains_what_to_do_first() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    let (mut app, rx) = f.app();
    branches_ready(&mut app, &rx);
    choose_action(&mut app, |a| matches!(a, Action::SetUpstream(_)));
    wait_review(&mut app, &rx);
    for shown in [screen(&app, 100), short_screen(&app)] {
        assert!(shown.contains("No fetched remote branches"), "{shown}");
    }
    key(&mut app, Enter);
    assert!(matches!(app.popup, Some(Popup::Pick(_))));
    key(&mut app, Esc);
    assert!(app.popup.is_none());
}
