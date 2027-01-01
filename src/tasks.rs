//! Tasks that the model does alone, one after the other. Each one works in a copy of the project,
//! and the project itself only changes when the user keeps the result.

use crate::git::{self, run as git};
use crate::undo::{self, Outcome};
use crate::{agent, diff};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

/// Folders that a project needs to run. They are copied even where a copy takes time and room.
const NEEDED: [&str; 3] = [".venv", "venv", "node_modules"];
/// How often the model may try to repair what the check has found.
pub const TRIES: usize = 2;
/// How long a check may take, in seconds.
const LONGEST_CHECK: u32 = 600;
/// The model gets no more of the output of a check.
const MOST_OUTPUT: usize = 6_000;

/// What waits, and the command that checks the work in each project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Queue {
    pub waiting: Vec<Planned>,
    pub checks: BTreeMap<PathBuf, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Planned {
    pub text: String,
    pub project: PathBuf,
}

/// What a session of a task knows besides its messages, until the result is kept.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Errand {
    pub project: PathBuf,
    /// The commit that the copy was made from. Empty while there is no copy.
    pub base: String,
    pub files: Vec<Touched>,
    /// Files that the check makes by itself. They are no result.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub made: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<Check>,
    /// How often the model had to repair it.
    pub tries: usize,
    /// It is not done. When Huli starts, this means that it was closed meanwhile.
    pub open: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub seconds: u64,
}

/// A file that differs from the commit at the start.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Touched {
    pub path: String,
    /// How many lines came and went, if it is text.
    pub lines: Option<(usize, usize)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub command: String,
    pub passed: bool,
    /// Whether it also passed before the model has changed anything.
    pub before: bool,
    pub output: String,
}

impl Errand {
    /// The lines that came and went in all files.
    pub fn lines(&self) -> (usize, usize) {
        self.files.iter().filter_map(|f| f.lines).fold((0, 0), |(a, b), (new, old)| (a + new, b + old))
    }
}

/// The tasks in a text: each point of a list, or all of it.
pub fn split(text: &str) -> Vec<String> {
    let point = |line: &str| {
        let rest = ["- ", "* ", "• "].iter().find_map(|p| line.strip_prefix(p)).or_else(|| {
            let (number, rest) = line.split_once(['.', ')'])?;
            (!number.is_empty() && number.chars().all(|c| c.is_ascii_digit())).then(|| rest.strip_prefix(' '))?
        })?;
        Some(rest.trim_start_matches("[ ] ").to_owned())
    };
    let text = text.trim();
    if text.lines().next().is_none_or(|l| point(l).is_none()) {
        return Some(text.to_owned()).filter(|t| !t.is_empty()).into_iter().collect();
    }
    let mut all: Vec<String> = Vec::new();
    for line in text.lines() {
        match (point(line), all.last_mut()) {
            (Some(task), _) => all.push(task),
            (None, Some(last)) => *last += &format!("\n{line}"),
            _ => {}
        }
    }
    all.into_iter().map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()).collect()
}

/// The command that most likely tests this project.
pub fn guess_check(project: &Path) -> String {
    let there = |name: &str| project.join(name).exists();
    let text = |name: &str| fs::read_to_string(project.join(name)).unwrap_or_default();
    let node = || {
        let package: Value = serde_json::from_str(&text("package.json")).unwrap_or_default();
        let test = package["scripts"]["test"].as_str().filter(|t| !t.contains("no test specified"))?;
        let with = [("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("bun.lock", "bun run")].iter().find(|(file, _)| there(file));
        (!test.is_empty()).then(|| format!("{} test", with.map_or("npm", |(_, program)| program)))
    };
    match () {
        _ if there("Cargo.toml") => "cargo test".into(),
        _ if there("go.mod") => "go test ./...".into(),
        _ if node().is_some() => node().unwrap_or_default(),
        _ if there("pytest.ini") || there("tests") && there("pyproject.toml") => "python -m pytest -q".into(),
        _ if text("Makefile").lines().any(|l| l.starts_with("test:")) => "make test".into(),
        _ => String::new(),
    }
}

/// The same command where it can only write into this folder, has no internet, and ends after a while.
/// The guard of the agent does the same for the commands of the model.
pub fn sandboxed(folder: &Path, command: &str) -> String {
    let (here, git) = (folder.display().to_string(), folder.join(".git").display().to_string());
    let most = LONGEST_CHECK.to_string();
    let args = [
        &["timeout", "--foreground", "-k", "5", &most, "bwrap"][..],
        &["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--tmpfs", "/run"],
        &["--bind", &here, &here, "--ro-bind-try", &git, &git, "--chdir", &here],
        &["--unshare-net", "--unshare-pid", "--unshare-ipc", "--die-with-parent", "--new-session"],
        &["--", "bash", "-c", command],
    ]
    .concat();
    let quoted: Vec<String> = args.iter().map(|a| format!("'{}'", a.replace('\'', "'\\''"))).collect();
    format!("exec {}", quoted.join(" "))
}

/// What the model gets when the check fails.
pub fn repair(command: &str, output: &str) -> String {
    format!(
        "Huli ran the check of this project, `{command}`. It passed before your changes, and now it fails. Find the cause and repair it. \
        Do not change or remove a test only to make it pass, unless the task makes it wrong. The end of its output:\n\n{}",
        agent::cut_to(output.to_owned(), MOST_OUTPUT, true)
    )
}

/// Runs git, and gives what it says when that fails.
fn tell(folder: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new("git")
        // A hook of the project would not expect this.
        .args(["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false"])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(folder)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("git cannot be started: {e}"))?;
    match out.status.success() {
        true => Ok(out.stdout),
        false => Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()),
    }
}

fn line(out: Vec<u8>) -> String {
    String::from_utf8_lossy(&out).trim_end_matches('\n').to_owned()
}

/// Whether tasks can work in this folder: it needs git, and a first commit.
pub fn can(project: &Path) -> bool {
    git(project, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_some() && !git::is_ignored(project)
}

/// Copies the project as it is in its last commit into `to`, with what git ignores, such as
/// installed packages. Gives the folder of the project in there, and the commit.
pub fn copy(project: &Path, to: &Path) -> Result<(PathBuf, String), String> {
    if !can(project) {
        return Err("tasks need a git repository with a commit, to start from it".into());
    }
    let top = PathBuf::from(line(tell(project, &["rev-parse", "--show-toplevel"])?));
    let inside = line(tell(project, &["rev-parse", "--show-prefix"])?);
    let base = line(tell(project, &["rev-parse", "HEAD"])?);
    fs::create_dir_all(to).map_err(|e| format!("cannot make the folder for the copy: {e}"))?;
    // The model sees the name of the folder.
    let copy = to.join(top.file_name().unwrap_or("project".as_ref()));
    tell(&top, &["worktree", "add", "--detach", "--quiet", &copy.display().to_string(), &base])?;
    add_ignored(&top, &copy, to);
    for folder in [top.as_path(), project] {
        let there = copy.join(folder.strip_prefix(&top).unwrap_or(Path::new("")));
        NEEDED[..2].iter().for_each(|env| rehouse(&there.join(env), &top, &copy));
    }
    Ok((copy.join(inside), base))
}

/// Copies what git ignores. On a disk that can share the data of files, that takes neither time nor
/// room. On others, only what the project needs to run is copied.
fn add_ignored(top: &Path, copy: &Path, own: &Path) {
    let all = git(top, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"]).unwrap_or_default();
    let mut free = true;
    for name in String::from_utf8_lossy(&all).split('\0').map(|n| n.trim_end_matches('/')).filter(|n| !n.is_empty()) {
        let (from, to) = (top.join(name), copy.join(name));
        // Neither the copies themselves nor other repositories.
        if own.starts_with(&from) || from.join(".git").exists() || to.exists() {
            continue;
        }
        if to.parent().is_some_and(|p| fs::create_dir_all(p).is_err()) {
            continue;
        }
        let run = |how: &str| {
            let status = Command::new("cp").args(["-a", how, "--"]).args([&from, &to]).stderr(Stdio::null()).status();
            let done = status.is_ok_and(|s| s.success());
            if !done {
                let _ = if to.is_dir() { fs::remove_dir_all(&to) } else { fs::remove_file(&to) };
            }
            done
        };
        free = free && run("--reflink=always");
        if !free && NEEDED.iter().any(|n| Path::new(name).file_name() == Some(n.as_ref())) {
            run("--reflink=auto");
        }
    }
}

/// A Python environment knows the place of its project. Without this, tests in the copy could run
/// the code of the original.
fn rehouse(env: &Path, from: &Path, to: &Path) {
    let mut files: Vec<PathBuf> = list(&env.join("bin"));
    for python in list(&env.join("lib")) {
        files.extend(list(&python.join("site-packages")).into_iter().filter(|f| {
            let name = f.file_name().unwrap_or_default().to_string_lossy();
            name.ends_with(".pth") || name.ends_with(".egg-link") || name.starts_with("__editable__")
        }));
    }
    let (from, to) = (from.display().to_string(), to.display().to_string());
    for f in files {
        let small = f.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() < 1 << 18);
        let Some(text) = small.then(|| fs::read_to_string(&f).ok()).flatten().filter(|t| t.contains(&from)) else { continue };
        let _ = fs::write(&f, replaced(&text, &from, &to));
    }
}

fn list(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

/// The text with this path replaced, but not where it is only the start of another name.
fn replaced(text: &str, from: &str, to: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(from) {
        let (before, found) = rest.split_at(at);
        let after = &found[from.len()..];
        let whole = after.chars().next().is_none_or(|c| !(c.is_alphanumeric() || "-_.".contains(c)));
        out += before;
        out += if whole { to } else { from };
        rest = after;
    }
    out + rest
}

/// Removes the copy of a task. `all` is the folder that was made for it.
pub fn remove(project: &Path, all: &Path) {
    for copy in list(all) {
        let _ = tell(project, &["worktree", "remove", "--force", &copy.display().to_string()]);
    }
    let _ = fs::remove_dir_all(all);
}

/// The files that differ from the commit at the start, without what git ignores and what the check has made.
pub fn touched(folder: &Path, base: &str, made: &[String]) -> Vec<Touched> {
    let args = ["diff", "--name-only", "-z", "--no-renames", "--no-ext-diff", "--relative", base, "--", "."];
    let old = git(folder, &args).unwrap_or_default();
    let new = git(folder, &["ls-files", "--others", "--exclude-standard", "-z"]).unwrap_or_default();
    let names = [old, new].map(|n| String::from_utf8_lossy(&n).into_owned());
    let mut names: Vec<&str> = names.iter().flat_map(|n| n.split('\0')).filter(|n| !n.is_empty()).collect();
    // What Python leaves behind is no work.
    names.retain(|n| !n.split('/').any(|part| part == "__pycache__") && !made.iter().any(|m| m == n));
    names.sort_unstable();
    names.dedup();
    let text = |bytes: Option<Vec<u8>>| String::from_utf8(bytes.unwrap_or_default()).ok().filter(|t| t.len() < 1 << 20 && !t.contains('\0'));
    names
        .into_iter()
        .map(|path| {
            let now = regular(&folder.join(path)).ok().and_then(text);
            let lines = text(before(folder, base, path)).zip(now).map(|(a, b)| {
                let all = diff::lines(&a, &b);
                let of = |sign| all.iter().filter(|l| l.0 == sign).count();
                (of('+'), of('-'))
            });
            Touched { path: path.to_owned(), lines }
        })
        .collect()
}

/// A file as it was at the start.
fn before(folder: &Path, base: &str, path: &str) -> Option<Vec<u8>> {
    git(folder, &["cat-file", "--filters", &format!("{base}:./{path}")])
}

/// What is in a file, or nothing if it is not there. A link is not followed.
fn regular(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let failed = |e: io::Error| format!("cannot read {}: {e}", path.display());
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => fs::read(path).map(Some).map_err(failed),
        Ok(_) => Err(format!("{} is a link or a folder, so this result has to be taken over by hand", path.display())),
        Err(e) if [io::ErrorKind::NotFound, io::ErrorKind::NotADirectory].contains(&e.kind()) => Ok(None),
        Err(e) => Err(failed(e)),
    }
}

#[derive(Debug, PartialEq)]
pub enum Kept {
    Done(Vec<Touched>),
    /// Nothing was done, because the user has changed the same places of these files since then.
    Differs(Vec<String>),
}

/// Brings the changes of a copy into the project: all of them, or none. What the user has changed there
/// since then stays. `undo` gets the copies that can take it back.
pub fn keep(folder: &Path, project: &Path, base: &str, made: &[String], undo: &Path) -> Result<Kept, String> {
    let project = project.canonicalize().map_err(|e| format!("cannot find the project: {e}"))?;
    let failed = |e: io::Error| format!("cannot keep the files: {e}");
    let _ = fs::remove_dir_all(undo);
    fs::create_dir_all(undo).map_err(failed)?;
    let files = touched(folder, base, made);
    let (mut differs, mut count) = (Vec::new(), 0);
    for f in &files {
        let (from, to) = (folder.join(&f.path), project.join(&f.path));
        way(&project, &f.path)?;
        let (then, theirs, ours) = (before(folder, base, &f.path), regular(&from)?, regular(&to)?);
        let mode = |p: &Path| p.symlink_metadata().map_or(0o644, |m| m.permissions().mode() & 0o777);
        let runs = |p: &Path| mode(p) & 0o111 != 0;
        if theirs == ours && (ours.is_none() || runs(&from) == runs(&to)) {
            continue;
        }
        let (after, like) = match (&then, &theirs, &ours) {
            _ if then == ours || theirs == ours => (theirs, &from),
            (Some(a), Some(b), Some(c)) => match merged(undo, c, a, b)? {
                Some(all) => (Some(all), &to),
                None => {
                    differs.push(f.path.clone());
                    continue;
                }
            },
            _ => {
                differs.push(f.path.clone());
                continue;
            }
        };
        let at = |ending: &str| undo.join(format!("{count}.{ending}"));
        for (ending, bytes, mode) in [("before", ours, mode(&to)), ("after", after, mode(like))] {
            if let Some(bytes) = bytes {
                fs::write(at(ending), bytes).map_err(failed)?;
                fs::set_permissions(at(ending), fs::Permissions::from_mode(mode | 0o600)).map_err(failed)?;
            }
        }
        let folders: Vec<&Path> = to.ancestors().skip(1).take_while(|p| !p.exists()).collect();
        fs::write(at("json"), json!({"path": to, "folders": folders}).to_string()).map_err(failed)?;
        count += 1;
    }
    if !differs.is_empty() || count == 0 {
        let _ = fs::remove_dir_all(undo);
        return Ok(if differs.is_empty() { Kept::Done(files) } else { Kept::Differs(differs) });
    }
    match undo::swap(undo, true, false) {
        Ok(Outcome::Done) => Ok(Kept::Done(files)),
        Ok(Outcome::Changed(all)) => {
            let name = |p: &PathBuf| p.strip_prefix(&project).unwrap_or(p).display().to_string();
            Ok(Kept::Differs(all.iter().map(name).collect()))
        }
        Err(e) => {
            // Half of it is worse than nothing.
            let _ = undo::swap(undo, false, true);
            Err(e)
        }
    }
}

/// A link on the way to a file could lead out of the project.
fn way(project: &Path, path: &str) -> Result<(), String> {
    let mut at = project.to_owned();
    for part in Path::new(path).parent().unwrap_or(Path::new("")).components() {
        let Component::Normal(name) = part else { return Err(format!("{path} is not inside of the project")) };
        at.push(name);
        if at.is_symlink() {
            return Err(format!("{} is a link, so {path} has to be taken over by hand", at.display()));
        }
    }
    Ok(())
}

/// Both changes of a file in one, if they do not touch the same place.
fn merged(room: &Path, ours: &[u8], base: &[u8], theirs: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let names = ["ours", "base", "theirs"].map(|n| room.join(n));
    for (name, bytes) in names.iter().zip([ours, base, theirs]) {
        fs::write(name, bytes).map_err(|e| format!("cannot merge: {e}"))?;
    }
    let out = Command::new("git").args(["merge-file", "-p", "-q"]).args(&names).current_dir(room).stdin(Stdio::null()).stderr(Stdio::null()).output();
    names.iter().for_each(|n| drop(fs::remove_file(n)));
    let out = out.map_err(|e| format!("git cannot be started: {e}"))?;
    Ok(out.status.success().then_some(out.stdout))
}

/// The agent only goes on with its record of a session while the folder in it is there.
pub fn move_session(record: &Path, folder: &Path) -> io::Result<()> {
    let text = fs::read_to_string(record)?;
    let (first, rest) = text.split_once('\n').unwrap_or((&text, ""));
    let mut head: Value = serde_json::from_str(first)?;
    head["cwd"] = json!(folder);
    crate::store::write(record, format!("{head}\n{rest}").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project in a folder of its repository, with something that git ignores.
    fn project(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("huli-tasks-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let den = dir.join("wood/den");
        for (file, text) in [("den/a.txt", "one\ntwo\nthree\nfour\nfive\n"), ("den/b.txt", "bee\n"), (".gitignore", ".venv\n*.log\n"), ("den/run.sh", "echo 1\n")] {
            let path = dir.join("wood").join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let run = |args: &[&str]| assert!(tell(&dir.join("wood"), args).is_ok(), "{args:?}");
        run(&["init", "-q"]);
        run(&["add", "-A"]);
        run(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "first"]);
        (dir, den)
    }

    #[test]
    fn a_list_is_several_tasks() {
        assert_eq!(split("  fix the den \nand the roof\n"), ["fix the den \nand the roof"]);
        assert_eq!(split("- one\n  more of it\n- [ ] two\n\n3) three"), ["one\n  more of it", "two", "three"]);
        assert_eq!(split("1. one\n2. two"), ["one", "two"]);
        assert!(split(" \n").is_empty());
        assert_eq!(split("2.5 is wrong"), ["2.5 is wrong"]);
    }

    #[test]
    fn a_copy_stands_alone_and_its_changes_can_be_kept() {
        let (dir, den) = project("keep");
        let env = dir.join("wood/den/.venv/lib/python3/site-packages");
        fs::create_dir_all(&env).unwrap();
        fs::write(env.join("den.pth"), format!("{}\n{}2/x\n", den.display(), dir.join("wood").display())).unwrap();
        fs::write(den.join("new.txt"), "not committed").unwrap();
        let (copy, base) = copy(&den, &dir.join("tasks/1")).unwrap();
        assert_eq!(copy, dir.join("tasks/1/wood/den"));
        assert!(!copy.join("new.txt").exists());
        let pth = fs::read_to_string(copy.join(".venv/lib/python3/site-packages/den.pth")).unwrap();
        assert_eq!(pth, format!("{}\n{}2/x\n", copy.display().to_string().trim_end_matches('/'), dir.join("wood").display()));
        assert!(touched(&copy, &base, &[]).is_empty());

        // The model changes, adds and removes files, and the user changes another place of the same file.
        fs::write(copy.join("a.txt"), "one\ntwo\nthree\nfour\nFIVE\n").unwrap();
        fs::create_dir_all(copy.join("x/__pycache__")).unwrap();
        fs::write(copy.join("x/__pycache__/c.pyc"), "c").unwrap();
        fs::write(copy.join("x/y.txt"), "y\n").unwrap();
        fs::write(copy.join("z.log"), "ignored").unwrap();
        fs::remove_file(copy.join("b.txt")).unwrap();
        fs::set_permissions(copy.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(den.join("a.txt"), "ONE\ntwo\nthree\nfour\nfive\n").unwrap();
        let names = |all: &[Touched]| all.iter().map(|t| (t.path.clone(), t.lines)).collect::<Vec<_>>();
        let all = touched(&copy, &base, &[]);
        let expected = [("a.txt", (1, 1)), ("b.txt", (0, 1)), ("run.sh", (0, 0)), ("x/y.txt", (1, 0))];
        assert_eq!(names(&all), expected.map(|(n, l)| (n.to_owned(), Some(l))));
        let undo = dir.join("undo");
        assert_eq!(keep(&copy, &den, &base, &[], &undo), Ok(Kept::Done(all)));
        let read = |name: &str| fs::read_to_string(den.join(name)).ok();
        assert_eq!(read("a.txt").as_deref(), Some("ONE\ntwo\nthree\nfour\nFIVE\n"));
        assert_eq!((read("b.txt"), read("x/y.txt").as_deref(), read("z.log")), (None, Some("y\n"), None));
        assert!(den.join("run.sh").metadata().unwrap().permissions().mode() & 0o100 != 0);
        assert_eq!(read("new.txt").as_deref(), Some("not committed"));
        // And all of it can be taken back.
        assert_eq!(undo::swap(&undo, false, false), Ok(Outcome::Done));
        assert_eq!((read("a.txt").as_deref(), read("b.txt").as_deref()), (Some("ONE\ntwo\nthree\nfour\nfive\n"), Some("bee\n")));
        assert!(!den.join("x").exists());

        remove(&den, &dir.join("tasks/1"));
        assert!(!dir.join("tasks/1").exists());
        assert_eq!(line(tell(&den, &["worktree", "list"]).unwrap()).lines().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nothing_is_kept_when_both_changed_the_same_place() {
        let (dir, den) = project("differs");
        let (copy, base) = copy(&den, &dir.join("tasks/1")).unwrap();
        fs::write(copy.join("a.txt"), "1\ntwo\nthree\nfour\nfive\n").unwrap();
        fs::write(copy.join("b.txt"), "changed\n").unwrap();
        fs::write(copy.join("c.txt"), "theirs\n").unwrap();
        fs::write(den.join("a.txt"), "uno\ntwo\nthree\nfour\nfive\n").unwrap();
        fs::write(den.join("c.txt"), "mine\n").unwrap();
        let undo = dir.join("undo");
        assert_eq!(keep(&copy, &den, &base, &[], &undo), Ok(Kept::Differs(vec!["a.txt".into(), "c.txt".into()])));
        assert_eq!(fs::read_to_string(den.join("b.txt")).unwrap(), "bee\n");

        // A link may not lead the files somewhere else.
        fs::create_dir_all(dir.join("out")).unwrap();
        fs::write(den.join("a.txt"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
        fs::remove_file(den.join("c.txt")).unwrap();
        fs::create_dir_all(copy.join("way")).unwrap();
        fs::write(copy.join("way/f"), "f").unwrap();
        std::os::unix::fs::symlink(dir.join("out"), den.join("way")).unwrap();
        assert!(keep(&copy, &den, &base, &[], &undo).is_err_and(|e| e.contains("is a link")));
        assert!(!dir.join("out/f").exists() && !den.join("c.txt").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_check_of_a_project_is_guessed() {
        let (dir, den) = project("guess");
        assert_eq!(guess_check(&den), "");
        fs::write(den.join("Makefile"), "all:\n\ntest: all\n\ttrue\n").unwrap();
        assert_eq!(guess_check(&den), "make test");
        fs::write(den.join("package.json"), r#"{"scripts": {"test": "echo \"Error: no test specified\" && exit 1"}}"#).unwrap();
        assert_eq!(guess_check(&den), "make test");
        fs::write(den.join("package.json"), r#"{"scripts": {"test": "vitest run"}}"#).unwrap();
        fs::write(den.join("pnpm-lock.yaml"), "").unwrap();
        assert_eq!(guess_check(&den), "pnpm test");
        assert!(copy(&dir, &dir.join("tasks")).is_err_and(|e| e.contains("git repository")));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_session_gets_another_folder() {
        let file = std::env::temp_dir().join(format!("huli-session-{}.jsonl", std::process::id()));
        fs::write(&file, "{\"type\":\"session\",\"cwd\":\"/gone\"}\n{\"type\":\"message\",\"cwd\":\"/gone\"}\n").unwrap();
        move_session(&file, Path::new("/here")).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.lines().next().unwrap().contains(r#""cwd":"/here""#) && text.ends_with("\"/gone\"}\n"), "{text}");
        fs::remove_file(file).unwrap();
    }
}
