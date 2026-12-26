//! Keep credentials embedded in remote URLs out of everything GitaRus shows.
//! Git always receives the original value.
use anyhow::{Result, ensure};
use std::collections::VecDeque;
use std::io::{self, Read};
use std::ops::Range;

const HIDDEN: &str = "***";

fn find(bytes: &[u8], needle: &[u8]) -> Option<usize> {
    bytes.windows(needle.len()).position(|w| w == needle)
}

fn boundary(byte: u8) -> bool {
    byte.is_ascii_whitespace() || byte.is_ascii_control()
}

// A numeric port is the only public value after a colon in the host part.
fn port_error(authority: &[u8]) -> Option<usize> {
    let host = match authority.iter().rposition(|&b| b == b']') {
        Some(end) => end,
        None if authority.starts_with(b"[") => return None, // Unfinished IPv6 address.
        None => 0,
    };
    let colon = host + authority[host..].iter().position(|&b| b == b':')?;
    authority[colon + 1..]
        .iter()
        .any(|b| !b.is_ascii_digit())
        .then_some(colon + 1)
}

fn secret_name(name: &[u8]) -> bool {
    let name = String::from_utf8_lossy(name).to_ascii_lowercase();
    matches!(name.as_str(), "auth" | "key" | "sig")
        || [
            "token",
            "secret",
            "passw",
            "signature",
            "credential",
            "api_key",
            "apikey",
            "api-key",
            "access_key",
            "private_key",
        ]
        .iter()
        .any(|part| name.contains(part))
}

// Find the user information and secret parameters of each URL in one word.
// SSH user names are part of the address, so only hide an SSH password.
fn url_secrets(word: &[u8], offset: usize, found: &mut Vec<Range<usize>>) {
    let mut from = 0;
    while let Some(sep) = find(&word[from..], b"://") {
        let scheme_end = from + sep;
        let start = scheme_end + 3;
        let scheme_start = word[..scheme_end]
            .iter()
            .rposition(|b| !(b.is_ascii_alphanumeric() || b"+-.".contains(b)))
            .map_or(0, |i| i + 1);
        let ssh = word[scheme_start..scheme_end]
            .to_ascii_lowercase()
            .split(|&b| b == b'+')
            .any(|part| part == b"ssh");
        let next = find(&word[start..], b"://").map_or(word.len(), |i| start + i);
        let rest = &word[start..next];
        let end = rest
            .iter()
            .position(|b| b"/?#\\".contains(b))
            .unwrap_or(rest.len());
        let authority = &rest[..end];
        let bad_port = port_error(authority);
        let at = authority
            .iter()
            .rposition(|&b| b == b'@')
            // An unescaped slash in a password moves the @ out of the host.
            .or_else(|| {
                bad_port
                    .and(rest.iter().rposition(|&b| b == b'@'))
                    .filter(|_| end < rest.len())
            });
        let secret = match at {
            Some(at) if ssh => rest[..at]
                .iter()
                .position(|&b| b == b':')
                .map(|i| i + 1..at),
            Some(at) => Some(0..at),
            None if ssh => bad_port.map(|colon| colon..end),
            // The part before the colon can be a token too.
            None => bad_port.map(|_| 0..end),
        };
        if let Some(range) = secret.filter(|r| !r.is_empty()) {
            found.push(offset + start + range.start..offset + start + range.end);
        }
        let mut position = at.unwrap_or(end).max(end);
        for part in rest[position..].split_inclusive(|b| b"?&#;".contains(b)) {
            let value = part.strip_suffix(b"?").unwrap_or(part);
            let value = value.strip_suffix(b"&").unwrap_or(value);
            let value = value.strip_suffix(b"#").unwrap_or(value);
            let value = value.strip_suffix(b";").unwrap_or(value);
            if let Some(equals) = value.iter().position(|&b| b == b'=')
                && secret_name(&value[..equals])
                && equals + 1 < value.len()
            {
                let base = offset + start + position;
                found.push(base + equals + 1..base + value.len());
            }
            position += part.len();
        }
        from = start;
    }
}

fn text_secrets(text: &[u8]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut offset = 0;
    for word in text.split(|&b| boundary(b)) {
        url_secrets(word, offset, &mut found);
        offset += word.len() + 1;
    }
    found
}

// A single value can also be a URL whose scheme was left out, such as
// user:token@host/path. Leave git@host:path and Windows drives alone.
fn value_secrets(value: &[u8]) -> Vec<Range<usize>> {
    let found = text_secrets(value);
    if found.is_empty()
        && find(value, b"://").is_none()
        && !value.iter().any(|&b| boundary(b))
        && let head = value.split(|b| b"/\\".contains(b)).next().unwrap_or(value)
        && let Some(at) = head.iter().rposition(|&b| b == b'@')
        && let Some(colon) = head.iter().position(|b| b"@:".contains(b))
        && head[colon] == b':'
        && colon > 1
        && colon + 1 < at
    {
        return std::iter::once(colon + 1..at).collect();
    }
    found
}

fn replace(text: &[u8], ranges: &[Range<usize>], hide: impl Fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut from = 0;
    for range in ranges {
        out.extend_from_slice(&text[from..range.start]);
        out.extend(hide(&text[range.clone()]));
        from = range.end;
    }
    out.extend_from_slice(&text[from..]);
    out
}

fn lossless(bytes: Vec<u8>) -> String {
    // Ranges start and end next to ASCII delimiters, so characters stay whole.
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Hide credentials in one URL or command argument.
pub fn redact(value: &str) -> String {
    let bytes = value.as_bytes();
    lossless(replace(bytes, &value_secrets(bytes), |_| HIDDEN.into()))
}

fn cover(value: &str, ranges: &[Range<usize>]) -> String {
    lossless(replace(value.as_bytes(), ranges, |secret| {
        "•"
            .repeat(String::from_utf8_lossy(secret).chars().count())
            .into()
    }))
}

/// Cover credentials in text the user is editing. The character count stays
/// the same, so the cursor keeps its position. After an edit that made a
/// credential `unclear`, cover everything but the scheme.
pub fn mask(value: &str, unclear: bool) -> String {
    if unclear {
        let start = value.find("://").filter(|&end| {
            value[..end]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
        });
        let start = start.map_or(0, |end| end + 3);
        return cover(value, std::slice::from_ref(&(start..value.len())));
    }
    cover(value, &value_secrets(value.as_bytes()))
}

/// Cover an unfinished URL too. Until the host ends, the text could still turn
/// out to be a user name, token or password.
pub fn mask_url(value: &str, unclear: bool) -> String {
    let pending = if let Some((scheme, rest)) = value.split_once("://") {
        let start = scheme.len() + 3;
        let scheme = scheme.to_ascii_lowercase();
        let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
        // Another @ could follow, and an unescaped slash can split a password.
        let unfinished = host.len() == rest.len()
            || (!rest.contains('@') && port_error(host.as_bytes()).is_some());
        if !unfinished || scheme.ends_with("file") {
            None
        } else if scheme.split('+').any(|part| part == "ssh") {
            rest.find(':').map(|colon| start + colon + 1)
        } else {
            Some(start)
        }
    } else if value.contains(['/', '\\']) {
        None
    } else {
        value
            .find([':', '@'])
            .filter(|&i| i > 1 && value[i..].starts_with(':'))
            .map(|colon| colon + 1)
    };
    match pending.filter(|_| !unclear) {
        Some(start) => cover(value, std::slice::from_ref(&(start..value.len()))),
        None => mask(value, unclear),
    }
}

/// Whether an edit would show text that was a credential before it, for
/// example by deleting the @ or adding a slash.
pub fn exposes(before: &str, after: &str) -> bool {
    let (before, after) = (before.as_bytes(), after.as_bytes());
    let hidden = |value: &[u8]| {
        let mut flags = vec![false; value.len()];
        for range in value_secrets(value) {
            flags[range].fill(true);
        }
        flags
    };
    let (old, new) = (hidden(before), hidden(after));
    let same = |(a, b): &(&u8, &u8)| a == b;
    let start = before.iter().zip(after).take_while(same).count();
    let end = before[start..]
        .iter()
        .rev()
        .zip(after[start..].iter().rev())
        .take_while(same)
        .count();
    let shown = |(old, new): (&bool, &bool)| *old && !new;
    old[..start].iter().zip(&new).any(shown)
        || old.iter().rev().zip(new.iter().rev()).take(end).any(shown)
}

pub fn has_credentials(value: &str) -> bool {
    !value_secrets(value.as_bytes()).is_empty()
}

pub fn validate(value: &str) -> Result<()> {
    ensure!(!value.is_empty(), "Enter a URL or local path.");
    ensure!(
        !value.starts_with('-') && !value.chars().any(char::is_control),
        "Enter a valid URL or local path."
    );
    if let Some((scheme, rest)) = value.split_once("://")
        && !scheme.eq_ignore_ascii_case("file")
    {
        ensure!(
            !rest.contains(char::is_whitespace),
            "Encode spaces in the URL as %20."
        );
        let authority = rest.split('/').next().unwrap_or("");
        let host = authority.rsplit('@').next().unwrap_or("");
        ensure!(
            port_error(host.as_bytes()).is_none(),
            "The host or port is invalid. Enter the URL again and write / in a password as %2F."
        );
        // Without a path, a pasted token would look like a host name.
        ensure!(
            !host.is_empty() && authority.len() < rest.len(),
            "Add the repository path after the host."
        );
    }
    Ok(())
}

/// Redact a command's output as it streams. Hooks receive the original URL and
/// can print it. Hold back a word only once it contains a URL, so prompts and
/// progress still appear at once.
pub struct Redacted<R> {
    inner: R,
    word: Vec<u8>,
    sent: usize,
    ready: VecDeque<u8>,
    // The rest of an oversized word is dropped.
    skipping: bool,
    ended: bool,
}

impl<R: Read> Redacted<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            word: Vec::new(),
            sent: 0,
            ready: VecDeque::new(),
            skipping: false,
            ended: false,
        }
    }

    fn finish_word(&mut self) {
        let mut found = Vec::new();
        url_secrets(&self.word, 0, &mut found);
        // Secrets follow "://", which is never sent before the word is complete.
        let word = replace(&self.word, &found, |_| HIDDEN.into());
        self.ready.extend(&word[self.sent..]);
        self.word.clear();
        self.sent = 0;
    }

    fn accept(&mut self, bytes: &[u8]) {
        const LONGEST: usize = 64 * 1024;
        for &byte in bytes {
            if boundary(byte) {
                self.finish_word();
                self.skipping = false;
                self.ready.push_back(byte);
            } else if !self.skipping {
                self.word.push(byte);
            }
            // The @ that marks a credential may still be to come. Never show
            // an unfinished word.
            if self.word.len() > LONGEST
                && let Some(start) = find(&self.word, b"://")
            {
                self.ready.extend(&self.word[self.sent..start + 3]);
                self.ready.extend(HIDDEN.as_bytes());
                self.word.clear();
                self.sent = 0;
                self.skipping = true;
            }
        }
        if find(&self.word, b"://").is_none() {
            self.ready.extend(&self.word[self.sent..]);
            // Keep enough of the word to recognize a scheme split across reads.
            let extra = self.word.len().saturating_sub(32);
            self.word.drain(..extra);
            self.sent = self.word.len();
        }
    }
}

impl<R: Read> Read for Redacted<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut chunk = [0; 4096];
        while self.ready.is_empty() && !self.ended {
            let n = self.inner.read(&mut chunk)?;
            if n == 0 {
                self.ended = true;
                self.finish_word();
            } else {
                self.accept(&chunk[..n]);
            }
        }
        self.ready.read(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_credentials_and_preserves_addresses() {
        for (url, shown) in [
            ("https://user:secret@host/repo", "https://***@host/repo"),
            (
                "HTTPS://secret@host:8443/repo",
                "HTTPS://***@host:8443/repo",
            ),
            ("https://user:se@cret@host/repo", "https://***@host/repo"),
            ("https://user:sec/ret@host/repo", "https://***@host/repo"),
            ("https://user:secret", "https://***"),
            ("https://secret:x-oauth-basic/x", "https://***/x"),
            ("https://ü:sécrët@host/ä", "https://***@host/ä"),
            ("ssh://git@host/repo", "ssh://git@host/repo"),
            ("ssh://git:secret@host/repo", "ssh://git:***@host/repo"),
            (
                "git+ssh://git:secret@host/repo",
                "git+ssh://git:***@host/repo",
            ),
            ("git@host:team/repo", "git@host:team/repo"),
            ("user:secret@host/repo", "user:***@host/repo"),
            ("https://host/a@b", "https://host/a@b"),
            ("https://[::1]:8080/repo", "https://[::1]:8080/repo"),
            (
                "https://host/repo?ref=x&access_token=secret#top",
                "https://host/repo?ref=x&access_token=***#top",
            ),
            ("/home/me/a@b//c@d", "/home/me/a@b//c@d"),
            ("C:\\repos\\a@b", "C:\\repos\\a@b"),
            ("file:///srv/a@b.git", "file:///srv/a@b.git"),
            ("ext::https://user:secret@host", "ext::https://***@host"),
        ] {
            assert_eq!(redact(url), shown);
            assert_eq!(has_credentials(url), url != shown, "{url}");
            for hidden in [mask(url, false), mask_url(url, false)] {
                assert_eq!(hidden.chars().count(), url.chars().count());
                assert!(!hidden.contains("cret"));
            }
        }
        let mut out = String::new();
        Redacted::new(
            "fatal: 'https://a:secret@h/x', https://secret@i/y and fix:this@once".as_bytes(),
        )
        .read_to_string(&mut out)
        .unwrap();
        assert_eq!(
            out,
            "fatal: 'https://***@h/x', https://***@i/y and fix:this@once"
        );
    }

    #[test]
    fn redacts_streams_at_every_split_without_delaying_prompts() {
        struct Parts(VecDeque<Vec<u8>>);
        impl Read for Parts {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let part = self.0.pop_front().unwrap_or_default();
                buf[..part.len()].copy_from_slice(&part);
                Ok(part.len())
            }
        }
        let text = b"To https://user:secret@host/x\nssh://git:secret@h \xff end";
        for i in 0..text.len() {
            for j in i..text.len() {
                let parts = [&text[..i], &text[i..j], &text[j..]];
                let parts = parts.iter().filter(|p| !p.is_empty()).map(|p| p.to_vec());
                let mut out = Vec::new();
                Redacted::new(Parts(parts.collect()))
                    .read_to_end(&mut out)
                    .unwrap();
                assert_eq!(out, b"To https://***@host/x\nssh://git:***@h \xff end");
            }
        }
        let mut prompt = Redacted::new(Parts([b"Continue? [y/n]".to_vec()].into()));
        let mut buf = [0; 64];
        assert_eq!(prompt.read(&mut buf).unwrap(), 15);
        let long = vec![b'z'; 200_000];
        let mut out = Vec::new();
        Redacted::new(&long[..]).read_to_end(&mut out).unwrap();
        assert_eq!(out, long);
        for size in [65_520, 65_529, 65_536, 70_000, 200_000] {
            let text = format!("see https://{}@host/x https://a:b@c/d", "s".repeat(size));
            let mut out = Vec::new();
            Redacted::new(text.as_bytes())
                .read_to_end(&mut out)
                .unwrap();
            let out = String::from_utf8(out).unwrap();
            assert!(!out.contains("ss") && out.starts_with("see https://***"));
            assert!(out.ends_with(" https://***@c/d"));
        }
    }

    #[test]
    fn every_editing_step_covers_credentials() {
        use crate::input::TextInput;
        use crossterm::event::KeyCode::*;
        let shown = |input: &TextInput| {
            let (left, right) = input.masked_parts(true);
            assert_eq!(left.chars().count(), input.parts().0.chars().count());
            left + &right
        };
        for url in [
            "https://QXZW@host/repo",
            "https://QXZW:x-oauth-basic@host/repo",
            "https://me:QXZW@host/repo",
            "ssh://git:QXZW@host/repo",
            "me:QXZW@host/repo",
            "https://host/repo?token=QXZW",
            "https://me:QX/ZW@host/repo",
            "ssh://git:QX/ZW@host/repo",
            "https://me:QX@ZW@host/repo",
            "me:QX@ZW@host/repo",
        ] {
            let mut input = TextInput::default();
            for ch in url.chars() {
                input.key(Char(ch));
                let text = shown(&input);
                assert!(!text.contains("QX") && !text.contains("ZW"), "{text}");
            }
            assert!(shown(&input).contains("host"), "{}", shown(&input));
            // Delete each character in turn, including every delimiter.
            for position in 0..url.chars().count() {
                let mut edited: TextInput = url.to_owned().into();
                edited.key(Home);
                for _ in 0..position {
                    edited.key(Right);
                }
                edited.key(Delete);
                let text = shown(&edited);
                assert!(!text.contains("QX") && !text.contains("ZW"), "{text}");
            }
            for _ in url.chars() {
                input.key(Backspace);
                let text = shown(&input);
                assert!(!text.contains("QX") && !text.contains("ZW"), "{text}");
            }
            input.insert("https://host/plain");
            assert_eq!(shown(&input), "https://host/plain");
        }
        for url in [
            "https://[::1]:8080/repo",
            "git@host:team/repo",
            "/local/path",
            "ssh://git@host/x",
        ] {
            let mut input = TextInput::default();
            url.chars().for_each(|ch| input.key(Char(ch)));
            assert_eq!(shown(&input), url);
        }
        for (url, valid) in [
            ("https://QXZW", false),
            ("https:///x", false),
            ("https://me@/x", false),
            ("https://me:QX/ZW@host/x", false),
            ("https://host:QX/x", false),
            ("https://me:QX@host:8443/x", true),
            ("ssh://git@[::1]:22/x", true),
            ("https://h/a b", false),
            ("-u", false),
            ("", false),
            ("https://h/", true),
            ("../a b", true),
            ("file:///a b", true),
            ("git@h:x", true),
        ] {
            assert_eq!(validate(url).is_ok(), valid, "{url}");
        }
    }
}
