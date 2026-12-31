//! Whether the changes in a folder could be undone with git.

use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Git {
    /// Not kept in a repository, or git does not work here.
    Missing,
    /// This many files differ from the last commit, or are not in it. A new folder counts once.
    Changed(usize),
}

/// What git prints for this, if it works.
fn git(folder: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("git")
        // Neither run a program that the repository names, nor write into it.
        .args(["-c", "core.fsmonitor=false", "--no-optional-locks"])
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// A folder that a repository around it ignores is not kept by it.
fn is_ignored(folder: &Path) -> bool {
    git(folder, &["check-ignore", "-q", "."]).is_some()
}

/// A file that differs from the last commit, or a new folder with a "/" at its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    /// It is not in the last commit.
    pub new: bool,
}

impl Change {
    /// Whether it is about this file, or about something in this folder, which ends with "/".
    pub fn touches(&self, path: &str) -> bool {
        let inside = |file: &str, folder: &str| (folder.is_empty() || folder.ends_with('/')) && file.starts_with(folder);
        self.path == path || inside(path, &self.path) || inside(&self.path, path)
    }
}

pub fn look(folder: &Path) -> (Git, Vec<Change>) {
    let Some(out) = git(folder, &["status", "--porcelain", "-z", "--", "."]).filter(|_| !is_ignored(folder)) else {
        return (Git::Missing, Vec::new());
    };
    // Git names the files from the top of the repository.
    let top = git(folder, &["rev-parse", "--show-prefix"]).unwrap_or_default();
    let changes = changed(&String::from_utf8_lossy(&out), String::from_utf8_lossy(&top).trim_end_matches('\n'));
    (Git::Changed(changes.len()), changes)
}

fn changed(status: &str, top: &str) -> Vec<Change> {
    let mut parts = status.split('\0');
    let mut all = Vec::new();
    while let Some(part) = parts.next() {
        let Some((kind, path)) = part.split_at_checked(3) else { continue };
        // The old name of a file follows.
        if kind.contains(['R', 'C']) {
            parts.next();
        }
        all.push(Change { path: path.strip_prefix(top).unwrap_or_default().to_owned(), new: kind.contains(['?', 'A']) });
    }
    all
}

/// A file as it is in the last commit.
pub fn before(folder: &Path, path: &str) -> Option<String> {
    String::from_utf8(git(folder, &["cat-file", "blob", &format!("HEAD:./{path}")])?).ok()
}

/// Characters of changes that are worth reading at once.
const LONGEST: usize = 30_000;

/// The changes that are not committed, as text for the model.
pub fn changes(folder: &Path) -> String {
    let text = |args: &[&str]| git(folder, args).map(|o| String::from_utf8_lossy(&o).into_owned());
    let Some(new) = text(&["ls-files", "--others", "--exclude-standard"]).filter(|_| !is_ignored(folder)) else {
        return "This folder has no git repository, so nobody knows what has changed.".into();
    };
    // Without a commit there is nothing to compare with, and every file is new.
    let diff = text(&["diff", "HEAD", "--no-ext-diff", "--no-textconv", "--no-color", "--relative", "--", "."]).unwrap_or_default();
    if diff.is_empty() && new.is_empty() {
        return "There are no changes that are not committed.".into();
    }
    let mut out = String::from("The changes that are not committed:\n");
    match diff.char_indices().nth(LONGEST) {
        Some((end, _)) => out += &format!("{}\n[There is more. Read the files for it.]\n", &diff[..end]),
        None => out += &diff,
    }
    if !new.is_empty() {
        out += "\nNew files, not shown here:\n";
        out.extend(new.lines().take(50).flat_map(|l| [l, "\n"]));
    }
    out
}

impl Git {
    /// A few words for it, if there is something to know.
    pub fn short(self) -> Option<String> {
        match self {
            Git::Missing => Some("no git".into()),
            Git::Changed(0) => None,
            Git::Changed(n) => Some(format!("{n} not committed")),
        }
    }

    /// What it means for the work of the model.
    pub fn warning(self) -> Option<String> {
        match self {
            Git::Missing => Some("This folder has no git repository, so what the model changes cannot be undone.".into()),
            Git::Changed(0) => None,
            Git::Changed(1) => Some("1 change is not committed. Commit it first, to keep it apart from the model's work.".into()),
            Git::Changed(n) => Some(format!("{n} changes are not committed. Commit them first, to keep them apart from the model's work.")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_found_in_the_project() {
        let all = changed("?? sub/new/\0 M sub/src/a b.rs\0R  sub/to\0sub/from\0", "sub/");
        let names: Vec<_> = all.iter().map(|c| (c.path.as_str(), c.new)).collect();
        assert_eq!(names, [("new/", true), ("src/a b.rs", false), ("to", false)]);
        assert!(all[0].touches("new/x") && all[0].touches("new/") && !all[0].touches("newer"));
        assert!(all[1].touches("src/") && all[1].touches("src/a b.rs") && !all[1].touches("src/a"));
        // The whole project is new in a larger repository.
        assert!(changed("?? sub/\0", "sub/")[0].touches("src/x"));
    }
}
