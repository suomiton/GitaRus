use super::*;
use crate::app::Mode;
use KeyCode::*;

#[test]
fn finder_distinguishes_a_staged_rename_from_a_new_file() {
    let f = Fixture::new();
    f.write("old", "contents\n");
    let head = f.commit_all("Original");
    f.git(&["mv", "old", "new path"]);
    f.write("added", "addition");
    f.git(&["add", "added"]);
    f.write("untracked", "another");
    let repo = Repo::discover(f.root()).unwrap();
    let files = crate::finder::Files::read(&repo, &Job::default()).unwrap();
    assert_eq!(files.entries.len(), 2);
    let renamed = &files.entries[files.search("nwpt")[0]];
    assert_eq!(renamed.path, Path::new("new path"));
    let history = files.history(renamed).unwrap();
    assert_eq!(history.path, Path::new("old"));
    assert_eq!(history.revision, Some(head));
    assert!(
        files
            .history(&files.entries[files.search("added")[0]])
            .is_none()
    );
    assert!(files.search("untracked").is_empty());
}

fn find(app: &mut App, rx: &Receiver<Msg>, query: &str) {
    key(app, F(1));
    app.paste("find file");
    key(app, Enter);
    wait_review(app, rx);
    assert!(
        matches!(&app.popup, Some(Popup::Finder(_))),
        "{}",
        screen(app, 120)
    );
    app.paste(query);
}

#[test]
fn fuzzy_search_opens_history_blame_and_editor_on_the_unchanged_file() {
    let f = Fixture::new();
    let file = "src/Über view [1].rs";
    fs::create_dir(f.root().join("src")).unwrap();
    f.write(file, "initial contents\n");
    let first = f.commit_all("Initial file");
    f.write("elsewhere", "unrelated\n");
    let head = f.commit_all("Other file");
    f.write("elsewhere", "draft\n");
    f.write("src/Über view [1].rs.bak", "not tracked");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.preview.patch.is_some());
    let selected = app.changes.selected().unwrap().1.path.clone();
    find(&mut app, &rx, "sübv1rs");
    for frame in [screen(&app, 120), display(&app, 60, 10)] {
        assert!(
            frame.contains(file) && !frame.contains(".rs.bak"),
            "{frame}"
        );
    }

    key(&mut app, Enter);
    assert!(screen(&app, 120).contains("Show file history"));
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.history.active().done);
    assert!(
        matches!(app.mode(), Some(Mode::File(_))),
        "{}",
        screen(&app, 100)
    );
    assert_eq!(app.history.active().selected().unwrap().id, first);
    assert_eq!(app.history.active().rows.len(), 1);
    key(&mut app, Esc);
    assert!(app.view == View::Changes);
    assert_eq!(app.changes.selected().unwrap().1.path, selected);

    find(&mut app, &rx, "view [1]");
    key(&mut app, F(1));
    key(&mut app, Down);
    key(&mut app, Enter);
    until(
        &mut app,
        &rx,
        |a| matches!(&a.popup, Some(Popup::Blame(b)) if b.done),
    );
    assert!(matches!(&app.popup, Some(Popup::Blame(b))
        if b.lines.len() == 1 && b.lines[0].id.as_ref() == Some(&first)));
    key(&mut app, Esc);

    find(&mut app, &rx, "sübv1rs");
    key(&mut app, F(1));
    key(&mut app, Down);
    key(&mut app, Down);
    key(&mut app, Enter);
    assert_eq!(app.changes.pending_editor.as_deref(), Some(Path::new(file)));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), head);
    assert!(f.git(&["diff", "--cached"]).is_empty());
}

#[test]
fn finder_cancel_and_empty_results_never_act_on_the_previous_selection() {
    let f = Fixture::new();
    f.write("abc", "original");
    f.commit_all("Original");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    key(&mut app, F(1));
    type_in(&mut app, "find file");
    key(&mut app, Enter);
    key(&mut app, Esc);
    assert!(app.popup.is_none());
    find(&mut app, &rx, "zzz");
    key(&mut app, Enter);
    assert!(app.popup.is_some() && app.mode().is_none());
    assert!(app.changes.pending_editor.is_none());
    for _ in 0..3 {
        key(&mut app, Backspace);
    }
    assert!(screen(&app, 80).contains("abc"));
    key(&mut app, Esc);
    assert!(app.popup.is_none() && app.view == View::Changes);
    assert!(f.git(&["status", "--short"]).is_empty());
}
