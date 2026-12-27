use super::*;
use KeyCode::*;

// Keep the bare remote outside the fixture so staging the rewrite cannot add it.
struct Rewrite {
    f: Fixture,
    storage: TempDir,
    origin: String,
    published: String,
    rewritten: String,
}

impl Rewrite {
    fn new() -> Self {
        let storage = tempdir().unwrap();
        let origin = bare(&storage, "my fork.git");
        let f = Fixture::new();
        f.git(&["remote", "add", "origin", &origin]);
        f.write("file", "published\n");
        let published = f.commit_all("Published");
        f.git(&["push", "-qu", "origin", "main"]);
        f.write("file", "corrected\n");
        f.git(&["commit", "-qam", "Rewritten", "--amend"]);
        let rewritten = f.git(&["rev-parse", "HEAD"]);
        Self {
            f,
            storage,
            origin,
            published,
            rewritten,
        }
    }

    fn app(&self) -> (App, Receiver<Msg>) {
        let (mut app, rx) = self.f.app();
        until(&mut app, &rx, |a| {
            a.changes.status.is_some() && a.changes.outgoing.is_some()
        });
        (app, rx)
    }
}

fn review(app: &mut App, rx: &Receiver<Msg>) {
    key(app, F(1));
    type_in(app, "lease");
    key(app, Enter);
    wait_review(app, rx);
    assert!(
        matches!(app.popup, Some(Popup::BranchAction(_))),
        "{}",
        screen(app, 120)
    );
}

fn confirm(app: &mut App) {
    type_in(app, "origin/main");
    apply_branch(app);
}

#[test]
fn a_missing_tracking_ref_and_a_mirror_remote_cannot_be_force_pushed() {
    for mirror in [false, true] {
        let repo = Rewrite::new();
        let f = &repo.f;
        if mirror {
            f.git(&["config", "remote.origin.mirror", "true"]);
        } else {
            f.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
        }
        let (mut app, rx) = repo.app();
        key(&mut app, F(1));
        type_in(&mut app, "lease");
        key(&mut app, Enter);
        wait_review(&mut app, &rx);
        let message = error(&app);
        assert!(
            message.contains(if mirror { "mirror" } else { "fetched" }),
            "{message}"
        );
        assert!(app.pending_branch.is_none());
        assert_eq!(
            refs(f, &repo.origin),
            format!("{}\trefs/heads/main", repo.published)
        );
    }
}

#[test]
fn ordinary_push_stays_non_forcing_and_lease_updates_only_the_reviewed_branch() {
    let repo = Rewrite::new();
    let f = &repo.f;
    f.git(&[
        "push",
        "-q",
        "origin",
        &format!("{}:refs/heads/keep", repo.published),
    ]);
    f.git(&["config", "push.followTags", "true"]);
    f.git(&["config", "tag.gpgSign", "false"]);
    f.git(&["tag", "-a", "private", "-m", "Local annotation"]);
    let before = refs(f, &repo.origin);
    let (mut app, rx) = repo.app();
    key(&mut app, Char('p'));
    apply_branch(&mut app);
    assert!(!error(&app).is_empty());
    assert_eq!(refs(f, &repo.origin), before);
    key(&mut app, Esc);
    until(&mut app, &rx, |a| a.changes.outgoing.is_some());
    review(&mut app, &rx);
    let shown = display(&app, 120, 32);
    for text in ["origin/main", &repo.published, &repo.rewritten] {
        assert!(shown.contains(text), "{text}\n{shown}");
    }
    type_in(&mut app, "main");
    key(&mut app, Enter);
    assert!(app.pending_branch.is_none());
    assert!(error(&app).contains("full remote/branch"));
    key(&mut app, Esc);
    assert_eq!(refs(f, &repo.origin), before);
    review(&mut app, &rx);
    confirm(&mut app);
    assert!(app.popup.is_none(), "{}", error(&app));
    assert_eq!(
        refs(f, &repo.origin),
        format!(
            "{}\trefs/heads/keep\n{}\trefs/heads/main",
            repo.published, repo.rewritten
        )
    );
    assert_eq!(f.git(&["rev-parse", "HEAD"]), repo.rewritten);
    assert_eq!(f.git(&["rev-parse", "@{u}"]), repo.rewritten);
    let commands = app.repo.console.tail(None, 100);
    let pushes: Vec<_> = commands
        .iter()
        .filter(|row| row.kind == crate::console::Kind::Command)
        .collect();
    assert_eq!(pushes.len(), 2);
    assert!(!pushes[0].text().contains("force"));
    assert!(pushes[1].text().contains(&format!(
        "--force-with-lease=refs/heads/main:{}",
        repo.published
    )));
}

#[test]
fn force_push_from_branches_uses_the_selected_branch_without_switching() {
    let repo = Rewrite::new();
    let f = &repo.f;
    f.git(&["switch", "-qc", "other"]);
    f.write("work", "other branch");
    let head = f.commit_all("Other work");
    let (mut app, rx) = f.app();
    branches_ready(&mut app, &rx);
    select_branch(&mut app, "main");
    review(&mut app, &rx);
    confirm(&mut app);
    assert!(app.popup.is_none(), "{}", error(&app));
    assert_eq!(f.git(&["branch", "--show-current"]), "other");
    assert_eq!(f.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(
        refs(f, &repo.origin),
        format!("{}\trefs/heads/main", repo.rewritten)
    );
}

#[test]
fn competing_remote_update_survives_even_if_fetched_after_confirmation_opens() {
    for fetch in [false, true] {
        let repo = Rewrite::new();
        let f = &repo.f;
        let (mut app, rx) = repo.app();
        review(&mut app, &rx);

        // Another checkout advances the server without informing the reviewing client.
        let other = Fixture::new();
        other.git(&["pull", "-q", &repo.origin, "main"]);
        other.write("theirs", "do not lose\n");
        let competing = other.commit_all("Concurrent change");
        other.git(&["push", "-q", &repo.origin, "main"]);
        if fetch {
            f.git(&["fetch", "-q", "origin"]);
        }
        confirm(&mut app);
        assert!(!error(&app).is_empty(), "{}", screen(&app, 120));
        assert_eq!(
            refs(f, &repo.origin),
            format!("{competing}\trefs/heads/main")
        );
        assert_eq!(f.git(&["rev-parse", "HEAD"]), repo.rewritten);
        let writes = app.repo.console.tail(None, 100);
        let attempts = writes
            .iter()
            .filter(|row| row.kind == crate::console::Kind::Command)
            .count();
        assert!(attempts <= 1, "unexpected retry");
    }
}

#[test]
fn a_changed_local_tip_or_push_url_invalidates_the_lease_review() {
    for redirect in [false, true] {
        let repo = Rewrite::new();
        let f = &repo.f;
        let elsewhere = bare(&repo.storage, "elsewhere");
        f.git(&[
            "push",
            "-q",
            &elsewhere,
            &format!("{}:refs/heads/main", repo.published),
        ]);
        let (mut app, rx) = repo.app();
        review(&mut app, &rx);
        if redirect {
            f.git(&["remote", "set-url", "--push", "origin", &elsewhere]);
        } else {
            f.write("new", "after review");
            f.commit_all("Unexpected local commit");
        }
        confirm(&mut app);
        assert!(!error(&app).is_empty(), "{}", screen(&app, 120));
        for remote in [&repo.origin, &elsewhere] {
            assert_eq!(
                refs(f, remote),
                format!("{}\trefs/heads/main", repo.published)
            );
        }
    }
}

#[test]
fn upstream_push_default_uses_the_forks_own_tip_for_a_lease() {
    let repo = Rewrite::new();
    let f = &repo.f;
    let fork = bare(&repo.storage, "second fork");
    f.git(&["remote", "add", "fork", &fork]);
    // Three different tips for local main, the upstream and the push remote.
    let other = f.git(&["commit-tree", "HEAD^{tree}", "-m", "Earlier fork work"]);
    f.git(&["push", "fork", &format!("{other}:refs/heads/main")]);
    f.git(&["config", "branch.main.pushRemote", "fork"]);
    f.git(&["config", "push.default", "upstream"]);
    let (mut app, rx) = repo.app();
    review(&mut app, &rx);
    let shown = display(&app, 120, 32);
    assert!(
        shown.contains("fork/main") && shown.contains(&other),
        "{shown}"
    );
    type_in(&mut app, "fork/main");
    apply_branch(&mut app);
    assert!(app.popup.is_none(), "{}", error(&app));
    assert_eq!(
        refs(f, &repo.origin),
        format!("{}\trefs/heads/main", repo.published)
    );
    assert_eq!(
        refs(f, &fork),
        format!("{}\trefs/heads/main", repo.rewritten)
    );
}

#[test]
fn fork_lease_follows_the_push_refspec_independently_of_the_pull_source() {
    let repo = Rewrite::new();
    let f = &repo.f;
    let fork = bare(&repo.storage, "fork");
    f.git(&["remote", "add", "fork", &fork]);
    f.git(&[
        "push",
        "fork",
        &format!("{}:refs/heads/topic", repo.published),
    ]);
    f.git(&["config", "branch.main.pushRemote", "fork"]);
    f.git(&[
        "config",
        "remote.fork.push",
        "refs/heads/main:refs/heads/topic",
    ]);
    let (mut app, rx) = repo.app();
    review(&mut app, &rx);
    let shown = screen(&app, 120);
    assert!(shown.contains("fork/topic"), "{shown}");
    type_in(&mut app, "fork/topic");
    apply_branch(&mut app);
    assert!(app.popup.is_none(), "{}", error(&app));
    assert_eq!(
        refs(f, &repo.origin),
        format!("{}\trefs/heads/main", repo.published)
    );
    assert_eq!(
        refs(f, &fork),
        format!("{}\trefs/heads/topic", repo.rewritten)
    );
    assert_eq!(f.git(&["rev-parse", "--abbrev-ref", "@{u}"]), "origin/main");
}
