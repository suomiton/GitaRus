use super::*;

#[test]
fn everyday_changes_release_scenario() {
    use KeyCode::*;
    let f = Fixture::new();
    f.write("tracked", "committed\n");
    let original = f.commit_all("First");
    let original_tree = f.git(&["rev-parse", "HEAD^{tree}"]);
    f.write("tracked", "unfinished\n");
    f.write("build output", "generated\n");
    let (mut app, rx) = f.app();
    let fake = clipboard::Fake::attach(&mut app);
    until(&mut app, &rx, |a| a.changes.status.is_some());
    ignore::select(&mut app, "build output");
    ignore::open(&mut app, &rx);
    ignore::submit(&mut app, &rx);
    assert_eq!(
        f.git(&["check-ignore", "--", "build output"]),
        "build output"
    );
    stash::save(&mut app, &rx);
    stash::submit(&mut app);
    assert_eq!(
        fs::read_to_string(f.root().join("tracked")).unwrap(),
        "committed\n"
    );
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.branches.branch().is_some());
    rename::edit(&mut app, "feature/work");
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.changes.status.as_ref().unwrap().branch == "feature/work"
    });
    key(&mut app, Tab);
    amend::open(&mut app, &rx);
    app.paste(" revised");
    amend::submit(&mut app);
    let revised = f.git(&["rev-parse", "HEAD"]);
    assert_ne!(original, revised);
    key(&mut app, Tab);
    until(&mut app, &rx, |a| {
        a.history
            .active()
            .selected()
            .is_some_and(|c| c.id == revised)
    });
    fake.copy(&mut app, &rx, "commit hash", &revised);
    key(&mut app, BackTab);
    stash::list(&mut app, &rx);
    key(&mut app, Char('p'));
    wait_review(&mut app, &rx);
    stash::submit(&mut app);
    assert!(app.popup.is_none(), "{}", screen(&app, 120));
    assert_eq!(f.git(&["branch", "--show-current"]), "feature/work");
    assert_eq!(f.git(&["show", "-s", "--format=%B"]), "First revised");
    assert_eq!(f.git(&["rev-parse", "HEAD^{tree}"]), original_tree);
    assert_eq!(f.git(&["show", ":tracked"]), "committed");
    assert_eq!(
        fs::read_to_string(f.root().join("tracked")).unwrap(),
        "unfinished\n"
    );
    assert_eq!(
        fs::read_to_string(f.root().join("build output")).unwrap(),
        "generated\n"
    );
    assert_eq!(f.git(&["status", "--short"]), " M tracked\n?? .gitignore");
    assert!(f.git(&["stash", "list"]).is_empty());
}

#[test]
fn short_terminal_can_scroll_to_every_action_with_console_open() {
    use KeyCode::*;
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.write("untracked", "data");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| {
        a.changes.selected().is_some() && a.history.active().selected().is_some()
    });
    key(&mut app, Char('v'));
    for view in [View::Changes, View::History, View::Branches] {
        assert!(app.view == view);
        if view != View::Changes {
            until(&mut app, &rx, |a| a.branches.branch().is_some());
        }
        key(&mut app, F(1));
        for action in app.actions() {
            let name: String = action.title(&app).chars().take(24).collect();
            let rendered = short_screen(&app);
            assert!(
                rendered.contains(&format!("▸ {name}")),
                "missing {name}\n{rendered}"
            );
            key(&mut app, Down);
        }
        key(&mut app, Esc);
        key(&mut app, Tab);
    }
}
