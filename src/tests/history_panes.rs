use super::*;
use crate::app::Action;
use KeyCode::*;

#[test]
fn history_and_search_align_author_and_date_under_their_headers() {
    let f = Fixture::new();
    for (author, date, subject) in [
        ("Ada", "2026-03-10", "Fix"),
        (
            "Robin Longauthor Surname",
            "2026-03-11",
            "更新 a subject that runs past the commit column",
        ),
    ] {
        f.git(&[
            "commit",
            "--allow-empty",
            "--author",
            &format!("{author} <team@example.test>"),
            "--date",
            &format!("{date}T12:00:00Z"),
            "-qm",
            subject,
        ]);
    }
    let tip = f.git(&["rev-parse", "HEAD"]);
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    until(&mut app, &rx, |a| a.history.graph.done);

    let check_columns = |app: &App, width, show_hash| {
        let display = screen(app, width);
        let mut lines = display
            .lines()
            .skip_while(|line| !line.contains("Author") || !line.contains("Date"));
        let header = lines.next().expect("history table header");
        let column = |label| header[..header.find(label).unwrap()].chars().count();
        let mut rows = lines.take(2);
        for (author, date) in [("Robin", "2026-03-11"), ("Ada", "2026-03-10")] {
            let row = rows.next().unwrap();
            let at = |label| row.chars().skip(column(label)).collect::<String>();
            assert!(at("Author").starts_with(author), "{row}");
            assert!(at("Date").starts_with(date), "{row}");
            if show_hash && author == "Robin" {
                assert!(at("Hash").starts_with(&tip[..8]), "{row}");
            }
        }
        assert_eq!(header.contains("Hash"), show_hash);
    };
    check_columns(&app, 120, false);
    check_columns(&app, 48, false);
    key(&mut app, Char('b'));
    key(&mut app, Char('d'));
    check_columns(&app, 120, true);

    key(&mut app, Char('s'));
    key(&mut app, Tab);
    type_in(&mut app, "team@example.test");
    key(&mut app, Enter);
    until(&mut app, &rx, |a| {
        a.history.results.as_ref().is_some_and(|r| r.done)
    });
    check_columns(&app, 120, true);
}

#[test]
fn history_panes_toggle_independently_and_hidden_details_still_open_files() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    until(&mut app, &rx, |a| {
        a.history.detail.is_some() && a.branches.data.is_some()
    });
    let wide = screen(&app, 120);
    assert!(wide.contains("Branches · 1") && wide.contains("Commit details · 3"));
    key(&mut app, Char('1'));
    assert!(screen(&app, 48).contains("Local branches"));
    key(&mut app, Char('b'));
    assert!(app.focus == Focus::List && !screen(&app, 120).contains("Branches · 1"));
    key(&mut app, Char('d'));
    assert!(!screen(&app, 120).contains("Commit details · 3"));
    key(&mut app, Enter);
    until(&mut app, &rx, |a| a.current_file().is_some());
    assert!(app.view == View::Files);
    key(&mut app, Esc);
    assert!(!app.history.details_visible && !app.history.branches_visible);
    key(&mut app, Char('3'));
    assert!(app.focus == Focus::Preview && screen(&app, 48).contains("Commit details · 3"));
    key(&mut app, Char('1'));
    key(&mut app, Char('n'));
    type_in(&mut app, "new/topic");
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.branches
            .branch()
            .is_some_and(|b| b.display() == "new/topic")
    });
    assert!(app.focus == Focus::Branches && app.view == View::History);
    assert_eq!(f.git(&["branch", "--show-current"]), "new/topic");
}

#[test]
fn jumping_to_a_remote_branch_leaves_search_and_preserves_checkout() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.git(&["switch", "-qc", "external"]);
    f.write("remote", "incoming");
    let tip = f.commit_all("Remote change");
    f.git(&["switch", "main"]);
    f.git(&["remote", "add", "team", "."]);
    f.git(&["update-ref", "refs/remotes/team/main", &tip]);
    f.git(&["branch", "-D", "external"]);
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    key(&mut app, Char('s'));
    type_in(&mut app, "Base");
    key(&mut app, Enter);
    until(&mut app, &rx, |a| {
        a.history.active().done && a.branches.data.is_some()
    });
    key(&mut app, Char('1'));
    key(&mut app, Char('s'));
    type_in(&mut app, "team/main");
    key(&mut app, Enter);
    assert!(
        app.actions()
            .iter()
            .any(|a| matches!(a, Action::Branch(BranchOp::Fetch(Some(r))) if r == "team"))
    );
    key(&mut app, Enter);
    assert!(screen(&app, 120).contains("Track team/main in a local branch"));
    key(&mut app, Esc);
    key(&mut app, F(1));
    assert!(screen(&app, 120).contains("Show team/main in history"));
    key(&mut app, Enter);
    until(&mut app, &rx, |a| {
        a.history.detail.as_ref().is_some_and(|d| d.id == tip)
    });
    assert!(app.focus == Focus::List && app.history.all && app.history.results.is_none());
    assert_eq!(f.git(&["branch", "--show-current"]), "main");
}
