use crate::git::{Repo, label, path};
use crate::process::Job;
use anyhow::{Context, Result, ensure};
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;

pub fn open(repo: &Repo, relative: &Path) -> Result<()> {
    let file = repo.root.join(relative);
    let name = label(&relative.to_string_lossy());
    let metadata = file
        .metadata()
        .with_context(|| format!("Cannot open the working copy of {name}"))?;
    ensure!(metadata.is_file(), "{name} is not a regular file");
    if let Some(editor) = configured_editor(repo)? {
        return launch(repo, &editor, &file);
    }
    default_editor(repo, &file)
}

fn configured_editor(repo: &Repo) -> Result<Option<OsString>> {
    if let Some(editor) = ["VISUAL", "EDITOR", "GIT_EDITOR"]
        .into_iter()
        .filter_map(std::env::var_os)
        .find(|s| !s.is_empty())
    {
        return Ok(Some(editor));
    }
    for scope in ["--global", "--system"] {
        let value = Job::default().bytes_with_codes(
            repo.cmd(&["config", scope, "--includes", "-z", "--get", "core.editor"]),
            &[0, 1],
        )?;
        if let Some(editor) = value.strip_suffix(&[0]).filter(|s| !s.is_empty()) {
            return Ok(Some(path(editor).into_os_string()));
        }
    }
    Ok(None)
}

fn launch(repo: &Repo, editor: &OsStr, file: &Path) -> Result<()> {
    let mut command = if Path::new(editor).is_absolute() && Path::new(editor).is_file() {
        Command::new(editor)
    } else {
        // Git's shell aliases support editor commands such as 'code --wait' on
        // both platforms. Git appends the file as a separate positional argument.
        let mut alias = OsString::from("alias.gitarus-edit=!");
        alias.push(editor);
        let mut cmd = Command::new("git");
        cmd.arg("-c").arg(alias).arg("gitarus-edit");
        cmd
    };
    let status = command
        .current_dir(&repo.root)
        .arg(file)
        .status()
        .with_context(|| format!("Could not start editor {}", editor.to_string_lossy()))?;
    ensure!(
        status.success(),
        "Editor {} exited with {status}",
        editor.to_string_lossy()
    );
    Ok(())
}

#[cfg(not(windows))]
fn default_editor(repo: &Repo, file: &Path) -> Result<()> {
    let alternative = Path::new("/usr/bin/editor");
    let editor = if alternative.is_file() {
        alternative.as_os_str()
    } else {
        OsStr::new("vi")
    };
    launch(repo, editor, file)
}

#[cfg(windows)]
fn default_editor(_: &Repo, file: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_CLASSNAME, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
        ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows_sys::core::w;

    let filename: Vec<u16> = file.as_os_str().encode_wide().chain(Some(0)).collect();
    // Use the system's text handler even for scripts and executables.
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_CLASSNAME | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("open"),
        lpFile: filename.as_ptr(),
        lpClass: w!(".txt"),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // Shell extensions can require COM. Balance each successful initialization on this thread.
    let com = unsafe {
        CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    ensure!(
        com >= 0 || com == RPC_E_CHANGED_MODE,
        "Could not initialize the Windows shell ({com:#x})"
    );
    // All strings are NUL-terminated and live through the synchronous call.
    let result = if unsafe { ShellExecuteExW(&mut info) } == 0 {
        Err(std::io::Error::last_os_error()).context(
            "Could not open the Windows text editor. Set VISUAL or EDITOR to select an editor",
        )
    } else {
        Ok(())
    };
    if com >= 0 {
        unsafe { CoUninitialize() };
    }
    result
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn editor_arguments_and_literal_file_names_survive_the_handoff() {
        let temp = tempfile::tempdir().unwrap();
        assert!(
            Command::new("git")
                .arg("init")
                .arg("-q")
                .arg(temp.path())
                .status()
                .unwrap()
                .success()
        );
        let repo = Repo::discover(temp.path()).unwrap();
        let file = repo.root.join("first draft's $5 & notes.txt");
        fs::write(&file, "draft").unwrap();
        fs::write(
            repo.root.join("test editor.sh"),
            r#"
[ "$#" = 2 ] && [ "$1" = "--wait" ] || exit 1
printf '%s' "$2" > received
"#,
        )
        .unwrap();
        launch(&repo, OsStr::new("sh 'test editor.sh' --wait"), &file).unwrap();
        assert_eq!(
            fs::read(repo.root.join("received")).unwrap(),
            file.as_os_str().as_bytes()
        );
        assert!(launch(&repo, OsStr::new("false"), &file).is_err());
        assert_eq!(repo.console.end(), 0);
    }
}
