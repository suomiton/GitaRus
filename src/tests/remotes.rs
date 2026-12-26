use super::*;
use crate::app::Action;
use KeyCode::*;

pub(super) fn open(app: &mut App, rx: &Receiver<Msg>) {
    choose_action(app, |a| matches!(a, Action::Remotes));
    wait_review(app, rx);
    assert!(matches!(app.popup, Some(Popup::Remotes(_))));
}

// Fill each field of the open form and ask for the review.
pub(super) fn submit(app: &mut App, rx: &Receiver<Msg>, values: &[&str]) {
    for value in values {
        app.paste(value);
        key(app, Enter);
    }
    key(app, Enter);
    wait_review(app, rx);
}

pub(super) fn add(app: &mut App, rx: &Receiver<Msg>, values: &[&str; 3]) {
    open(app, rx);
    key(app, Char('a'));
    submit(app, rx, values);
    apply_branch(app);
}

fn replace(app: &mut App, value: &str) {
    let Some(Popup::Form(form)) = &app.popup else {
        panic!("expected a form");
    };
    for _ in 0..form.fields[form.selected].input.value.chars().count() {
        key(app, Backspace);
    }
    app.paste(value);
}

fn select(app: &mut App, name: &str) {
    let Some(Popup::Remotes(state)) = &mut app.popup else {
        panic!("expected the remotes");
    };
    state.index = state.entries.iter().position(|r| r.name == name).unwrap();
}

#[test]
fn first_and_second_remote_with_separate_push_url_and_duplicate_name() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    let storage = tempdir().unwrap();
    let (source, fork) = (bare(&storage, "source"), bare(&storage, "my fork"));
    let (mut app, rx) = f.app();
    branches_ready(&mut app, &rx);
    open(&mut app, &rx);
    assert!(screen(&app, 80).contains("No remotes. Press a to add one."));
    key(&mut app, Char('a'));
    // Cancelling the form or the review writes nothing.
    app.paste("origin");
    key(&mut app, Esc);
    open(&mut app, &rx);
    key(&mut app, Char('a'));
    submit(&mut app, &rx, &["origin", &source, ""]);
    let review = screen(&app, 120);
    assert!(review.contains("Add remote origin") && review.contains("Push   Git default"));
    assert!(review.contains("Pushes go to the fetch URL."));
    key(&mut app, Esc);
    assert!(app.pending_branch.is_none() && f.git(&["remote"]).is_empty());

    add(&mut app, &rx, &["origin", &source, ""]);
    assert_eq!(f.git(&["config", "remote.origin.url"]), source);
    until(&mut app, &rx, |a| {
        a.branches
            .data
            .as_ref()
            .is_some_and(|d| d.remotes == ["origin"])
            && a.changes
                .outgoing
                .as_ref()
                .is_some_and(|o| o.target.is_some())
    });
    add(&mut app, &rx, &["team.dev", &source, &fork]);
    assert_eq!(f.git(&["config", "remote.team.dev.pushurl"]), fork);
    // A name that is only a prefix of another one is free.
    add(&mut app, &rx, &["team", &fork, ""]);
    assert_eq!(f.git(&["remote"]), "origin\nteam\nteam.dev");

    open(&mut app, &rx);
    for (width, height) in [(140, 30), (42, 10)] {
        let list = display(&app, width, height);
        assert!(list.contains("origin") && list.contains("Fetch"), "{list}");
    }
    let list = screen(&app, 140);
    let row = list.lines().find(|l| l.contains("team.dev")).unwrap();
    assert!(row.contains("source") && row.contains("push →") && row.contains("my fork"));
    key(&mut app, Char('a'));
    submit(&mut app, &rx, &["origin", &fork, ""]);
    assert!(error(&app).contains("already exists"));
    assert!(
        short_screen(&app).contains("already"),
        "{}",
        short_screen(&app)
    );
    // The form keeps what was typed, so only the name needs correcting.
    let Some(Popup::Form(form)) = &app.popup else {
        panic!("expected the form");
    };
    assert_eq!(form.fields[1].input.value, fork);
    assert_eq!(f.git(&["config", "remote.origin.url"]), source);
    for (name, url) in [("bad name", "/x"), ("-x", "/x"), ("ok", "--upload-pack=x")] {
        open_form(&mut app, &rx);
        submit(&mut app, &rx, &[name, url, ""]);
        assert!(!error(&app).is_empty(), "{name} {url}");
    }
    assert_eq!(f.git(&["remote"]), "origin\nteam\nteam.dev");
}

fn open_form(app: &mut App, rx: &Receiver<Msg>) {
    key(app, Esc);
    open(app, rx);
    key(app, Char('a'));
}

#[test]
fn an_explicit_push_url_survives_and_a_blank_one_names_where_git_pushes() {
    let f = Fixture::new();
    f.write("file", "base");
    let tip = f.commit_all("Base");
    let storage = tempdir().unwrap();
    let (source, fork) = (bare(&storage, "source"), bare(&storage, "fork"));
    f.git(&["config", &format!("url.{fork}.pushInsteadOf"), &source]);
    let (mut app, rx) = f.app();
    branches_ready(&mut app, &rx);
    open(&mut app, &rx);
    key(&mut app, Char('a'));
    submit(&mut app, &rx, &["origin", &source, &source]);
    assert!(!screen(&app, 160).contains("rewrites"));
    apply_branch(&mut app);
    assert_eq!(f.git(&["config", "remote.origin.pushurl"]), source);
    f.git(&["push", "-q", "origin", "main"]);
    assert!(refs(&f, &source).contains(&tip) && refs(&f, &fork).is_empty());

    // Changing only the fetch URL keeps the push URL.
    open(&mut app, &rx);
    key(&mut app, Char('e'));
    replace(&mut app, &format!("{source}/."));
    key(&mut app, Enter);
    submit(&mut app, &rx, &[""]);
    assert!(screen(&app, 160).contains("(unchanged)"));
    apply_branch(&mut app);
    assert_eq!(f.git(&["config", "remote.origin.pushurl"]), source);

    // Clearing it hands the choice to Git, which now pushes to the fork.
    open(&mut app, &rx);
    key(&mut app, Char('e'));
    key(&mut app, Enter);
    replace(&mut app, "");
    key(&mut app, Enter);
    key(&mut app, Enter);
    wait_review(&mut app, &rx);
    let review = screen(&app, 160);
    assert!(review.contains("→  Git default"), "{review}");
    assert!(review.contains(&format!("Git rewrites pushes to {fork}")));
    // The review expires if that destination changes.
    let section = format!("url.{fork}");
    f.git(&["config", "--rename-section", &section, "url./elsewhere"]);
    apply_branch(&mut app);
    assert!(error(&app).contains("changed"));
    assert_eq!(f.git(&["config", "remote.origin.pushurl"]), source);
    f.git(&["config", "--rename-section", "url./elsewhere", &section]);
    apply_branch(&mut app);
    assert!(app.popup.is_none(), "{}", error(&app));
    assert_eq!(f.git(&["remote", "get-url", "--push", "origin"]), {
        format!("{fork}/.")
    });
}

#[test]
fn rename_and_removal_show_and_update_tracking_header_and_destination() {
    let f = Fixture::new();
    f.write("file", "base");
    let tip = f.commit_all("Base");
    let storage = tempdir().unwrap();
    let source = bare(&storage, "source");
    f.git(&["remote", "add", "origin", &source]);
    f.git(&["push", "-q", "origin", "main:feature/one"]);
    f.git(&["push", "-qu", "origin", "main"]);
    f.git(&["config", "remote.pushDefault", "origin"]);
    let (mut app, rx) = f.app();
    branches_ready(&mut app, &rx);
    open(&mut app, &rx);
    key(&mut app, Char('r'));
    replace(&mut app, "team");
    key(&mut app, Enter);
    submit(&mut app, &rx, &[]);
    let review = screen(&app, 120);
    assert!(review.contains("The upstream follows for main."));
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.changes.outgoing.as_ref().is_some_and(|o| {
            o.target
                .as_ref()
                .is_some_and(|t| t.display() == "team/main")
        }) && a.changes.status.as_ref().unwrap().tracking.as_deref() == Some("team/main")
            && a.branches.data.as_ref().unwrap().remotes == ["team"]
    });
    let shown = screen(&app, 120);
    assert!(shown.contains("Remote team") && shown.contains("Renamed remote origin to team"));

    open(&mut app, &rx);
    key(&mut app, Char('d'));
    wait_review(&mut app, &rx);
    let review = screen(&app, 120);
    for text in [
        "The server stays unchanged",
        "Clears the upstream of main.",
        "Clears the default push remote.",
        "Deletes 2 remote-tracking refs",
        "team/feature/one",
    ] {
        assert!(review.contains(text), "{text}\n{review}");
    }
    // Every line of the review can be reached in a short terminal.
    let mut seen = String::new();
    for _ in 0..20 {
        seen += &short_screen(&app);
        key(&mut app, Down);
    }
    assert!(seen.contains("team/feature/one"), "{seen}");
    // A branch fetched since the review must not disappear unseen.
    f.git(&["update-ref", "refs/remotes/team/later", &tip]);
    apply_branch(&mut app);
    assert!(error(&app).contains("changed"));
    assert_eq!(f.git(&["remote"]), "team");
    key(&mut app, Esc);
    open(&mut app, &rx);
    key(&mut app, Char('d'));
    wait_review(&mut app, &rx);
    apply_branch(&mut app);
    until(&mut app, &rx, |a| {
        a.branches.data.as_ref().unwrap().remotes.is_empty()
            && a.changes.status.as_ref().unwrap().tracking.is_none()
            && a.changes
                .outgoing
                .as_ref()
                .is_some_and(|o| o.target.is_none())
    });
    assert!(screen(&app, 120).contains("Remote none"));
    assert!(f.git(&["for-each-ref", "refs/remotes"]).is_empty());
    assert_eq!(refs(&f, &source).lines().count(), 2);
}

#[test]
fn stale_shared_and_multiple_url_configuration_is_never_overwritten() {
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    f.git(&["remote", "add", "origin", "/first"]);
    f.git(&["remote", "add", "many", "/one"]);
    f.git(&["remote", "set-url", "--add", "many", "/two"]);
    let (mut app, rx) = f.app();
    branches_ready(&mut app, &rx);
    open(&mut app, &rx);
    select(&mut app, "many");
    let list = screen(&app, 120);
    assert!(list.contains("Push   /one") && list.contains("Push   /two"));
    key(&mut app, Char('e'));
    assert!(error(&app).contains("several URLs"));
    key(&mut app, Esc);
    open(&mut app, &rx);
    select(&mut app, "origin");
    key(&mut app, Char('e'));
    replace(&mut app, "/second");
    key(&mut app, Enter);
    submit(&mut app, &rx, &[""]);
    f.git(&["remote", "set-url", "origin", "/external"]);
    apply_branch(&mut app);
    assert!(error(&app).contains("changed"));
    assert_eq!(f.git(&["config", "remote.origin.url"]), "/external");
    key(&mut app, Esc);

    // An included file can define a remote for several repositories.
    let shared = f.root().join("shared.config");
    fs::write(&shared, "[remote \"shared\"]\n\turl = /shared\n").unwrap();
    f.git(&["config", "include.path", shared.to_str().unwrap()]);
    open(&mut app, &rx);
    select(&mut app, "shared");
    key(&mut app, Char('d'));
    wait_review(&mut app, &rx);
    assert!(error(&app).contains("defined outside .git/config"));
}

#[test]
fn credentials_never_reach_the_screen_or_transcript() {
    const SECRET: &str = "s3cret";
    let f = Fixture::new();
    f.write("file", "base");
    f.commit_all("Base");
    let storage = tempdir().unwrap();
    let source = bare(&storage, "source");
    let url = format!("https://ada:{SECRET}@example.invalid/repo");
    let (mut app, rx) = f.app();
    key(&mut app, Char('v'));
    branches_ready(&mut app, &rx);
    let check = |app: &App| {
        for (width, height) in [(160, 40), (80, 24), (42, 10)] {
            let shown = display(app, width, height);
            assert!(!shown.contains(SECRET), "{shown}");
        }
        assert!(!error(app).contains(SECRET));
        let rows = app.repo.console.tail(None, 1000);
        assert!(rows.iter().all(|row| !row.text().contains(SECRET)));
    };
    open(&mut app, &rx);
    key(&mut app, Char('a'));
    app.paste("origin");
    key(&mut app, Enter);
    // Type it, so every intermediate value is drawn too.
    for ch in url.chars() {
        key(&mut app, Char(ch));
        assert!(!screen(&app, 120).contains("s3"));
    }
    key(&mut app, Enter);
    check(&app);
    submit(&mut app, &rx, &[""]);
    check(&app);
    let review = screen(&app, 120);
    assert!(review.contains("https://***@example.invalid/repo"));
    assert!(review.contains("plain text"));
    apply_branch(&mut app);
    check(&app);
    assert_eq!(f.git(&["config", "remote.origin.url"]), url);
    open(&mut app, &rx);
    check(&app);
    key(&mut app, Char('e'));
    check(&app);
    // Deleting the @ would turn the credentials into part of the host.
    for _ in 0.."example.invalid/repo".len() {
        key(&mut app, Left);
    }
    key(&mut app, Backspace);
    check(&app);
    key(&mut app, Enter);
    submit(&mut app, &rx, &[""]);
    assert!(error(&app).contains("the URL again"));
    assert!(matches!(&app.popup, Some(Popup::Form(form)) if form.selected == 0));
    check(&app);
    assert_eq!(f.git(&["config", "remote.origin.url"]), url);
    // Entering a public URL in the cleared field works.
    key(&mut app, End);
    replace(&mut app, "https://example.invalid/public");
    key(&mut app, Enter);
    submit(&mut app, &rx, &[""]);
    assert!(screen(&app, 120).contains("https://example.invalid/public"));
    key(&mut app, Esc);
    assert_eq!(f.git(&["config", "remote.origin.url"]), url);

    // Keep the push local. The hook prints the configured URL, as real hooks do.
    f.git(&["config", &format!("url.{source}.insteadOf"), &url]);
    key(&mut app, Tab);
    assert!(app.view == View::Changes);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let hooks = storage.path().join("hooks");
        fs::create_dir(&hooks).unwrap();
        f.git(&["config", "core.hooksPath", hooks.to_str().unwrap()]);
        for (code, pushed) in [(1, false), (0, true)] {
            let hook = hooks.join("pre-push");
            let script = format!("#!/bin/sh\ngit config remote.origin.url >&2\nexit {code}\n");
            fs::write(&hook, script).unwrap();
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
            until(&mut app, &rx, |a| {
                a.changes
                    .outgoing
                    .as_ref()
                    .is_some_and(|o| o.target.is_some())
            });
            key(&mut app, Char('p'));
            apply_branch(&mut app);
            check(&app);
            let rows = app.repo.console.tail(None, 1000);
            assert!(
                rows.iter()
                    .any(|r| r.text() == "https://***@example.invalid/repo")
            );
            assert_eq!(!refs(&f, &source).is_empty(), pushed);
            assert_eq!(app.popup.is_none(), pushed);
            key(&mut app, Esc);
        }
    }
}
