use super::*;
use crate::startup::{Action, Setup};
use KeyCode::*;
use crossterm::event::{Event, KeyEventKind};

fn setup_screen(setup: &Setup, width: u16, height: u16) -> String {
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

fn press(setup: &mut Setup, code: KeyCode) -> Action {
    setup.handle(Event::Key(KeyEvent::from(code)))
}

#[test]
fn startup_can_be_declined_or_cancelled_without_writing_anything() {
    let dir = tempdir().unwrap();
    assert!(Repo::find(dir.path()).unwrap().is_none());
    let mut setup = Setup::new(dir.path()).unwrap();
    let welcome = setup_screen(&setup, 80, 24);
    assert!(welcome.contains("No Git repository found"));
    assert!(welcome.contains(dir.path().file_name().unwrap().to_str().unwrap()));
    assert!(welcome.contains("Set up") && welcome.contains("Quit"));
    assert_eq!(press(&mut setup, Char('n')), Action::Quit);
    assert_eq!(press(&mut setup, Char('y')), Action::Stay);
    let form = setup_screen(&setup, 48, 14);
    for field in [
        "Initial branch",
        "Author name",
        "Author email",
        "Origin URL",
        "Create repository",
    ] {
        assert!(form.contains(field), "{form}");
    }
    press(&mut setup, BackTab);
    let repeat = KeyEvent::new_with_kind(Enter, KeyModifiers::NONE, KeyEventKind::Repeat);
    assert_eq!(setup.handle(Event::Key(repeat)), Action::Stay);
    assert_eq!(press(&mut setup, Esc), Action::Stay);
    assert_eq!(press(&mut setup, Esc), Action::Quit);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn startup_initializes_here_and_opens_changes_with_only_local_settings() {
    let f = Fixture(tempdir().unwrap());
    f.write("notes.txt", "keep me");
    let mut setup = Setup::new(f.root()).unwrap();
    press(&mut setup, Enter);
    for _ in 0..setup.fields[0].value.chars().count() {
        press(&mut setup, Backspace);
    }
    let url = "ssh://example.invalid/team/project.git";
    for value in ["feature/start", "Test Author", "dev@example.test", url] {
        setup.handle(Event::Paste(format!("{value}\r\n")));
        assert_eq!(press(&mut setup, Enter), Action::Stay);
    }
    assert!(!f.root().join(".git").exists());
    assert_eq!(press(&mut setup, Enter), Action::Create);
    let (tx, rx) = mpsc::channel();
    let mut app = setup.create(tx).unwrap();
    until(&mut app, &rx, |a| a.changes.status.is_some());
    assert!(app.view == View::Changes && app.popup.is_none());
    let status = app.changes.status.as_ref().unwrap();
    assert!(status.unborn && status.branch == "feature/start");
    assert_eq!(f.git(&["config", "--local", "user.name"]), "Test Author");
    assert_eq!(
        f.git(&["config", "--local", "user.email"]),
        "dev@example.test"
    );
    assert_eq!(f.git(&["config", "--local", "remote.origin.url"]), url);
    assert_eq!(f.git(&["status", "--short"]), "?? notes.txt");
    assert_eq!(
        fs::read_to_string(f.root().join("notes.txt")).unwrap(),
        "keep me"
    );
    let display = screen(&app, 120);
    assert!(display.contains("notes.txt") && display.contains("origin added"));
}

#[test]
fn startup_rejects_bad_names_before_writing_and_allows_correction() {
    let f = Fixture(tempdir().unwrap());
    let mut setup = Setup::new(f.root()).unwrap();
    press(&mut setup, Enter);
    let (tx, _rx) = mpsc::channel();
    for invalid in ["", "-bad", "not a branch", "topic..old"] {
        setup.fields[0] = invalid.to_owned().into();
        press(&mut setup, Up);
        assert_eq!(press(&mut setup, Enter), Action::Create);
        setup.error = Some(setup.create(tx.clone()).err().unwrap().to_string());
        assert_eq!(setup.selected, Some(0));
        assert!(setup_screen(&setup, 48, 14).contains("valid initial branch"));
        assert!(!f.root().join(".git").exists());
    }
    setup.fields[0] = "trunk".to_owned().into();
    press(&mut setup, Up);
    assert_eq!(press(&mut setup, Enter), Action::Create);
    let app = setup.create(tx).unwrap();
    assert!(app.popup.is_none());
    assert_eq!(f.git(&["branch", "--show-current"]), "trunk");
    assert!(f.git(&["remote"]).is_empty());
    assert!(!f.git(&["config", "--local", "--list"]).contains("user."));
}

#[test]
fn discovery_and_submit_protect_existing_and_broken_repositories() {
    let f = Fixture(tempdir().unwrap());
    let mut setup = Setup::new(f.root()).unwrap();
    setup.fields[1] = "Do not apply".to_owned().into();
    f.git(&["init", "-qb", "existing"]);
    let nested = f.root().join("nested");
    fs::create_dir(&nested).unwrap();
    assert_eq!(
        Repo::find(&nested)
            .unwrap()
            .unwrap()
            .root
            .canonicalize()
            .unwrap(),
        f.root().canonicalize().unwrap()
    );
    assert!(setup.create(mpsc::channel().0).is_err());
    assert_eq!(f.git(&["branch", "--show-current"]), "existing");
    assert!(
        !f.git(&["config", "--local", "--list"])
            .contains("Do not apply")
    );
    let bare = Fixture(tempdir().unwrap());
    bare.git(&["init", "--bare", "-q"]);
    assert!(Repo::find(bare.root()).is_err());
    let broken = tempdir().unwrap();
    fs::create_dir(broken.path().join(".git")).unwrap();
    assert!(Repo::find(broken.path()).is_err());
}
