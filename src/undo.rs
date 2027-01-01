//! Takes back what the agent changed in one turn. Its guard keeps a copy of each file from before
//! the first change and after the last one, next to a note that says where the file belongs.

use serde::Deserialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// So many turns of a session keep their copies.
const MOST: usize = 30;

#[derive(Deserialize)]
struct Note {
    path: PathBuf,
    /// The folders that were made for it, the innermost first.
    #[serde(default)]
    folders: Vec<PathBuf>,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Done,
    /// Nothing was done, because these files have changed since then.
    Changed(Vec<PathBuf>),
}

/// The text of a file, or nothing if there is none.
fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Makes `to` the same as `from`, also when that means that it is not there.
fn put(from: &Path, to: &Path) -> io::Result<()> {
    if !from.exists() {
        return match fs::remove_file(to) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::copy(from, to).map(drop)
}

/// Puts the files of one turn back as they were before it, or with `redo` as they were after it.
/// A file that is different now is only replaced with `force`. What was in it can be brought back.
pub fn swap(dir: &Path, redo: bool, force: bool) -> Result<Outcome, String> {
    let gone = || "the copies of these files are not there any more".to_owned();
    let (mut files, mut folders) = (Vec::new(), Vec::new());
    for entry in fs::read_dir(dir).map_err(|_| gone())?.flatten() {
        let note = entry.path();
        if note.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let read: Option<Note> = fs::read(&note).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let Note { path, folders: made } = read.ok_or("a note about these files cannot be read")?;
        folders.extend(made);
        let (before, after) = (note.with_extension("before"), note.with_extension("after"));
        let (now, then) = if redo { (before, after) } else { (after, before) };
        files.push((path, now, then));
    }
    if files.is_empty() {
        return Err(gone());
    }
    files.sort();
    let failed = |path: &Path, e: io::Error| format!("cannot put back {}: {e}", path.display());
    let mut changed = Vec::new();
    for (path, now, then) in &files {
        let is = read(path).map_err(|e| failed(path, e))?;
        // A file that is right already is no reason to ask.
        if is != read(now).map_err(|e| failed(path, e))? && is != read(then).map_err(|e| failed(path, e))? {
            changed.push(path.clone());
        }
    }
    if !changed.is_empty() && !force {
        return Ok(Outcome::Changed(changed));
    }
    for (path, now, then) in &files {
        if changed.contains(path) {
            put(path, now).map_err(|e| failed(path, e))?;
        }
        put(then, path).map_err(|e| failed(path, e))?;
    }
    if !redo {
        // Only empty ones go.
        folders.sort_by_key(|f| std::cmp::Reverse(f.components().count()));
        folders.iter().for_each(|f| drop(fs::remove_dir(f)));
    }
    Ok(Outcome::Done)
}

/// The copies of this file in the folder of a turn, without their ending.
fn copies(dir: &Path, file: &Path) -> Option<PathBuf> {
    // The guard names files by where they really are.
    let real = file.canonicalize().or_else(|_| file.parent().unwrap_or(file).canonicalize().map(|p| p.join(file.file_name().unwrap_or_default())));
    let real = real.unwrap_or_else(|_| file.to_owned());
    let notes = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json"));
    notes.into_iter().find(|n| {
        let note: Option<Note> = fs::read(n).ok().and_then(|b| serde_json::from_slice(&b).ok());
        note.is_some_and(|n| n.path == real || n.path == file)
    })
}

/// The text of a copy. A file that was not there is empty.
fn text(copy: &Path) -> Option<String> {
    String::from_utf8(read(copy).ok()?.unwrap_or_default()).ok()
}

/// A file as it was before this turn. Nothing when the turn has no copy of it.
pub fn before(dir: &Path, file: &Path) -> Option<String> {
    text(&copies(dir, file)?.with_extension("before"))
}

/// How many lines came and went in a file in this turn.
pub fn count(dir: &Path, file: &Path) -> Option<(usize, usize)> {
    let copy = copies(dir, file)?;
    let lines = crate::diff::lines(&text(&copy.with_extension("before"))?, &text(&copy.with_extension("after"))?);
    let of = |sign| lines.iter().filter(|l| l.0 == sign).count();
    Some((of('+'), of('-')))
}

/// Removes the copies of the oldest turns of a session.
pub fn prune(session: &Path) {
    let turns = fs::read_dir(session).into_iter().flatten().flatten();
    let mut turns: Vec<u64> = turns.filter_map(|e| e.file_name().to_str()?.parse().ok()).collect();
    turns.sort_unstable();
    for turn in turns.iter().rev().skip(MOST) {
        let _ = fs::remove_dir_all(session.join(turn.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_go_back_and_forth() {
        let dir = std::env::temp_dir().join(format!("huli-undo-{}", std::process::id()));
        let (kept, den) = (dir.join("kept/3"), dir.join("den"));
        fs::create_dir_all(&kept).unwrap();
        fs::create_dir_all(&den).unwrap();
        let note = |name: &str, path: &str, before: Option<&str>, after: Option<&str>| {
            fs::write(kept.join(format!("{name}.json")), serde_json::json!({"path": den.join(path), "folders": [den.join("in/new"), den.join("in")]}).to_string()).unwrap();
            before.iter().for_each(|t| fs::write(kept.join(format!("{name}.before")), t).unwrap());
            after.iter().for_each(|t| fs::write(kept.join(format!("{name}.after")), t).unwrap());
        };
        let is = |path: &str| fs::read_to_string(den.join(path)).ok();
        note("a", "old", Some("one"), Some("two"));
        note("b", "in/new/file", None, Some("made"));
        fs::write(den.join("old"), "two").unwrap();
        fs::create_dir_all(den.join("in/new")).unwrap();
        fs::write(den.join("in/new/file"), "made").unwrap();

        assert_eq!(swap(&kept, false, false), Ok(Outcome::Done));
        assert_eq!((is("old").as_deref(), is("in/new/file")), (Some("one"), None));
        assert!(!den.join("in").exists());
        assert_eq!(swap(&kept, true, false), Ok(Outcome::Done));
        assert_eq!((is("old").as_deref(), is("in/new/file").as_deref()), (Some("two"), Some("made")));

        // The user has changed one meanwhile.
        fs::write(den.join("old"), "mine").unwrap();
        assert_eq!(swap(&kept, false, false), Ok(Outcome::Changed(vec![den.join("old")])));
        assert_eq!((is("old").as_deref(), is("in/new/file").as_deref()), (Some("mine"), Some("made")), "nothing was done");
        assert_eq!(swap(&kept, false, true), Ok(Outcome::Done));
        assert_eq!((is("old").as_deref(), is("in/new/file")), (Some("one"), None));
        assert_eq!(swap(&kept, true, false), Ok(Outcome::Done));
        assert_eq!(is("old").as_deref(), Some("mine"), "it is not lost");

        for turn in 0..40 {
            fs::create_dir_all(dir.join(format!("kept/{turn}"))).unwrap();
        }
        prune(&dir.join("kept"));
        assert!(!dir.join("kept/9").exists() && dir.join("kept/10").exists());
        assert!(swap(&kept, false, false).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
