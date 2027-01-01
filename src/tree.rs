//! The files of a project as a tree, and one of them to read.

use crate::diff;
use crate::files::{self, LARGEST_FILE, Look};
use crate::highlight::{self, Token};
use crate::markdown::visible;
use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

/// A line of the tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Inside the project, without a "/" at the end.
    pub path: String,
    pub depth: usize,
    pub folder: bool,
    pub open: bool,
}

impl Row {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or_default()
    }
}

/// The lines that show when these folders are open: in each folder its folders, then its files.
/// The files have to be sorted, so that those of a folder are next to each other.
pub fn rows(files: &[String], open: &HashSet<String>) -> Vec<Row> {
    let mut rows = Vec::new();
    add(files, 0, 0, open, &mut rows);
    rows
}

/// The files share their first `start` bytes, the folder they are in.
fn add(files: &[String], start: usize, depth: usize, open: &HashSet<String>, rows: &mut Vec<Row>) {
    let end = |f: &String| f[start..].find('/').map(|i| start + i);
    let (mut folders, mut here) = (Vec::new(), Vec::new());
    for group in files.chunk_by(|a, b| end(a).is_some_and(|i| b.get(..=i) == a.get(..=i))) {
        match end(&group[0]) {
            Some(i) => folders.push((&group[0][..i], group)),
            None => here.extend(group),
        }
    }
    folders.sort_by_cached_key(|(path, _)| path.to_lowercase());
    here.sort_by_cached_key(|f| f.to_lowercase());
    for (path, group) in folders {
        let open_now = open.contains(path);
        rows.push(Row { path: path.to_owned(), depth, folder: true, open: open_now });
        if open_now {
            add(group, path.len() + 1, depth + 1, open, rows);
        }
    }
    rows.extend(here.into_iter().map(|f| Row { path: f.clone(), depth, folder: false, open: false }));
}

/// A larger text is not shown.
const LARGEST: u64 = 2 << 20;

/// What a file holds.
pub enum Content {
    Text(Page),
    Picture(Look, u64),
}

/// The text of a file, split into lines and colored parts.
#[derive(Debug, Default)]
pub struct Page {
    pub text: String,
    /// As it is in the file.
    pub raw: String,
    pub lines: Vec<Vec<(Range<usize>, Token)>>,
    /// Characters of the longest line.
    pub width: usize,
    /// What is different from the last commit.
    pub changes: Vec<diff::Line>,
}

/// Reads a file, and a picture at most this wide and high.
pub fn read(file: &Path, side: u32) -> Result<Content, String> {
    let bad = |e: std::io::Error| format!("This file cannot be read: {e}");
    let info = std::fs::metadata(file).map_err(bad)?;
    let too_large = |most: u64| format!("This file is larger than {} MB, too large to show here.", most >> 20);
    if !info.is_file() {
        return Err("This is not a file.".into());
    }
    if info.len() > LARGEST_FILE {
        return Err(too_large(LARGEST_FILE));
    }
    let bytes = std::fs::read(file).map_err(bad)?;
    let picture = image::guess_format(&bytes).is_ok();
    // A text can begin like a picture.
    if picture && let Ok(look) = files::look(&bytes, side) {
        return Ok(Content::Picture(look, info.len()));
    }
    if info.len() > LARGEST {
        return Err(too_large(LARGEST));
    }
    let text = String::from_utf8(bytes).ok().filter(|t| !t.contains('\0')).ok_or(match picture {
        true => "This picture is broken, or of a kind that Huli does not know.",
        false => "This is not a text file or a picture.",
    })?;
    let extension = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    Ok(Content::Text(page(&extension, text)))
}

/// More changed lines are not shown.
const MOST: usize = 5000;

impl Page {
    /// The text of a line.
    pub fn line(&self, i: usize) -> &str {
        match self.lines.get(i).map(Vec::as_slice) {
            Some([first, .., last]) => &self.text[first.0.start..last.0.end],
            Some([only]) => &self.text[only.0.clone()],
            _ => "",
        }
    }

    /// Compares it with an earlier text.
    pub fn compare(&mut self, before: &str) {
        self.changes = diff::lines(&clean(before), &self.text);
        self.changes.truncate(MOST);
    }

    /// Where these words are, in small or large letters: the line, and the place in the text.
    pub fn find(&self, words: &str) -> Vec<(usize, Range<usize>)> {
        find(&self.text, words)
    }
}

/// The same in any text.
pub fn find(text: &str, words: &str) -> Vec<(usize, Range<usize>)> {
    let small = |c: char| c.to_lowercase().next().unwrap_or(c);
    let words: Vec<char> = words.chars().map(small).collect();
    let mut found = Vec::new();
    let mut start = 0;
    for (i, line) in text.split('\n').enumerate().filter(|_| !words.is_empty()) {
        let mut after = 0;
        for (at, _) in line.char_indices() {
            let mut rest = line[at..].char_indices();
            if at >= after && words.iter().all(|w| rest.next().is_some_and(|(_, c)| small(c) == *w)) {
                after = at + rest.next().map_or(line.len() - at, |(n, _)| n);
                found.push((i, start + at..start + after));
            }
        }
        start += line.len() + 1;
    }
    found
}

/// The lines, with signs that could hide something made visible.
fn clean(text: &str) -> String {
    text.lines().map(visible).collect::<Vec<_>>().join("\n")
}

fn page(language: &str, raw: String) -> Page {
    let text = clean(&raw);
    let mut lines = vec![Vec::new()];
    for (range, token) in highlight::tokens(language, &text) {
        let mut from = range.start;
        for part in text[range].split_inclusive('\n') {
            let to = from + part.len();
            let whole = part.ends_with('\n');
            if let Some(line) = lines.last_mut().filter(|_| part != "\n") {
                line.push((from..to - usize::from(whole), token));
            }
            if whole {
                lines.push(Vec::new());
            }
            from = to;
        }
    }
    let width = text.lines().map(|l| l.chars().count()).max().unwrap_or(0);
    Page { text, raw, lines, width, changes: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_shows_what_is_open() {
        let mut files: Vec<String> =
            ["src/app/view.rs", "src/app.rs", "src/Main.rs", "README.md", "a.txt", "Zoo/x", "src-old/y"].map(str::to_owned).to_vec();
        files.sort_unstable();
        let shown = |open: &[&str]| -> Vec<String> {
            let open = open.iter().map(|s| s.to_string()).collect();
            rows(&files, &open).iter().map(|r| format!("{}{}{}", " ".repeat(r.depth), r.name(), if r.folder { "/" } else { "" })).collect()
        };
        assert_eq!(shown(&[]), ["src/", "src-old/", "Zoo/", "a.txt", "README.md"]);
        assert_eq!(
            shown(&["src", "src/app"]),
            ["src/", " app/", "  view.rs", " app.rs", " Main.rs", "src-old/", "Zoo/", "a.txt", "README.md"]
        );
    }

    #[test]
    fn a_page_has_every_line() {
        let p = page("rs", "fn den() {\r\n\n    /* two\n    lines */\n}\n".into());
        let line = |i: usize| p.lines[i].iter().map(|(r, _)| &p.text[r.clone()]).collect::<String>();
        assert_eq!((0..p.lines.len()).map(line).collect::<Vec<_>>(), ["fn den() {", "", "    /* two", "    lines */", "}"]);
        assert_eq!([p.line(0), p.line(1), p.line(4), p.line(9)], ["fn den() {", "", "}", ""]);
        assert_eq!(p.width, 12);
        let found = |what: &str| p.find(what).into_iter().map(|(i, r)| (i, &p.text[r])).collect::<Vec<_>>();
        assert_eq!(found("DEN("), [(0, "den(")]);
        assert_eq!(found("  "), [(2, "  "), (2, "  "), (3, "  "), (3, "  ")]);
        assert!(found("").is_empty() && found("den()x").is_empty());
        assert_eq!(page("", "Đường ĐƯỜNG".into()).find("đường").len(), 2);
        assert!(page("", "a\u{202e}b".into()).text.contains("u{202e}"), "nothing hides");
    }
}
