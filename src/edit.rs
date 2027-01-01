//! Changing a text file by hand: the keys that a plain text box does not know, and saving without
//! losing what another program wrote meanwhile.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// A larger text takes too long for each key.
pub const LARGEST: usize = 256 << 10;

/// A file with changes that are not saved yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unsaved {
    pub file: PathBuf,
    pub text: String,
    /// What the file had when the user began.
    pub base: String,
    #[serde(default)]
    pub crlf: bool,
}

/// The text with the line ends of Linux, and whether all of them were those of Windows. Mixed ones stay.
pub fn normal(raw: String) -> (String, bool) {
    let windows = raw.matches("\r\n").count();
    if windows == 0 || windows != raw.matches('\n').count() || windows != raw.matches('\r').count() {
        return (raw, false);
    }
    (raw.replace("\r\n", "\n"), true)
}

/// Saves the text, unless the file has changed since `base`. Then nothing is written, and the new text of the
/// file is the answer. A file that is gone is written again.
pub fn save(file: &Path, base: &str, text: &str, crlf: bool) -> io::Result<Option<String>> {
    // What a link leads to, and not the link.
    let file = &fs::canonicalize(file).unwrap_or_else(|_| file.to_owned());
    match fs::read(file) {
        Ok(now) => {
            let now = String::from_utf8(now).map_err(|_| io::Error::other("it is not a text file any more"))?;
            let now = normal(now).0;
            if now != base && now != text {
                return Ok(Some(now));
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let whole = if crlf { text.replace('\n', "\r\n") } else { text.to_owned() };
    write(file, whole.as_bytes())?;
    Ok(None)
}

/// Writes a new file and puts it in the place of the old one, so that there is always a whole one. Where that
/// is not possible, the old one is written over.
fn write(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = file.parent().ok_or_else(|| io::Error::other("no folder"))?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let new = dir.join(format!(".{name}.huli-{}", std::process::id()));
    let old = fs::metadata(file);
    let mine = old.as_ref().is_ok_and(|m| m.permissions().readonly());
    if mine {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "it is read-only"));
    }
    let made = (|| {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&new)?;
        if let Ok(m) = &old {
            f.set_permissions(fs::Permissions::from_mode(m.permissions().mode()))?;
        }
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&new, file)
    })();
    match made {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&new);
            // A full disk would only leave half a file.
            if e.kind() == io::ErrorKind::PermissionDenied && old.is_ok() { fs::write(file, bytes) } else { Err(e) }
        }
    }
}

/// Where the cursor goes when undo makes `new` from `old`: behind what is different. In characters.
pub fn place(old: &str, new: &str) -> (usize, usize) {
    let begin = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
    let all = new.chars().count();
    let room = all.min(old.chars().count()) - begin;
    let end = all - old.chars().rev().zip(new.chars().rev()).take(room).take_while(|(a, b)| a == b).count();
    (end, end)
}

/// What one step to the right is in this text.
pub fn step(text: &str, file: &str) -> String {
    let name = file.rsplit('/').next().unwrap_or_default();
    let mut least = 0;
    for l in text.lines().take(5000) {
        let spaces = l.len() - l.trim_start_matches(' ').len();
        if l.starts_with('\t') {
            return "\t".into();
        }
        // One space more is the star of a comment.
        if spaces > 1 && spaces < l.len() && (least == 0 || spaces < least) {
            least = spaces;
        }
    }
    match least {
        0 if name == "Makefile" || name.ends_with(".go") || name.ends_with(".mk") => "\t".into(),
        0 => "    ".into(),
        n => " ".repeat(n.min(8)),
    }
}

/// The place of a character in bytes.
fn byte(text: &str, at: usize) -> usize {
    text.char_indices().nth(at).map_or(text.len(), |(i, _)| i)
}

/// Tab, or Shift+Tab. Moves the marked lines, or puts a step in front of the cursor. Takes and gives the marked
/// place in characters, from the smaller to the larger.
pub fn tab(text: &mut String, (from, to): (usize, usize), back: bool, step: &str) -> (usize, usize) {
    let (a, b) = (byte(text, from), byte(text, to));
    if from == to && !back {
        text.insert_str(a, step);
        let at = from + step.chars().count();
        return (at, at);
    }
    let start = text[..a].rfind('\n').map_or(0, |i| i + 1);
    // A line whose beginning is just touched does not count.
    let end = if b > a && text[..b].ends_with('\n') { b - 1 } else { b };
    let end = text[end..].find('\n').map_or(text.len(), |i| end + i);
    let (mut out, mut first, mut all) = (String::new(), 0isize, 0isize);
    for (i, l) in text[start..end].split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let moved = match back {
            false if l.is_empty() => 0,
            false => {
                out += step;
                step.len() as isize
            }
            true if l.starts_with('\t') => -1,
            true => -(l.bytes().take(step.len().max(2)).take_while(|c| *c == b' ').count() as isize),
        };
        out += &l[(-moved).max(0) as usize..];
        if i == 0 {
            first = moved;
        }
        all += moved;
    }
    let begin = text[..start].chars().count();
    text.replace_range(start..end, &out);
    let near = |at: usize, by: isize| (at as isize + by).max(begin as isize) as usize;
    (near(from, first), near(to, all).max(near(from, first)))
}

/// Enter: the next line begins where this one does. Gives the new place of the cursor.
pub fn enter(text: &mut String, (from, to): (usize, usize)) -> usize {
    let (a, b) = (byte(text, from), byte(text, to));
    let start = text[..a].rfind('\n').map_or(0, |i| i + 1);
    let space: String = text[start..a].chars().take_while(|c| matches!(c, ' ' | '\t')).collect();
    text.replace_range(a..b, &format!("\n{space}"));
    from + 1 + space.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_goes_to_the_place_of_the_change() {
        assert_eq!(place("one two", "one"), (3, 3));
        assert_eq!(place("one", "one two"), (7, 7));
        assert_eq!(place("aé bb c", "aé c"), (3, 3));
        assert_eq!(place("aa", "aaa"), (3, 3));
        assert_eq!(place("same", "same"), (4, 4));
        assert_eq!(place("", "x"), (1, 1));
    }

    #[test]
    fn steps_are_those_of_the_file() {
        for (text, file, step_) in [("a\n  b\n    c", "x.js", "  "), ("a\n\tb", "x.py", "\t"), ("/*\n * x\n */\nfn a() {\n    b\n", "x.rs", "    "), ("", "src/x.go", "\t"), ("", "a", "    "), ("   \nx", "a", "    ")] {
            assert_eq!(step(text, file), step_, "{text:?}");
        }
    }

    /// "|" marks the place, before and after.
    fn with(before: &str, act: impl Fn(&mut String, (usize, usize)) -> (usize, usize)) -> String {
        let marks: Vec<usize> = before.chars().enumerate().filter(|(_, c)| *c == '|').map(|(i, _)| i).collect();
        let (from, to) = (marks[0], marks.get(1).map_or(marks[0], |m| m - 1));
        let mut text = before.replace('|', "");
        let (a, b) = act(&mut text, (from, to));
        let mut all: Vec<char> = text.chars().collect();
        if b != a {
            all.insert(b, '|');
        }
        all.insert(a, '|');
        all.into_iter().collect()
    }

    #[test]
    fn tab_moves_what_is_marked() {
        let go = |s: &str| with(s, |t, r| tab(t, r, false, "  "));
        let back = |s: &str| with(s, |t, r| tab(t, r, true, "  "));
        assert_eq!(go("é|x"), "é  |x");
        assert_eq!(go("a\n|b\n\nç|\nd"), "a\n  |b\n\n  ç|\nd");
        assert_eq!(go("|a\n|b"), "  |a\n|b");
        assert_eq!(back("a\n    b|\nc"), "a\n  b|\nc");
        assert_eq!(back("  |a\n b|\n\tc"), "|a\nb|\n\tc");
        assert_eq!(back("x\n |\ty"), "x\n|\ty");
        assert_eq!(back("|a"), "|a");
        assert_eq!(back("\ta|"), "a|");
    }

    #[test]
    fn enter_keeps_the_beginning_of_the_line() {
        let go = |s: &str| with(s, |t, r| { let at = enter(t, r); (at, at) });
        assert_eq!(go("  ü = 1|\nb"), "  ü = 1\n  |\nb");
        assert_eq!(go("    a|bc|d"), "    a\n    |d");
        assert_eq!(go(" | a"), " \n | a", "only what stands before the cursor");
        assert_eq!(go("|"), "\n|");
    }

    #[test]
    fn line_ends_stay_as_they_were() {
        assert_eq!(normal("a\r\nb\r\n".into()), ("a\nb\n".into(), true));
        for mixed in ["a\r\nb\n", "a\rb\r\n", "a\nb", "ab"] {
            assert_eq!(normal(mixed.into()), (mixed.to_owned(), false));
        }
    }

    #[test]
    fn a_file_is_only_replaced_when_nobody_else_wrote_it() {
        let dir = std::env::temp_dir().join(format!("huli-edit-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (file, link) = (dir.join("run.sh"), dir.join("link"));
        fs::write(&file, "a\r\nb\r\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o750)).unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(save(&link, "a\nb\n", "a\nc\n", true).unwrap(), None);
        assert_eq!(fs::read_to_string(&file).unwrap(), "a\r\nc\r\n");
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o750);
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        // Another program was there.
        fs::write(&file, "theirs\n").unwrap();
        assert_eq!(save(&file, "a\nc\n", "mine\n", false).unwrap().as_deref(), Some("theirs\n"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "theirs\n");
        assert_eq!(save(&file, "theirs\n", "mine\n", false).unwrap(), None);
        // It is gone, or cannot be written.
        fs::remove_file(&file).unwrap();
        assert_eq!(save(&file, "mine\n", "again\n", false).unwrap(), None);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o440)).unwrap();
        assert!(save(&file, "again\n", "no\n", false).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "again\n");
        assert!(save(&dir.join("no/where"), "", "x", false).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "nothing is left over");
        fs::remove_dir_all(dir).unwrap();
    }
}
