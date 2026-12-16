use super::*;
use crate::app::Action;
use KeyCode::*;

pub(super) fn select(app: &mut App, path: &str) {
    let count = app.changes.status.as_ref().unwrap().files.len();
    for _ in 0..count {
        if app.changes.selected().unwrap().1.path == Path::new(path) {
            return;
        }
        key(app, Down);
    }
    panic!("missing untracked path {path}");
}

pub(super) fn open(app: &mut App, rx: &Receiver<Msg>) {
    choose_action(app, |a| matches!(a, Action::Ignore(_)));
    wait_review(app, rx);
}

pub(super) fn submit(app: &mut App, rx: &Receiver<Msg>) {
    key(app, Enter);
    until(app, rx, |a| !a.changes.index_busy);
}

#[cfg(unix)]
#[test]
fn literal_nested_path_with_wildcards_spaces_backslash_and_crlf() {
    let f = Fixture::new();
    f.write(".gitignore", "# keep\r\n*.tmp");
    fs::create_dir(f.root().join("src")).unwrap();
    f.write("src/base", "base");
    f.commit_all("Base");
    let file = r"src/!x [abc]*?\tail ";
    let sibling = r"src/!x abcd\tail ";
    f.write(file, "generated");
    f.write(sibling, "sibling");
    let index = f.git(&["ls-files", "--stage"]);
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    select(&mut app, file);
    open(&mut app, &rx);
    assert!(screen(&app, 120).contains(r"/src/!x\ \[abc\]\*\?\\tail\ "));
    key(&mut app, Esc);
    assert_eq!(
        fs::read(f.root().join(".gitignore")).unwrap(),
        b"# keep\r\n*.tmp"
    );
    open(&mut app, &rx);
    submit(&mut app, &rx);
    assert!(app.popup.is_none(), "{}", screen(&app, 80));
    for (name, code) in [(file, 0), (sibling, 1)] {
        let out = Command::new("git")
            .current_dir(f.root())
            .args(["check-ignore", "-q", "--", name])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{name:?}");
    }
    assert_eq!(
        fs::read_to_string(f.root().join(".gitignore")).unwrap(),
        "# keep\r\n*.tmp\r\n/src/!x\\ \\[abc\\]\\*\\?\\\\tail\\ \r\n"
    );
    assert_eq!(f.git(&["ls-files", "--stage"]), index);
    assert!(f.root().join(file).exists());
}

#[test]
fn anchored_directory_and_single_file_under_an_expanded_directory() {
    let f = Fixture::new();
    for dir in ["art [1]", "art 1", "other/art [1]"] {
        fs::create_dir_all(f.root().join(dir)).unwrap();
        f.write(&format!("{dir}/a"), "file");
    }
    f.write("other/b", "other");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    select(&mut app, "art [1]/");
    open(&mut app, &rx);
    assert!(short_screen(&app).contains(r"/art\ \[1\]/"));
    submit(&mut app, &rx);
    assert_eq!(
        f.git(&[
            "check-ignore",
            "--",
            "art [1]/a",
            "art 1/a",
            "other/art [1]/a"
        ]),
        "art [1]/a"
    );
    assert!(f.root().join("art [1]/a").exists());
    select(&mut app, "other/");
    key(&mut app, Enter);
    until(&mut app, &rx, |a| {
        a.changes
            .status
            .as_ref()
            .unwrap()
            .files
            .iter()
            .any(|(_, f)| f.path == Path::new("other/b"))
    });
    select(&mut app, "other/b");
    open(&mut app, &rx);
    submit(&mut app, &rx);
    assert_eq!(
        f.git(&["check-ignore", "--", "other/b", "other/art [1]/a"]),
        "other/b"
    );
    assert!(f.git(&["ls-files"]).is_empty());
}

#[test]
fn overriding_rules_changed_destination_and_newly_tracked_selection_are_safe() {
    let f = Fixture::new();
    f.write("output", "data");
    f.write(".gitignore", "/output\n!/output\n");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    select(&mut app, "output");
    open(&mut app, &rx);
    assert!(screen(&app, 80).contains("already exists"));
    key(&mut app, Esc);
    f.write(".gitignore", "# initial");
    open(&mut app, &rx);
    f.write(".gitignore", "# changed");
    submit(&mut app, &rx);
    assert!(screen(&app, 80).contains(".gitignore changed"));
    key(&mut app, Esc);
    open(&mut app, &rx);
    f.git(&["add", "output"]);
    submit(&mut app, &rx);
    assert!(screen(&app, 80).contains("now tracked"));
    assert_eq!(
        fs::read_to_string(f.root().join(".gitignore")).unwrap(),
        "# changed"
    );
    assert_eq!(f.git(&["show", ":output"]), "data");
}

#[cfg(unix)]
#[test]
fn symlink_before_or_after_review_never_writes_its_target() {
    let f = Fixture::new();
    f.write(".gitignore", "# original\n");
    f.write("output", "file");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    select(&mut app, "output");
    open(&mut app, &rx);
    let path = f.root().join(".gitignore");
    let actual = f.root().join("actual");
    fs::rename(&path, &actual).unwrap();
    std::os::unix::fs::symlink(&actual, &path).unwrap();
    submit(&mut app, &rx);
    assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
    key(&mut app, Esc);
    open(&mut app, &rx);
    assert!(screen(&app, 80).contains("symlink"));
    assert_eq!(fs::read_to_string(actual).unwrap(), "# original\n");
}
