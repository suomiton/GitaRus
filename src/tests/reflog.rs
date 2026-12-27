use super::*;
use KeyCode::*;

#[test]
fn reflog_handles_unborn_head_pages_and_redacts_remote_credentials() {
    let f = Fixture::new();
    let repo = Repo::discover(f.root()).unwrap();
    let job = Job::default();
    let read = |limit| crate::reflog::read(&repo, &job, limit).unwrap();
    assert!(read(1).entries.is_empty());
    f.write("file", "base");
    let first = f.commit_all("Base");
    f.write("file", "tip");
    let second = f.commit_all("Tip");
    f.git(&[
        "update-ref",
        "-m",
        "pull https://user:fake-secret@example.test/project?token=hidden-value",
        "HEAD",
        &first,
        &second,
    ]);
    let page = read(2);
    assert!(page.more && page.entries.len() == 2);
    assert_eq!(page.entries[0].oid, first);
    assert_eq!(page.entries[1].oid, second);
    let action = &page.entries[0].action;
    assert!(action.contains("example.test"));
    assert!(!action.contains("fake-secret") && !action.contains("hidden-value"));
    let detail = page.entries[0].inspect(&repo, &job).unwrap().join("\n");
    assert!(!detail.contains("fake-secret") && !detail.contains("hidden-value"));
    let full = read(3);
    assert!(!full.more && full.entries.len() == 3);
}

fn open(app: &mut App, rx: &Receiver<Msg>) {
    key(app, Tab);
    until(app, rx, |a| {
        a.changes.status.is_some() && a.history.graph.done
    });
    key(app, F(1));
    type_in(app, "reflog");
    key(app, Enter);
    wait_review(app, rx);
    assert!(matches!(&app.popup, Some(Popup::Reflog(s)) if s.entries.len() >= 2));
}

#[test]
fn branch_rename_does_not_introduce_misleading_reflog_positions() {
    let f = Fixture::new();
    f.write("file", "first");
    let first = f.commit_all("First");
    f.write("file", "second");
    f.commit_all("Second");
    f.git(&["branch", "-m", "renamed"]);
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    let shown = screen(&app, 120);
    assert!(!shown.contains("HEAD@{"), "{shown}");
    assert!(shown.contains(&first[..8]));
    let git = f.git(&["log", "-g", "--format=%H", "HEAD", "--"]);
    let Some(Popup::Reflog(s)) = &app.popup else {
        unreachable!()
    };
    for (entry, oid) in s.entries.iter().zip(git.lines()) {
        assert_eq!(entry.oid, oid);
        assert!(shown.contains(&entry.date[..16]));
    }
}

#[test]
fn recover_an_unreachable_commit_without_switching_or_disturbing_local_edits() {
    let f = Fixture::new();
    f.write("file", "base\n");
    let base = f.commit_all("Base");
    f.write("file", "important work\n");
    let lost = f.commit_all("Accidentally removed");
    f.git(&["reset", "--hard", &base]);
    assert!(f.git(&["branch", "--contains", &lost]).is_empty());
    f.write("file", "staged\n");
    f.git(&["add", "file"]);
    f.write("file", "working\n");
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    key(&mut app, Down);
    let entries = screen(&app, 120);
    assert!(
        entries.contains("Accidentally removed") && entries.contains(&lost[..8]),
        "{entries}"
    );
    key(&mut app, Enter);
    wait_review(&mut app, &rx);
    let detail = display(&app, 120, 32);
    assert!(detail.contains(&lost), "{detail}");
    key(&mut app, Char('n'));
    type_in(&mut app, "recover/lost");
    apply_branch(&mut app);
    assert!(app.popup.is_none(), "{}", screen(&app, 120));
    assert_eq!(f.git(&["rev-parse", "refs/heads/recover/lost"]), lost);
    assert_eq!(f.git(&["branch", "--show-current"]), "main");
    assert_eq!(f.git(&["rev-parse", "HEAD"]), base);
    assert_eq!(f.git(&["show", ":file"]), "staged");
    assert_eq!(fs::read(f.root().join("file")).unwrap(), b"working\n");
}

#[test]
fn cancelling_or_reusing_a_branch_name_never_moves_an_existing_ref() {
    let f = Fixture::new();
    f.write("file", "one");
    let base = f.commit_all("Base");
    f.write("file", "two");
    let tip = f.commit_all("Tip");
    f.git(&["branch", "keep", &tip]);
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    key(&mut app, Down);
    assert!(screen(&app, 120).contains(&base[..8]));
    key(&mut app, Char('n'));
    type_in(&mut app, "cancelled");
    key(&mut app, Esc);
    assert!(f.git(&["branch", "--list", "cancelled"]).is_empty());
    let (mut app, rx) = f.app();
    open(&mut app, &rx);
    key(&mut app, Down);
    key(&mut app, Char('n'));
    type_in(&mut app, "keep");
    apply_branch(&mut app);
    assert!(!error(&app).is_empty(), "{}", screen(&app, 120));
    assert_eq!(f.git(&["rev-parse", "refs/heads/keep"]), tip);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
}
