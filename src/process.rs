//! A read job owns at most one Git child. Replacing the job interrupts that child,
//! including a history search which has yet to produce its first result.
use crate::console::{Console, Kind, Run, WriteOutput};
use anyhow::{Context, Result, bail};
use std::io::{self, BufReader, IsTerminal, Read, Write};
use std::ops::{Deref, DerefMut};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

pub struct GitCommand {
    inner: Command,
    console: Console,
}

impl GitCommand {
    pub fn new(console: &Console) -> Self {
        Self {
            inner: Command::new("git"),
            console: console.clone(),
        }
    }
    fn start_write(&mut self) -> Result<(Child, Run)> {
        let run = self.console.start(&self.inner);
        let child = self
            .inner
            .spawn()
            .inspect_err(|e| run.line(Kind::Stderr, &e.to_string()))
            .context("Could not start Git")?;
        Ok((child, run))
    }
}
impl Deref for GitCommand {
    type Target = Command;
    fn deref(&self) -> &Command {
        &self.inner
    }
}
impl DerefMut for GitCommand {
    fn deref_mut(&mut self) -> &mut Command {
        &mut self.inner
    }
}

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
        command: GitCommand,
        allowed_codes: &[i32],
        read: impl FnOnce(BufReader<ChildStdout>) -> Result<(T, bool)>,
    ) -> Result<T> {
        self.read_with_stdin(command, allowed_codes, Stdio::null(), read)
    }

    fn read_with_stdin<T>(
        &self,
        mut command: GitCommand,
        allowed_codes: &[i32],
        stdin: Stdio,
        read: impl FnOnce(BufReader<ChildStdout>) -> Result<(T, bool)>,
    ) -> Result<T> {
        let (stdout, stderr) = {
            let mut state = self.0.lock().unwrap();
            if state.cancelled {
                bail!("Cancelled");
            }
            command
                .stdin(stdin)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = command.spawn().context("Could not start Git")?;
            let pipes = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
            state.child = Some(child);
            pipes
        };
        let errors = thread::spawn(move || {
            let mut message = Vec::new();
            let mut stderr = crate::url::Redacted::new(stderr);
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

    pub fn bytes(&self, command: GitCommand) -> Result<Vec<u8>> {
        self.bytes_with_codes(command, &[0])
    }
    pub fn bytes_with_codes(&self, command: GitCommand, allowed_codes: &[i32]) -> Result<Vec<u8>> {
        self.read(command, allowed_codes, |mut reader| {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes)?;
            Ok((bytes, false))
        })
    }

    /// A file holds the input, so Git can neither block on it nor on us.
    pub fn bytes_with_input(&self, command: GitCommand, input: &[u8]) -> Result<Vec<u8>> {
        use std::io::Seek;
        let mut file = tempfile::tempfile()?;
        file.write_all(input)?;
        file.rewind()?;
        self.read_with_stdin(command, &[0], file.into(), |mut reader| {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes)?;
            Ok((bytes, false))
        })
    }
}

pub(crate) fn checked(cmd: GitCommand) -> Result<Vec<u8>> {
    Job::default().read_with_stdin(cmd, &[0], Stdio::inherit(), |mut r| {
        let mut bytes = Vec::new();
        r.read_to_end(&mut bytes)?;
        Ok((bytes, false))
    })
}

// Git keeps the terminal on stdin for hooks and credentials. Drain both output
// pipes concurrently so either stream can fill without blocking the other.
pub(crate) fn run_write(cmd: GitCommand) -> Result<()> {
    run_with_input(cmd, None)
}

pub(crate) fn run_with_input(mut cmd: GitCommand, input: Option<Vec<u8>>) -> Result<()> {
    let forward = matches!(cmd.console.output, WriteOutput::Terminal);
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::inherit()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let (mut child, run) = cmd.start_write()?;
    let writer = input.map(|bytes| {
        let mut stdin = child.stdin.take().expect("piped stdin");
        thread::spawn(move || stdin.write_all(&bytes))
    });
    let mut stdout = run.reader(child.stdout.take().unwrap(), Kind::Stdout);
    let output = thread::spawn(move || -> io::Result<()> {
        let mut buf = [0; 8192];
        loop {
            let n = stdout.read(&mut buf)?;
            if n == 0 {
                return Ok(());
            }
            if forward {
                let mut tty = io::stdout().lock();
                tty.write_all(&buf[..n])?;
                tty.flush()?;
            }
        }
    });
    let errors = run.reader(child.stderr.take().unwrap(), Kind::Stderr);
    let tail = read_stderr(errors, forward);
    if tail.is_err() {
        let _ = child.kill();
    }
    let status = child.wait();
    let output = output
        .join()
        .map_err(|_| anyhow::anyhow!("Git stdout reader panicked"));
    let written = writer.map(|w| {
        w.join()
            .map_err(|_| anyhow::anyhow!("Git stdin writer panicked"))
    });
    let status = status?;
    let tail = tail?;
    output??;
    run.line(Kind::Status, &status.to_string());
    if !status.success() {
        let msg = String::from_utf8_lossy(&tail);
        if msg.trim().is_empty() {
            bail!("Git exited with {status}");
        }
        bail!("{}", msg.trim());
    }
    if let Some(result) = written {
        result??;
    }
    Ok(())
}

fn read_stderr(mut errors: impl Read, forward: bool) -> io::Result<Vec<u8>> {
    let mut buffer = [0; 4096];
    let mut tail = Vec::new();
    let terminal = io::stderr().is_terminal();
    loop {
        let n = errors.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        if forward && terminal {
            let mut tty = io::stderr().lock();
            let _ = tty.write_all(&buffer[..n]);
            let _ = tty.flush();
        }
        tail.extend_from_slice(&buffer[..n]);
        if tail.len() > 16384 {
            tail.drain(..tail.len() - 16384);
        }
    }
    Ok(tail)
}
