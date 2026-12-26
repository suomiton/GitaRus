use super::*;
use crate::console::Kind;
use crate::process::{checked, run_write};
use KeyCode::*;

#[test]
fn console_toggle_preserves_view_and_keeps_v_as_text_in_forms() {
    let f = Fixture::new();
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| {
        a.changes.status.is_some() && a.changes.outgoing.is_some() && a.history.graph.done
    });
    assert!(!screen(&app, 120).contains("Console output"));
    key(&mut app, Char('v'));
    for width in [48, 120] {
        let display = screen(&app, width);
        let panel = display
            .lines()
            .position(|l| l.contains("Console output"))
            .unwrap();
        let lines: Vec<_> = display.lines().collect();
        assert!(lines[panel].starts_with('╭') && lines[panel].ends_with('╮'));
        let bottom = (panel + 1..lines.len())
            .find(|&i| lines[i].starts_with('╰'))
            .unwrap();
        assert!(lines[bottom].ends_with('╯'));
        assert!(bottom > panel + 1);
        assert!(
            lines[panel + 1..bottom]
                .iter()
                .all(|l| l.starts_with('│') && l.ends_with('│'))
        );
        assert!(display.contains("Branch main"));
    }
    for _ in 0..3 {
        key(&mut app, Tab);
        assert!(screen(&app, 120).contains("Console output"));
    }
    key(&mut app, Tab);
    key(&mut app, Char('s'));
    key(&mut app, Char('v'));
    assert!(
        matches!(&app.popup, Some(Popup::Search(form)) if form.input(crate::app::Field::Text).unwrap().value == "v")
    );
    assert!(app.console.open);
    key(&mut app, Esc);
    app.key(KeyEvent::new(PageUp, KeyModifiers::SHIFT));
    assert!(app.console.anchor.is_some());
    key(&mut app, End);
    assert!(app.console.anchor.is_none());
    key(&mut app, Char('v'));
    assert!(app.view == View::History && !app.console.open);
}

#[test]
fn transcript_only_records_repository_writes_including_failures() {
    let f = Fixture::new();
    let repo = Repo::discover(f.root()).unwrap();
    f.write("space file", "change\n");
    let status = repo.status(&Job::default()).unwrap();
    assert!(checked(repo.cmd(&["rev-parse", "--verify", "absent"])).is_err());
    assert!(repo.console.tail(None, 100).is_empty());

    repo.change_index(status.files[0].0, std::slice::from_ref(&status.files[0].1))
        .unwrap();
    repo.change_index(Side::Staged, std::slice::from_ref(&status.files[0].1))
        .unwrap();
    let base = f.commit_all("Base");
    let create = crate::branches::BranchOp::Create {
        name: "feature".into(),
        base: None,
        unborn: false,
    };
    create.run(&repo).unwrap();
    let storage = tempdir().unwrap();
    let bare = storage.path().join("remote.git");
    let bare = bare.to_str().unwrap();
    f.git(&["init", "--bare", "-q", bare]);
    f.git(&["remote", "add", "origin", bare]);
    crate::branches::BranchOp::Push(repo.outgoing(&Job::default(), 0).unwrap().target.unwrap())
        .run(&repo)
        .unwrap();
    crate::branches::BranchOp::Fetch(Some("origin".into()))
        .run(&repo)
        .unwrap();
    let status = repo.status(&Job::default()).unwrap();
    let checkout = crate::pull::Checkout::review(&status).unwrap();
    crate::branches::BranchOp::Pull(Box::new(checkout.upstream_pull().unwrap()))
        .run(&repo)
        .unwrap();
    assert!(run_write(repo.cmd(&["branch", "-d", "missing"])).is_err());

    let end = repo.console.end();
    repo.branches(&Job::default()).unwrap();
    repo.detail(&Job::default(), &base).unwrap();
    repo.outgoing(&Job::default(), 5).unwrap();
    checked(repo.cmd(&["branch", "--show-current"])).unwrap();
    assert_eq!(repo.console.end(), end);

    let rows = repo.console.tail(None, 100);
    let commands: Vec<_> = rows.iter().filter(|r| r.kind == Kind::Command).collect();
    let expected = [
        "add -A",
        "reset -q",
        "switch --no-track -c feature",
        "push --no-follow-tags",
        "fetch -- origin",
        "pull --rebase --no-autostash",
        "branch -d missing",
    ];
    assert_eq!(commands.len(), expected.len());
    for (row, op) in commands.iter().zip(expected) {
        assert!(row.text().contains(op), "{op}");
    }
    let failure = commands.last().unwrap().command;
    assert!(
        rows.iter()
            .any(|r| r.command == failure && r.kind == Kind::Stderr && !r.text().is_empty())
    );
    assert!(
        rows.iter()
            .any(|r| r.command == failure && r.kind == Kind::Status)
    );
}

#[test]
#[cfg(unix)]
fn console_streams_both_pipes_before_git_exits() {
    let f = Fixture::new();
    let repo = Repo::discover(f.root()).unwrap();
    let console = repo.console.clone();
    let (tx, rx) = mpsc::channel();
    console.listen(Some(tx));
    let worker = std::thread::spawn(move || {
        run_write(repo.cmd(&["-c",
            "alias.stream=!printf 'first output'; printf 'early error' >&2; for i in 1 2 3 4 5; do test -e release && break; sleep 1; done; git config test.stream complete; printf ' done'",
            "stream"]))
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        console.acknowledge();
        let rows = console.tail(None, 20);
        if rows
            .iter()
            .any(|r| r.kind == Kind::Stdout && r.text() == "first output")
            && rows
                .iter()
                .any(|r| r.kind == Kind::Stderr && r.text() == "early error")
        {
            break;
        }
    }
    assert!(!worker.is_finished());
    f.write("release", "");
    worker.join().unwrap().unwrap();
    assert_eq!(f.git(&["config", "test.stream"]), "complete");
    assert!(
        console
            .tail(None, 20)
            .iter()
            .any(|r| r.kind == Kind::Stdout && r.text() == "first output done")
    );
}
