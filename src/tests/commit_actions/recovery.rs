use super::*;

fn conflict(f: &Fixture, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(f.root())
        .args(args)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(f.git(&["status", "--short"]), "UU file");
}

fn choose_step(app: &mut App, step: Step) {
    choose_action(
        app,
        |a| matches!(a, Action::Branch(BranchOp::Sequence(s, _)) if *s == step),
    );
}

#[test]
fn abort_and_skip_list_all_staged_work_and_recheck_it() {
    let f = Fixture::new();
    f.write("file", "base");
    f.write("other", "old");
    f.commit_all("Base");
    f.write("file", "change");
    let tip = f.commit_all("Edit");
    let (mut app, rx) = history(&f);
    open(&mut app, &rx, "Revert this commit");
    apply_branch(&mut app);
    wait_review(&mut app, &rx);
    key(&mut app, Esc);
    f.write("new file", "unrelated");
    f.write("other", "unrelated");
    f.git(&["add", "new file", "other"]);
    let (mut app, _) = paused(&f, "revert");
    for action in [Step::Skip, Step::Abort] {
        choose_step(&mut app, action);
        let preview = screen(&app, 120);
        assert!(preview.contains("Delete from disk  new file"), "{preview}");
        assert!(preview.contains("Discard edits  other"));
        assert!(preview.contains("Discard edits  file"));
        key(&mut app, Esc);
    }
    choose_step(&mut app, Step::Abort);
    f.write("other", "even newer");
    f.git(&["add", "other"]);
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("changed")));
    assert_eq!(f.git(&["show", ":other"]), "even newer");
    assert_eq!(f.git(&["show", ":new file"]), "unrelated");
    assert_eq!(
        fs::read_to_string(f.root().join("new file")).unwrap(),
        "unrelated"
    );
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
}

#[test]
fn pick_conflict_preserves_hash_lines_subject_author_and_body() {
    for message in [
        "#42 Fix parser",
        "Fix parser\n\n#42 is the ticket\n\nOther work",
    ] {
        let f = Fixture::new();
        f.write("file", "base");
        f.commit_all("Base");
        f.git(&["switch", "-qc", "topic"]);
        f.write("file", "topic");
        f.git(&[
            "commit",
            "-qam",
            message,
            "--author",
            "Parser <parser@example.test>",
        ]);
        f.git(&["switch", "main"]);
        f.write("file", "main");
        let tip = f.commit_all("Main");
        conflict(&f, &["cherry-pick", "topic"]);
        f.write("file", "resolved");
        f.git(&["add", "file"]);
        let (mut app, _) = paused(&f, "cherry-pick");
        step(&mut app, Step::Continue);
        assert_eq!(f.git(&["show", "-s", "--format=%B"]), message);
        assert_eq!(f.git(&["show", "-s", "--format=%an"]), "Parser");
        assert_eq!(f.git(&["rev-parse", "HEAD^"]), tip);
    }
}

#[test]
fn blocked_next_pick_is_not_reported_as_empty() {
    let f = Fixture::new();
    f.write("file", "base");
    f.write("next", "base");
    f.commit_all("Base");
    f.git(&["switch", "-qc", "topic"]);
    f.write("file", "topic");
    f.commit_all("First");
    f.write("next", "topic");
    f.commit_all("Second");
    f.git(&["switch", "main"]);
    f.write("file", "main");
    f.commit_all("Main");
    conflict(&f, &["cherry-pick", "topic^", "topic"]);
    f.write("file", "resolved");
    f.git(&["add", "file"]);
    f.write("next", "local");
    let (mut app, _) = paused(&f, "cherry-pick");
    choose_step(&mut app, Step::Continue);
    apply_branch(&mut app);
    assert!(
        matches!(&app.popup, Some(Popup::ChangeError(e)) if !e.contains("skip this step") && !e.contains("Nothing is staged"))
    );
    assert_eq!(fs::read_to_string(f.root().join("next")).unwrap(), "local");
    assert_eq!(f.git(&["log", "-1", "--format=%s"]), "First");
    let (mut app, _) = paused(&f, "cherry-pick");
    choose_step(&mut app, Step::Continue);
    assert!(screen(&app, 120).contains("Second"));
    let plan = fs::read(f.root().join(".git/sequencer/todo")).unwrap();
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("could drop")));
    assert_eq!(
        fs::read(f.root().join(".git/sequencer/todo")).unwrap(),
        plan
    );
}

#[test]
fn multi_revert_review_shows_the_queue_and_rechecks_it() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.write("file", "selected");
    let first = f.commit_all("Earlier edit");
    f.write("other", "extra");
    let second = f.commit_all("Also reverted");
    f.write("file", "new");
    let tip = f.commit_all("Newer edit");
    conflict(&f, &["revert", "--no-edit", &first, &second]);
    f.write("file", "resolved");
    f.git(&["add", "file"]);
    let (mut app, _) = paused(&f, "revert");
    choose_step(&mut app, Step::Continue);
    let review = screen(&app, 120);
    assert!(
        review.contains("whole series")
            && review.contains("Also reverted")
            && review.contains("Earlier edit"),
        "{review}"
    );
    let plan = fs::read_to_string(f.root().join(".git/sequencer/todo")).unwrap();
    f.write(
        ".git/sequencer/todo",
        &format!("{}\n", plan.lines().next().unwrap()),
    );
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("changed")));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), tip);
    f.write(".git/sequencer/todo", &plan);
    let (mut app, _) = paused(&f, "revert");
    step(&mut app, Step::Continue);
    assert_eq!(f.git(&["rev-parse", "HEAD~2"]), tip);
    assert!(!f.root().join("other").exists());
}

#[test]
fn reftable_supports_revert_and_cherry_pick_recovery() {
    let f = Fixture::new();
    // Git versions before reftable support cannot create this fixture.
    let supports = Command::new("git")
        .args(["refs", "migrate", "-h"])
        .output()
        .unwrap();
    if !String::from_utf8_lossy(&supports.stdout).contains("ref-format")
        && !String::from_utf8_lossy(&supports.stderr).contains("ref-format")
    {
        return;
    }
    f.git(&["refs", "migrate", "--ref-format=reftable"]);
    assert_eq!(f.git(&["rev-parse", "--show-ref-format"]), "reftable");
    f.write("file", "base");
    f.commit_all("Base");
    f.write("file", "edit");
    let tip = f.commit_all("Change");
    let (mut app, rx) = history(&f);
    open(&mut app, &rx, "Revert this commit");
    apply_branch(&mut app);
    wait_review(&mut app, &rx);
    assert!(screen(&app, 120).contains("Revert \"Change\""));
    drop(app);
    let (mut app, _) = paused(&f, "revert");
    step(&mut app, Step::Continue);
    assert_eq!(f.git(&["rev-parse", "HEAD^"]), tip);
    f.write("file", "conflict");
    let before = f.commit_all("Conflict");
    conflict(&f, &["cherry-pick", &tip]);
    let (mut app, _) = paused(&f, "cherry-pick");
    step(&mut app, Step::Abort);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), before);
}

#[test]
fn unborn_revert_still_loads_changes_and_recovery() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Initial");
    f.write("file", "edit");
    let change = f.commit_all("Edit");
    f.git(&["switch", "--orphan", "new"]);
    let result = Command::new("git")
        .current_dir(f.root())
        .args(["revert", "--no-commit", &change])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let (app, _) = paused(&f, "revert");
    assert!(app.changes.status.as_ref().unwrap().unborn);
    assert!(
        app.actions()
            .iter()
            .any(|a| matches!(a, Action::Branch(BranchOp::Sequence(Step::Abort, _))))
    );
}

#[test]
fn message_scroll_is_bounded_and_preview_does_not_split_utf8_or_render_tabs_as_errors() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Initial");
    f.write("file", "edit");
    f.commit_all("Edit");
    f.git(&["revert", "--no-commit", "HEAD"]);
    let mut msg = "Review\n\n#\tfile\n".to_string();
    for i in 0..28 {
        msg.push_str(&format!("message {i}\n"));
    }
    msg.push_str(&"x".repeat(4095 - msg.len()));
    msg.push_str("ééé\n");
    f.write(".git/MERGE_MSG", &msg);
    let (mut app, _) = paused(&f, "revert");
    choose_step(&mut app, Step::Continue);
    let Some(Popup::BranchAction(dialog)) = &app.popup else {
        panic!()
    };
    let preview = dialog.revert_message().unwrap();
    assert!(!preview.contains('�'));
    assert!(preview.contains("preview truncated"));
    key(&mut app, End);
    let last = short_screen(&app);
    for _ in 0..10 {
        key(&mut app, Down);
    }
    assert_eq!(short_screen(&app), last);
    key(&mut app, Up);
    assert_ne!(short_screen(&app), last);
    key(&mut app, Home);
    assert!(short_screen(&app).contains("Review"));
}

#[test]
fn edited_pick_message_and_provenance_survive_continuing_a_series() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.git(&["switch", "-qc", "topic"]);
    f.write("file", "topic");
    let source = f.commit_all("#42 Fix parser");
    f.write("next", "other");
    f.commit_all("Later work");
    f.git(&["switch", "main"]);
    f.write("file", "main");
    let tip = f.commit_all("Main");
    conflict(&f, &["cherry-pick", "-x", "topic^", "topic"]);
    let prepared = fs::read_to_string(f.root().join(".git/MERGE_MSG")).unwrap();
    f.write(
        ".git/MERGE_MSG",
        &prepared.replace("Fix parser", "Fix parser after review"),
    );
    f.write("file", "resolved");
    f.git(&["add", "file"]);
    let (mut app, _) = paused(&f, "cherry-pick");
    step(&mut app, Step::Continue);
    assert_eq!(f.git(&["rev-parse", "HEAD~2"]), tip);
    assert_eq!(
        f.git(&["log", "-1", "--format=%B", "HEAD^"]),
        format!("#42 Fix parser after review\n\n(cherry picked from commit {source})")
    );
    assert_eq!(f.git(&["show", "HEAD:next"]), "other");
}
