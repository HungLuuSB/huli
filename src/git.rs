//! Whether the changes in a folder could be undone with git.

use std::io::Write;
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
pub fn run(folder: &Path, args: &[&str]) -> Option<Vec<u8>> {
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
pub fn is_ignored(folder: &Path) -> bool {
    run(folder, &["check-ignore", "-q", "."]).is_some()
}

/// A file that differs from the last commit, or a new folder with a "/" at its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    /// It is not in the last commit.
    pub new: bool,
    /// It was deleted.
    pub gone: bool,
}

impl Change {
    /// Whether its name is one that often stands for a password or a key.
    pub fn is_secret(&self) -> bool {
        let name = self.path.rsplit('/').next().unwrap_or_default().to_lowercase();
        let example = ["example", "sample", "template"].iter().any(|e| name.ends_with(e));
        let ending = name.rsplit_once('.').is_some_and(|(_, e)| ["pem", "key", "p12", "pfx", "keystore", "jks"].contains(&e));
        let known = ["id_rsa", "id_ed25519", "id_ecdsa", "credentials.json", ".netrc"].contains(&name.as_str());
        !example && (ending || known || name == ".env" || name.starts_with(".env."))
    }

    /// Whether it is about this file, or about something in this folder, which ends with "/".
    pub fn touches(&self, path: &str) -> bool {
        let inside = |file: &str, folder: &str| (folder.is_empty() || folder.ends_with('/')) && file.starts_with(folder);
        self.path == path || inside(path, &self.path) || inside(&self.path, path)
    }
}

/// Where the next commit goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Branch {
    /// Empty when no branch is checked out. Commits made there are easy to lose.
    pub name: String,
    /// The branch on the server that it belongs to, if there is one, and how many commits that one does not have yet.
    pub server: String,
    pub ahead: usize,
}

impl Branch {
    /// From the first line of the status, such as `## master...origin/master [ahead 6, behind 1]`. How far it is behind
    /// is only as new as the last time that somebody asked the server, so that is left out.
    fn read(line: &str) -> Option<Self> {
        let line = line.strip_prefix("## ")?;
        if line.starts_with("HEAD (no branch)") {
            return Some(Self::default());
        }
        let line = line.strip_prefix("No commits yet on ").unwrap_or(line);
        let (names, state) = line.split_once(" [").unwrap_or((line, ""));
        let (name, server) = names.split_once("...").unwrap_or((names, ""));
        let ahead = state.split([',', ']']).find_map(|s| s.trim().strip_prefix("ahead ")?.parse().ok()).unwrap_or(0);
        let server = if state.starts_with("gone") { "" } else { server };
        Some(Self { name: name.to_owned(), server: server.to_owned(), ahead })
    }

    /// A few words for it.
    pub fn short(&self) -> String {
        match (self.name.as_str(), self.ahead) {
            ("", _) => "no branch".into(),
            (name, 0) => name.to_owned(),
            (name, n) => format!("{name} ↑{n}"),
        }
    }

    pub fn about(&self) -> String {
        match (self.name.as_str(), self.server.as_str(), self.ahead) {
            ("", ..) => "No branch is checked out. Commits that are made here are easy to lose, so switch to a branch first.".into(),
            (name, "", _) => format!("The branch {name}. It is not on a server."),
            (name, server, 0) => format!("The branch {name}. All its commits are in {server}."),
            (name, server, 1) => format!("The branch {name}. 1 commit is not pushed to {server} yet."),
            (name, server, n) => format!("The branch {name}. {n} commits are not pushed to {server} yet."),
        }
    }
}

pub fn look(folder: &Path) -> (Git, Option<Branch>, Vec<Change>) {
    match status(folder, &["--branch"]) {
        Some((branch, changes)) => (Git::Changed(changes.len()), branch, changes),
        None => (Git::Missing, None, Vec::new()),
    }
}

/// The same with every file of a new folder, and with both names of a renamed file.
pub fn uncommitted(folder: &Path) -> Vec<Change> {
    status(folder, &["--no-renames", "--untracked-files=all"]).unwrap_or_default().1
}

fn status(folder: &Path, more: &[&str]) -> Option<(Option<Branch>, Vec<Change>)> {
    let args = [&["status", "--porcelain", "-z"], more, &["--", "."]].concat();
    let out = run(folder, &args).filter(|_| !is_ignored(folder))?;
    // Git names the files from the top of the repository.
    let top = run(folder, &["rev-parse", "--show-prefix"]).unwrap_or_default();
    let out = String::from_utf8_lossy(&out);
    let (branch, files) = match out.split_once('\0') {
        Some((first, rest)) if first.starts_with("## ") => (Branch::read(first), rest),
        _ => (None, &*out),
    };
    Some((branch, changed(files, String::from_utf8_lossy(&top).trim_end_matches('\n'))))
}

/// Runs git for these files, whose names are not patterns. An error is what it said.
fn with_files(folder: &Path, args: &[&str], files: &[&Change]) -> Result<(), String> {
    let mut child = Command::new("git")
        .args(["-c", "core.fsmonitor=false", "--literal-pathspecs"])
        .args(args)
        .args(["--pathspec-from-file=-", "--pathspec-file-nul"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("git cannot be started: {e}"))?;
    let names: String = files.iter().flat_map(|f| [f.path.as_str(), "\0"]).collect();
    if let Some(mut stdin) = child.stdin.take() {
        // When git has ended before, it says why.
        let _ = stdin.write_all(names.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let said = [out.stderr, out.stdout].map(|o| String::from_utf8_lossy(&o).trim().to_owned());
    let said = said.into_iter().find(|s| !s.is_empty()).unwrap_or_else(|| "git did not say why".into());
    let lines: Vec<&str> = said.lines().collect();
    Err(lines[lines.len().saturating_sub(MOST_SAID)..].join("\n"))
}

/// Lines of an error that are shown. The last ones say the most.
const MOST_SAID: usize = 30;

/// Commits exactly these files as they are now. What else was made ready for a commit stays so.
pub fn commit(folder: &Path, message: &str, files: &[Change]) -> Result<(), String> {
    // Git has to know a new file before it can be named.
    let known = run(folder, &["ls-files", "-z"]).unwrap_or_default();
    let known: std::collections::HashSet<&[u8]> = known.split(|b| *b == 0).collect();
    let new: Vec<&Change> = files.iter().filter(|f| f.new && !known.contains(f.path.as_bytes())).collect();
    if !new.is_empty() {
        with_files(folder, &["add", "--intent-to-add"], &new)?;
    }
    let done = with_files(folder, &["commit", "--quiet", "--only", "-m", message], &files.iter().collect::<Vec<_>>());
    if done.is_err() && !new.is_empty() {
        let _ = with_files(folder, &["reset", "--quiet"], &new);
    }
    done
}

/// More of the changes is not read for a message.
const DESCRIBED: usize = 12_000;

/// What these files change, as text for the model that writes the message of their commit.
pub fn describe(folder: &Path, files: &[Change]) -> String {
    let text = |args: &[&str]| run(folder, args).map(|o| String::from_utf8_lossy(&o).into_owned()).unwrap_or_default();
    let mut out = String::new();
    let earlier = text(&["log", "-5", "--format=- %s"]);
    if !earlier.is_empty() {
        out += &format!("Earlier messages of this project, for the style:\n{earlier}\n");
    }
    out += "The changes:\n";
    for f in files.iter().take(100) {
        out += &format!("{} {}\n", if f.new { "new:" } else if f.gone { "deleted:" } else { "changed:" }, f.path);
    }
    let old: Vec<&str> = files.iter().filter(|f| !f.new && !f.gone).take(100).map(|f| f.path.as_str()).collect();
    let mut all = String::new();
    if !old.is_empty() {
        let args = ["--literal-pathspecs", "diff", "HEAD", "--no-ext-diff", "--no-textconv", "--no-color", "--relative", "--"];
        all = text(&[&args[..], &old].concat());
    }
    for f in files.iter().filter(|f| f.new) {
        if all.len() > DESCRIBED {
            break;
        }
        // A link could lead out of the project.
        let path = folder.join(&f.path);
        let small = path.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() < 1 << 20);
        if let Some(content) = small.then(|| std::fs::read_to_string(&path).ok()).flatten() {
            let start: Vec<&str> = content.lines().take(40).collect();
            all += &format!("\nThe start of {}:\n{}\n", f.path, start.join("\n"));
        }
    }
    match all.char_indices().nth(DESCRIBED) {
        Some((end, _)) => out + "\n" + &all[..end] + "\n[There is more.]\n",
        None => out + "\n" + &all,
    }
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
        all.push(Change { path: path.strip_prefix(top).unwrap_or_default().to_owned(), new: kind.contains(['?', 'A']), gone: kind.contains('D') });
    }
    all
}

/// A file as it is in the last commit.
pub fn before(folder: &Path, path: &str) -> Option<String> {
    String::from_utf8(run(folder, &["cat-file", "blob", &format!("HEAD:./{path}")])?).ok()
}

/// Characters of changes that are worth reading at once.
const LONGEST: usize = 30_000;

/// The changes that are not committed, as text for the model.
pub fn changes(folder: &Path) -> String {
    let text = |args: &[&str]| run(folder, args).map(|o| String::from_utf8_lossy(&o).into_owned());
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

    #[test]
    fn the_branch_is_read_from_the_status() {
        let of = |line: &str| Branch::read(line).map(|b| (b.short(), b.server));
        assert_eq!(of("## master...origin/master [ahead 6, behind 1]"), Some(("master ↑6".into(), "origin/master".into())));
        assert_eq!(of("## fix/a.b...origin/fix/a.b [behind 2]"), Some(("fix/a.b".into(), "origin/fix/a.b".into())));
        assert_eq!(of("## old...origin/old [gone]"), Some(("old".into(), String::new())));
        assert_eq!(of("## No commits yet on main"), Some(("main".into(), String::new())));
        assert_eq!(of("## HEAD (no branch)"), Some(("no branch".into(), String::new())));
        assert_eq!(of(" M src/a"), None);
    }

    #[test]
    fn a_commit_takes_only_what_was_chosen() {
        let top = std::env::temp_dir().join(format!("huli-commit-{}", std::process::id()));
        let den = top.join("den");
        std::fs::create_dir_all(den.join("deep")).unwrap();
        let run = |args: &[&str]| {
            let out = Command::new("git").args(args).current_dir(&den).output().unwrap();
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap()
        };
        let write = |path: &str, text: &str| std::fs::write(den.join(path), text).unwrap();
        run(&["init", "-q", ".."]);
        for (key, value) in [("user.name", "fox"), ("user.email", "fox@den"), ("commit.gpgsign", "false")] {
            run(&["config", key, value]);
        }
        let pick = |names: &[&str]| uncommitted(&den).into_iter().filter(|c| names.contains(&c.path.as_str())).collect::<Vec<_>>();
        let left = || uncommitted(&den).into_iter().map(|c| c.path).collect::<Vec<_>>();
        for f in ["a", "b", "old", "we*ird [1].txt"] {
            write(f, "1\n");
        }
        assert!(describe(&den, &pick(&["a"])).contains("new: a\n\n\nThe start of a:\n1"), "{}", describe(&den, &pick(&["a"])));
        commit(&den, "the first one", &uncommitted(&den)).unwrap();
        assert!(left().is_empty());
        // A new name, a deleted file, a name like a pattern, and a change that is staged but not chosen.
        run(&["mv", "old", "renamed"]);
        std::fs::remove_file(den.join("b")).unwrap();
        write("a", "2\n");
        run(&["add", "a"]);
        write("we*ird [1].txt", "2\n");
        write("deep/new", "1\n");
        let about = describe(&den, &pick(&["we*ird [1].txt", "b"]));
        assert!(about.contains("- the first one") && about.contains("deleted: b") && about.contains("-1\n+2"), "{about}");
        commit(&den, "several\n\nand why", &pick(&["b", "old", "renamed", "we*ird [1].txt"])).unwrap();
        assert_eq!(left(), ["a", "deep/new"]);
        assert_eq!(run(&["diff", "--cached", "--name-only"]), "den/a\n", "it is still staged");
        assert_eq!(run(&["log", "-1", "--format=%B"]).trim(), "several\n\nand why");
        // What the project's own check says, and nothing has changed after it.
        let hook = top.join(".git/hooks/pre-commit");
        std::fs::write(&hook, "#!/bin/sh\necho 'no tabs' >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        assert_eq!(commit(&den, "x", &pick(&["deep/new"])), Err("no tabs".into()));
        assert!(run(&["status", "--porcelain", "-uall"]).contains("?? den/deep/new") || run(&["status", "--porcelain", "-uall"]).contains("?? deep/new"));
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn secrets_are_known_by_their_names() {
        let secret = |path: &str| Change { path: path.into(), new: true, gone: false }.is_secret();
        assert!([".env", "a/.env.local", "server.PEM", "keys/id_rsa"].iter().all(|p| secret(p)));
        assert!(![".env.example", "src/key.rs", "environment", "monkey"].iter().any(|p| secret(p)));
    }
}
