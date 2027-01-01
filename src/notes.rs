//! Notes of the user on lines of a file, which the model gets with the next message.

use crate::diff::Line;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub path: String,
    /// Its number in the new text. A line that went has the number of the one after it. 0 when
    /// nobody knows.
    pub line: usize,
    /// The last line, when it is about several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<usize>,
    /// '+' or '-' for a line of a comparison that has changed, or ' '.
    pub kind: char,
    pub code: String,
    pub text: String,
}

impl Note {
    /// An empty one on a line of a comparison. Gaps have none.
    pub fn on(path: &str, lines: &[Line], at: usize) -> Option<Self> {
        let (kind, code) = lines.get(at).filter(|l| l.0 != '…')?;
        let gap = lines[..at].iter().rposition(|l| l.0 == '…');
        let first = gap.and_then(|i| lines[i].1.parse::<usize>().ok());
        let before = lines[gap.map_or(0, |i| i + 1)..at].iter().filter(|l| l.0 != '-').count();
        Some(Self { path: path.to_owned(), line: first.map_or(0, |n| n + before), to: None, kind: *kind, code: code.clone(), text: String::new() })
    }

    /// An empty one on these lines of a file, which are counted from 1.
    pub fn about(path: &str, line: usize, to: usize, code: String) -> Self {
        Self { path: path.to_owned(), line, to: (to > line).then_some(to), kind: ' ', code, text: String::new() }
    }

    /// Whether both are on the same lines.
    pub fn is_at(&self, other: &Note) -> bool {
        (&self.path, self.line, self.to, self.kind, &self.code) == (&other.path, other.line, other.to, other.kind, &other.code)
    }

    /// The file and the line, in the way compilers name them.
    pub fn place(&self) -> String {
        match (self.line, self.to) {
            (0, _) => self.path.clone(),
            (line, None) => format!("{}:{line}", self.path),
            (line, Some(to)) => format!("{}:{line}-{to}", self.path),
        }
    }

    /// Whether it is about this line of its file, when the line still says the same.
    pub fn covers(&self, line: usize, code: &str) -> bool {
        let at = line.checked_sub(self.line).filter(|_| self.line > 0 && self.kind != '-');
        at.and_then(|i| self.code.split('\n').nth(i)).is_some_and(|c| c == code)
    }

    /// The lines as the model gets them. It can read a long part itself.
    fn quote(&self) -> String {
        let all = self.code.split('\n').count();
        let mut lines: Vec<String> = self.code.split('\n').take(MOST).map(|l| format!("{} {l}", self.kind).trim_end().to_owned()).collect();
        if all > MOST {
            lines.push(format!("  [{} more lines]", all - MOST));
        }
        lines.join("\n")
    }
}

/// More lines of a note are not sent with it.
const MOST: usize = 40;

/// The message with the notes after it.
pub fn message(text: &str, notes: &[Note]) -> String {
    let mut parts: Vec<String> = Some(text.to_owned()).into_iter().filter(|t| !t.is_empty()).collect();
    if !notes.is_empty() {
        parts.push("Notes on the code:".into());
    }
    parts.extend(notes.iter().map(|n| format!("{}\n{}\n{}", n.place(), n.quote(), n.text)));
    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff;

    #[test]
    fn notes_name_their_lines() {
        let long: String = (1..=20).map(|i| format!("{i}\n")).collect();
        let lines = diff::lines(&long, &long.replace("3\n4\n", "three\nmore\n4\n").replace("18\n", ""));
        let place = |kind, code: &str| {
            let at = lines.iter().position(|l| l.0 == kind && l.1 == code).unwrap();
            Note::on("a.rs", &lines, at).unwrap().place()
        };
        assert_eq!([place('+', "more"), place(' ', "4"), place('-', "18"), place(' ', "19")], ["a.rs:4", "a.rs:5", "a.rs:19", "a.rs:19"]);
        assert!(Note::on("a.rs", &lines, 0).is_none(), "a gap has no note");
        let note = Note { text: "why?".into(), ..Note::on("a.rs", &[('+', "  x ".into())], 0).unwrap() };
        assert_eq!(note.line, 0);
        assert_eq!(message("fix it", std::slice::from_ref(&note)), "fix it\n\nNotes on the code:\n\na.rs\n+   x\nwhy?");
        assert!(message("", &[note]).starts_with("Notes on"));
        assert_eq!(message("only this", &[]), "only this");
    }

    #[test]
    fn a_note_can_be_about_several_lines() {
        let note = Note { text: "why?".into(), ..Note::about("a.rs", 4, 6, "if x {\n\n}".into()) };
        assert_eq!(message("", std::slice::from_ref(&note)), "Notes on the code:\n\na.rs:4-6\n  if x {\n\n  }\nwhy?");
        assert!(note.covers(4, "if x {") && note.covers(6, "}") && !note.covers(6, "];") && !note.covers(7, "") && !note.covers(3, ""));
        assert_eq!(Note::about("a.rs", 4, 4, "x".into()).place(), "a.rs:4");
        let long = Note::about("a.rs", 1, 90, vec!["x"; 90].join("\n"));
        assert!(message("", &[long]).contains("  [50 more lines]"));
    }
}
