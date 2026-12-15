use super::*;
use crate::app::Action;
use KeyCode::*;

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
