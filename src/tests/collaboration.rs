//! The release check for 0.6.0, from an empty folder to a published tag.
use super::*;
use crate::app::Action;
use crate::pull::Strategy;
use crate::startup::Setup;
use KeyCode::*;

#[test]
fn fork_release_scenario() {
    let storage = tempdir().unwrap();
    let (fork, upstream) = (
        bare(&storage, "my fork.git"),
        bare(&storage, "upstream.git"),
    );
    let maintainer = Fixture::new();
    maintainer.write("file", "base");
    let base = maintainer.commit_all("Base");
    maintainer.git(&["push", "-q", &fork, "main"]);
    maintainer.git(&["push", "-q", &upstream, "main:trunk"]);
    maintainer.write("feature", "upstream work");
    let ahead = maintainer.commit_all("Upstream work");
    maintainer.git(&["push", "-q", &upstream, "main:trunk"]);

    // Clone the fork.
    let work = tempdir().unwrap();
    let mut setup = Setup::new(work.path()).unwrap();
    clone::review(&mut setup, &fork, None);
    let (mut app, rx) = clone::run(&mut setup).unwrap();
    let root = app.repo.root.clone();
    assert!(root.ends_with("my fork"));
    let git = |args: &[&str]| {
        let mut args = args.to_vec();
        args.splice(0..0, ["-C", root.to_str().unwrap()]);
        maintainer.git(&args)
    };
    for (key, value) in [
        ("user.name", "An Author"),
        ("user.email", "author@example.test"),
        ("tag.gpgSign", "false"),
        ("core.hooksPath", "unused-hooks"),
        ("remote.pushDefault", "origin"),
    ] {
        git(&["config", key, value]);
    }

    // Add its upstream and fetch it.
    branches_ready(&mut app, &rx);
    remotes::add(&mut app, &rx, &["upstream", &upstream, ""]);
    assert!(app.popup.is_none(), "{}", error(&app));
    until(&mut app, &rx, |a| {
        a.branches.data.as_ref().unwrap().remotes == ["origin", "upstream"]
    });
    choose_action(&mut app, |a| {
        matches!(a, Action::Branch(BranchOp::Fetch(None)))
    });
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        let data = a.branches.data.as_ref().unwrap();
        data.items.iter().any(|b| b.display() == "upstream/trunk")
    });

    // Track it, keeping origin as the push destination.
    select_branch(&mut app, "main");
    upstream::choose(&mut app, &rx, "upstream/trunk");
    assert!(screen(&app, 120).contains("origin/main (unchanged)"));
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.changes.status.as_ref().unwrap().tracking.as_deref() == Some("upstream/trunk")
    });

    // Pull from it.
    key(&mut app, Tab);
    choose_action(&mut app, |a| matches!(a, Action::Pull));
    let Some(Popup::BranchAction(dialog)) = &app.popup else {
        panic!("expected the pull");
    };
    assert!(matches!(&dialog.operation, BranchOp::Pull(p) if p.strategy == Strategy::Rebase));
    key(&mut app, Down);
    key(&mut app, Down);
    assert!(screen(&app, 120).contains("▸ Fast-forward only"));
    apply_branch(&mut app);
    assert!(app.popup.is_none(), "{}", error(&app));
    assert_eq!(git(&["rev-parse", "HEAD"]), ahead);

    // Tag the result and publish only that tag to the fork.
    git(&["tag", "private", &base]);
    tags::history(&mut app, &rx);
    until(&mut app, &rx, |a| {
        a.history.active().selected().is_some_and(|c| c.id == ahead)
    });
    tags::create(&mut app, &rx, "v1.0", "First release");
    apply_branch(&mut app);
    tags::list(&mut app, &rx, "v1.0");
    tags::on_remote(&mut app, &rx, "Push tag", "origin");
    apply_branch(&mut app);
    assert!(app.popup.is_none(), "{}", error(&app));

    let object = git(&["rev-parse", "refs/tags/v1.0"]);
    assert_eq!(
        refs(&maintainer, &fork),
        format!("{base}\trefs/heads/main\n{object}\trefs/tags/v1.0")
    );
    assert_eq!(
        refs(&maintainer, &upstream),
        format!("{ahead}\trefs/heads/trunk")
    );
    assert_eq!(
        git(&["rev-parse", "--abbrev-ref", "@{u}"]),
        "upstream/trunk"
    );
    key(&mut app, BackTab);
    assert!(app.view == View::Changes);
    until(&mut app, &rx, |a| {
        a.changes
            .outgoing
            .as_ref()
            .is_some_and(|o| o.target.is_some() && o.commits.len() == 1)
    });
    let target = app.changes.outgoing.as_ref().unwrap().target.as_ref();
    assert_eq!(target.unwrap().display(), "origin/main");
}
