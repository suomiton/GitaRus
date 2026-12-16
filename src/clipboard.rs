use anyhow::{Context, Result, bail};
use std::ffi::OsString;
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Clone)]
pub enum Value {
    Hash(String),
    Branch(OsString),
    Path(OsString),
}

impl Value {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Hash(_) => "commit hash",
            Self::Branch(_) => "branch name",
            Self::Path(_) => "file path",
        }
    }

    pub fn copy(&self, clipboard: &dyn Clipboard) -> Result<()> {
        let value = match self {
            Self::Hash(id) => id.as_str(),
            Self::Branch(name) | Self::Path(name) => name.to_str().context(
                "Cannot copy this non-UTF-8 name exactly. Use Git to read its original bytes.",
            )?,
        };
        clipboard.set(value)
    }
}

pub trait Clipboard: Send + Sync {
    fn set(&self, value: &str) -> Result<()>;
}

pub struct System;

impl Clipboard for System {
    fn set(&self, value: &str) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            let mut command = Command::new("/usr/bin/pbcopy");
            command.env("LC_ALL", "en_US.UTF-8");
            send(command, value).context("pbcopy failed. Check access to the macOS pasteboard.")
        }
        #[cfg(windows)]
        {
            let mut command = Command::new("powershell.exe");
            command.args(["-NoProfile", "-NonInteractive", "-Command",
                "[Console]::InputEncoding = [Text.UTF8Encoding]::new($false); Set-Clipboard -Value ([Console]::In.ReadToEnd()) -ErrorAction Stop"]);
            send(command, value)
                .context("Check Windows PowerShell 5.1 and access to Set-Clipboard.")
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let mut errors = Vec::new();
            for (display, program, args) in [
                (
                    "WAYLAND_DISPLAY",
                    "wl-copy",
                    &["--type", "text/plain;charset=utf-8"][..],
                ),
                ("DISPLAY", "xclip", &["-selection", "clipboard"][..]),
                ("DISPLAY", "xsel", &["--clipboard", "--input"][..]),
            ] {
                if std::env::var_os(display).is_none_or(|s| s.is_empty()) {
                    continue;
                }
                let mut cmd = Command::new(program);
                cmd.args(args);
                match send(cmd, value) {
                    Ok(()) => return Ok(()),
                    Err(e) => errors.push(format!("{program}: {e}")),
                }
            }
            bail!(
                "Clipboard unavailable. Check your graphical session and install wl-clipboard (Wayland) or xclip/xsel (X11).\n{}",
                errors.join("\n")
            )
        }
    }
}

// Use stdin for the exact text. Clipboard owners may fork and keep their
// output descriptors open until the next copy, so don't wait on output pipes.
fn send(mut command: Command, value: &str) -> Result<()> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let written = child.stdin.take().unwrap().write_all(value.as_bytes());
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > std::time::Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("clipboard helper timed out");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    written?;
    if !status.success() {
        bail!("clipboard helper exited with {status}");
    }
    Ok(())
}
