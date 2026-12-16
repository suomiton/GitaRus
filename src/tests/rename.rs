use super::*;
use crate::app::Action;
use KeyCode::*;

fn rename_action(a: &Action) -> bool {
    matches!(a, Action::Branch(BranchOp::Rename { .. }))
}

pub(super) fn edit(app: &mut App, replacement: &str) {
    let name = app.branches.branch().unwrap().display();
    choose_action(app, rename_action);
    assert!(
        matches!(&app.popup, Some(Popup::BranchAction(dialog)) if dialog.input.as_ref().unwrap().value == name)
    );
    for _ in name.chars() {
        key(app, Backspace);
    }
    app.paste(replacement);
}

#[test]
fn rename_in_both_branch_trees_preserves_upstream_and_published_refs() {
    let f = Fixture::new();
    f.write("file", "base");
    let oid = f.commit_all("Base");
    let bare = tempdir().unwrap();
    f.git(&["init", "--bare", "-q", bare.path().to_str().unwrap()]);
    f.git(&["remote", "add", "origin", bare.path().to_str().unwrap()]);
    f.git(&["push", "-u", "origin", "main"]);
    f.git(&["branch", "topic"]);
    let (mut app, rx) = f.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| {
        a.branches.branch().is_some() && a.changes.status.is_some()
    });
    edit(&mut app, "feature/ui/new");
    assert!(short_screen(&app).contains("feature/ui/new"));
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.branches
            .branch()
            .is_some_and(|b| b.display() == "feature/ui/new" && b.current)
            && a.changes.status.as_ref().unwrap().branch == "feature/ui/new"
    });
    assert!(screen(&app, 120).contains("Branch feature/ui/new"));
    assert_eq!(f.git(&["rev-parse", "--abbrev-ref", "@{u}"]), "origin/main");
    assert_eq!(
        f.git(&["ls-remote", "--heads", "origin"]),
        format!("{oid}\trefs/heads/main")
    );
    key(&mut app, BackTab);
    key(&mut app, Char('1'));
    key(&mut app, Char('s'));
    app.paste("topic");
    key(&mut app, Enter);
    edit(&mut app, "archive/sub/topic");
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.branches
            .branch()
            .is_some_and(|b| b.display() == "archive/sub/topic" && !b.current)
    });
    assert_eq!(f.git(&["rev-parse", "archive/sub/topic"]), oid);
    assert_eq!(f.git(&["branch", "--show-current"]), "feature/ui/new");
    key(&mut app, Char('s'));
    app.paste("origin/main");
    key(&mut app, Enter);
    assert!(app.branches.branch().unwrap().remote.is_some());
    assert!(!app.actions().iter().any(rename_action));
}

#[test]
fn cancellation_invalid_collision_git_refusal_and_stale_selection_keep_branches() {
    let f = Fixture::new();
    f.write("file", "base");
    let oid = f.commit_all("Base");
    f.git(&["branch", "other"]);
    let (mut app, rx) = f.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.branches.branch().is_some());
    edit(&mut app, "cancel");
    key(&mut app, Esc);
    assert!(app.pending_branch.is_none());
    for name in ["bad..name", "other", "other/nested"] {
        edit(&mut app, name);
        apply_branch(&mut app);
        assert!(matches!(&app.popup, Some(Popup::BranchAction(d)) if d.error.is_some()));
        assert_eq!(f.git(&["branch", "--show-current"]), "main");
        assert_eq!(f.git(&["rev-parse", "other"]), oid);
        key(&mut app, Esc);
    }
    edit(&mut app, "stale");
    f.write("another", "file");
    let new = f.commit_all("External");
    apply_branch(&mut app);
    assert!(screen(&app, 100).contains("selected branch changed"));
    assert_eq!(f.git(&["rev-parse", "main"]), new);
    assert_eq!(
        f.git(&["branch", "--format=%(refname:short)"]),
        "main\nother"
    );
}
