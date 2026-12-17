use super::*;
use crate::app::Action;
use KeyCode::*;

#[test]
fn history_badges_lead_the_subject_and_stay_visible_on_selection() {
    let f = Fixture::new();
    f.write("file", "first");
    f.commit_all("First commit");
    f.git(&["tag", "v1"]);
    f.write("file", "next");
    f.commit_all("Keep the commit message visible");
    f.git(&["branch", "topic"]);
    f.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    until(&mut app, &rx, |a| a.history.graph.done);
    key(&mut app, Char('b'));
    key(&mut app, Char('d'));

    for selected in [true, false] {
        let frame = render(&app, 140, 32);
        let mut rows = frame.content.chunks(140);
        let row = rows
            .find(|r| row_text(r).contains("Keep the commit"))
            .unwrap();
        let text = row_text(row);
        let (prefix, _) = text.split_once("Keep the commit").unwrap();
        assert!(
            prefix.contains("●  HEAD→main")
                && prefix.contains("origin/main")
                && prefix.contains("topic")
        );
        let at = |s| text[..text.find(s).unwrap()].chars().count();
        assert_eq!(
            row[at("HEAD")].modifier.contains(TextModifier::REVERSED),
            !selected
        );
        assert_eq!(
            row[at("Keep")].modifier.contains(TextModifier::REVERSED),
            selected
        );
        assert!(row_text(rows.next().unwrap()).contains("#v1  First commit"));
        key(&mut app, Down);
    }

    let compact = screen(&app, 80);
    assert!(compact.contains("+2  Keep the commit"), "{compact}");
    assert!(screen(&app, 48).contains("HEAD  Keep the"));
}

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

fn open_reset(app: &mut App) {
    choose_action(app, |a| matches!(a, Action::Branch(BranchOp::Reset(_))));
    assert!(matches!(app.popup, Some(Popup::BranchAction(_))));
}

#[test]
fn reset_from_history_distinguishes_head_index_and_working_files() {
    use crate::reset::ResetMode::{Hard, Mixed, Soft};
    for mode in [Soft, Mixed, Hard] {
        let f = Fixture::new();
        f.write("file", "base");
        let base = f.commit_all("Base version");
        f.write("file", "tip");
        let tip = f.commit_all("New version");
        f.write("file", "index");
        f.git(&["add", "file"]);
        f.write("file", "worktree");
        f.write("other", "untracked");

        let (mut app, rx) = f.app();
        key(&mut app, Tab);
        until(&mut app, &rx, |a| {
            a.history.graph.done && a.branches.data.is_some() && a.changes.status.is_some()
        });
        assert!(
            !app.actions()
                .iter()
                .any(|a| matches!(a, Action::Branch(BranchOp::Reset(_))))
        );
        key(&mut app, Char('b'));
        key(&mut app, Char('d'));
        key(&mut app, Down);
        open_reset(&mut app);
        let dialog = screen(&app, 100);
        assert!(dialog.contains("Reset branch to this commit") && dialog.contains("Move HEAD"));
        assert!(
            dialog.contains("▸ Soft reset")
                && dialog.contains("Mixed reset")
                && dialog.contains("Hard reset")
        );
        assert!(
            dialog.contains(&base[..8])
                && dialog.contains(&tip[..8])
                && dialog.contains("Base version")
        );
        if mode != Soft {
            key(&mut app, Down);
            assert!(screen(&app, 48).contains("▸ Mixed reset"));
            assert!(screen(&app, 100).contains("Reset the index"));
            assert!(short_screen(&app).contains("Lose staged-only edits."));
        }
        if mode == Hard {
            key(&mut app, Down);
            assert!(short_screen(&app).contains("obstructing untracked files."));
            key(&mut app, Enter);
            assert!(short_screen(&app).contains("obstructing untracked files."));
            assert!(
                app.pending_branch.is_none() && screen(&app, 48).contains("Discard all staged")
            );
            key(&mut app, Esc);
            assert!(app.popup.is_none());
            assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
            assert_eq!(
                fs::read_to_string(f.root().join("file")).unwrap(),
                "worktree"
            );
            open_reset(&mut app);
            key(&mut app, Down);
            key(&mut app, Down);
            key(&mut app, Enter);
            assert!(matches!(app.popup, Some(Popup::ConfirmHardReset(_))));
        }
        apply_branch(&mut app);
        assert!(app.popup.is_none(), "{}", screen(&app, 100));
        assert_eq!(f.git(&["rev-parse", "HEAD"]), base);
        assert_eq!(
            f.git(&["show", ":file"]),
            if mode == Soft { "index" } else { "base" }
        );
        assert_eq!(
            fs::read_to_string(f.root().join("file")).unwrap(),
            if mode == Hard { "base" } else { "worktree" }
        );
        assert_eq!(
            fs::read_to_string(f.root().join("other")).unwrap(),
            "untracked"
        );
        until(&mut app, &rx, |a| {
            a.history.graph.done
                && a.history.graph.selected().is_some_and(|c| c.id == base)
                && a.branches.current().is_some_and(|b| b.oid == base)
        });
    }
}

#[test]
fn reviewed_reset_rejects_a_switched_branch_or_moved_tip() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("First");
    f.write("file", "second");
    let tip = f.commit_all("Second");
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    until(&mut app, &rx, |a| {
        a.branches.data.is_some() && a.history.graph.done
    });
    key(&mut app, Down);
    open_reset(&mut app);
    key(&mut app, Down);
    key(&mut app, Down);
    key(&mut app, Enter);
    assert!(matches!(app.popup, Some(Popup::ConfirmHardReset(_))));
    key(&mut app, Enter);
    let dialog = app.pending_branch.take().unwrap();
    f.git(&["switch", "-qc", "other"]);
    assert!(dialog.operation.run(&app.repo).is_err());
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    f.git(&["switch", "main"]);
    f.write("file", "new");
    let new = f.commit_all("Another commit");
    assert!(dialog.operation.run(&app.repo).is_err());
    assert_eq!(f.git(&["rev-parse", "HEAD"]), new);
}

#[test]
fn history_offers_checkout_for_other_branch_tips_and_their_earlier_commits() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.git(&["switch", "-qc", "topic"]);
    f.write("file", "one");
    let earlier = f.commit_all("Topic work");
    f.write("file", "two");
    let tip = f.commit_all("Topic tip");
    f.git(&["switch", "main"]);
    let (mut app, rx) = f.app();
    key(&mut app, Tab);
    until(&mut app, &rx, |a| {
        a.history.graph.done && a.branches.data.is_some()
    });
    choose_action(&mut app, |a| matches!(a, Action::Scope));
    until(&mut app, &rx, |a| a.history.graph.done);
    for oid in [&earlier, &tip] {
        app.history.graph.index = app
            .history
            .graph
            .rows
            .iter()
            .position(|row| row.commit.as_ref().is_some_and(|c| c.id == *oid))
            .unwrap();
        key(&mut app, F(1));
        until(
            &mut app,
            &rx,
            |a| matches!(&a.popup,Some(Popup::Actions(items,_)) if !items.iter().any(|item| matches!(item,Action::CheckingBranches))),
        );
        let Some(Popup::Actions(items, _)) = &app.popup else {
            panic!()
        };
        assert!(
            !items
                .iter()
                .any(|a| matches!(a, Action::Branch(BranchOp::Reset(_))))
        );
        let index=items.iter().position(|a|matches!(a,Action::Branch(BranchOp::Checkout {branch,..}) if branch.display()=="topic")).unwrap();
        assert!(screen(&app, 120).contains("Checkout branch · topic"));
        for _ in 0..index {
            key(&mut app, Down);
        }
        key(&mut app, Enter);
        if *oid == earlier {
            key(&mut app, Esc);
        }
    }
    apply_branch(&mut app);
    assert_eq!(f.git(&["branch", "--show-current"]), "topic");
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
}
