use super::*;
use crate::console::Kind;
use crate::process::{checked, run_write};
use KeyCode::*;

#[test]
fn console_toggle_preserves_view_and_keeps_v_as_text_in_forms() {
    let f = Fixture::new();
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| {
        a.status.is_some() && a.outgoing.is_some() && a.graph.done
    });
    assert!(!screen(&app, 120).contains("Console output"));
    key(&mut app, Char('v'));
    for width in [48, 120] {
        let display = screen(&app, width);
        let panel = display
            .lines()
            .position(|l| l.contains("Console output"))
            .unwrap();
        assert!(panel > 12 && panel < 22);
        assert!(display.contains("Branch main"));
    }
    for _ in 0..3 {
        key(&mut app, Tab);
        assert!(screen(&app, 120).contains("Console output"));
    }
    key(&mut app, Tab);
    key(&mut app, Char('s'));
    key(&mut app, Char('v'));
    assert!(matches!(&app.popup, Some(Popup::Search(form)) if form.fields[0] == "v"));
    assert!(app.console_open);
    key(&mut app, Esc);
    app.key(KeyEvent::new(PageUp, KeyModifiers::SHIFT), true);
    assert!(app.console_anchor.is_some());
    key(&mut app, End);
    assert!(app.console_anchor.is_none());
    key(&mut app, Char('v'));
    assert!(app.view == View::History && !app.console_open);
}

#[test]
fn transcript_covers_discovery_reads_index_and_foreground_writes() {
    let f = Fixture::new();
    let repo = Repo::discover(f.root()).unwrap();
    f.write("space file", "change\n");
    let status = repo.status(&Job::default()).unwrap();
    repo.change_index(status.files[0].0, std::slice::from_ref(&status.files[0].1))
        .unwrap();
    assert!(checked(repo.cmd(&["rev-parse", "--verify", "absent"])).is_err());
    run_write(repo.cmd(&["branch", "--show-current"])).unwrap();
    let rows = repo.console.tail(None, 100);
    let commands: Vec<_> = rows
        .iter()
        .filter(|r| r.kind == Kind::Command)
        .map(|r| r.text())
        .collect();
    for cmd in [
        "rev-parse --show-toplevel",
        "status --porcelain",
        "add -A",
        "branch --show-current",
    ] {
        assert!(commands.iter().any(|s| s.contains(cmd)), "{cmd}");
    }
    let id = rows
        .iter()
        .find(|r| r.text().contains("rev-parse --verify absent"))
        .unwrap()
        .command;
    assert!(
        rows.iter()
            .any(|r| r.command == id && r.kind == Kind::Stderr && !r.text().is_empty())
    );
    assert!(
        rows.iter()
            .any(|r| r.kind == Kind::Stdout && r.text() == "main")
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
        Job::default().bytes(repo.cmd(&["-c",
            "alias.stream=!printf 'first output'; printf 'early error' >&2; for i in 1 2 3 4 5; do test -e release && break; sleep 1; done; printf ' done'",
            "stream"]))
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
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
    assert_eq!(worker.join().unwrap().unwrap(), b"first output done");
}
