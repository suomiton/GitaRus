//! A read job owns at most one Git child. Replacing the job interrupts that child,
//! including a history search which has yet to produce its first result.
use anyhow::{Context, Result, bail};
use std::io::{BufReader, Read};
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
        self.read(command, &[0], |mut reader| {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes)?;
            Ok((bytes, false))
        })
    }
}
