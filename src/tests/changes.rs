use super::*;
use crate::branches::BranchOp;
use KeyCode::*;
use crossterm::event::{KeyEventKind, ModifierKeyCode};

fn space(app: &mut App, rx: &Receiver<Msg>) {
    key(app, Char(' '));
    assert!(app.changes.index_busy);
    until(app, rx, |a| !a.changes.index_busy);
    assert!(!matches!(app.popup, Some(Popup::ChangeError(_))));
}

fn apply_change(app: &mut App) {
    let op = app.changes.pending_commit.take().unwrap();
    let result = op.commit(&app.repo);
    app.finish_change(op, result);
}

fn shift(app: &mut App, kind: KeyEventKind) {
    app.key(KeyEvent::new_with_kind(
        Modifier(ModifierKeyCode::LeftShift),
        KeyModifiers::SHIFT,
        kind,
    ));
}

#[test]
fn mark_stage_switch_unstage_and_commit_only_the_index() {
    let f = Fixture::new();
    for file in ["a", "b", "c[*]"] {
        f.write(file, "first\n");
    }
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    key(&mut app, Char('c'));
    assert!(app.popup.is_none());
    key(&mut app, Char('x'));
    key(&mut app, Down);
    key(&mut app, Down);
    key(&mut app, Char('x'));
    key(&mut app, Up); // The unmarked cursor must not be added to the batch.
    assert!(screen(&app, 120).contains("2 marked"));
    space(&mut app, &rx);
    assert_eq!(f.git(&["diff", "--cached", "--name-only"]), "a\nc[*]");
    assert!(app.changes.marked.is_empty());
    assert_eq!(app.changes.selected().unwrap().1.path, Path::new("b"));
    shift(&mut app, KeyEventKind::Press);
    shift(&mut app, KeyEventKind::Release);
    assert_eq!(app.changes.selected().unwrap().0, Side::Staged);
    key(&mut app, Char('x'));
    key(&mut app, Down);
    key(&mut app, Char('x'));
    space(&mut app, &rx);
    assert_eq!(f.git(&["ls-files"]), "");
    assert_eq!(
        fs::read_to_string(f.root().join("c[*]")).unwrap(),
        "first\n"
    );
    space(&mut app, &rx);
    let name = f.git(&["ls-files"]);
    f.write(&name, "later\n");
    key(&mut app, F(4));
    let before = app.changes.index;
    shift(&mut app, KeyEventKind::Press);
    key(&mut app, Char('X'));
    shift(&mut app, KeyEventKind::Release);
    assert_eq!(app.changes.index, before);
    key(&mut app, Char('c'));
    app.paste("discard draft");
    key(&mut app, Esc);
    assert!(matches!(app.popup, Some(Popup::DiscardDraft { .. })));
    key(&mut app, Enter);
    assert!(app.changes.pending_commit.is_none() && app.popup.is_none());
    key(&mut app, Char('c'));
    key(&mut app, Enter);
    assert!(matches!(&app.popup, Some(Popup::Commit(d)) if d.error.is_some()));
    app.paste("Stage a file\r\n\r\nWith a body");
    key(&mut app, Enter);
    apply_change(&mut app);
    assert_eq!(
        f.git(&["show", "-s", "--format=%B"]),
        "Stage a file\n\nWith a body"
    );
    assert_eq!(f.git(&["show", &format!("HEAD:{name}")]), "first");
    assert_eq!(fs::read_to_string(f.root().join(name)).unwrap(), "later\n");
    until(&mut app, &rx, |a| {
        a.changes
            .outgoing
            .as_ref()
            .is_some_and(|o| o.commits.len() == 1)
    });
    assert!(screen(&app, 120).contains("Stage a file"));
}

fn remote(f: &Fixture, root: &Path, name: &str) {
    let path = root.join(name);
    f.git(&["init", "--bare", "-q", path.to_str().unwrap()]);
    f.git(&["remote", "add", name, path.to_str().unwrap()]);
}

fn is_sync(action: &crate::app::Action) -> bool {
    matches!(action, crate::app::Action::Branch(BranchOp::Sync(_)))
}

fn review_sync(app: &mut App, rx: &Receiver<Msg>) {
    until(app, rx, |a| a.actions().iter().any(is_sync));
    choose_action(app, is_sync);
}

fn write_commands(app: &App) -> Vec<String> {
    app.repo
        .console
        .tail(None, 100)
        .iter()
        .filter(|row| row.kind == crate::console::Kind::Command)
        .map(|row| row.text())
        .collect()
}

#[test]
fn sync_publishes_the_current_branch_on_its_first_sync() {
    let f = Fixture::new();
    f.write("base", "base");
    let tip = f.commit_all("Base");
    let storage = tempdir().unwrap();
    remote(&f, storage.path(), "team");
    f.git(&["push", "team", "main"]);
    f.git(&["switch", "--no-track", "-c", "topic"]);

    let (mut app, rx) = f.app();
    key(&mut app, BackTab);
    until(&mut app, &rx, |a| a.actions().iter().any(is_sync));
    key(&mut app, Up);
    assert!(!app.actions().iter().any(is_sync));
    key(&mut app, Down);
    key(&mut app, Enter);
    assert!(app.popup.is_none() && app.pending_branch.is_none());
    assert!(screen(&app, 120).contains("Already on topic"));
    key(&mut app, F(1));
    assert!(matches!(&app.popup, Some(Popup::Actions(actions, _)) if actions.iter().any(is_sync)));
    key(&mut app, Esc);
    review_sync(&mut app, &rx);
    assert!(screen(&app, 120).contains("team/topic and set it as the upstream"));
    key(&mut app, Esc);
    assert!(f.git(&["ls-remote", "--heads", "team", "topic"]).is_empty());
    review_sync(&mut app, &rx);
    apply_branch(&mut app);
    assert!(app.popup.is_none());
    assert_eq!(f.git(&["rev-parse", "--abbrev-ref", "@{u}"]), "team/topic");
    assert_eq!(
        f.git(&["ls-remote", "--heads", "team", "topic"]),
        format!("{tip}\trefs/heads/topic")
    );
    let commands = write_commands(&app);
    assert_eq!(commands.len(), 1);
    assert!(commands[0].contains("push --no-follow-tags --set-upstream"));
}

fn diverged_fork(conflict: bool) -> (Fixture, TempDir, String) {
    let f = Fixture::new();
    let storage = tempdir().unwrap();
    for name in ["team", "fork"] {
        remote(&f, storage.path(), name);
    }
    f.write("base", "base\n");
    f.commit_all("Base");
    f.git(&["push", "-u", "team", "main:trunk"]);
    f.git(&["push", "fork", "main:published"]);
    f.git(&["switch", "-qc", "incoming"]);
    f.write("base", "incoming\n");
    let incoming = f.commit_all("Incoming");
    f.git(&["push", "team", "HEAD:trunk"]);
    f.git(&["switch", "-q", "main"]);
    f.write(if conflict { "base" } else { "local" }, "local\n");
    f.commit_all("Local");
    f.git(&["config", "branch.main.pushRemote", "fork"]);
    f.git(&[
        "config",
        "remote.fork.push",
        "refs/heads/main:refs/heads/published",
    ]);
    (f, storage, incoming)
}

#[test]
fn branch_counts_follow_the_push_remote_and_refspec_independently_of_pull() {
    let (f, _storage, _) = diverged_fork(false);
    // The local commit is already on the fork, but not on team/trunk.
    f.git(&["push", "fork", "main:published"]);
    f.git(&["commit", "--allow-empty", "-qm", "Second local"]);
    let repo = Repo::discover(f.root()).unwrap();
    let counts = || {
        let branches = repo.branches(&Job::default()).unwrap();
        let main = branches.items.iter().find(|b| b.current).unwrap();
        (main.incoming, main.outgoing)
    };
    assert_eq!(counts(), (Some(1), Some(1)));

    // With no push refspec the app proposes fork/main, even in simple mode.
    f.git(&["config", "--unset", "remote.fork.push"]);
    f.git(&["config", "push.default", "simple"]);
    f.git(&["push", "fork", "main~2:refs/heads/main"]);
    assert_eq!(counts(), (Some(1), Some(2)));
    f.git(&["push", "fork", "main"]);
    assert_eq!(counts(), (Some(1), None));

    f.git(&["config", "--unset", "branch.main.pushRemote"]);
    f.git(&["config", "push.default", "upstream"]);
    assert_eq!(counts(), (Some(1), Some(2)));
}

#[test]
fn sync_reviews_both_destinations_then_rebases_and_pushes_to_the_fork() {
    let (f, _storage, incoming) = diverged_fork(false);
    let (mut app, rx) = f.app();
    review_sync(&mut app, &rx);
    let review = screen(&app, 34);
    for name in ["refs/heads/trunk", "team", "fork/published"] {
        assert!(review.contains(name), "{review}");
    }
    apply_branch(&mut app);
    assert!(app.popup.is_none());
    let tip = f.git(&["rev-parse", "HEAD"]);
    assert_eq!(f.git(&["rev-parse", "HEAD^"]), incoming);
    assert_eq!(
        f.git(&["ls-remote", "fork", "refs/heads/published"]),
        format!("{tip}\trefs/heads/published")
    );
    assert_eq!(f.git(&["rev-parse", "--abbrev-ref", "@{u}"]), "team/trunk");
    let commands = write_commands(&app);
    assert_eq!(commands.len(), 2);
    assert!(commands[0].contains("pull --rebase") && commands[1].contains("push --no-follow-tags"));
}

#[test]
fn sync_stops_before_pushing_if_the_pull_conflicts() {
    let (f, _storage, _) = diverged_fork(true);
    let (mut app, rx) = f.app();
    review_sync(&mut app, &rx);
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("Rebase paused")));
    assert!(
        app.repo
            .status(&Job::default())
            .unwrap()
            .pending_rebase
            .is_some()
    );
    let commands = write_commands(&app);
    assert_eq!(commands.len(), 1);
    assert!(commands[0].contains("pull --rebase"));
}

#[test]
fn sync_rechecks_the_push_target_before_pulling_and_reports_a_rejected_push() {
    let (f, _storage, incoming) = diverged_fork(false);
    let (mut app, rx) = f.app();
    review_sync(&mut app, &rx);
    f.git(&[
        "config",
        "remote.fork.push",
        "refs/heads/main:refs/heads/elsewhere",
    ]);
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("destination changed")));
    assert!(write_commands(&app).is_empty());

    // Publishing the pre-rebase tip makes a later push of the replayed commit non-fast-forward.
    let original = f.git(&["rev-parse", "HEAD"]);
    f.git(&["push", "fork", "main:elsewhere"]);
    key(&mut app, Esc);
    review_sync(&mut app, &rx);
    apply_branch(&mut app);
    assert!(
        matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("Pull completed") && e.contains("rejected"))
    );
    assert_eq!(f.git(&["rev-parse", "HEAD^"]), incoming);
    assert_eq!(
        f.git(&["ls-remote", "fork", "refs/heads/elsewhere"]),
        format!("{original}\trefs/heads/elsewhere")
    );
}

#[test]
fn first_push_then_pull_with_rebase_preserves_untracked_and_blocks_dirty_files() {
    let f = Fixture::new();
    f.write("base", "base");
    f.commit_all("Base");
    let storage = tempdir().unwrap();
    remote(&f, storage.path(), "origin");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| {
        a.changes
            .outgoing
            .as_ref()
            .is_some_and(|o| o.commits.len() == 1)
    });
    key(&mut app, Char('p'));
    assert!(app.pending_branch.is_none());
    apply_branch(&mut app);
    assert_eq!(f.git(&["rev-parse", "--abbrev-ref", "@{u}"]), "origin/main");
    until(&mut app, &rx, |a| {
        a.changes
            .outgoing
            .as_ref()
            .is_some_and(|o| o.commits.is_empty())
            && a.changes
                .status
                .as_ref()
                .is_some_and(|s| s.pull_source.is_some())
    });
    assert!(screen(&app, 120).contains("No unpushed commits"));

    let peer = Fixture::new();
    peer.git(&[
        "remote",
        "add",
        "origin",
        storage.path().join("origin").to_str().unwrap(),
    ]);
    peer.git(&["pull", "origin", "main"]);
    peer.write("incoming", "from peer");
    let remote_tip = peer.commit_all("Incoming");
    peer.git(&["push", "origin", "main"]);

    f.git(&["config", "rebase.autoStash", "true"]);
    f.write("base", "dirty");
    key(&mut app, Char('s'));
    assert!(app.pending_branch.is_none());
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("base")));
    assert!(!f.root().join("incoming").exists());
    key(&mut app, Esc);
    f.git(&["add", "base"]);
    key(&mut app, Char('s'));
    assert!(app.pending_branch.is_none());
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("base")));
    key(&mut app, Esc);
    f.write("base", "base");
    f.git(&["add", "base"]);
    f.write("incoming", "local collision");
    key(&mut app, Char('s'));
    assert!(app.pending_branch.is_none());
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("incoming")));
    assert_eq!(
        fs::read_to_string(f.root().join("incoming")).unwrap(),
        "local collision"
    );
    key(&mut app, Esc);
    fs::rename(f.root().join("incoming"), f.root().join("unrelated")).unwrap();
    f.write("local", "local");
    f.git(&["add", "local"]);
    f.git(&["commit", "-qm", "Local"]);
    until(&mut app, &rx, |a| a.changes.outgoing.is_some());
    key(&mut app, Char('p'));
    assert!(app.pending_branch.is_none());
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("rejected")));
    key(&mut app, Esc);
    // The pull review names the local tip, so wait for the commit made above.
    let local = f.git(&["rev-parse", "HEAD"]);
    until(&mut app, &rx, |a| {
        a.changes.status.as_ref().is_some_and(|s| s.oid == local)
    });
    key(&mut app, Char('s'));
    assert!(app.pending_branch.is_none());
    apply_branch(&mut app);
    assert!(app.popup.is_none());
    assert_eq!(f.git(&["rev-parse", "HEAD^"]), remote_tip);
    assert_eq!(f.git(&["show", "-s", "--format=%s"]), "Local");
    assert_eq!(
        fs::read_to_string(f.root().join("unrelated")).unwrap(),
        "local collision"
    );
}

#[test]
fn outgoing_and_push_follow_the_fork_refspec_independently_of_pull() {
    let f = Fixture::new();
    f.write("base", "1");
    let base = f.commit_all("Shared base");
    let storage = tempdir().unwrap();
    remote(&f, storage.path(), "upstream");
    remote(&f, storage.path(), "fork");
    f.git(&["push", "fork", "main:published"]);
    f.write("base", "2");
    let tip = f.commit_all("Ready for the fork");
    f.git(&["push", "-u", "upstream", "main:trunk"]);
    f.git(&["config", "branch.main.pushRemote", "fork"]);
    f.git(&[
        "config",
        "remote.fork.push",
        "refs/heads/main:refs/heads/published",
    ]);
    let repo = Repo::discover(f.root()).unwrap();
    let data = repo.outgoing(&Job::default(), 10).unwrap();
    assert_eq!(data.commits.len(), 1);
    assert!(data.commits[0].ends_with("Ready for the fork"));
    assert_eq!(f.git(&["rev-parse", "fork/published"]), base);
    let target = data.target.unwrap();
    assert_eq!(target.display(), "fork/published");
    BranchOp::Push(target).run(&repo).unwrap();
    assert_eq!(f.git(&["rev-parse", "fork/published"]), tip);
    assert_eq!(
        f.git(&["rev-parse", "--abbrev-ref", "@{u}"]),
        "upstream/trunk"
    );
    assert!(
        repo.outgoing(&Job::default(), 10)
            .unwrap()
            .commits
            .is_empty()
    );
}

#[test]
fn failed_commit_keeps_the_message_and_staged_files() {
    let f = Fixture::new();
    f.write("a", "a");
    f.git(&["add", "a"]);
    f.git(&["config", "commit.gpgSign", "true"]);
    f.git(&["config", "gpg.program", "missing-signing-program-for-test"]);
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    key(&mut app, Char('c'));
    app.paste("Keep this draft");
    key(&mut app, Enter);
    apply_change(&mut app);
    assert!(
        matches!(&app.popup, Some(Popup::Commit(d)) if d.message.value == "Keep this draft" && d.error.is_some())
    );
    assert_eq!(f.git(&["diff", "--cached", "--name-only"]), "a");
    f.git(&["config", "commit.gpgSign", "false"]);
    key(&mut app, Enter);
    apply_change(&mut app);
    assert_eq!(f.git(&["show", "-s", "--format=%s"]), "Keep this draft");
}

#[test]
fn unstaging_a_rename_preserves_the_working_copy_and_other_staged_paths() {
    let f = Fixture::new();
    f.write("old name", "contents");
    f.commit_all("Base");
    f.git(&["mv", "old name", "new [name]"]);
    f.write("also staged", "independent");
    f.git(&["add", "also staged"]);
    let repo = Repo::discover(f.root()).unwrap();
    let status = repo.status(&Job::default()).unwrap();
    let (side, rename) = status.files.iter().find(|(_, f)| f.status == "R").unwrap();
    repo.change_index(*side, std::slice::from_ref(rename))
        .unwrap();
    assert_eq!(f.git(&["diff", "--cached", "--name-only"]), "also staged");
    assert!(!f.root().join("old name").exists());
    assert_eq!(
        fs::read_to_string(f.root().join("new [name]")).unwrap(),
        "contents"
    );
}

#[test]
fn edit_targets_the_highlighted_working_copy_from_the_list_and_preview() {
    use crate::app::Action;
    let f = Fixture::new();
    f.write("first", "base");
    f.write("second", "base");
    f.commit_all("Base");
    f.git(&["mv", "first", "renamed file"]);
    f.write("second", "unstaged");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    key(&mut app, Char('e'));
    assert_eq!(
        app.changes.pending_editor.take().unwrap(),
        Path::new("renamed file")
    );
    key(&mut app, Char('x'));
    key(&mut app, Down);
    key(&mut app, Enter);
    assert!(app.focus == Focus::Preview);
    choose_action(&mut app, |a| matches!(a, Action::EditFile));
    assert_eq!(
        app.changes.pending_editor.take().unwrap(),
        Path::new("second")
    );
    key(&mut app, Tab);
    key(&mut app, Char('e'));
    assert!(app.changes.pending_editor.is_none());
    assert!(!app.actions().iter().any(|a| matches!(a, Action::EditFile)));
}

#[test]
fn editing_a_missing_working_copy_reports_its_path_and_keeps_it_deleted() {
    let f = Fixture::new();
    f.write("removed", "base");
    f.commit_all("Base");
    fs::remove_file(f.root().join("removed")).unwrap();
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    key(&mut app, Char('e'));
    let path = app.changes.pending_editor.take().unwrap();
    let error = crate::editor::open(&app.repo, &path).unwrap_err();
    assert!(error.to_string().contains("working copy of removed"));
    assert!(!f.root().join(path).exists());
}

#[test]
fn push_requires_a_loaded_target_and_unmodified_shortcut() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    let storage = tempdir().unwrap();
    remote(&f, storage.path(), "origin");
    let (mut app, rx) = f.app();
    key(&mut app, Char('p'));
    assert!(app.popup.is_none() && app.pending_branch.is_none());
    until(&mut app, &rx, |a| a.changes.outgoing.is_some());
    for modifier in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
        for c in ['p', 's', 'r', 'x', 'q', ' '] {
            app.key(KeyEvent::new(Char(c), modifier));
            assert!(
                app.popup.is_none()
                    && !app.quit
                    && !app.changes.index_busy
                    && app.changes.marked.is_empty()
            );
        }
    }
    key(&mut app, Char('p'));
    assert!(screen(&app, 120).contains("Push refs/heads/main to origin/main?"));
    key(&mut app, Esc);
    assert!(app.pending_branch.is_none());
    key(&mut app, Char('p'));
    f.git(&[
        "config",
        "remote.origin.push",
        "refs/heads/main:refs/heads/elsewhere",
    ]);
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("destination changed")));
    assert!(f.git(&["ls-remote", "--heads", "origin"]).is_empty());
}

#[test]
fn untracked_folders_expand_on_demand_for_individual_staging() {
    let f = Fixture::new();
    fs::create_dir(f.root().join("folder")).unwrap();
    f.write("folder/first", "one");
    f.write("folder/second", "two");
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    assert!(app.changes.selected().unwrap().1.untracked_directory());
    key(&mut app, Enter);
    until(&mut app, &rx, |a| {
        a.changes.status.as_ref().unwrap().files.len() == 2
    });
    space(&mut app, &rx);
    assert_eq!(f.git(&["diff", "--cached", "--name-only"]), "folder/first");
}

#[test]
fn pull_rechecks_the_reviewed_upstream_before_fetching() {
    let f = Fixture::new();
    f.write("file", "base");
    let base = f.commit_all("Base");
    f.git(&["branch", "source"]);
    f.git(&["branch", "other"]);
    f.git(&["branch", "--set-upstream-to=source"]);
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    key(&mut app, Char('s'));
    assert!(app.pending_branch.is_none());
    assert!(screen(&app, 120).contains("Pull local branch source into main"));
    f.git(&["branch", "--set-upstream-to=other"]);
    apply_branch(&mut app);
    assert!(matches!(&app.popup, Some(Popup::ChangeError(e)) if e.contains("upstream changed")));
    assert_eq!(f.git(&["rev-parse", "HEAD"]), base);
    assert!(!f.root().join(".git/FETCH_HEAD").exists());
}

#[test]
fn an_embedded_repository_can_be_staged_after_expanding_its_entry() {
    let f = Fixture::new();
    let inner = Fixture::new();
    inner.write("file", "content");
    inner.commit_all("Nested");
    f.git(&["clone", "-q", inner.root().to_str().unwrap(), "nested"]);
    let (mut app, rx) = f.app();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    key(&mut app, Enter);
    until(&mut app, &rx, |a| {
        a.changes
            .selected()
            .is_some_and(|(_, f)| !f.untracked_directory())
    });
    space(&mut app, &rx);
    assert!(f.git(&["ls-files", "--stage"]).starts_with("160000 "));
}
