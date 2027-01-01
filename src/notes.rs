//! Notes of the user on changed lines, which the model gets with the next message.

use crate::diff::Line;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub path: String,
    /// Its number in the new text. A line that went has the number of the one after it. 0 when
    /// nobody knows.
    pub line: usize,
    /// '+', '-' or ' ', as in a comparison.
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
        Some(Self { path: path.to_owned(), line: first.map_or(0, |n| n + before), kind: *kind, code: code.clone(), text: String::new() })
    }

    /// Whether both are on the same line.
    pub fn is_at(&self, other: &Note) -> bool {
        (&self.path, self.line, self.kind, &self.code) == (&other.path, other.line, other.kind, &other.code)
    }

    /// The file and the line, in the way compilers name them.
    pub fn place(&self) -> String {
        if self.line == 0 { self.path.clone() } else { format!("{}:{}", self.path, self.line) }
    }
}

/// The message with the notes after it.
pub fn message(text: &str, notes: &[Note]) -> String {
    let mut parts: Vec<String> = Some(text.to_owned()).into_iter().filter(|t| !t.is_empty()).collect();
    if !notes.is_empty() {
        parts.push("Notes on the changes:".into());
    }
    parts.extend(notes.iter().map(|n| format!("{}\n{} {}\n{}", n.place(), n.kind, n.code.trim_end(), n.text)));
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
        assert_eq!(message("fix it", std::slice::from_ref(&note)), "fix it\n\nNotes on the changes:\n\na.rs\n+   x\nwhy?");
        assert!(message("", &[note]).starts_with("Notes on"));
        assert_eq!(message("only this", &[]), "only this");
    }
}
