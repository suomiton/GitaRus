use crossterm::event::KeyCode;

#[derive(Default, Clone, Debug)]
pub struct TextInput {
    pub value: String,
    cursor: usize,
}

impl From<String> for TextInput {
    fn from(value: String) -> Self {
        Self {
            cursor: value.len(),
            value,
        }
    }
}

impl TextInput {
    pub fn parts(&self) -> (&str, &str) {
        self.value.split_at(self.cursor)
    }
    pub fn insert(&mut self, value: &str) {
        self.value.insert_str(self.cursor, value);
        self.cursor += value.len();
    }
    pub fn key(&mut self, code: KeyCode) {
        let (left, right) = self.parts();
        let prev = left.char_indices().next_back().map_or(0, |(p, _)| p);
        let next = self.cursor + right.chars().next().map_or(0, char::len_utf8);
        let start = left.rfind('\n').map_or(0, |i| i + 1);
        let end = self.cursor + right.find('\n').unwrap_or(right.len());
        match code {
            KeyCode::Left => self.cursor = prev,
            KeyCode::Right => self.cursor = next,
            KeyCode::Home => self.cursor = start,
            KeyCode::End => self.cursor = end,
            KeyCode::Up | KeyCode::Down => {
                let col = self.value[start..self.cursor].chars().count();
                let (offset, line) = if code == KeyCode::Up && start > 0 {
                    let line = self.value[..start - 1].rsplit('\n').next().unwrap_or("");
                    (start - 1 - line.len(), line)
                } else if code == KeyCode::Down && end < self.value.len() {
                    (
                        end + 1,
                        self.value[end + 1..].split('\n').next().unwrap_or(""),
                    )
                } else {
                    return;
                };
                self.cursor = offset + line.char_indices().nth(col).map_or(line.len(), |(i, _)| i);
            }
            KeyCode::Backspace => {
                self.value.replace_range(prev..self.cursor, "");
                self.cursor = prev;
            }
            KeyCode::Delete => self.value.replace_range(self.cursor..next, ""),
            KeyCode::Char(c) if !c.is_control() => {
                self.value.insert(self.cursor, c);
                self.cursor += c.len_utf8();
            }
            _ => {}
        }
    }
}
