use super::*;

#[test]
fn switches_picks_and_reverts_leave_ignored_work_untouched() {
    for title in [
        "Check out this commit",
        "Create branch here",
        "Cherry-pick onto current branch",
        "Revert this commit",
    ] {
        let f = Fixture::new();
        f.write(".gitignore", "secrets/\n");
        f.commit_all("Ignore secrets");
        fs::create_dir(f.root().join("secrets")).unwrap();
        f.write("secrets/local key", "tracked");
        f.git(&["add", "-f", "secrets/local key"]);
        let added = f.commit_all("Track the file");
        f.git(&["rm", "secrets/local key"]);
        let removed = f.commit_all("Remove it");
        let (mut app, rx) = history(&f);
        if title != "Revert this commit" {
            select(&mut app, &rx, &added);
        }
        // An unrelated ignored sibling must not block the review.
        fs::create_dir_all(f.root().join("secrets")).unwrap();
        f.write("secrets/sibling", "other");
        open(&mut app, &rx, title);
        if title == "Create branch here" {
            type_in(&mut app, "new");
        }
        f.write("secrets/local key", "private work");
        apply_branch(&mut app);
        assert!(app.view == View::History);
        assert!(app.popup.is_some(), "{title}");
        assert_eq!(f.git(&["rev-parse", "HEAD"]), removed, "{title}");
        assert_eq!(f.git(&["branch", "--show-current"]), "main");
        assert_eq!(f.git(&["branch", "--list", "new"]), "");
        assert_eq!(f.git(&["status", "--short"]), "");
        assert_eq!(
            fs::read_to_string(f.root().join("secrets/local key")).unwrap(),
            "private work",
            "{title}"
        );
        assert!(
            app.repo
                .pending_sequence(&Job::default())
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn shallow_boundary_is_not_a_root_commit() {
    let source = Fixture::new();
    source.write("file", "before");
    source.write("untouched", "important");
    source.commit_all("First");
    source.write("file", "after");
    let tip = source.commit_all("Edit one file");
    let f = Fixture(tempdir().unwrap());
    f.git(&[
        "clone",
        "-q",
        "--no-local",
        "--depth=1",
        source.root().to_str().unwrap(),
        ".",
    ]);
    assert_eq!(f.git(&["rev-parse", "--is-shallow-repository"]), "true");
    let (mut app, rx) = history(&f);
    for title in ["Revert this commit", "Cherry-pick onto current branch"] {
        review(&mut app, &rx, title);
        assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("shallow")));
        key(&mut app, Esc);
    }
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(f.git(&["status", "--short"]), "");
    assert_eq!(f.git(&["show", ":untouched"]), "important");
    let (mut app, rx) = history(&source);
    key(&mut app, Down);
    open(&mut app, &rx, "Revert this commit");
}

#[test]
fn leaving_unreferenced_detached_work_warns_and_rechecks_at_execution() {
    let f = Fixture::new();
    f.write("file", "base");
    let base = f.commit_all("Base");
    f.git(&["switch", "--detach"]);
    f.write("file", "new");
    let orphan = f.commit_all("Detached work");
    let (mut app, rx) = history(&f);
    select(&mut app, &rx, &base);
    for title in ["Check out this commit", "Create branch here"] {
        open(&mut app, &rx, title);
        let preview = short_screen(&app);
        assert!(
            preview.contains("No branch holds") && preview.contains(&orphan[..10]),
            "{preview}"
        );
        key(&mut app, Esc);
    }
    f.git(&["branch", "keep"]);
    open(&mut app, &rx, "Check out this commit");
    assert!(!screen(&app, 120).contains("No branch holds"));
    f.git(&["branch", "-D", "keep"]);
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("changed")));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), orphan);
}

#[test]
fn empty_revert_does_not_prompt_commit_or_leave_recovery_state() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.write("file", "edit");
    let change = f.commit_all("Edit");
    f.git(&["revert", "--no-edit", "HEAD"]);
    let tip = f.git(&["rev-parse", "HEAD"]);
    let (mut app, rx) = history(&f);
    select(&mut app, &rx, &change);
    open(&mut app, &rx, "Revert this commit");
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("Nothing to revert")));
    assert!(app.view == View::History);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    assert_eq!(f.git(&["status", "--short"]), "");
    assert!(
        app.repo
            .pending_sequence(&Job::default())
            .unwrap()
            .is_none()
    );
}
