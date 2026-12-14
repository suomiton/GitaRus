//! A read job owns at most one Git child. Replacing the job interrupts that child,
//! including a history search which has yet to produce its first result.
use anyhow::{Context, Result, bail};
use std::io::{self, BufReader, IsTerminal, Read, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Default)]
struct State {
    cancelled: bool,
    child: Option<Child>,
}

#[derive(Default, Clone)]
pub struct Job(Arc<Mutex<State>>);

impl Job {
    pub fn cancel(&self) {
        let mut state = self.0.lock().unwrap();
        state.cancelled = true;
        if let Some(child) = &mut state.child {
            let _ = child.kill();
        }
    }

    pub fn cancelled(&self) -> bool {
        self.0.lock().unwrap().cancelled
    }

    /// The reader returns true when its bounded preview is complete before EOF.
    pub fn read<T>(
        &self,
        mut command: Command,
        allowed_codes: &[i32],
        read: impl FnOnce(BufReader<ChildStdout>) -> Result<(T, bool)>,
    ) -> Result<T> {
        let (stdout, stderr) = {
            let mut state = self.0.lock().unwrap();
            if state.cancelled {
                bail!("Cancelled");
            }
            let mut child = command
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .context("Could not start Git")?;
            let pipes = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
            state.child = Some(child);
            pipes
        };
        let errors = thread::spawn(move || {
            let mut message = Vec::new();
            let mut stderr = stderr;
            let _ = stderr.by_ref().take(8192).read_to_end(&mut message);
            let _ = std::io::copy(&mut stderr, &mut std::io::sink());
            String::from_utf8_lossy(&message).trim().to_owned()
        });
        let result = read(BufReader::new(stdout));
        let stopped = !matches!(&result, Ok((_, false)));
        // stdout has closed, or the reader asked us to stop producing output.
        let mut child = self.0.lock().unwrap().child.take().unwrap();
        if stopped || self.cancelled() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        let message = errors.join().unwrap_or_default();
        let (value, _) = result?;
        if self.cancelled() {
            bail!("Cancelled");
        }
        if !stopped && !status.code().is_some_and(|c| allowed_codes.contains(&c)) {
            if message.is_empty() {
                bail!("Git exited with {status}");
            }
            bail!("{message}");
        }
        Ok(value)
    }

    pub fn bytes(&self, command: Command) -> Result<Vec<u8>> {
        self.bytes_with_codes(command, &[0])
    }
    pub fn bytes_with_codes(&self, command: Command, allowed_codes: &[i32]) -> Result<Vec<u8>> {
        self.read(command, allowed_codes, |mut reader| {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes)?;
            Ok((bytes, false))
        })
    }
}

pub(crate) fn checked(mut cmd: Command) -> Result<Vec<u8>> {
    let output = cmd
        .stdin(Stdio::inherit())
        .output()
        .context("Could not run Git")?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        if error.trim().is_empty() {
            bail!("Git exited with {}", output.status);
        }
        bail!("{}", error.trim());
    }
    Ok(output.stdout)
}

// The caller lends Git the terminal. Forward stderr live for hooks and credentials,
// and retain the tail of a failure for the dialog after the TUI resumes.
pub(crate) fn run_write(mut cmd: Command) -> Result<()> {
    let mut child = cmd
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::piped())
        .spawn()
        .context("Could not start Git")?;
    let mut errors = child.stderr.take().unwrap();
    let mut buffer = [0; 4096];
    let mut tail = Vec::new();
    let terminal = io::stderr().is_terminal();
    loop {
        let n = errors.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        if terminal {
            let _ = io::stderr().write_all(&buffer[..n]);
        }
        tail.extend_from_slice(&buffer[..n]);
        if tail.len() > 16384 {
            tail.drain(..tail.len() - 16384);
        }
    }
    let status = child.wait()?;
    if !status.success() {
        let msg = String::from_utf8_lossy(&tail);
        if msg.trim().is_empty() {
            bail!("Git exited with {status}");
        }
        bail!("{}", msg.trim());
    }
    Ok(())
}
