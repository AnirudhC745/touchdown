//! The text box.

use crate::style::width;

#[derive(Default)]
pub struct Input {
    pub text: String,
    /// Byte position in `text`.
    pub at: usize,
    history: Vec<String>,
    /// Position while browsing, and the draft that was being written.
    browsing: Option<(usize, String)>,
    /// The `!` at the start is a key that the user pressed in the empty box. Text that came any other way,
    /// such as a paste, never sets this, whatever it begins with.
    bang: bool,
    /// Commands that were sent, to tell them from messages that look the same.
    ran: Vec<String>,
    past: Vec<Shot>,
    /// What was undone, until something else changes.
    undone: Vec<Shot>,
    /// Where the last key left off typing (true) or deleting. Keys in a row are undone together.
    streak: Option<(bool, usize)>,
    /// What Ctrl+U, Ctrl+K, Ctrl+W or Alt+D took away last.
    cut: String,
}

/// The box as it was before a change.
struct Shot {
    text: String,
    at: usize,
    bang: bool,
}

/// How many changes can be undone.
const PAST: usize = 200;

impl Input {
    /// Something to draw with `view`, such as dots in place of a key.
    pub fn shown(text: String, at: usize) -> Input {
        Input { text, at, ..Default::default() }
    }

    pub fn set(&mut self, s: &str) {
        self.change(0, self.text.len(), s);
    }

    pub fn insert(&mut self, s: &str) {
        self.change(self.at, self.at, s);
        self.browsing = None;
    }

    /// One key. Words are undone one by one.
    pub fn typed(&mut self, c: char) {
        let new_word = !c.is_whitespace() && self.text[..self.at].ends_with(char::is_whitespace);
        if new_word || self.streak != Some((true, self.at)) {
            self.remember();
        }
        self.undone.clear();
        self.bang = if self.at == 0 { c == '!' && self.text.is_empty() } else { self.bang };
        self.text.insert(self.at, c);
        self.at += c.len_utf8();
        self.streak = Some((true, self.at));
        self.browsing = None;
    }

    /// The user began it with `!`, so it is a command of their own and not a message.
    pub fn is_command(&self) -> bool {
        self.bang
    }

    /// Something that was sent before, as a command if it was one.
    pub fn recall(&mut self, s: &str) {
        self.set(s);
        self.bang = self.ran.iter().any(|r| r == s);
    }

    /// The same text after the user worked on it elsewhere. It stays a command or a message.
    pub fn edited(&mut self, s: &str) {
        let bang = self.bang && s.starts_with('!');
        self.set(s);
        self.bang = bang;
        self.browsing = None;
    }

    pub fn take(&mut self) -> String {
        if self.bang {
            self.ran.push(self.text.clone());
        }
        (self.at, self.bang, self.streak) = (0, false, None);
        self.browsing = None;
        (self.past, self.undone) = Default::default();
        let t = std::mem::take(&mut self.text);
        if !t.trim().is_empty() && self.history.last() != Some(&t) {
            self.history.push(t.clone());
        }
        t
    }

    /// Puts messages of earlier conversations before those of this one.
    pub fn add_older(&mut self, mut older: Vec<String>) {
        older.retain(|t| !self.history.contains(t));
        if let Some((i, _)) = &mut self.browsing {
            *i += older.len();
        }
        self.history.splice(0..0, older);
    }

    /// Everything that was sent, the oldest first.
    pub fn sent(&self) -> &[String] {
        &self.history
    }

    /// An earlier message is in the box, as it was sent.
    pub fn is_browsing(&self) -> bool {
        self.browsing.is_some()
    }

    fn before(&self) -> usize {
        self.text[..self.at].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn after(&self) -> usize {
        self.text[self.at..].chars().next().map_or(self.at, |c| self.at + c.len_utf8())
    }

    pub fn left(&mut self) {
        self.at = self.before();
    }
    pub fn right(&mut self) {
        self.at = self.after();
    }

    pub fn word_left(&mut self) {
        let t = self.text[..self.at].trim_end();
        self.at = t.rfind(char::is_whitespace).map_or(0, |i| i + t[i..].chars().next().unwrap().len_utf8());
    }
    pub fn word_right(&mut self) {
        let rest = &self.text[self.at..];
        let skip = rest.len() - rest.trim_start().len();
        self.at += skip + rest[skip..].find(char::is_whitespace).unwrap_or(rest.len() - skip);
    }

    pub fn home(&mut self) {
        self.at = self.text[..self.at].rfind('\n').map_or(0, |i| i + 1);
    }
    pub fn end(&mut self) {
        self.at += self.text[self.at..].find('\n').unwrap_or(self.text.len() - self.at);
    }

    fn shot(&self) -> Shot {
        Shot { text: self.text.clone(), at: self.at, bang: self.bang }
    }

    fn remember(&mut self) {
        if self.past.len() == PAST {
            self.past.remove(0);
        }
        self.past.push(self.shot());
    }

    /// Every change but a typed key goes through here, so that all of them can be undone.
    fn change(&mut self, from: usize, to: usize, new: &str) {
        if self.text[from..to] != *new {
            self.remember();
            self.undone.clear();
        }
        self.streak = None;
        self.text.replace_range(from..to, new);
        self.at = from + new.len();
        // The sign that was typed is gone, or not the first one any more.
        self.bang &= from > 0 || from == to && new.is_empty();
    }

    fn back_to(&mut self, s: Shot) {
        (self.text, self.at, self.bang) = (s.text, s.at, s.bang);
        (self.streak, self.browsing) = (None, None);
    }
    pub fn undo(&mut self) {
        if let Some(s) = self.past.pop() {
            self.undone.push(self.shot());
            self.back_to(s);
        }
    }
    pub fn redo(&mut self) {
        if let Some(s) = self.undone.pop() {
            self.past.push(self.shot());
            self.back_to(s);
        }
    }

    pub fn backspace(&mut self) {
        let (from, goes_on) = (self.before(), self.streak == Some((false, self.at)));
        if from == self.at {
            return;
        }
        self.change(from, self.at, "");
        if goes_on {
            self.past.pop();
        }
        self.streak = Some((false, self.at));
    }
    pub fn delete(&mut self) {
        self.change(self.at, self.after(), "");
    }

    /// Takes away what is between here and the place that `go` leads to, and keeps it for `put_back`.
    fn cut(&mut self, go: fn(&mut Input)) {
        let here = self.at;
        go(self);
        let there = std::mem::replace(&mut self.at, here);
        let (from, to) = (here.min(there), here.max(there));
        if from < to {
            self.cut = self.text[from..to].into();
            self.change(from, to, "");
        }
    }
    pub fn cut_word(&mut self) {
        self.cut(Input::word_left);
    }
    pub fn cut_next_word(&mut self) {
        self.cut(Input::word_right);
    }
    pub fn cut_to_start(&mut self) {
        self.cut(Input::home);
    }
    pub fn cut_to_end(&mut self) {
        self.cut(Input::end);
    }
    pub fn put_back(&mut self) {
        self.insert(&self.cut.clone());
    }

    /// Up: the line above, or the previous message from the first line.
    pub fn up(&mut self) {
        let start = self.text[..self.at].rfind('\n').map_or(0, |i| i + 1);
        if start > 0 {
            let column = self.text[start..self.at].chars().count();
            let above = self.text[..start - 1].rfind('\n').map_or(0, |i| i + 1);
            self.at = nth(&self.text, above, start - 1, column);
            return;
        }
        let next = match &self.browsing {
            None if !self.history.is_empty() => self.history.len() - 1,
            Some((i, _)) if *i > 0 => i - 1,
            _ => return,
        };
        let draft = self.browsing.take().map_or_else(|| self.text.clone(), |b| b.1);
        self.recall(&self.history[next].clone());
        self.browsing = Some((next, draft));
    }

    pub fn down(&mut self) {
        if let Some(i) = self.text[self.at..].find('\n') {
            let start = self.text[..self.at].rfind('\n').map_or(0, |i| i + 1);
            let column = self.text[start..self.at].chars().count();
            let below = self.at + i + 1;
            let end = self.text[below..].find('\n').map_or(self.text.len(), |i| below + i);
            self.at = nth(&self.text, below, end, column);
            return;
        }
        let Some((i, draft)) = self.browsing.take() else { return };
        match self.history.get(i + 1).cloned() {
            Some(h) => {
                self.recall(&h);
                self.browsing = Some((i + 1, draft));
            }
            None => self.set(&draft),
        }
    }

    /// The word being typed, and where it starts.
    pub fn word(&self) -> (usize, &str) {
        let start = self.text[..self.at]
            .rfind(char::is_whitespace)
            .map_or(0, |i| i + self.text[i..].chars().next().unwrap().len_utf8());
        (start, &self.text[start..self.at])
    }

    pub fn replace_word(&mut self, with: &str) {
        let start = self.word().0;
        self.change(start, self.at, with);
        self.browsing = None;
    }

    /// Lines as shown in `cols` columns, and the cursor's row and column.
    pub fn view(&self, cols: usize) -> (Vec<String>, (usize, usize)) {
        let cols = cols.max(4);
        let mut rows = vec![String::new()];
        let (mut w, mut cursor) = (0, (0, 0));
        for (i, c) in self.text.char_indices().chain([(self.text.len(), '\0')]) {
            let mut buf = [0; 4];
            let cw = if c == '\0' || c == '\n' { 0 } else { width(c.encode_utf8(&mut buf)) };
            if w + cw > cols || (c == '\0' && w == cols) {
                rows.push(String::new());
                w = 0;
            }
            if i == self.at {
                cursor = (rows.len() - 1, w);
            }
            match c {
                '\0' => {}
                '\n' => {
                    rows.push(String::new());
                    w = 0;
                }
                c => {
                    rows.last_mut().unwrap().push(c);
                    w += cw;
                }
            }
        }
        (rows, cursor)
    }
}

fn nth(s: &str, from: usize, to: usize, column: usize) -> usize {
    s[from..to].char_indices().nth(column).map_or(to, |(i, _)| from + i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_like_a_shell() {
        let mut i = Input::default();
        i.insert("héllo wörld");
        i.word_left();
        i.backspace();
        i.insert("\n");
        assert_eq!(i.text, "héllo\nwörld");
        i.up();
        assert_eq!(i.at, 0);
        i.right();
        i.right();
        i.down();
        assert_eq!(&i.text[i.at..], "rld");
        i.cut_to_start();
        assert_eq!(i.text, "héllo\nrld");
        i.end();
        i.cut_word();
        assert_eq!(i.text, "héllo\n");
        i.take();
        i.insert("draft");
        i.up();
        assert_eq!(i.text, "héllo\n");
        i.at = i.text.len();
        i.down();
        assert_eq!(i.text, "draft");
        let (rows, c) = i.view(5);
        assert_eq!((rows.len(), c), (2, (1, 0)));
    }

    fn typed(i: &mut Input, s: &str) {
        s.chars().for_each(|c| i.typed(c));
    }

    #[test]
    fn every_change_can_be_undone_and_done_again() {
        let mut i = Input::default();
        typed(&mut i, "one two");
        i.undo();
        assert_eq!(i.text, "one ");
        i.undo();
        assert_eq!(i.text, "");
        i.undo();
        i.redo();
        i.redo();
        i.redo();
        assert_eq!((i.text.as_str(), i.at), ("one two", 7));
        // Emptied by accident, for example with Esc.
        i.set("");
        i.undo();
        assert_eq!(i.text, "one two");
        // Several keys in a row are one step, but not after going elsewhere.
        (0..3).for_each(|_| i.backspace());
        i.home();
        i.backspace();
        i.delete();
        assert_eq!(i.text, "ne ");
        i.undo();
        assert_eq!((i.text.as_str(), i.at), ("one ", 0));
        i.undo();
        assert_eq!((i.text.as_str(), i.at), ("one two", 7));
        // A paste, a chosen suggestion and an earlier message are steps too.
        i.insert(" @a");
        i.replace_word("@a.txt ");
        assert_eq!(i.text, "one two @a.txt ");
        i.undo();
        assert_eq!(i.text, "one two @a");
        i.undo();
        assert_eq!(i.text, "one two");
        // Something new: what was undone does not come back.
        typed(&mut i, "!");
        i.redo();
        assert_eq!(i.text, "one two!");
        // What was sent is not in the next message's past.
        i.take();
        i.undo();
        assert_eq!(i.text, "");
        // It does not grow without end.
        (0..PAST + 50).for_each(|n| i.set(&n.to_string()));
        assert_eq!(i.past.len(), PAST);
    }

    #[test]
    fn what_was_cut_can_be_put_back() {
        let mut i = Input::default();
        typed(&mut i, "één two  three");
        i.home();
        i.cut_next_word();
        assert_eq!((i.text.as_str(), i.at), (" two  three", 0));
        i.cut_next_word();
        assert_eq!(i.text, "  three");
        i.end();
        i.put_back();
        assert_eq!(i.text, "  three two");
        i.cut_word();
        assert_eq!((i.text.as_str(), i.cut.as_str()), ("  three ", "two"));
        i.undo();
        assert_eq!((i.text.as_str(), i.at), ("  three two", 11));
        i.cut_to_start();
        // Nothing to cut leaves what there is, and so does sending.
        i.cut_to_start();
        i.cut_to_end();
        typed(&mut i, "first ");
        i.take();
        i.put_back();
        assert_eq!(i.text, "  three two");
    }

    #[test]
    fn only_a_typed_sign_makes_a_command() {
        let mut i = Input::default();
        for way in [Input::insert, Input::set, Input::edited, Input::recall] {
            way(&mut i, "!ls");
            assert!(i.text == "!ls" && !i.is_command());
            i.take();
        }
        // The one that was sent as a message is still a message when it comes back.
        i.up();
        assert!(i.text == "!ls" && !i.is_command());
        i.set("");
        typed(&mut i, "!ls");
        assert!(i.is_command());
        // In another place it is just a character, also when the start is taken away.
        i.home();
        i.delete();
        assert!(!i.is_command());
        i.insert("!");
        assert!(i.text == "!ls" && !i.is_command());
        i.undo();
        i.undo();
        assert!(i.text == "!ls" && i.is_command());
        i.insert("!rm x");
        assert!(i.text == "!rm x!ls" && !i.is_command(), "pasted before it");
        i.undo();
        assert!(i.is_command());
        i.home();
        i.typed('!');
        assert!(!i.is_command());
        i.undo();
        i.end();
        (0..3).for_each(|_| i.backspace());
        i.insert("!rm x");
        assert!(!i.is_command(), "typed, taken away, and then pasted");
        i.set("");
        typed(&mut i, " !ls");
        assert!(!i.is_command());
        i.set("");
        // In the editor it stays what it was.
        typed(&mut i, "!l");
        i.edited("!ls -l");
        assert!(i.is_command());
        i.take();
        i.up();
        assert!(i.text == "!ls -l" && i.is_command());
        i.edited("ls");
        assert!(!i.is_command());
    }

    #[test]
    fn older_messages_come_before_those_of_this_conversation() {
        let mut i = Input::default();
        i.insert("new");
        i.take();
        i.insert("draft");
        i.up();
        // They may arrive while the user is already looking back.
        i.add_older(vec!["old".into(), "new".into(), "older".into()]);
        assert_eq!((i.text.as_str(), i.sent().len()), ("new", 3));
        i.up();
        assert_eq!(i.text, "older");
        i.down();
        i.down();
        assert_eq!((i.text.as_str(), i.is_browsing()), ("draft", false));
    }
}
