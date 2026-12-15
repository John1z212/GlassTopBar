//! The text being typed in a settings box: its cursor and its selection, as in any text box.

#[derive(Default)]
pub struct TextEdit {
    text: String,
    /// Byte offsets into `text`. The selection is what lies between the two.
    caret: usize,
    anchor: usize,
}

/// A key that moves the cursor or deletes ahead of it (the rest comes in as characters).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditKey {
    Left,
    Right,
    Home,
    End,
    Delete,
}

impl TextEdit {
    /// `text`, all of it selected: typing replaces it.
    pub fn selected(text: String) -> Self {
        Self { caret: text.len(), anchor: 0, text }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selection(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn select_all(&mut self) {
        (self.anchor, self.caret) = (0, self.text.len());
    }

    /// How many characters there are before byte `at`.
    fn chars_before(&self, at: usize) -> usize {
        self.text[..at].chars().count()
    }

    /// Cursor and selection, counted in characters.
    pub fn caret_char(&self) -> usize {
        self.chars_before(self.caret)
    }

    pub fn selection_chars(&self) -> std::ops::Range<usize> {
        let s = self.selection();
        self.chars_before(s.start)..self.chars_before(s.end)
    }

    /// Characters that stay when something is typed now.
    pub fn kept_chars(&self) -> usize {
        self.text.chars().count() - self.selected_text().chars().count()
    }

    fn go(&mut self, at: usize, extend: bool) {
        self.caret = at;
        if !extend {
            self.anchor = at;
        }
    }

    /// Puts the cursor before character `i`; `extend` keeps the other end of the selection.
    pub fn go_to_char(&mut self, i: usize, extend: bool) {
        let at = self.text.char_indices().nth(i).map_or(self.text.len(), |(b, _)| b);
        self.go(at, extend);
    }

    pub fn insert(&mut self, s: &str) {
        let sel = self.selection();
        self.text.replace_range(sel.clone(), s);
        self.go(sel.start + s.len(), false);
    }

    fn before(&self) -> usize {
        self.text[..self.caret].char_indices().next_back().map_or(0, |(b, _)| b)
    }

    fn after(&self) -> usize {
        self.text[self.caret..].chars().next().map_or(self.caret, |c| self.caret + c.len_utf8())
    }

    pub fn backspace(&mut self) {
        if self.selection().is_empty() {
            self.anchor = self.before();
        }
        self.insert("");
    }

    /// Ctrl+Backspace: everything before the cursor up to the last space.
    pub fn backspace_word(&mut self) {
        if self.selection().is_empty() {
            let head = self.text[..self.caret].trim_end();
            self.anchor = head.rfind(' ').map_or(0, |i| i + 1);
        }
        self.insert("");
    }

    pub fn key(&mut self, key: EditKey, shift: bool, ctrl: bool) {
        let sel = self.selection();
        // An arrow without Shift first leaves the selection, on its side.
        let leave = !shift && !sel.is_empty();
        match key {
            EditKey::Left if ctrl => self.go(0, shift),
            EditKey::Right if ctrl => self.go(self.text.len(), shift),
            EditKey::Left if leave => self.go(sel.start, false),
            EditKey::Right if leave => self.go(sel.end, false),
            EditKey::Left => self.go(self.before(), shift),
            EditKey::Right => self.go(self.after(), shift),
            EditKey::Home => self.go(0, shift),
            EditKey::End => self.go(self.text.len(), shift),
            EditKey::Delete => {
                if sel.is_empty() {
                    self.anchor = self.after();
                }
                self.insert("");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_replaces_what_is_selected() {
        let mut e = TextEdit::selected("FFFFFF".to_string());
        assert_eq!(e.kept_chars(), 0);
        e.insert("4");
        e.insert("0");
        assert_eq!((e.text(), e.caret_char()), ("40", 2));
    }

    #[test]
    fn cursor_moves_and_deletes_in_the_middle() {
        let mut e = TextEdit::selected("40A1FF".to_string());
        e.key(EditKey::Left, false, false);
        assert_eq!(e.caret_char(), 0);
        e.key(EditKey::Right, false, false);
        e.key(EditKey::Delete, false, false);
        assert_eq!(e.text(), "4A1FF");
        e.insert("9");
        e.key(EditKey::End, true, false);
        assert_eq!(e.selected_text(), "A1FF");
        e.backspace();
        assert_eq!(e.text(), "49");
        e.backspace();
        assert_eq!(e.text(), "4");
    }

    #[test]
    fn accented_letters_are_whole() {
        let mut e = TextEdit::selected("chữ đẹp".to_string());
        e.key(EditKey::End, false, false);
        e.key(EditKey::Left, false, false);
        e.backspace();
        assert_eq!(e.text(), "chữ đp");
        e.go_to_char(3, false);
        e.backspace();
        assert_eq!(e.text(), "ch đp");
        e.key(EditKey::End, false, false);
        e.backspace_word();
        assert_eq!(e.text(), "ch ");
    }
}
