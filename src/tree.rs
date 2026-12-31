//! The files of a project as a tree, and one of them to read.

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

/// A larger file is not shown.
const LARGEST: u64 = 2 << 20;

/// The text of a file, split into lines and colored parts.
#[derive(Debug, Default)]
pub struct Page {
    pub text: String,
    pub lines: Vec<Vec<(Range<usize>, Token)>>,
    /// Characters of the longest line.
    pub width: usize,
}

pub fn read(file: &Path) -> Result<Page, String> {
    let info = std::fs::metadata(file).map_err(|e| format!("This file cannot be read: {e}"))?;
    if !info.is_file() || info.len() > LARGEST {
        return Err(format!("This file is larger than {} MB, too large to show here.", LARGEST >> 20));
    }
    let bytes = std::fs::read(file).map_err(|e| format!("This file cannot be read: {e}"))?;
    let text = String::from_utf8(bytes).ok().filter(|t| !t.contains('\0')).ok_or("This is not a text file.")?;
    let extension = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    Ok(page(&extension, &text))
}

fn page(language: &str, text: &str) -> Page {
    let text = text.lines().map(visible).collect::<Vec<_>>().join("\n");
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
    Page { text, lines, width }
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
        let p = page("rs", "fn den() {\r\n\n    /* two\n    lines */\n}\n");
        let line = |i: usize| p.lines[i].iter().map(|(r, _)| &p.text[r.clone()]).collect::<String>();
        assert_eq!((0..p.lines.len()).map(line).collect::<Vec<_>>(), ["fn den() {", "", "    /* two", "    lines */", "}"]);
        assert_eq!(p.width, 12);
        assert!(page("", "a\u{202e}b").text.contains("u{202e}"), "nothing hides");
    }
}
