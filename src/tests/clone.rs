use super::*;
use crate::console::WriteOutput;
use crate::startup::{Action, Setup};
use KeyCode::*;
use crossterm::event::Event;

fn press(setup: &mut Setup, code: KeyCode) -> Action {
    setup.handle(Event::Key(KeyEvent::from(code)))
}

fn shown(setup: &Setup, width: u16, height: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|frame| ui::draw_setup(frame, setup)).unwrap();
    term.backend()
        .buffer()
        .content
        .chunks(width as usize)
        .map(row_text)
        .collect::<Vec<_>>()
        .join("\n")
}

// Fill in the clone form and ask for its review. None keeps the suggestion.
pub(super) fn review(setup: &mut Setup, source: &str, folder: Option<&str>) {
    if setup.clone.is_none() {
        assert_eq!(press(setup, Char('c')), Action::Stay);
    }
    let form = setup.clone.as_mut().unwrap();
    form.selected = 0;
    let typed = form.source.value.chars().count();
    press(setup, End);
    for _ in 0..typed {
        press(setup, Backspace);
    }
    setup.handle(Event::Paste(source.into()));
    press(setup, Enter);
    if let Some(folder) = folder {
        let typed = setup.clone.as_ref().unwrap().folder.value.chars().count();
        press(setup, End);
        for _ in 0..typed {
            press(setup, Backspace);
        }
        setup.handle(Event::Paste(folder.into()));
    }
    press(setup, Enter);
    assert_eq!(press(setup, Enter), Action::Stay);
}

fn planned(setup: &Setup) -> bool {
    setup.clone.as_ref().is_some_and(|form| form.plan.is_some())
}

pub(super) fn run(setup: &mut Setup) -> anyhow::Result<(App, Receiver<Msg>)> {
    assert!(planned(setup), "{:?}", setup.error);
    assert_eq!(press(setup, Enter), Action::Clone);
    let (tx, rx) = mpsc::channel();
    Ok((setup.clone(tx, WriteOutput::Transcript)?, rx))
}

fn source(storage: &TempDir) -> (String, String) {
    let f = Fixture::new();
    f.write("file", "content");
    let tip = f.commit_all("First");
    f.git(&["branch", "-m", "trunk"]);
    let source = storage.path().join("team project.git");
    let source = source.to_str().unwrap();
    f.git(&["clone", "-q", "--bare", ".", source]);
    (source.into(), tip)
}

#[test]
fn clone_is_offered_beside_init_and_opens_the_reviewed_destination() {
    let storage = tempdir().unwrap();
    let (source, tip) = source(&storage);
    let work = tempdir().unwrap();
    let mut setup = Setup::new(work.path()).unwrap();
    for (width, height) in [(80, 24), (42, 10)] {
        let welcome = shown(&setup, width, height);
        assert!(
            welcome.contains("Set up") && welcome.contains("Clone"),
            "{welcome}"
        );
    }
    review(&mut setup, &source, None);
    let expected = work.path().canonicalize().unwrap().join("team project");
    for (width, height) in [(160, 24), (42, 10)] {
        let preview = shown(&setup, width, height);
        assert!(preview.contains("Folder"), "{preview}");
    }
    let preview = shown(&setup, 120, 40);
    assert!(preview.contains("Git creates this folder.") && preview.contains("Source"));
    // Esc returns to the form and then to the invitation, without writing.
    press(&mut setup, Esc);
    assert!(setup.clone.is_some() && !planned(&setup));
    press(&mut setup, Esc);
    assert!(setup.clone.is_none() && press(&mut setup, Esc) == Action::Quit);
    assert_eq!(fs::read_dir(work.path()).unwrap().count(), 0);

    // An existing empty folder and missing parents both work, with spaces.
    fs::create_dir(work.path().join("empty one")).unwrap();
    for folder in [None, Some("empty one"), Some("new/deep folder")] {
        let mut setup = Setup::new(work.path()).unwrap();
        review(&mut setup, &source, folder);
        let (mut app, rx) = run(&mut setup).unwrap();
        let root = folder.map_or(expected.clone(), |f| {
            work.path().canonicalize().unwrap().join(f)
        });
        assert_eq!(app.repo.root.canonicalize().unwrap(), root);
        until(&mut app, &rx, |a| a.changes.status.is_some());
        let status = app.changes.status.as_ref().unwrap();
        assert!(status.branch == "trunk" && status.oid == tip && status.files.is_empty());
        assert_eq!(status.tracking.as_deref(), Some("origin/trunk"));
        assert!(screen(&app, 120).contains("Repository cloned"));
        assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "content");
        let rows = app.repo.console.tail(None, 100);
        assert!(
            rows.iter()
                .any(|r| r.text().contains("git clone --progress --"))
        );
    }
}

#[test]
fn an_empty_source_opens_an_unborn_branch() {
    let storage = tempdir().unwrap();
    let source = bare(&storage, "empty.git");
    let work = tempdir().unwrap();
    let mut setup = Setup::new(work.path()).unwrap();
    review(&mut setup, &source, Some("."));
    assert!(shown(&setup, 120, 24).contains("exists and is empty"));
    let (mut app, rx) = run(&mut setup).unwrap();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    let status = app.changes.status.as_ref().unwrap();
    assert!(status.unborn && status.branch == "main");
    assert_eq!(
        app.repo.root.canonicalize().unwrap(),
        work.path().canonicalize().unwrap()
    );
}

#[test]
fn occupied_destinations_and_failures_keep_existing_content_and_the_form() {
    let storage = tempdir().unwrap();
    let (source, _) = source(&storage);
    let work = tempdir().unwrap();
    let taken = work.path().join("taken");
    fs::create_dir(&taken).unwrap();
    fs::write(taken.join("mine"), "keep").unwrap();
    fs::write(work.path().join("plain"), "keep").unwrap();
    let mut setup = Setup::new(work.path()).unwrap();
    for (folder, message) in [
        ("taken", "not empty"),
        ("plain", "Cannot use"),
        ("", "Enter a folder"),
    ] {
        review(&mut setup, &source, Some(folder));
        // An emptied folder field accepts the suggestion again.
        if folder.is_empty() && planned(&setup) {
            press(&mut setup, Esc);
            continue;
        }
        let error = setup.error.clone().unwrap();
        assert!(error.contains(message), "{error}");
        assert!(shown(&setup, 60, 14).contains("Clone repository"));
    }

    // Content that appears after the review stops the clone.
    review(&mut setup, &source, Some("later"));
    fs::create_dir(work.path().join("later")).unwrap();
    assert!(
        run(&mut setup)
            .err()
            .unwrap()
            .to_string()
            .contains("changed")
    );
    review(&mut setup, &source, Some("later"));
    fs::write(work.path().join("later/mine"), "keep").unwrap();
    assert!(
        run(&mut setup)
            .err()
            .unwrap()
            .to_string()
            .contains("not empty")
    );
    assert_eq!(
        fs::read_to_string(work.path().join("later/mine")).unwrap(),
        "keep"
    );

    // A failed clone keeps an empty folder that was there before.
    fs::create_dir(work.path().join("before")).unwrap();
    for (folder, stays) in [("before", true), ("fresh", false)] {
        review(&mut setup, "missing.git", Some(folder));
        let error = run(&mut setup).err().unwrap().to_string();
        assert!(error.contains("missing.git"), "{error}");
        assert_eq!(work.path().join(folder).exists(), stays);
        assert_eq!(setup.clone.as_ref().unwrap().source.value, "missing.git");
    }
    assert_eq!(fs::read_to_string(taken.join("mine")).unwrap(), "keep");
}

// Windows lets any user create a junction, but not a symbolic link.
fn link_folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([link, target])
            .output()
            .unwrap();
        assert!(made.status.success());
    }
}

#[test]
fn a_destination_redirected_by_a_link_or_junction_is_refused() {
    let storage = tempdir().unwrap();
    let (source, _) = source(&storage);
    let work = tempdir().unwrap();
    let other = tempdir().unwrap();
    fs::create_dir(work.path().join("existing")).unwrap();
    let mut setup = Setup::new(work.path()).unwrap();
    // Replace the destination, a missing parent and an existing parent.
    for (folder, link) in [
        ("fresh", "fresh"),
        ("missing/deep/fresh", "missing"),
        ("existing/fresh", "existing"),
    ] {
        review(&mut setup, &source, Some(folder));
        let link = work.path().join(link);
        if link.exists() {
            fs::remove_dir(&link).unwrap();
        }
        link_folder(other.path(), &link);
        let error = run(&mut setup).err().unwrap().to_string();
        assert!(error.contains("destination changed"), "{error}");
        assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
    }
    // A link that was there all along is resolved in the review.
    review(&mut setup, &source, Some("existing/fresh"));
    let real = other.path().canonicalize().unwrap().join("fresh");
    let destination = &setup
        .clone
        .as_ref()
        .unwrap()
        .plan
        .as_ref()
        .unwrap()
        .destination;
    // Git for Windows needs the path without its \\?\ prefix.
    let plain = real.to_str().unwrap().trim_start_matches(r"\\?\");
    assert_eq!(destination, Path::new(plain));
    let (app, _rx) = run(&mut setup).unwrap();
    assert_eq!(app.repo.root.canonicalize().unwrap(), real);
}

#[test]
fn credentials_stay_hidden_and_a_broken_url_is_never_submitted() {
    let work = tempdir().unwrap();
    let mut setup = Setup::new(work.path()).unwrap();
    press(&mut setup, Char('c'));
    let url = "https://MOCKTOKEN@host.invalid/r";
    setup.handle(Event::Paste(url.into()));
    let hidden = |setup: &Setup| {
        for (width, height) in [(120, 30), (42, 10)] {
            let text = shown(setup, width, height);
            assert!(!text.contains("MOCK") && !text.contains("TOKEN"), "{text}");
        }
        assert!(!setup.error.as_ref().is_some_and(|e| e.contains("MOCK")));
    };
    hidden(&setup);
    assert_eq!(setup.clone.as_ref().unwrap().folder.value, "r");
    for _ in 0.."host.invalid/r".len() {
        press(&mut setup, Left);
    }
    press(&mut setup, Backspace);
    hidden(&setup);
    press(&mut setup, Tab);
    setup.handle(Event::Paste("folder".into()));
    press(&mut setup, Tab);
    press(&mut setup, Enter);
    assert!(!planned(&setup));
    assert!(setup.error.as_ref().unwrap().contains("Clear the field"));
    assert_eq!(setup.clone.as_ref().unwrap().selected, 0);
    hidden(&setup);
    // Clearing the field and entering a public URL works.
    review(&mut setup, "https://host.invalid/r", Some("folder"));
    assert!(planned(&setup), "{:?}", setup.error);
    assert!(shown(&setup, 120, 30).contains("https://host.invalid/r"));
    press(&mut setup, Esc);
    review(&mut setup, url, Some("folder"));
    let preview = shown(&setup, 120, 30);
    assert!(preview.contains("https://***@host.invalid/r") && preview.contains("plain text"));
    hidden(&setup);

    // The Origin URL of a new repository follows the same rule.
    let mut setup = Setup::new(work.path()).unwrap();
    press(&mut setup, Enter);
    press(&mut setup, Up);
    press(&mut setup, Up);
    setup.handle(Event::Paste(url.into()));
    hidden(&setup);
    for _ in 0.."host.invalid/r".len() {
        press(&mut setup, Left);
    }
    press(&mut setup, Backspace);
    let error = setup.create(mpsc::channel().0).err().unwrap();
    assert!(error.to_string().contains("Clear the field"));
    assert!(setup.selected == Some(3) && !work.path().join(".git").exists());
}
