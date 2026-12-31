//! Skills: folders with a `SKILL.md` that holds instructions for one kind of task.
//! In a chat, "/name question" sends the instructions together with the question.

use std::fs;
use std::path::{Path, PathBuf};

/// Larger files would fill the context by themselves.
const LARGEST: u64 = 128 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub about: String,
    path: PathBuf,
    body: String,
}

impl Skill {
    /// A rough count of the tokens this adds to a message.
    pub fn tokens(&self) -> u64 {
        self.body.chars().count() as u64 / 4
    }

    /// The message to send for a question that uses this skill.
    pub fn prompt(&self, question: &str) -> String {
        let folder = self.path.parent().unwrap_or(Path::new("/")).display();
        let mut s = format!(
            "<skill name=\"{}\" location=\"{}\">\nReferences are relative to {folder}.\n\n{}\n</skill>\n\n\
             There are no tools in this chat: you cannot run commands or open files. \
             Tell the user what to do instead.",
            self.name,
            self.path.display(),
            self.body.trim(),
        );
        if !question.is_empty() {
            s += "\n\n";
            s += question;
        }
        s
    }
}

/// All skills in this folder. The first one with a name wins.
pub fn load(folder: &Path) -> Vec<Skill> {
    let mut skills: Vec<Skill> = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path().join("SKILL.md");
        if fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= LARGEST)
            && let Ok(text) = fs::read_to_string(&path)
            && let Some(skill) = parse(path, &text)
            && skills.iter().all(|s| s.name != skill.name)
        {
            skills.push(skill);
        }
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

fn parse(path: PathBuf, text: &str) -> Option<Skill> {
    let text = text.replace("\r\n", "\n");
    let (head, body) = text.strip_prefix("---\n")?.split_once("\n---")?;
    let name = field(head, "name").or_else(|| Some(path.parent()?.file_name()?.to_str()?.to_owned()))?;
    let valid = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if name.is_empty() || !name.chars().all(valid) {
        return None;
    }
    let about = field(head, "description").filter(|d| !d.is_empty())?;
    Some(Skill { name, about, path, body: body.split_once('\n').map_or("", |b| b.1).to_owned() })
}

/// A text value of the YAML header, also when it is folded over several lines.
fn field(head: &str, key: &str) -> Option<String> {
    let mut lines = head.lines().skip_while(|l| !l.strip_prefix(key).is_some_and(|r| r.starts_with(':')));
    let first = lines.next()?[key.len() + 1..].trim();
    let first = if first.starts_with(['>', '|']) { "" } else { first };
    let more = lines.take_while(|l| l.starts_with([' ', '\t']) || l.is_empty()).map(str::trim);
    let value = std::iter::once(first).chain(more).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    let quoted = ['"', '\''].iter().find_map(|q| value.strip_prefix(*q)?.strip_suffix(*q));
    Some(quoted.unwrap_or(&value).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_names_and_folded_descriptions() {
        let p = PathBuf::from("/s/tidy/SKILL.md");
        let s = parse(p.clone(), "---\nname: tidy\ndescription: >\n  Clean up\n  a folder.\nlicense: MIT\n---\n\nDo it.\n").unwrap();
        assert_eq!((s.name.as_str(), s.about.as_str(), s.body.trim()), ("tidy", "Clean up a folder.", "Do it."));
        let sent = s.prompt("my desk");
        assert!(sent.starts_with("<skill name=\"tidy\" location=\"/s/tidy/SKILL.md\">") && sent.ends_with("\n\nmy desk"));
        assert_eq!(parse(p.clone(), "---\ndescription: \"a: b\"\n---\nx").unwrap().about, "a: b");
        assert_eq!(parse(p.clone(), "---\nname: tidy\n---\nx"), None, "no description");
        assert_eq!(parse(p, "just text"), None);
    }
}
