use super::*;
use crate::app::Action;
use KeyCode::*;

#[test]
fn filtering_keeps_shortcuts_visible_and_dispatches_only_the_selected_action() {
    let f = Fixture::new();
    f.write("file", "base\n");
    f.commit_all("Base");
    f.write("file", "edit\n");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.preview.patch.is_some());

    key(&mut app, F(1));
    type_in(&mut app, "eDiToR");
    for frame in [screen(&app, 120), display(&app, 60, 10)] {
        assert!(
            frame.contains("Open file in editor") && frame.contains("·  e"),
            "{frame}"
        );
        assert!(!frame.contains("Revert selected changes"));
    }
    key(&mut app, Char('q'));
    key(&mut app, Down);
    key(&mut app, Enter);
    assert!(matches!(app.popup, Some(Popup::Actions(..))));
    assert!(!app.quit && app.changes.pending_editor.is_none());
    key(&mut app, Backspace);
    key(&mut app, Enter);
    assert_eq!(
        app.changes.pending_editor.take().as_deref(),
        Some(Path::new("file"))
    );
    assert!(app.popup.is_none());

    key(&mut app, F(1));
    type_in(&mut app, "stage files");
    key(&mut app, Esc);
    assert!(app.popup.is_none());
    assert!(f.git(&["diff", "--cached"]).is_empty());
    key(&mut app, F(1));
    let menu = screen(&app, 120);
    assert!(
        menu.contains("Open file in editor") && menu.contains("Stage files"),
        "{menu}"
    );
}

#[test]
fn filtered_history_actions_update_when_branch_lookup_completes() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.git(&["branch", "topic"]);
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    until(&mut app, &rx, |a| {
        a.history.graph.done && a.branches.data.is_some() && a.changes.status.is_some()
    });
    choose_action(&mut app, |a| matches!(a, Action::Scope));
    until(&mut app, &rx, |a| a.history.graph.done);

    // Queue the query before the asynchronous list of containing branches arrives.
    key(&mut app, F(1));
    type_in(&mut app, "topic");
    until(&mut app, &rx, |a| {
        screen(a, 100).contains("Checkout branch · topic")
    });
    let filtered = screen(&app, 100);
    assert!(!filtered.contains("Revert this commit"), "{filtered}");
    key(&mut app, Enter);
    assert!(matches!(&app.popup, Some(Popup::BranchAction(dialog))
        if matches!(&dialog.operation, BranchOp::Checkout { branch, .. } if branch.display() == "topic")));
    key(&mut app, Esc);
    assert_eq!(f.git(&["branch", "--show-current"]), "main");
}
