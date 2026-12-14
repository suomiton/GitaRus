//! Per-session transcript. Git readers keep their original bytes; formatting is for display only.
use crate::app::Msg;
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc::Sender};

const MAX_ROWS: usize = 1024;
const MAX_BYTES: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Command,
    Stdout,
    Stderr,
    Status,
}

#[derive(Clone)]
pub struct Row {
    pub command: u64,
    pub kind: Kind,
    bytes: Vec<u8>,
}
impl Row {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes)
            .chars()
            .map(|c| match c {
                '\t' => ' ',
                c if c.is_control() => '�',
                c => c,
            })
            .collect()
    }
}

#[derive(Default)]
struct State {
    rows: VecDeque<Row>,
    end: u64,
    next_command: u64,
    notify: Option<Sender<Msg>>,
    pending: bool,
}
impl State {
    fn append(&mut self, command: u64, kind: Kind) -> u64 {
        if self.rows.len() == MAX_ROWS {
            self.rows.pop_front();
        }
        self.rows.push_back(Row {
            command,
            kind,
            bytes: Vec::new(),
        });
        self.end += 1;
        self.end - 1
    }
    fn wake(&mut self) {
        if !self.pending
            && let Some(tx) = &self.notify
        {
            self.pending = tx.send(Msg::Console).is_ok();
        }
    }
}

#[derive(Clone, Default)]
pub struct Console {
    state: Arc<Mutex<State>>,
    // Only the foreground operation borrows the terminal's console region.
    pub live_terminal: bool,
}
impl Console {
    pub fn listen(&self, tx: Option<Sender<Msg>>) {
        let mut state = self.state.lock().unwrap();
        state.notify = tx;
        state.pending = false;
    }
    pub fn end(&self) -> u64 {
        self.state.lock().unwrap().end
    }
    pub fn tail(&self, end: Option<u64>, count: usize) -> Vec<Row> {
        let mut s = self.state.lock().unwrap();
        s.pending = false;
        let first = s.end - s.rows.len() as u64;
        let end = match end {
            Some(anchor) if anchor <= first => first.saturating_add(count as u64).min(s.end),
            Some(anchor) => anchor.min(s.end),
            None => s.end,
        };
        let last = (end - first) as usize;
        s.rows
            .range(last.saturating_sub(count)..last)
            .cloned()
            .collect()
    }
    pub fn start(&self, cmd: &Command) -> Run {
        let id = {
            let mut s = self.state.lock().unwrap();
            s.next_command += 1;
            s.next_command
        };
        let run = Run {
            console: self.clone(),
            id,
        };
        let args = std::iter::once(cmd.get_program())
            .chain(cmd.get_args())
            .map(quote)
            .collect::<Vec<_>>()
            .join(" ");
        run.line(Kind::Command, &format!("$ {args}"));
        run
    }
}

fn quote(value: &OsStr) -> String {
    let value = value.to_string_lossy();
    if !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./:=@%+,-".contains(&b))
    {
        value.into_owned()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

#[derive(Clone)]
pub struct Run {
    console: Console,
    id: u64,
}
impl Run {
    pub fn line(&self, kind: Kind, text: &str) {
        let mut stream = self.stream(kind, true);
        stream.write(text.as_bytes());
        stream.write(b"\n");
    }
    fn stream(&self, kind: Kind, mirror: bool) -> Stream {
        Stream {
            run: self.clone(),
            kind,
            partial: None,
            last_cr: false,
            mirror: mirror && self.console.live_terminal,
        }
    }
    pub fn reader<R: Read>(&self, reader: R, kind: Kind, mirror: bool) -> LoggedReader<R> {
        LoggedReader {
            reader,
            stream: self.stream(kind, mirror),
        }
    }
}

struct Stream {
    run: Run,
    kind: Kind,
    partial: Option<u64>,
    last_cr: bool,
    mirror: bool,
}
impl Stream {
    fn write(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if self.mirror {
            let text = String::from_utf8_lossy(bytes);
            let safe: String = text
                .chars()
                .map(|c| match c {
                    '\0' => '\n',
                    '\n' | '\r' | '\t' => c,
                    c if c.is_control() => '�',
                    c => c,
                })
                .collect();
            let mut tty = io::stdout().lock();
            let _ = tty.write_all(safe.as_bytes());
            let _ = tty.flush();
        }
        let mut s = self.run.console.state.lock().unwrap();
        for part in bytes.split_inclusive(|b| matches!(b, b'\n' | b'\r' | 0)) {
            let (&tail, prefix) = part.split_last().unwrap();
            if part == b"\n" && self.last_cr {
                self.last_cr = false;
                continue;
            }
            self.last_cr = tail == b'\r';
            let complete = matches!(tail, b'\n' | b'\r' | 0);
            let mut data = if complete { prefix } else { part };
            loop {
                let first = s.end - s.rows.len() as u64;
                let seq = self
                    .partial
                    .filter(|&seq| seq >= first)
                    .unwrap_or_else(|| s.append(self.run.id, self.kind));
                let first = s.end - s.rows.len() as u64;
                let row = &mut s.rows[(seq - first) as usize];
                let n = data.len().min(MAX_BYTES - row.bytes.len());
                row.bytes.extend_from_slice(&data[..n]);
                data = &data[n..];
                if data.is_empty() {
                    self.partial = (!complete).then_some(seq);
                    break;
                }
                self.partial = None;
            }
        }
        s.wake();
    }
}

pub struct LoggedReader<R> {
    reader: R,
    stream: Stream,
}
impl<R: Read> Read for LoggedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.reader.read(buf)?;
        self.stream.write(&buf[..n]);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interleaved_streams_preserve_partial_utf8_lines_and_bound_scrollback() {
        let console = Console::default();
        let run = console.start(Command::new("git").args(["show", "two words"]));
        let mut out = run.stream(Kind::Stdout, false);
        let mut err = run.stream(Kind::Stderr, false);
        out.write(b"caf\xc3");
        err.write(b"progress\r");
        out.write(b"\xa9\0next");
        err.write(b"\nwarning\x1b\n");
        let rows = console.tail(None, 10);
        let text: Vec<_> = rows.iter().map(Row::text).collect();
        assert_eq!(
            text,
            [
                "$ git show 'two words'",
                "café",
                "progress",
                "next",
                "warning�"
            ]
        );
        assert!(rows[2].kind == Kind::Stderr);

        err.write(&vec![b'z'; MAX_BYTES * 3 + 1]);
        let rows = console.tail(None, 4);
        assert!(rows.iter().all(|r| r.bytes.len() <= MAX_BYTES));
        assert_eq!(
            rows.iter().map(|r| r.bytes.len()).sum::<usize>(),
            MAX_BYTES * 3 + 1
        );
        err.write(&vec![b'\n'; MAX_ROWS + 3]);
        out.write(b"after eviction");
        let rows = console.tail(None, usize::MAX);
        assert_eq!(rows.len(), MAX_ROWS);
        assert_eq!(rows.last().unwrap().text(), "after eviction");
    }
}
