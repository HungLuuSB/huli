//! Opens a file in the editor of the user.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// Editors with a window of their own. Every other one may need a terminal.
const WINDOWS: [&str; 12] =
    ["code", "codium", "cursor", "zed", "zeditor", "subl", "gedit", "gnome-text-editor", "kate", "kwrite", "mousepad", "plain"];

/// What to run, with the file after it: the choice of the settings as it is, or the editor of the
/// environment, in a terminal unless it has its own window.
fn command(chosen: &str, editor: &str, terminal: Option<&str>) -> Result<Vec<String>, String> {
    let none = "no editor is known. name yours on the code page of the settings";
    let shell = |editor: &str| ["sh".to_owned(), "-c".into(), format!("{editor} \"$1\""), "sh".into()];
    let (chosen, editor) = (chosen.trim(), editor.trim());
    if !chosen.is_empty() {
        return Ok(shell(chosen).into());
    }
    let program = editor.split_whitespace().next().ok_or(none)?;
    if WINDOWS.contains(&program.rsplit('/').next().unwrap_or(program)) {
        return Ok(shell(editor).into());
    }
    let terminal = terminal.ok_or(none)?.split_whitespace().map(str::to_owned);
    Ok(terminal.chain(shell(editor)).collect())
}

/// Returns when the editor has ended, or could not start.
pub fn open(chosen: &str, folder: &Path, file: &str) -> Result<(), String> {
    let get = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    let editor = get("VISUAL").or(get("EDITOR")).unwrap_or_default();
    let terminal = match crate::agent::installed("xdg-terminal-exec") {
        true => Some("xdg-terminal-exec".to_owned()),
        false => get("TERMINAL").map(|t| t + " -e"),
    };
    let command = command(chosen, &editor, terminal.as_deref())?;
    let status = Command::new(&command[0])
        .args(&command[1..])
        .arg(folder.join(file))
        .current_dir(folder)
        // It stays when Huli closes.
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("the editor cannot be started: {e}"))?;
    // What a shell says when there is no such program.
    if status.code() == Some(127) { Err(format!("this editor is not installed: {}", if chosen.trim().is_empty() { &editor } else { chosen })) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_editor_gets_a_terminal_when_it_may_need_one() {
        let run = |chosen, editor, terminal| command(chosen, editor, terminal).map(|c| c.join(" "));
        assert_eq!(run("", "nvim", Some("term -e")).unwrap(), "term -e sh -c nvim \"$1\" sh");
        assert_eq!(run("", "/usr/bin/code --wait", None).unwrap(), "sh -c /usr/bin/code --wait \"$1\" sh");
        assert_eq!(run("my editor", "nvim", Some("term")).unwrap(), "sh -c my editor \"$1\" sh");
        assert!(run("", "nvim", None).is_err() && run(" ", "", Some("term")).is_err());
    }

    #[test]
    fn a_file_reaches_the_editor() {
        let dir = std::env::temp_dir().join(format!("huli-editor-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a b$(x).txt"), "fox").unwrap();
        assert_eq!(open("cp -t out --", &dir, "a b$(x).txt").map(|_| ()), Ok(()));
        std::fs::create_dir(dir.join("out")).unwrap();
        open("cp -t out --", &dir, "a b$(x).txt").unwrap();
        let copied = std::fs::read_to_string(dir.join("out/a b$(x).txt"));
        let missing = open("no-such-editor", &dir, "x");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(copied.unwrap(), "fox");
        assert!(missing.unwrap_err().contains("not installed"));
    }
}
