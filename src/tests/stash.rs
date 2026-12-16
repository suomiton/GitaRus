use super::*;
use crate::app::Action;
use KeyCode::*;

pub(super) fn save(app: &mut App, rx: &Receiver<Msg>) {
    choose_action(app, |a| matches!(a, Action::Stash));
    wait_review(app, rx);
    assert!(
        matches!(app.popup, Some(Popup::StashReview(..))),
        "{}",
        screen(app, 80)
    );
}

pub(super) fn list(app: &mut App, rx: &Receiver<Msg>) {
    choose_action(app, |a| matches!(a, Action::Stashes));
    wait_review(app, rx);
    assert!(
        matches!(app.popup, Some(Popup::Stashes(_))),
        "{}",
        screen(app, 80)
    );
}

pub(super) fn submit(app: &mut App) {
    key(app, Enter);
    let op = app
        .changes
        .pending_stash
        .take()
        .expect("expected reviewed stash action");
    app.finish_stash(op.run(&app.repo));
}

#[test]
fn preview_both_versions_include_untracked_and_pop() {
    let f = Fixture::new();
    f.write("file", "original\n");
    f.commit_all("Base");
    f.write("file", "in index\n");
    f.git(&["add", "file"]);
    f.write("file", "on disk\n");
    fs::create_dir(f.root().join("new")).unwrap();
    f.write("new/a [1]", "new content\n");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    list(&mut app, &rx);
    assert!(short_screen(&app).contains("No stashes"));
    key(&mut app, Esc);
    save(&mut app, &rx);
    assert!(screen(&app, 120).contains("Staged") && screen(&app, 120).contains("Unstaged"));
    assert!(!screen(&app, 120).contains("new/a"));
    app.paste("work in progress");
    key(&mut app, Tab);
    wait_review(&mut app, &rx);
    assert!(screen(&app, 120).contains("Untracked") && screen(&app, 120).contains("new/a [1]"));
    submit(&mut app);
    assert!(app.popup.is_none(), "{}", screen(&app, 80));
    assert_eq!(f.git(&["status", "--short"]), "");
    assert_eq!(f.git(&["show", "stash@{0}^2:file"]), "in index");
    list(&mut app, &rx);
    assert!(screen(&app, 100).contains("work in progress"));
    key(&mut app, Enter);
    until(
        &mut app,
        &rx,
        |a| matches!(&a.popup, Some(Popup::Stashes(s)) if s.files.is_some()),
    );
    for patch in ["+in index", "+on disk", "+new content"] {
        key(&mut app, Enter);
        until(
            &mut app,
            &rx,
            |a| matches!(&a.popup, Some(Popup::Stashes(s)) if s.patch.is_some() && matches!(s.page, crate::app::stashes::Page::Patch)),
        );
        assert!(screen(&app, 72).contains(patch));
        key(&mut app, Esc);
        key(&mut app, Down);
    }
    key(&mut app, Esc);
    key(&mut app, F(1));
    key(&mut app, Down);
    key(&mut app, Down);
    assert!(short_screen(&app).contains("▸ Pop stash"));
    key(&mut app, Enter);
    wait_review(&mut app, &rx);
    assert!(screen(&app, 80).contains("remove this stash on success"));
    submit(&mut app);
    assert_eq!(f.git(&["stash", "list"]), "");
    assert_eq!(
        fs::read_to_string(f.root().join("file")).unwrap(),
        "on disk\n"
    );
    assert_eq!(
        fs::read_to_string(f.root().join("new/a [1]")).unwrap(),
        "new content\n"
    );
}

#[test]
fn apply_keeps_stash_and_only_confirmed_drop_removes_it() {
    let f = Fixture::new();
    f.write("a", "base");
    f.commit_all("Base");
    f.write("a", "edit");
    f.write("local", "private");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    save(&mut app, &rx);
    submit(&mut app);
    assert_eq!(f.git(&["status", "--short"]), "?? local");
    let oid = f.git(&["rev-parse", "refs/stash"]);
    list(&mut app, &rx);
    key(&mut app, Char('a'));
    wait_review(&mut app, &rx);
    submit(&mut app);
    assert_eq!(fs::read_to_string(f.root().join("a")).unwrap(), "edit");
    assert_eq!(f.git(&["rev-parse", "refs/stash"]), oid);
    list(&mut app, &rx);
    key(&mut app, Char('d'));
    wait_review(&mut app, &rx);
    assert!(short_screen(&app).contains("Permanently remove"));
    key(&mut app, Esc);
    wait_review(&mut app, &rx);
    assert_eq!(f.git(&["rev-parse", "refs/stash"]), oid);
    key(&mut app, Char('d'));
    wait_review(&mut app, &rx);
    submit(&mut app);
    assert_eq!(f.git(&["stash", "list"]), "");
    assert_eq!(fs::read_to_string(f.root().join("a")).unwrap(), "edit");
}

#[test]
fn rejects_stale_files_or_renumbered_stash_and_cancels_reads() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.write("file", "first");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    choose_action(&mut app, |a| matches!(a, Action::Stash));
    key(&mut app, Esc);
    assert!(app.popup.is_none());
    save(&mut app, &rx);
    f.write("file", "other");
    submit(&mut app);
    assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
    assert!(f.git(&["stash", "list"]).is_empty());
    key(&mut app, Esc);
    f.git(&["stash", "push", "-m", "original"]);
    for code in ['a', 'p', 'd'] {
        list(&mut app, &rx);
        key(&mut app, Char(code));
        wait_review(&mut app, &rx);
        f.write("file", &code.to_string());
        f.git(&["stash", "push", "-m", "external"]);
        let before = f.git(&["stash", "list", "--format=%H"]);
        submit(&mut app);
        assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
        assert_eq!(f.git(&["stash", "list", "--format=%H"]), before);
        assert_eq!(f.git(&["status", "--short"]), "");
        key(&mut app, Esc);
    }
}

#[test]
fn conflicting_pop_keeps_the_stash_and_refreshes_conflicts() {
    let f = Fixture::new();
    f.write("file", "base\n");
    f.commit_all("Base");
    f.write("file", "stashed\n");
    f.git(&["stash", "push"]);
    let oid = f.git(&["rev-parse", "refs/stash"]);
    f.write("file", "committed\n");
    f.commit_all("Diverge");
    let (mut app, rx) = f.app();
    list(&mut app, &rx);
    key(&mut app, Char('p'));
    wait_review(&mut app, &rx);
    submit(&mut app);
    assert!(screen(&app, 100).contains("Stash kept"));
    key(&mut app, Esc);
    until(&mut app, &rx, |a| {
        a.changes
            .selected()
            .is_some_and(|(s, _)| *s == Side::Conflicted)
    });
    assert!(screen(&app, 80).contains("Conflicted"));
    assert_eq!(f.git(&["rev-parse", "refs/stash"]), oid);
    assert!(!f.git(&["ls-files", "-u"]).is_empty());
}

#[test]
fn save_never_removes_an_obstructing_directory_even_if_created_after_review() {
    let f = Fixture::new();
    f.write("f", "base");
    f.write(".gitignore", "*.ignored\n");
    f.commit_all("Base");
    fs::remove_file(f.root().join("f")).unwrap();
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    save(&mut app, &rx);
    fs::create_dir(f.root().join("f")).unwrap();
    f.write("f/precious", "new");
    f.write("f/also.ignored", "ignored");
    submit(&mut app);
    assert!(screen(&app, 120).contains("could delete the directory f"));
    key(&mut app, Esc);
    choose_action(&mut app, |a| matches!(a, Action::Stash));
    wait_review(&mut app, &rx);
    assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
    assert_eq!(f.git(&["stash", "list"]), "");
    assert_eq!(f.git(&["show", ":f"]), "base");
    assert_eq!(
        fs::read_to_string(f.root().join("f/precious")).unwrap(),
        "new"
    );
    assert_eq!(
        fs::read_to_string(f.root().join("f/also.ignored")).unwrap(),
        "ignored"
    );
}

#[test]
fn save_never_removes_a_file_that_replaced_a_parent_directory() {
    let f = Fixture::new();
    fs::create_dir(f.root().join("dir")).unwrap();
    f.write("dir/child", "base");
    f.commit_all("Base");
    fs::rename(f.root().join("dir"), f.root().join("moved")).unwrap();
    f.write("dir", "private");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    choose_action(&mut app, |a| matches!(a, Action::Stash));
    wait_review(&mut app, &rx);
    assert!(screen(&app, 120).contains("blocks dir/child"));
    assert_eq!(fs::read_to_string(f.root().join("dir")).unwrap(), "private");
    assert_eq!(f.git(&["stash", "list"]), "");
}

fn with_submodule() -> Fixture {
    let sub = Fixture::new();
    sub.write("inside", "base");
    sub.commit_all("Submodule base");
    let f = Fixture::new();
    f.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        sub.root().to_str().unwrap(),
        "sub",
    ]);
    f.write("outside", "base");
    f.commit_all("Base");
    f.write("sub/inside", "submodule edits");
    f
}

#[test]
fn save_apply_and_pop_leave_a_dirty_submodule_alone() {
    for verb in ['a', 'p'] {
        let f = with_submodule();
        f.write("outside", "superproject edits");
        let (mut app, rx) = f.app();
        until(&mut app, &rx, |a| a.changes.status.is_some());
        save(&mut app, &rx);
        let Some(Popup::StashReview(op, _)) = &app.popup else {
            unreachable!()
        };
        assert!(
            matches!(op.as_ref(), crate::stash::Operation::Save {work, ..} if work.len() == 1 && work.row(0).1.path == Path::new("outside"))
        );
        submit(&mut app);
        assert_eq!(
            fs::read_to_string(f.root().join("outside")).unwrap(),
            "base"
        );
        list(&mut app, &rx);
        key(&mut app, Char(verb));
        wait_review(&mut app, &rx);
        submit(&mut app);
        assert!(app.popup.is_none(), "{}", screen(&app, 120));
        assert_eq!(
            fs::read_to_string(f.root().join("outside")).unwrap(),
            "superproject edits"
        );
        assert_eq!(
            fs::read_to_string(f.root().join("sub/inside")).unwrap(),
            "submodule edits"
        );
        assert_eq!(f.git(&["stash", "list"]).is_empty(), verb == 'p');
    }
}

#[test]
fn successful_git_exit_without_a_new_stash_is_not_reported_as_saved() {
    let f = with_submodule();
    f.write("outside", "earlier changes");
    f.git(&["stash", "push"]);
    let old = f.git(&["rev-parse", "refs/stash"]);
    f.git(&[
        "-C",
        "sub",
        "-c",
        "user.name=Author",
        "-c",
        "user.email=a@example.test",
        "-c",
        "commit.gpgSign=false",
        "commit",
        "-qam",
        "Next",
    ]);
    f.git(&["add", "sub"]);
    let index = f.git(&["ls-files", "--stage"]);
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    save(&mut app, &rx);
    submit(&mut app);
    assert!(screen(&app, 120).contains("no new stash"));
    assert_ne!(app.notice.as_deref(), Some("Stashed changes"));
    assert_eq!(f.git(&["rev-parse", "refs/stash"]), old);
    assert_eq!(f.git(&["ls-files", "--stage"]), index);
}

#[test]
fn untracked_collisions_block_apply_and_pop_before_any_tracked_changes() {
    for verb in ['a', 'p'] {
        let f = Fixture::new();
        f.write("tracked", "base");
        f.commit_all("Base");
        f.write("tracked", "staged");
        f.git(&["add", "tracked"]);
        f.write("tracked", "unstaged");
        fs::create_dir(f.root().join("nested")).unwrap();
        f.write("nested/new [file]", "stashed copy");
        f.git(&["stash", "push", "-u"]);
        let stash = f.git(&["rev-parse", "refs/stash"]);
        let (mut app, rx) = f.app();
        list(&mut app, &rx);
        key(&mut app, Char(verb));
        wait_review(&mut app, &rx);
        assert!(matches!(app.popup, Some(Popup::StashReview(..))));
        fs::create_dir_all(f.root().join("nested")).unwrap();
        f.write("nested/new [file]", "local copy");
        submit(&mut app);
        assert!(screen(&app, 120).contains("nested/new [file]"));
        assert!(!screen(&app, 120).contains("conflict"));
        key(&mut app, Esc);
        list(&mut app, &rx);
        key(&mut app, Char(verb));
        wait_review(&mut app, &rx);
        assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
        assert_eq!(f.git(&["rev-parse", "refs/stash"]), stash);
        assert_eq!(f.git(&["show", ":tracked"]), "base");
        assert_eq!(
            fs::read_to_string(f.root().join("tracked")).unwrap(),
            "base"
        );
        assert_eq!(
            fs::read_to_string(f.root().join("nested/new [file]")).unwrap(),
            "local copy"
        );
        fs::rename(f.root().join("nested"), f.root().join("backup")).unwrap();
        key(&mut app, Esc);
        list(&mut app, &rx);
        key(&mut app, Char(verb));
        wait_review(&mut app, &rx);
        submit(&mut app);
        assert!(app.popup.is_none(), "{}", screen(&app, 120));
        assert_eq!(f.git(&["show", ":tracked"]), "staged");
        assert_eq!(
            fs::read_to_string(f.root().join("tracked")).unwrap(),
            "unstaged"
        );
        assert_eq!(
            fs::read_to_string(f.root().join("nested/new [file]")).unwrap(),
            "stashed copy"
        );
        assert_eq!(f.git(&["stash", "list"]).is_empty(), verb == 'p');
    }
}

#[test]
fn cached_removal_lists_and_rechecks_the_working_copy_reset_by_git() {
    let f = Fixture::new();
    f.write("c", "base");
    f.commit_all("Base");
    f.git(&["rm", "--cached", "c"]);
    f.write("c", "untracked contents");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    save(&mut app, &rx);
    let review = screen(&app, 120);
    assert!(review.contains("reset to HEAD"));
    assert!(
        review
            .lines()
            .any(|l| l.contains("Replaced") && l.contains("?  c"))
    );
    f.write("c", "newer contents");
    submit(&mut app);
    assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
    assert!(f.git(&["stash", "list"]).is_empty());
    key(&mut app, Esc);
    save(&mut app, &rx);
    submit(&mut app);
    assert_eq!(f.git(&["show", "stash@{0}:c"]), "newer contents");
    assert_eq!(fs::read_to_string(f.root().join("c")).unwrap(), "base");
    list(&mut app, &rx);
    key(&mut app, Char('p'));
    wait_review(&mut app, &rx);
    submit(&mut app);
    assert!(f.git(&["ls-files", "--", "c"]).is_empty());
    assert_eq!(
        fs::read_to_string(f.root().join("c")).unwrap(),
        "newer contents"
    );
}

#[test]
fn an_embedded_repo_replacing_a_tracked_file_is_not_a_dirty_submodule() {
    let f = Fixture::new();
    f.write("f", "base");
    f.write("other", "base");
    f.commit_all("Base");
    fs::remove_file(f.root().join("f")).unwrap();
    f.git(&["init", "-qb", "main", "f"]);
    f.git(&[
        "-C",
        "f",
        "-c",
        "user.name=Author",
        "-c",
        "user.email=a@example.test",
        "-c",
        "commit.gpgSign=false",
        "commit",
        "-qm",
        "root",
        "--allow-empty",
    ]);
    f.write("f/precious", "private");
    f.write("other", "modification");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    choose_action(&mut app, |a| matches!(a, Action::Stash));
    wait_review(&mut app, &rx);
    assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
    assert_eq!(
        fs::read_to_string(f.root().join("f/precious")).unwrap(),
        "private"
    );
    assert_eq!(f.git(&["stash", "list"]), "");
}
