use super::*;
use KeyCode::*;

// Inspect the file list at the parent of HEAD, through the same keys as History.
fn parent_files(f: &Fixture) -> (App, Receiver<Msg>) {
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    until(&mut app, &rx, |a| {
        a.history.graph.done && a.changes.status.is_some()
    });
    key(&mut app, Down);
    assert_eq!(
        app.history.active().selected().unwrap().id,
        f.git(&["rev-parse", "HEAD^"])
    );
    key(&mut app, Enter);
    if app.view == View::History {
        key(&mut app, Enter);
    }
    until(&mut app, &rx, |a| a.files.entries.is_some());
    (app, rx)
}

fn review(app: &mut App, rx: &Receiver<Msg>) {
    key(app, F(1));
    type_in(app, "restore");
    key(app, Enter);
    wait_review(app, rx);
    assert!(
        matches!(app.popup, Some(Popup::Restore(..))),
        "{}",
        screen(app, 120)
    );
}

fn confirm(app: &mut App, rx: &Receiver<Msg>) {
    key(app, Enter);
    until(app, rx, |a| !a.changes.index_busy);
}

#[test]
fn finder_to_file_history_restores_without_details_and_refreshes_the_saved_preview() {
    let f = Fixture::new();
    f.write("file", "first\n");
    let first = f.commit_all("Base");
    f.write("file", "committed\n");
    f.commit_all("Second");
    f.write("file", "local draft\n");
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    key(&mut app, Char('d'));
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.preview.patch.is_some());
    assert!(screen(&app, 120).contains("+local draft"));
    key(&mut app, F(1));
    app.paste("find file");
    key(&mut app, Enter);
    wait_review(&mut app, &rx);
    key(&mut app, Enter);
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.history.active().done);
    key(&mut app, Down);
    assert_eq!(app.history.active().selected().unwrap().id, first);
    review(&mut app, &rx);
    confirm(&mut app, &rx);
    key(&mut app, Esc);
    assert!(app.view == View::Changes && app.mode().is_none());
    until(&mut app, &rx, |a| a.preview.patch.is_some());
    let changes = screen(&app, 120);
    assert!(
        changes.contains("+first") && !changes.contains("local draft"),
        "{changes}"
    );
    assert_eq!(f.git(&["show", ":file"]), "committed");
}

#[test]
fn restoring_a_literal_path_previews_the_loss_and_preserves_partial_staging() {
    let f = Fixture::new();
    let file = "report [1].txt";
    f.write(file, "original without newline");
    let source = f.commit_all("Original");
    f.write(file, "committed\n");
    f.write("report 1.txt", "sibling\n");
    let head = f.commit_all("Next");
    f.write(file, "staged\n");
    f.git(&["add", "-A"]);
    f.write(file, "draft on disk\n");
    f.write("report 1.txt", "unrelated draft\n");
    let index = f.git(&["ls-files", "--stage"]);
    let (mut app, rx) = parent_files(&f);
    review(&mut app, &rx);
    let shown = display(&app, 120, 32);
    for text in [
        file,
        &source[..8],
        "draft on disk",
        "original without newline",
    ] {
        assert!(shown.contains(text), "{text}\n{shown}");
    }
    key(&mut app, Esc);
    assert_eq!(
        fs::read_to_string(f.root().join(file)).unwrap(),
        "draft on disk\n"
    );
    review(&mut app, &rx);
    confirm(&mut app, &rx);
    assert!(error(&app).is_empty(), "{}", screen(&app, 120));
    assert_eq!(
        fs::read(f.root().join(file)).unwrap(),
        b"original without newline"
    );
    assert_eq!(
        fs::read(f.root().join("report 1.txt")).unwrap(),
        b"unrelated draft\n"
    );
    assert_eq!(f.git(&["ls-files", "--stage"]), index);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), head);
}

#[test]
fn a_same_length_edit_after_preview_blocks_the_restore() {
    let f = Fixture::new();
    f.write("file", "before\n");
    f.commit_all("Base");
    f.write("file", "after\n");
    f.commit_all("Next");
    f.write("file", "draft one\n");
    let (mut app, rx) = parent_files(&f);
    review(&mut app, &rx);
    f.write("file", "draft two\n");
    confirm(&mut app, &rx);
    assert!(!error(&app).is_empty(), "{}", screen(&app, 120));
    assert_eq!(fs::read(f.root().join("file")).unwrap(), b"draft two\n");
    assert_eq!(f.git(&["show", ":file"]), "after");
}

#[test]
fn a_deleted_file_can_be_recreated_but_a_new_file_at_that_path_is_protected() {
    let f = Fixture::new();
    f.write("missing", "previous contents\n");
    f.commit_all("Original");
    f.git(&["rm", "missing"]);
    f.commit_all("Deleted");
    for collision in [false, true] {
        let (mut app, rx) = parent_files(&f);
        review(&mut app, &rx);
        if collision {
            f.write("missing", "new work\n");
        }
        confirm(&mut app, &rx);
        assert_eq!(!error(&app).is_empty(), collision, "{}", screen(&app, 120));
        let expected = if collision {
            "new work\n"
        } else {
            "previous contents\n"
        };
        assert_eq!(
            fs::read_to_string(f.root().join("missing")).unwrap(),
            expected
        );
        assert_eq!(f.git(&["status", "--short"]), "?? missing");
        fs::remove_file(f.root().join("missing")).unwrap();
    }
}

#[test]
fn restoring_from_a_deletion_uses_the_parent_and_preserves_binary_bytes() {
    let f = Fixture::new();
    fs::create_dir(f.root().join("assets")).unwrap();
    let path = "assets/data.bin";
    let bytes = b"\0\xff\x01\x80\n";
    fs::write(f.root().join(path), bytes).unwrap();
    let source = f.commit_all("Add asset");
    f.git(&["rm", path]);
    let head = f.commit_all("Remove asset");
    let (mut app, rx) = f.app();
    tags::history(&mut app, &rx);
    key(&mut app, Enter);
    if app.view == View::History {
        key(&mut app, Enter);
    }
    until(&mut app, &rx, |a| a.current_file().is_some());
    review(&mut app, &rx);
    let shown = screen(&app, 120);
    assert!(
        shown.contains(&source[..8]) && shown.contains("Binary"),
        "{shown}"
    );
    confirm(&mut app, &rx);
    assert!(error(&app).is_empty(), "{}", screen(&app, 120));
    assert_eq!(fs::read(f.root().join(path)).unwrap(), bytes);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), head);
    assert!(f.git(&["ls-files"]).is_empty());
}

#[cfg(unix)]
#[test]
fn restoring_an_executable_over_a_symlink_leaves_the_link_target_alone() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let f = Fixture::new();
    f.git(&["config", "core.filemode", "true"]);
    f.git(&["config", "core.symlinks", "true"]);
    let name = "tool";
    let file = f.root().join(name);
    f.write(name, "#!/bin/sh\nexit 0\n");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    f.commit_all("Executable");
    fs::remove_file(&file).unwrap();
    f.write("target", "keep this\n");
    symlink("target", &file).unwrap();
    f.commit_all("Link");
    let index = f.git(&["ls-files", "--stage"]);
    let (mut app, rx) = parent_files(&f);
    review(&mut app, &rx);
    confirm(&mut app, &rx);
    assert!(error(&app).is_empty(), "{}", screen(&app, 120));
    let meta = file.symlink_metadata().unwrap();
    assert!(meta.is_file() && meta.permissions().mode() & 0o100 != 0);
    assert_eq!(fs::read(&file).unwrap(), b"#!/bin/sh\nexit 0\n");
    assert_eq!(fs::read(f.root().join("target")).unwrap(), b"keep this\n");
    assert_eq!(f.git(&["ls-files", "--stage"]), index);
}

#[test]
fn restore_uses_checkout_line_endings_without_converting_the_staged_blob() {
    let f = Fixture::new();
    f.write(".gitattributes", "notes text eol=crlf\n");
    f.commit_all("Attributes");
    f.write("notes", "first\r\nline\r\n");
    f.commit_all("Previous");
    f.write("notes", "changed\r\n");
    f.commit_all("Current");
    let (mut app, rx) = parent_files(&f);
    review(&mut app, &rx);
    confirm(&mut app, &rx);
    assert!(error(&app).is_empty(), "{}", screen(&app, 120));
    assert_eq!(
        fs::read(f.root().join("notes")).unwrap(),
        b"first\r\nline\r\n"
    );
    assert_eq!(
        f.git(&["rev-parse", ":notes"]),
        f.git(&["rev-parse", "HEAD:notes"])
    );
}

#[cfg(unix)]
#[test]
fn restore_rechecks_parent_directories_before_writing() {
    let f = Fixture::new();
    let outside = tempdir().unwrap();
    fs::create_dir(f.root().join("sub")).unwrap();
    f.write("sub/file", "old\n");
    f.commit_all("Base");
    f.write("sub/file", "current\n");
    f.commit_all("Next");
    let (mut app, rx) = parent_files(&f);
    review(&mut app, &rx);
    fs::rename(f.root().join("sub"), outside.path().join("moved")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("moved"), f.root().join("sub")).unwrap();
    confirm(&mut app, &rx);
    assert!(!error(&app).is_empty(), "{}", screen(&app, 120));
    assert_eq!(
        fs::read(outside.path().join("moved/file")).unwrap(),
        b"current\n"
    );
}
