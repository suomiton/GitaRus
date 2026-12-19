use super::*;
use crate::app::Action;
use KeyCode::*;

fn index(f: &Fixture) -> Vec<u8> {
    let output = Command::new("git")
        .current_dir(f.root())
        .args(["show", ":file"])
        .output()
        .unwrap();
    assert!(output.status.success());
    output.stdout
}

fn assert_state(f: &Fixture, staged: &str, disk: &str) {
    assert_eq!(String::from_utf8(index(f)).unwrap(), staged);
    assert_eq!(fs::read_to_string(f.root().join("file")).unwrap(), disk);
}

pub(super) fn select(app: &mut App, rx: &Receiver<Msg>) {
    until(app, rx, |a| a.preview.patch.is_some());
    choose_action(app, |a| matches!(a, crate::app::Action::Hunks));
    wait_review(app, rx);
    assert!(
        matches!(app.popup, Some(Popup::Selection(_))),
        "{}",
        screen(app, 120)
    );
}

pub(super) fn submit(app: &mut App, rx: &Receiver<Msg>, code: KeyCode) {
    key(app, code);
    assert!(app.changes.index_busy);
    until(app, rx, |a| !a.changes.index_busy);
    assert!(app.popup.is_none(), "{}", screen(app, 120));
}

#[test]
fn separate_hunks_and_staged_discard_preserve_the_other_side() {
    let f = Fixture::new();
    let base = format!("first\n{}last", "same\n".repeat(18));
    let first = base.replace("first", "a\tb\nextra");
    let last = base.replace("last", "new last");
    let both = first.replace("last", "new last");
    f.write("file", &base);
    f.commit_all("Base");
    f.write("file", &both);
    let (mut app, rx) = f.app();
    select(&mut app, &rx);
    assert!(screen(&app, 120).contains("Hunk 1/2"));
    key(&mut app, F(1));
    for _ in 0..7 {
        key(&mut app, Down);
    }
    assert!(short_screen(&app).contains("Return to file"));
    key(&mut app, Esc);
    key(&mut app, Down);
    assert!(screen(&app, 48).contains("Hunk 2/2"));
    submit(&mut app, &rx, Char(' '));
    assert_state(&f, &last, &both);

    key(&mut app, F(4));
    select(&mut app, &rx);
    submit(&mut app, &rx, Char(' '));
    assert_state(&f, &base, &both);
    select(&mut app, &rx);
    key(&mut app, Down);
    submit(&mut app, &rx, Char(' '));
    key(&mut app, F(4));
    select(&mut app, &rx);
    key(&mut app, Char('r'));
    assert!(screen(&app, 120).contains("index + disk"));
    key(&mut app, Esc);
    assert_state(&f, &last, &both);
    key(&mut app, Char('r'));
    submit(&mut app, &rx, Enter);
    assert_state(&f, &base, &first);
    select(&mut app, &rx);
    key(&mut app, Char('r'));
    submit(&mut app, &rx, Enter);
    assert_state(&f, &base, &base);
}

#[test]
fn line_ranges_and_single_additions_keep_context_crlf_and_unterminated_lines() {
    let f = Fixture::new();
    let base = "same\r\nold\r\nsame\r\nold\r\nsame\r\nend";
    let both = "same\r\nnew\r\nsame\r\nnew\r\n\textra\r\nsame\r\nend";
    let staged = "same\r\nold\r\nsame\r\nnew\r\nsame\r\nend";
    f.write("file", base);
    f.commit_all("Base");
    f.write("file", both);
    let (mut app, rx) = f.app();
    select(&mut app, &rx);
    // Re-entering line mode must keep the cursor and range anchor.
    for code in [Char('l'), Down, Down, Char('x'), Down, Char('l')] {
        key(&mut app, code);
    }
    assert!(screen(&app, 100).contains("stage 2 lines"));
    submit(&mut app, &rx, Char(' '));
    assert_state(&f, staged, both);
    key(&mut app, F(4));
    select(&mut app, &rx);
    key(&mut app, Char('x'));
    key(&mut app, Down);
    submit(&mut app, &rx, Char(' '));
    assert_state(&f, base, both);
    select(&mut app, &rx);
    key(&mut app, Char('l'));
    for _ in 0..4 {
        key(&mut app, Down);
    }
    submit(&mut app, &rx, Char(' '));
    let extra = base.replace("same\r\nend", "\textra\r\nsame\r\nend");
    assert_state(&f, &extra, both);
    select(&mut app, &rx);
    for code in [Char('x'), Down, Char('r')] {
        key(&mut app, code);
    }
    submit(&mut app, &rx, Enter);
    assert_state(&f, &extra, &both.replacen("new", "old", 1));
}

#[test]
fn stale_and_overlapping_edits_never_fall_back_to_whole_file() {
    let f = Fixture::new();
    f.write("file", "original\n");
    f.commit_all("Base");
    f.write("file", "staged\n");
    f.git(&["add", "file"]);
    f.write("file", "working\n");
    let (mut app, rx) = f.app();
    select(&mut app, &rx);
    key(&mut app, Char('r'));
    key(&mut app, Enter);
    until(&mut app, &rx, |a| !a.changes.index_busy);
    assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
    assert_state(&f, "staged\n", "working\n");
    key(&mut app, Esc);
    key(&mut app, F(4));
    select(&mut app, &rx);
    key(&mut app, Char('l'));
    f.write("file", "working\nnew work\n");
    key(&mut app, Char(' '));
    until(&mut app, &rx, |a| !a.changes.index_busy);
    assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
    assert_state(&f, "staged\n", "working\nnew work\n");
}

#[test]
fn binary_rename_and_truncated_previews_keep_file_actions() {
    let f = Fixture::new();
    f.write("file", "base\n");
    f.write("other", "rename\n");
    f.write("z", "binary\0");
    f.commit_all("Base");
    f.git(&["mv", "other", "name"]);
    f.write("file", &"a\n".repeat(PREVIEW_BYTES));
    f.write("z", "binary\0new");
    let (mut app, rx) = f.app();
    for _ in 0..3 {
        until(&mut app, &rx, |a| a.preview.patch.is_some());
        assert!(!app.actions().iter().any(|a| matches!(a, Action::Hunks)));
        assert!(!screen(&app, 120).contains("h hunks"));
        key(&mut app, Char('h'));
        wait_review(&mut app, &rx);
        assert!(
            matches!(app.popup, Some(Popup::ChangeError(_))),
            "{}",
            screen(&app, 120)
        );
        key(&mut app, Esc);
        assert!(
            app.actions()
                .iter()
                .any(|a| matches!(a, crate::app::Action::Index))
        );
        key(&mut app, Down);
    }
    assert_eq!(index(&f), b"base\n");
}

#[test]
fn additions_and_untracked_files_do_not_offer_partial_actions() {
    let f = Fixture::new();
    f.write("added", "staged\n");
    f.git(&["add", "added"]);
    f.write("untracked", "new\n");
    let (mut app, rx) = f.app();
    for status in ["A", "?"] {
        until(&mut app, &rx, |a| a.preview.patch.is_some());
        assert_eq!(app.changes.selected().unwrap().1.status, status);
        assert!(!app.actions().iter().any(|a| matches!(a, Action::Hunks)));
        key(&mut app, Down);
    }
}

#[test]
fn blank_context_survives_suppress_blank_empty_on_both_sides() {
    let f = Fixture::new();
    f.git(&["config", "diff.suppressBlankEmpty", "true"]);
    let base = "one\n\nold\n\nend\n";
    let edit = "one\n\nnew\n\nend\n";
    f.write("file", base);
    f.commit_all("Base");
    f.write("file", edit);
    let (mut app, rx) = f.app();
    select(&mut app, &rx);
    submit(&mut app, &rx, Char(' '));
    assert_state(&f, edit, edit);
    select(&mut app, &rx);
    submit(&mut app, &rx, Char(' '));
    assert_state(&f, base, edit);
}

#[test]
fn missing_working_file_allows_unstage_but_not_discard_or_working_blame() {
    let f = Fixture::new();
    let base = format!("first\n{}last\n", "same\n".repeat(12));
    let edit = base.replace("first", "changed").replace("last", "later");
    f.write("file", &base);
    f.commit_all("Base");
    f.write("file", &edit);
    f.git(&["add", "file"]);
    fs::remove_file(f.root().join("file")).unwrap();
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.preview.patch.is_some());
    assert!(!app.actions().iter().any(|a| matches!(a, Action::Blame(..))));
    select(&mut app, &rx);
    key(&mut app, Char('r'));
    key(&mut app, Enter);
    until(&mut app, &rx, |a| !a.changes.index_busy);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(s)) if s.contains("working file")));
    assert_eq!(index(&f), edit.as_bytes());
    assert!(!f.root().join("file").exists());
    key(&mut app, Esc);
    select(&mut app, &rx);
    submit(&mut app, &rx, Char(' '));
    assert_eq!(index(&f), base.replace("last", "later").as_bytes());
    assert!(!f.root().join("file").exists());
    key(&mut app, F(4));
    until(&mut app, &rx, |a| a.preview.patch.is_some());
    assert_eq!(app.changes.selected().unwrap().1.status, "D");
    assert!(
        !app.actions()
            .iter()
            .any(|a| matches!(a, Action::Blame(..) | Action::Hunks))
    );
    assert!(
        app.actions()
            .iter()
            .any(|a| matches!(a, Action::FileHistory(_)))
    );
}

#[test]
fn single_deletions_and_staged_line_discard_touch_only_the_selected_bytes() {
    let f = Fixture::new();
    let base = "start\nremoved\nkeep\nend";
    let edited = "start\nkeep\nadded\nend";
    f.write("file", base);
    f.commit_all("Base");
    f.write("file", edited);
    let (mut app, rx) = f.app();
    select(&mut app, &rx);
    key(&mut app, Char('l'));
    submit(&mut app, &rx, Char(' '));
    assert_state(&f, "start\nkeep\nend", edited);
    select(&mut app, &rx);
    submit(&mut app, &rx, Char(' '));
    assert_state(&f, edited, edited);
    select(&mut app, &rx);
    for code in [Char('l'), Down, Char('r')] {
        key(&mut app, code);
    }
    submit(&mut app, &rx, Enter);
    assert_state(&f, "start\nkeep\nend", "start\nkeep\nend");
}

#[test]
fn invalid_unterminated_selection_and_changed_index_leave_both_copies_alone() {
    let f = Fixture::new();
    f.write("file", "first\nend");
    f.commit_all("Base");
    f.write("file", "first\nnew");
    let (mut app, rx) = f.app();
    select(&mut app, &rx);
    for code in [Char('l'), Down, Char(' ')] {
        key(&mut app, code);
    }
    until(&mut app, &rx, |a| !a.changes.index_busy);
    assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
    assert_state(&f, "first\nend", "first\nnew");
    key(&mut app, Esc);
    select(&mut app, &rx);
    key(&mut app, Char('r'));
    f.write("file", "other\nnew");
    f.git(&["add", "file"]);
    f.write("file", "first\nnew");
    key(&mut app, Enter);
    until(&mut app, &rx, |a| !a.changes.index_busy);
    assert!(matches!(app.popup, Some(Popup::ChangeError(_))));
    assert_state(&f, "other\nnew", "first\nnew");
}

#[test]
fn discard_cannot_normalize_other_lines_in_a_mixed_file() {
    let f = Fixture::new();
    f.git(&["config", "core.autocrlf", "true"]);
    f.write("file", "a\r\nb\r\nc\r\n");
    f.commit_all("Base");
    let edit = "a\r\nb\nc changed\r\n";
    f.write("file", edit);
    let (mut app, rx) = f.app();
    select(&mut app, &rx);
    key(&mut app, Char('r'));
    key(&mut app, Enter);
    until(&mut app, &rx, |a| !a.changes.index_busy);
    assert!(matches!(&app.popup,Some(Popup::ChangeError(s)) if s.contains("line endings")));
    assert_state(&f, "a\nb\nc\n", edit);
}

#[test]
fn discard_refuses_lossy_checkout_conversion_before_touching_either_copy() {
    for (attr, ending) in [("text=auto", "\r\n"), ("text eol=crlf", "\n")] {
        let base = format!("start\n{}end\n", "same\n".repeat(12));
        let first = base.replace("start", "first");
        let edited = first.replace("end", "last");
        let disk = edited.replace('\n', ending);
        // Unstaged discard, staged discard with independent edits, and --index.
        for staged in [&base, &first, &edited] {
            let f = Fixture::new();
            f.git(&["config", "core.eol", "lf"]);
            f.write(".gitattributes", &format!("* {attr}\n"));
            f.write("file", &base);
            f.commit_all("Base");
            f.write("file", &staged.replace('\n', ending));
            f.git(&["add", "file"]);
            f.write("file", &disk);
            let (mut app, rx) = f.app();
            select(&mut app, &rx);
            assert_eq!(
                app.changes.selected().unwrap().0 == Side::Staged,
                staged != &base
            );
            key(&mut app, Char('r'));
            key(&mut app, Enter);
            until(&mut app, &rx, |a| !a.changes.index_busy);
            assert_state(&f, staged, &disk);
            assert!(
                matches!(&app.popup, Some(Popup::ChangeError(s)) if s.contains("line endings"))
            );
        }
    }
}

#[test]
fn staged_discard_checks_attributes_that_only_remain_in_the_index() {
    let f = Fixture::new();
    f.write(".gitattributes", "file text eol=crlf\n");
    f.write("file", "start\nkeep\n");
    f.commit_all("Base");
    let edit = "first\nkeep\n";
    f.write("file", edit);
    f.git(&["add", "file"]);
    fs::remove_file(f.root().join(".gitattributes")).unwrap();
    let (mut app, rx) = f.app();
    select(&mut app, &rx);
    key(&mut app, Char('r'));
    key(&mut app, Enter);
    until(&mut app, &rx, |a| !a.changes.index_busy);
    assert_state(&f, edit, edit);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(s)) if s.contains("line endings")));
}

#[test]
fn discard_allows_crlf_when_git_converts_it_back_exactly() {
    let f = Fixture::new();
    f.write(".gitattributes", "file text eol=crlf\n");
    let base = "start\r\n\r\nkeep\r\nend\r\n";
    f.write("file", base);
    f.commit_all("Base");
    for staged in [false, true] {
        f.write("file", "start\r\nadded\r\n\r\nkeep\r\nend\r\n");
        if staged {
            f.git(&["add", "file"]);
        }
        let (mut app, rx) = f.app();
        select(&mut app, &rx);
        key(&mut app, Char('l'));
        key(&mut app, Char('r'));
        submit(&mut app, &rx, Enter);
        assert_state(&f, &base.replace("\r\n", "\n"), base);
    }
}

#[test]
fn conflict_cannot_enter_selection_or_stage_any_path() {
    let f = Fixture::new();
    f.write("file", "base\n");
    f.commit_all("Base");
    f.git(&["switch", "-qc", "feature"]);
    f.write("file", "theirs\n");
    f.commit_all("Other");
    f.git(&["switch", "main"]);
    f.write("file", "ours\n");
    f.commit_all("Main");
    let merge = Command::new("git")
        .current_dir(f.root())
        .args(["merge", "feature"])
        .output()
        .unwrap();
    assert!(!merge.status.success());
    let index = f.git(&["ls-files", "-u"]);
    let disk = fs::read(f.root().join("file")).unwrap();
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.preview.patch.is_some());
    assert!(!app.actions().iter().any(|a| matches!(a, Action::Hunks)));
    key(&mut app, Char('h'));
    wait_review(&mut app, &rx);
    assert!(matches!(&app.popup,Some(Popup::ChangeError(s)) if s.contains("conflicts")));
    assert_eq!(f.git(&["ls-files", "-u"]), index);
    assert_eq!(fs::read(f.root().join("file")).unwrap(), disk);
}
