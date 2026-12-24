//! Lines of a given width, and a field to type in.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Where the lines of `text` are if none may be wider than `width`. The
/// ranges cover the whole text but its line breaks. A space at the end of a
/// line may stand over.
pub fn wrap(text: &str, width: usize) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut offset = 0;
    for paragraph in text.split('\n') {
        let (mut start, mut used) = (offset, 0);
        // After the last space of this line, with the width up to there.
        let mut chance = None;
        for (i, grapheme) in paragraph.grapheme_indices(true) {
            let (at, wide) = (offset + i, grapheme.width());
            if grapheme == " " {
                used += 1;
                chance = Some((at + 1, used));
                continue;
            }
            if used + wide > width && at > start {
                let (next, before) = chance.take().unwrap_or((at, used));
                lines.push(start..next);
                start = next;
                used -= before;
                // The word itself is wider than a line.
                if used + wide > width && at > start {
                    lines.push(start..at);
                    start = at;
                    used = 0;
                }
            }
            used += wide;
        }
        offset += paragraph.len();
        lines.push(start..offset);
        offset += 1;
    }
    lines
}

/// What a person types.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Editor {
    text: String,
    /// In bytes, always between two graphemes.
    cursor: usize,
}

impl Editor {
    pub fn new(text: &str) -> Self {
        let mut editor = Editor::default();
        editor.insert(text, true);
        editor
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Typed or pasted. Characters that would steer the terminal are left
    /// out, and line breaks where there is only one line.
    pub fn insert(&mut self, text: &str, lines: bool) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', " ");
        let clean: String = text.chars().filter(|&c| if c == '\n' { lines } else { circlepost_chat::visible(c.encode_utf8(&mut [0; 4])) != "\u{fffd}" }).collect();
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
        // An accent may have joined the letter before it.
        let boundary = self.boundaries().find(|b| *b >= self.cursor);
        self.cursor = boundary.unwrap_or(self.text.len());
    }

    fn boundaries(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.text.grapheme_indices(true).map(|(i, _)| i).chain([self.text.len()])
    }

    fn before(&self) -> usize {
        self.boundaries().rfind(|b| *b < self.cursor).unwrap_or(0)
    }

    fn after(&self) -> usize {
        self.boundaries().find(|b| *b > self.cursor).unwrap_or(self.cursor)
    }

    pub fn left(&mut self) {
        self.cursor = self.before();
    }

    pub fn right(&mut self) {
        self.cursor = self.after();
    }

    /// To the start of the line.
    pub fn home(&mut self) {
        self.cursor = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
    }

    pub fn end(&mut self) {
        self.cursor = self.text[self.cursor..].find('\n').map_or(self.text.len(), |i| self.cursor + i);
    }

    pub fn backspace(&mut self) {
        let start = self.before();
        self.text.drain(start..self.cursor);
        self.cursor = start;
    }

    pub fn delete(&mut self) {
        let end = self.after();
        self.text.drain(self.cursor..end);
    }

    /// The lines at this width, and the line and column of the cursor.
    pub fn lines(&self, width: usize) -> (Vec<&str>, (usize, usize)) {
        let lines = wrap(&self.text, width);
        let row = lines.iter().rposition(|l| l.start <= self.cursor).unwrap_or(0);
        let column = self.text[lines[row].start..self.cursor].width().min(width);
        (lines.into_iter().map(|l| &self.text[l]).collect(), (row, column))
    }

    /// One line up or down, or false at the edge.
    pub fn vertical(&mut self, down: bool, width: usize) -> bool {
        let lines = wrap(&self.text, width);
        let (_, (row, column)) = self.lines(width);
        let Some(line) = (if down { lines.get(row + 1) } else { row.checked_sub(1).and_then(|r| lines.get(r)) }) else { return false };
        let mut used = 0;
        self.cursor = line.end;
        for (i, grapheme) in self.text[line.clone()].grapheme_indices(true) {
            if used >= column {
                self.cursor = line.start + i;
                break;
            }
            used += grapheme.width();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrapped(text: &str, width: usize) -> Vec<&str> {
        wrap(text, width).into_iter().map(|l| &text[l]).collect()
    }

    #[test]
    fn lines_break_at_spaces_and_long_words_anywhere() {
        assert_eq!(wrapped("", 5), [""]);
        assert_eq!(wrapped("ein Wort mehr", 8), ["ein Wort ", "mehr"]);
        assert_eq!(wrapped("eins\n\nzwei", 9), ["eins", "", "zwei"]);
        assert_eq!(wrapped("a abcdefgh", 4), ["a ", "abcd", "efgh"]);
        assert_eq!(wrapped("👋👋👋", 5), ["👋👋", "👋"]);
        assert_eq!(wrapped("👋", 1), ["👋"]);
        for width in 1..12 {
            let text = "Grüße an  alle, die e\u{301}s lesen 👨‍👩‍👧 und אבג";
            assert_eq!(wrapped(text, width).concat(), text);
            assert!(wrapped(text, width).iter().all(|l| l.trim_end().width() <= width.max(2)), "{width}");
        }
    }

    #[test]
    fn typing() {
        let mut e = Editor::default();
        e.insert("Gru\u{1b}[31m\u{202e}\r\nß", true);
        assert_eq!(e.text(), "Gru[31m\nß");
        let mut e = Editor::new("ab");
        e.left();
        e.insert("e", false);
        e.insert("\u{301}", false);
        assert_eq!(e.text(), "ae\u{301}b");
        e.backspace();
        e.insert("x\ny", false);
        assert_eq!(e.text(), "axyb");
        e.home();
        e.delete();
        e.end();
        e.backspace();
        assert_eq!(e.text(), "xy");
        e.right();
        e.delete();
        assert_eq!(e.text(), "xy");
    }

    #[test]
    fn moving_between_lines() {
        let mut e = Editor::new("lang genug\nab");
        assert_eq!(e.lines(5), (vec!["lang ", "genug", "ab"], (2, 2)));
        assert!(e.vertical(false, 5));
        assert_eq!(e.lines(5).1, (1, 2));
        assert!(e.vertical(false, 5) && !e.vertical(false, 5));
        assert_eq!(e.lines(5).1, (0, 2));
        assert!(e.vertical(true, 5) && e.vertical(true, 5) && !e.vertical(true, 5));
        assert_eq!(e.lines(5).1, (2, 2));
    }
}
