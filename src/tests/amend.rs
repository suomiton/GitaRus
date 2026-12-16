use super::*;
use crate::app::Action;
use KeyCode::*;

pub(super) fn open(app: &mut App, rx: &Receiver<Msg>) {
    until(app, rx, |a| a.changes.status.is_some());
    choose_action(app, |a| matches!(a, Action::Amend));
    wait_review(app, rx);
    assert!(
        matches!(&app.popup, Some(Popup::Commit(d)) if d.amend.is_some()),
        "{}",
        screen(app, 80)
    );
}

pub(super) fn submit(app: &mut App) {
    key(app, Enter);
    let draft = app.changes.pending_commit.take().unwrap();
    let result = draft.commit(&app.repo);
    app.finish_change(draft, result);
}

#[test]
fn message_only_then_partially_staged_amend_preserve_parents_and_working_copy() {
    let f = Fixture::new();
    f.write("file", "base\n");
    let parent = f.commit_all("Base");
    f.write("file", "before\n");
    let original = f.commit_all("Subject\n\nFull body α\nLast line");
    let tree = f.git(&["rev-parse", "HEAD^{tree}"]);
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    assert!(short_screen(&app).contains(&original[..12]));
    let wide = screen(&app, 120);
    assert!(wide.contains("published") && wide.contains("Message only"));
    assert!(
        matches!(&app.popup, Some(Popup::Commit(d)) if d.message.value == "Subject\n\nFull body α\nLast line")
    );
    app.paste(" edited");
    submit(&mut app);
    assert!(app.popup.is_none());
    assert_eq!(
        f.git(&["show", "-s", "--format=%B"]),
        "Subject\n\nFull body α\nLast line edited"
    );
    assert_eq!(f.git(&["rev-parse", "HEAD^{tree}"]), tree);
    assert_eq!(f.git(&["show", "-s", "--format=%P"]), parent);
    f.write("file", "index\n");
    f.git(&["add", "file"]);
    f.write("file", "working\n");
    open(&mut app, &rx);
    assert!(screen(&app, 100).contains("Staged (1)  file"));
    submit(&mut app);
    assert_eq!(f.git(&["show", "HEAD:file"]), "index");
    assert_eq!(f.git(&["show", "-s", "--format=%P"]), parent);
    assert!(f.git(&["diff", "--cached"]).is_empty());
    assert_eq!(
        fs::read_to_string(f.root().join("file")).unwrap(),
        "working\n"
    );
}

#[test]
fn reword_an_empty_commit_without_changing_its_tree() {
    let f = Fixture::new();
    f.git(&["commit", "-qm", "Marker", "--allow-empty"]);
    let tree = f.git(&["rev-parse", "HEAD^{tree}"]);
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    app.paste(" revised");
    submit(&mut app);
    assert_eq!(f.git(&["show", "-s", "--format=%B"]), "Marker revised");
    assert_eq!(f.git(&["rev-parse", "HEAD^{tree}"]), tree);
}

#[test]
fn pending_operation_moved_head_and_changed_index_block_submission() {
    let f = Fixture::new();
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    assert!(!app.actions().iter().any(|a| matches!(a, Action::Amend)));
    f.write("file", "base");
    let original = f.commit_all("Base");
    f.write("file", "staged");
    f.git(&["add", "file"]);
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    f.write("file", "another index");
    f.git(&["add", "file"]);
    submit(&mut app);
    assert!(matches!(&app.popup, Some(Popup::Commit(d)) if d.error.is_some()));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), original);
    assert_eq!(f.git(&["show", ":file"]), "another index");

    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    let moved = f.commit_all("External");
    submit(&mut app);
    assert!(
        matches!(&app.popup, Some(Popup::Commit(d)) if d.error.is_some() && d.message.value == "Base")
    );
    assert_eq!(f.git(&["rev-parse", "HEAD"]), moved);

    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    f.write(".git/MERGE_HEAD", &format!("{original}\n"));
    submit(&mut app);
    assert!(
        matches!(&app.popup, Some(Popup::Commit(d)) if d.error.as_deref().unwrap().contains("merge"))
    );
    until(&mut app, &rx, |a| {
        a.changes.status.as_ref().unwrap().pending_merge.is_some()
    });
    assert!(!app.actions().iter().any(|a| matches!(a, Action::Amend)));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), moved);
}

#[cfg(unix)]
#[test]
fn rejected_hook_preserves_amend_draft_for_retry() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.write("a", "a");
    let oid = f.commit_all("Before");
    fs::create_dir(f.root().join("hooks")).unwrap();
    f.write(
        "hooks/pre-commit",
        "#!/bin/sh\necho 'rejected amend' >&2\nexit 1\n",
    );
    fs::set_permissions(
        f.root().join("hooks/pre-commit"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    f.git(&["config", "core.hooksPath", "hooks"]);
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    app.paste(" hook");
    submit(&mut app);
    assert!(
        matches!(&app.popup, Some(Popup::Commit(d)) if d.message.value == "Before hook" && d.error.as_deref().unwrap().contains("rejected amend"))
    );
    assert_eq!(f.git(&["rev-parse", "HEAD"]), oid);
    f.git(&["config", "core.hooksPath", "unused-hooks"]);
    app.paste(" retry");
    submit(&mut app);
    assert_eq!(f.git(&["show", "-s", "--format=%B"]), "Before hook retry");
    assert_eq!(f.git(&["show", "-s", "--format=%P"]), "");
}

#[cfg(unix)]
#[test]
fn retry_after_formatter_hook_keeps_the_message_and_reviews_the_new_index() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.write("file", "base\n");
    let oid = f.commit_all("Original");
    f.write("file", "unformatted\n");
    f.git(&["add", "file"]);
    fs::create_dir(f.root().join("hooks")).unwrap();
    for (name, script) in [
        ("pre-commit", "echo formatted > file\ngit add file"),
        ("commit-msg", "echo 'rejected message' >&2\nexit 1"),
    ] {
        let path = format!("hooks/{name}");
        f.write(&path, &format!("#!/bin/sh\n{script}\n"));
        fs::set_permissions(f.root().join(path), fs::Permissions::from_mode(0o755)).unwrap();
    }
    f.git(&["config", "core.hooksPath", "hooks"]);
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    app.paste(" edited");
    submit(&mut app);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), oid);
    assert_eq!(f.git(&["show", ":file"]), "formatted");
    let review = screen(&app, 120);
    assert!(review.contains("rejected message") && review.contains("Index changed"));
    assert!(review.contains("Original edited") && review.contains("Staged (1)  file"));
    f.git(&["config", "core.hooksPath", "unused-hooks"]);
    app.paste(" again");
    submit(&mut app);
    assert!(app.popup.is_none(), "{}", screen(&app, 120));
    assert_eq!(
        f.git(&["show", "-s", "--format=%B"]),
        "Original edited again"
    );
    assert_eq!(f.git(&["show", "HEAD:file"]), "formatted");
}

#[test]
fn amend_and_commit_label_utf8_input_correctly_in_a_latin1_repository() {
    let f = Fixture::new();
    f.git(&["config", "i18n.commitEncoding", "ISO-8859-1"]);
    fs::write(f.root().join(".git/message"), b"p\xe4\n\ncaf\xe9\n").unwrap();
    f.git(&["commit", "-q", "--allow-empty", "-F", ".git/message"]);
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    assert!(matches!(&app.popup, Some(Popup::Commit(d)) if d.message.value == "pä\n\ncafé"));
    app.paste(" 日本語");
    submit(&mut app);
    let read = || f.git(&["show", "-s", "--encoding=UTF-8", "--format=%B"]);
    assert_eq!(read(), "pä\n\ncafé 日本語");
    let detail = app
        .repo
        .detail(&Job::default(), &f.git(&["rev-parse", "HEAD"]))
        .unwrap();
    assert!(detail.text.iter().any(|s| s == "café 日本語"));
    f.write("more", "contents");
    f.git(&["add", "more"]);
    app.read_status();
    until(&mut app, &rx, |a| {
        a.changes
            .selected()
            .is_some_and(|(s, _)| *s == Side::Staged)
    });
    key(&mut app, Char('c'));
    app.paste("Hyvää päivää");
    submit(&mut app);
    assert_eq!(read(), "Hyvää päivää");
    assert_eq!(f.git(&["config", "i18n.commitEncoding"]), "ISO-8859-1");
}
