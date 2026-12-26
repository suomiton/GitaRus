use super::*;
use crate::app::Action;
use KeyCode::*;

pub(super) fn history(app: &mut App, rx: &Receiver<Msg>) {
    while app.view != View::History {
        key(app, Tab);
    }
    until(app, rx, |a| a.history.active().selected().is_some());
}

pub(super) fn create(app: &mut App, rx: &Receiver<Msg>, name: &str, message: &str) {
    choose_action(app, |a| matches!(a, Action::CreateTag(_)));
    remotes::submit(app, rx, &[name, message]);
}

pub(super) fn list(app: &mut App, rx: &Receiver<Msg>, name: &str) {
    choose_action(app, |a| matches!(a, Action::Tags));
    wait_review(app, rx);
    let Some(Popup::Tags(state)) = &mut app.popup else {
        panic!("expected the tags");
    };
    state.index = state.entries.iter().position(|t| t.name() == name).unwrap();
}

// Open the tag's menu and pick a remote for the chosen command.
pub(super) fn on_remote(app: &mut App, rx: &Receiver<Msg>, title: &str, remote: &str) {
    key(app, F(1));
    while !screen(app, 100).contains(&format!("▸ {title}")) {
        key(app, Down);
    }
    key(app, Enter);
    wait_review(app, rx);
    app.paste(remote);
    key(app, Enter);
    wait_review(app, rx);
}

#[test]
fn both_kinds_are_created_inspected_and_deleted_locally() {
    let f = Fixture::new();
    f.write("file", "base");
    let first = f.commit_all("First");
    f.write("file", "next");
    let second = f.commit_all("Second");
    f.git(&["config", "tag.gpgSign", "true"]);
    // A branch with the same name must never be touched.
    f.git(&["branch", "v1", &first]);
    let (mut app, rx) = f.app();
    history(&mut app, &rx);
    create(&mut app, &rx, "v1", "");
    assert!(screen(&app, 100).contains("Create lightweight tag"));
    key(&mut app, Esc);
    assert!(f.git(&["tag"]).is_empty());
    create(&mut app, &rx, "v1", "");
    apply_branch(&mut app);
    assert!(app.popup.is_none(), "{}", error(&app));
    assert_eq!(f.git(&["cat-file", "-t", "refs/tags/v1"]), "commit");
    assert_eq!(f.git(&["rev-parse", "refs/tags/v1"]), second);
    until(&mut app, &rx, |a| {
        a.history
            .active()
            .selected()
            .is_some_and(|c| c.refs.contains("tag: v1"))
    });
    assert!(screen(&app, 140).contains("v1"));

    create(&mut app, &rx, "v1", "");
    assert!(error(&app).contains("already exists"));
    key(&mut app, Esc);
    for bad in ["", "-d", "a..b", "with space"] {
        create(&mut app, &rx, bad, "");
        assert!(error(&app).contains("valid tag name"), "{bad}");
        key(&mut app, Esc);
    }
    f.git(&["config", "tag.gpgSign", "false"]);
    key(&mut app, Down);
    let message = "Release notes\n\n#12 fixed\nLast line";
    create(&mut app, &rx, "v2", message);
    let review = screen(&app, 100);
    assert!(review.contains("Create annotated tag") && review.contains("#12 fixed"));
    apply_branch(&mut app);
    assert_eq!(f.git(&["cat-file", "-t", "refs/tags/v2"]), "tag");
    assert_eq!(f.git(&["rev-parse", "refs/tags/v2^{commit}"]), first);
    assert_eq!(
        f.git(&["tag", "-l", "--format=%(contents)", "v2"]).trim(),
        message
    );

    list(&mut app, &rx, "v2");
    let shown = screen(&app, 120);
    assert!(shown.contains("annotated") && shown.contains("lightweight"));
    key(&mut app, Enter);
    wait_review(&mut app, &rx);
    let object = f.git(&["rev-parse", "refs/tags/v2"]);
    let detail = display(&app, 120, 30);
    for text in ["refs/tags/v2", &object, &first, "An Author", "#12 fixed"] {
        assert!(detail.contains(text), "{text}\n{detail}");
    }
    key(&mut app, Char('g'));
    until(&mut app, &rx, |a| {
        a.history.active().selected().is_some_and(|c| c.id == first)
    });
    assert!(app.view == View::History && app.popup.is_none());

    list(&mut app, &rx, "v1");
    key(&mut app, Char('d'));
    wait_review(&mut app, &rx);
    assert!(screen(&app, 100).contains("Copies on remotes stay."));
    // The tag moved after the review.
    f.git(&["tag", "-f", "v1", &first]);
    apply_branch(&mut app);
    assert!(error(&app).contains("changed"));
    assert_eq!(f.git(&["rev-parse", "refs/tags/v1"]), first);
    key(&mut app, Esc);
    list(&mut app, &rx, "v1");
    key(&mut app, Char('d'));
    wait_review(&mut app, &rx);
    apply_branch(&mut app);
    assert_eq!(f.git(&["tag"]), "v2");
    assert_eq!(f.git(&["rev-parse", "refs/heads/v1"]), first);
}

#[test]
fn long_tag_messages_scroll_by_wrapped_rows() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    let words: Vec<_> = (0..200).map(|i| format!("word{i:03}")).collect();
    f.git(&["tag", "-a", "long", "-m", &words.join(" ")]);
    let (mut app, rx) = f.app();
    history(&mut app, &rx);
    list(&mut app, &rx, "long");
    key(&mut app, Enter);
    wait_review(&mut app, &rx);
    let mut seen = String::new();
    for _ in 0..60 {
        seen += &display(&app, 60, 10);
        key(&mut app, Down);
    }
    for word in &words {
        assert!(seen.contains(word), "{word} was never shown");
    }
    // Up responds at once after overshooting the end.
    let end = display(&app, 60, 10);
    assert!(end.contains("Target"), "{end}");
    key(&mut app, Up);
    assert_ne!(display(&app, 60, 10), end);
    key(&mut app, Esc);
    assert!(matches!(&app.popup, Some(Popup::Tags(t)) if t.detail.is_none()));
}

#[test]
fn a_push_sends_one_tag_and_a_remote_deletion_is_leased() {
    let f = Fixture::new();
    f.write("file", "base");
    let base = f.commit_all("Base");
    let storage = tempdir().unwrap();
    let origin = bare(&storage, "origin");
    f.git(&["remote", "add", "origin", &origin]);
    // Neither setting may add refs to the push.
    f.git(&["config", "push.followTags", "true"]);
    f.git(&["config", "remote.origin.push", "refs/heads/*:refs/heads/*"]);
    f.git(&["branch", "v1"]);
    f.git(&["tag", "-a", "v1", "-m", "One"]);
    f.git(&["tag", "-a", "v2", "-m", "Two"]);
    let object = f.git(&["rev-parse", "refs/tags/v1"]);
    let (mut app, rx) = f.app();
    history(&mut app, &rx);
    list(&mut app, &rx, "v1");
    on_remote(&mut app, &rx, "Push tag", "origin");
    let review = screen(&app, 140);
    assert!(review.contains("refs/tags/v1 to origin") && review.contains(&origin));
    apply_branch(&mut app);
    assert!(app.popup.is_none(), "{}", error(&app));
    assert_eq!(refs(&f, &origin), format!("{object}\trefs/tags/v1"));
    f.git(&[
        "push",
        "-q",
        "--no-follow-tags",
        "origin",
        "refs/heads/v1:refs/heads/v1",
    ]);

    list(&mut app, &rx, "v1");
    on_remote(&mut app, &rx, "Delete tag on a remote", "origin");
    key(&mut app, Enter);
    assert!(app.pending_branch.is_none() && error(&app).contains("full remote/tag name"));
    app.paste("origin/v1");
    // Someone replaced the tag after the review.
    f.git(&[
        "push",
        "-qf",
        "--no-follow-tags",
        "origin",
        &format!("{base}:refs/tags/v1"),
    ]);
    apply_branch(&mut app);
    let message = error(&app);
    assert!(message.contains("Git refused the deletion"), "{message}");
    assert!(refs(&f, &origin).contains(&format!("{base}\trefs/tags/v1")));
    f.git(&[
        "push",
        "-qf",
        "--no-follow-tags",
        "origin",
        "refs/tags/v1:refs/tags/v1",
    ]);
    apply_branch(&mut app);
    assert!(app.popup.is_none(), "{}", error(&app));
    assert_eq!(refs(&f, &origin), format!("{base}\trefs/heads/v1"));
    assert_eq!(f.git(&["rev-parse", "refs/tags/v1"]), object);
}

#[test]
fn a_partial_failure_across_push_urls_is_not_reported_as_unchanged() {
    let f = Fixture::new();
    f.write("file", "base");
    let base = f.commit_all("Base");
    let storage = tempdir().unwrap();
    let (first, second) = (bare(&storage, "first"), bare(&storage, "second"));
    f.git(&["remote", "add", "origin", &first]);
    for url in [&first, &second] {
        f.git(&["remote", "set-url", "--add", "--push", "origin", url]);
    }
    f.git(&["tag", "-a", "v1", "-m", "One"]);
    f.git(&["push", "-q", &first, "refs/tags/v1"]);
    f.git(&["push", "-q", &second, &format!("{base}:refs/tags/v1")]);
    let (mut app, rx) = f.app();
    history(&mut app, &rx);
    list(&mut app, &rx, "v1");
    on_remote(&mut app, &rx, "Delete tag on a remote", "origin");
    let review = display(&app, 140, 30);
    assert!(review.contains(&first) && review.contains(&second));
    assert!(review.contains("2 destinations separately"));
    app.paste("origin/v1");
    apply_branch(&mut app);
    // Git deleted the matching tag and kept the other one.
    assert!(refs(&f, &first).is_empty() && refs(&f, &second).contains(&base));
    let message = error(&app);
    assert!(message.contains("at least one destination"), "{message}");
    assert!(message.contains("Others may have deleted"), "{message}");
    key(&mut app, Esc);

    // The same applies to a push that one destination rejects.
    list(&mut app, &rx, "v1");
    on_remote(&mut app, &rx, "Push tag", "origin");
    apply_branch(&mut app);
    let message = error(&app);
    assert!(message.contains("Others may have received"), "{message}");
    assert!(!refs(&f, &first).is_empty());
}
