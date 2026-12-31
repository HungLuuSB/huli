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

pub fn look(folder: &Path) -> Git {
    let git = |args: &[&str]| {
        Command::new("git")
            // Neither run a program that the repository names, nor write into it.
            .args(["-c", "core.fsmonitor=false", "--no-optional-locks"])
            .args(args)
            .current_dir(folder)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
    };
    match git(&["status", "--porcelain", "--", "."]) {
        // A folder that a repository around it ignores is not kept by it.
        Some(_) if git(&["check-ignore", "-q", "."]).is_some() => Git::Missing,
        Some(o) => Git::Changed(o.stdout.split(|b| *b == b'\n').filter(|l| !l.is_empty()).count()),
        None => Git::Missing,
    }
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
