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

pub fn look(folder: &Path) -> Git {
    match git(folder, &["status", "--porcelain", "--", "."]) {
        Some(_) if is_ignored(folder) => Git::Missing,
        Some(o) => Git::Changed(o.split(|b| *b == b'\n').filter(|l| !l.is_empty()).count()),
        None => Git::Missing,
    }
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
