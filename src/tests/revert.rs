use super::*;
use KeyCode::*;

fn review(app: &mut App, rx: &Receiver<Msg>) {
    key(app, Char('r'));
    until(app, rx, |a| !a.changes.index_busy);
    assert!(matches!(app.popup, Some(Popup::Revert(..))));
}

fn confirm(app: &mut App, rx: &Receiver<Msg>) {
    key(app, Enter);
    until(app, rx, |a| !a.changes.index_busy);
}

#[test]
fn double_mark_and_revert_confines_the_operation_to_the_reviewed_section() {
    let f = Fixture::new();
    for path in ["one", "two[*]", "staged"] {
        f.write(path, "base\n");
    }
    f.commit_all("Base");
    f.write("staged", "in index\n");
    f.git(&["add", "staged"]);
    f.write("untracked", "keep me\n");
    for path in ["one", "two[*]", "staged"] {
        f.write(path, "working\n");
    }
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    key(&mut app, F(4));
    key(&mut app, Char('x'));
    key(&mut app, Down);
    key(&mut app, Up);
    key(&mut app, Char('x'));
    assert!(app.changes.marked.is_empty());
    key(&mut app, Up);
    key(&mut app, Down);
    key(&mut app, Char('x'));
    key(&mut app, Char('x'));
    assert_eq!(app.changes.marked.len(), 4);
    review(&mut app, &rx);
    assert!(screen(&app, 120).contains("Revert unstaged changes · 4 files"));
    assert!(screen(&app, 120).contains("Delete  untracked"));
    key(&mut app, Esc);
    assert!(f.root().join("untracked").exists());
    assert_eq!(
        fs::read_to_string(f.root().join("two[*]")).unwrap(),
        "working\n"
    );
    review(&mut app, &rx);
    f.write("one", "external edit\n");
    confirm(&mut app, &rx);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("changed")));
    assert!(f.root().join("untracked").exists());
    assert_eq!(
        fs::read_to_string(f.root().join("two[*]")).unwrap(),
        "working\n"
    );
    key(&mut app, Esc);
    review(&mut app, &rx);
    confirm(&mut app, &rx);
    assert!(app.popup.is_none());
    assert_eq!(f.git(&["diff", "--name-only"]), "");
    assert_eq!(f.git(&["diff", "--cached", "--name-only"]), "staged");
    assert!(!f.root().join("untracked").exists());
    assert_eq!(
        fs::read_to_string(f.root().join("staged")).unwrap(),
        "in index\n"
    );
}

#[test]
fn revert_untracked_rechecks_contents_and_tracking_before_deleting() {
    let f = Fixture::new();
    let name = "-scratch[1]";
    f.write(name, "draft");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    review(&mut app, &rx);
    assert!(screen(&app, 100).contains("Permanently delete"));
    key(&mut app, Esc);
    assert_eq!(fs::read_to_string(f.root().join(name)).unwrap(), "draft");

    review(&mut app, &rx);
    f.write(name, "edited");
    confirm(&mut app, &rx);
    assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
    assert_eq!(fs::read_to_string(f.root().join(name)).unwrap(), "edited");

    key(&mut app, Esc);
    review(&mut app, &rx);
    f.git(&["--literal-pathspecs", "add", "--", name]);
    confirm(&mut app, &rx);
    assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
    assert_eq!(f.git(&["show", &format!(":{name}")]), "edited");
    assert_eq!(fs::read_to_string(f.root().join(name)).unwrap(), "edited");
}

#[test]
fn deleting_an_untracked_folder_only_removes_the_reviewed_files() {
    let f = Fixture::new();
    f.write(".gitignore", "*.keep\n");
    f.commit_all("Ignore local files");
    fs::create_dir(f.root().join("scratch")).unwrap();
    f.write("scratch/empty", "");
    fs::write(f.root().join("scratch/blob"), [0, 255, 0]).unwrap();
    f.write("scratch/local.keep", "ignored");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    assert!(app.changes.selected().unwrap().1.untracked_directory());
    review(&mut app, &rx);
    let rendered = screen(&app, 120);
    assert!(
        rendered.contains("Delete  scratch/empty") && rendered.contains("Delete  scratch/blob")
    );
    assert!(!rendered.contains("scratch/local.keep"));
    f.write("scratch/after-review", "new");
    confirm(&mut app, &rx);
    assert!(app.popup.is_none(), "{}", screen(&app, 120));
    assert!(!f.root().join("scratch/empty").exists());
    assert!(!f.root().join("scratch/blob").exists());
    assert!(f.root().join("scratch/local.keep").is_file());
    assert!(f.root().join("scratch/after-review").is_file());
}

#[cfg(unix)]
#[test]
fn deleting_an_untracked_symlink_keeps_its_target() {
    let f = Fixture::new();
    let outside = tempdir().unwrap();
    let target = outside.path().join("target");
    fs::write(&target, "keep").unwrap();
    let link = f.root().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    review(&mut app, &rx);
    confirm(&mut app, &rx);
    assert!(app.popup.is_none());
    assert!(link.symlink_metadata().is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "keep");
}

#[test]
fn revert_staged_keeps_new_files_and_separate_edits_in_the_same_file() {
    let f = Fixture::new();
    f.write("mixed", "base\n");
    f.write("removed", "restore me\n");
    f.commit_all("Base");
    f.write("mixed", "base\nstaged\n");
    f.write("new", "added\n");
    f.git(&["rm", "removed"]);
    f.git(&["add", "-A"]);
    f.write("mixed", "base\nstaged\nunsaved\n");
    f.write("new", "newest\n");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    key(&mut app, Char('x'));
    key(&mut app, Char('x'));
    review(&mut app, &rx);
    confirm(&mut app, &rx);
    assert!(app.popup.is_none(), "{}", screen(&app, 120));
    assert_eq!(f.git(&["diff", "--cached", "--name-only"]), "");
    assert_eq!(
        fs::read_to_string(f.root().join("mixed")).unwrap(),
        "base\nunsaved\n"
    );
    assert_eq!(
        fs::read_to_string(f.root().join("new")).unwrap(),
        "newest\n"
    );
    assert_eq!(
        fs::read_to_string(f.root().join("removed")).unwrap(),
        "restore me\n"
    );
}

#[test]
fn overlapping_staged_and_unstaged_edits_preserve_the_entire_batch() {
    let f = Fixture::new();
    f.write("a", "base\n");
    f.write("b", "base\n");
    f.commit_all("Base");
    f.write("a", "stage one\n");
    f.write("b", "stage two\n");
    f.git(&["add", "-u"]);
    f.write("b", "work two\n");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    key(&mut app, Char('x'));
    key(&mut app, Char('x'));
    review(&mut app, &rx);
    confirm(&mut app, &rx);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("could not separate")));
    assert_eq!(f.git(&["show", ":a"]), "stage one");
    assert_eq!(f.git(&["show", ":b"]), "stage two");
    assert_eq!(
        fs::read_to_string(f.root().join("a")).unwrap(),
        "stage one\n"
    );
    assert_eq!(
        fs::read_to_string(f.root().join("b")).unwrap(),
        "work two\n"
    );
}

#[test]
fn revert_renamed_file_keeps_its_working_edits_and_unborn_additions_stay_on_disk() {
    let f = Fixture::new();
    f.write("old [name]", "base\n");
    f.git(&["add", "-A"]);
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    review(&mut app, &rx);
    confirm(&mut app, &rx);
    assert!(app.popup.is_none());
    assert_eq!(f.git(&["ls-files"]), "");
    assert_eq!(
        fs::read_to_string(f.root().join("old [name]")).unwrap(),
        "base\n"
    );
    f.commit_all("Base");
    f.git(&["mv", "old [name]", "new [name]"]);
    f.write("new [name]", "base\nworking\n");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    review(&mut app, &rx);
    confirm(&mut app, &rx);
    assert!(app.popup.is_none(), "{}", screen(&app, 120));
    assert_eq!(f.git(&["diff", "--cached", "--name-only"]), "");
    assert!(!f.root().join("new [name]").exists());
    assert_eq!(
        fs::read_to_string(f.root().join("old [name]")).unwrap(),
        "base\nworking\n"
    );
}
