use super::*;
use crate::app::Action;
use crate::clipboard::Clipboard;
use KeyCode::*;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(super) struct Fake(Mutex<Vec<String>>);

impl Clipboard for Fake {
    fn set(&self, value: &str) -> anyhow::Result<()> {
        self.0.lock().unwrap().push(value.into());
        Ok(())
    }
}

impl Fake {
    pub(super) fn attach(app: &mut App) -> Arc<Self> {
        let fake = Arc::new(Self::default());
        app.clipboard = fake.clone();
        fake
    }

    pub(super) fn copy(&self, app: &mut App, rx: &Receiver<Msg>, kind: &str, expected: &str) {
        let before = self.0.lock().unwrap().len();
        copy(app, rx, kind);
        let values = self.0.lock().unwrap();
        assert_eq!(values.len(), before + 1);
        assert_eq!(values.last().unwrap(), expected);
        assert!(short_screen(app).contains(&format!("Copied {kind}")));
    }
}

fn copy(app: &mut App, rx: &Receiver<Msg>, kind: &str) {
    choose_action(
        app,
        |a| matches!(a, Action::Copy(value) if value.kind() == kind),
    );
    until(app, rx, |a| !matches!(a.popup, Some(Popup::Copying)));
}

#[test]
fn copies_full_values_from_changes_history_files_and_both_branch_trees() {
    let f = Fixture::new();
    let name = "very long name including spaces and Unicode ää 日本語.txt";
    f.write(name, "base");
    let oid = f.commit_all("Base");
    let bare = tempdir().unwrap();
    f.git(&["init", "--bare", "-q", bare.path().to_str().unwrap()]);
    f.git(&["remote", "add", "origin", bare.path().to_str().unwrap()]);
    let remote = "origin/feature/long/truncated/日本語";
    f.git(&[
        "push",
        "origin",
        "main:refs/heads/feature/long/truncated/日本語",
    ]);
    f.write(name, "index");
    f.git(&["add", "--", name]);
    let index = f.git(&["ls-files", "--stage"]);
    let (mut app, rx) = f.app();
    let fake = Fake::attach(&mut app);
    until(&mut app, &rx, |a| {
        a.changes.selected().is_some() && a.history.active().selected().is_some()
    });
    assert!(!short_screen(&app).contains(name));
    fake.copy(&mut app, &rx, "file path", name);
    assert_eq!(app.changes.selected().unwrap().1.path, Path::new(name));
    key(&mut app, Tab);
    until(&mut app, &rx, |a| {
        a.history.detail.is_some() && a.branches.data.is_some()
    });
    fake.copy(&mut app, &rx, "commit hash", &oid);
    assert_eq!(app.history.active().selected().unwrap().id, oid);
    key(&mut app, Enter);
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.current_file().is_some());
    fake.copy(&mut app, &rx, "file path", name);
    key(&mut app, Esc);
    key(&mut app, Char('1'));
    fake.copy(&mut app, &rx, "branch name", "main");
    key(&mut app, Tab);
    key(&mut app, Char('s'));
    app.paste(remote);
    key(&mut app, Enter);
    assert!(app.view == View::Branches);
    fake.copy(&mut app, &rx, "branch name", remote);
    assert_eq!(app.branches.branch().unwrap().display(), remote);
    assert_eq!(f.git(&["branch", "--show-current"]), "main");
    assert_eq!(f.git(&["rev-parse", "HEAD"]), oid);
    assert_eq!(f.git(&["ls-files", "--stage"]), index);
}

#[test]
fn unavailable_clipboard_reports_a_recovery_step() {
    struct Absent;
    impl Clipboard for Absent {
        fn set(&self, _: &str) -> anyhow::Result<()> {
            anyhow::bail!("Clipboard unavailable. Install wl-clipboard.")
        }
    }
    let f = Fixture::new();
    f.write("file", "local");
    let (mut app, rx) = f.app();
    app.clipboard = Arc::new(Absent);
    until(&mut app, &rx, |a| a.changes.selected().is_some());
    copy(&mut app, &rx, "file path");
    assert!(screen(&app, 120).contains("Install wl-clipboard"));
    assert_eq!(app.changes.selected().unwrap().1.path, Path::new("file"));
}

#[cfg(unix)]
#[test]
fn non_utf8_path_is_never_copied_lossily() {
    let f = Fixture::new();
    let name = crate::git::path(b"not-utf8-\xff");
    fs::write(f.root().join(&name), b"local").unwrap();
    let (mut app, rx) = f.app();
    let fake = Fake::attach(&mut app);
    until(&mut app, &rx, |a| a.changes.selected().is_some());
    copy(&mut app, &rx, "file path");
    assert!(screen(&app, 120).contains("non-UTF-8"));
    assert!(fake.0.lock().unwrap().is_empty());
}
