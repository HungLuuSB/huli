//! What a command in the sandbox can see of the user's own files: the project, and the programs that it may need.
//! The chats have a smaller sandbox of their own in [`crate::cmd`].

use crate::shell;
use std::fs;
use std::path::{Path, PathBuf};

/// Where tools live in a home folder. Files with passwords stay out, also those of the tools, such as `.cargo/credentials.toml`.
const TOOLS: &[&str] = &[
    ".local/bin", ".local/lib", ".gitconfig", ".config/git/config", ".config/git/ignore", ".config/git/attributes",
    // Rust
    ".cargo/bin", ".cargo/env", ".cargo/registry", ".cargo/git", ".cargo/config", ".cargo/config.toml", ".cargo/.package-cache",
    ".cargo/.package-cache-mutate", ".cargo/.global-cache", ".rustup",
    // Python
    ".pyenv", ".local/share/uv", ".cache/uv", ".cache/pip", ".local/share/pipx", ".local/share/virtualenvs", ".cache/pypoetry", "miniconda3",
    "anaconda3", "miniforge3", "mambaforge", "micromamba",
    // JavaScript
    ".nvm", ".fnm", ".local/share/fnm", ".volta", ".bun", ".deno", ".cache/deno", ".npm/_cacache", ".local/share/pnpm", ".yarn", ".cache/yarn",
    ".cache/node", ".cache/ms-playwright", ".cache/puppeteer",
    // Go, Java, .NET, Ruby, Haskell and others
    "go/bin", "go/pkg", ".cache/go-build", ".config/go", ".sdkman", ".m2/repository", ".m2/wrapper", ".gradle/caches", ".gradle/wrapper", ".dotnet",
    ".nuget/packages", ".rbenv", ".rvm", ".gem/ruby", ".local/share/gem", ".ghcup", ".cabal/bin", ".cabal/packages", ".cabal/store", ".stack", ".opam",
    ".juliaup", ".julia", ".elan", ".pub-cache", "Android/Sdk",
    // Managers of versions
    ".asdf", ".asdfrc", ".tool-versions", ".local/share/mise", ".config/mise", ".local/state/mise", ".cache/mise", ".nix-profile", ".local/state/nix",
];
/// Where else people keep their own files.
const DRIVES: [&str; 2] = ["/mnt", "/media"];

/// The arguments for `bwrap` that hide the user's own files: those before the project is put in its place, and those after it.
pub fn hide(project: &Path) -> [Vec<String>; 2] {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let path = std::env::var_os("PATH").unwrap_or_default();
    around(project, &home, &std::env::split_paths(&path).collect::<Vec<_>>())
}

fn around(project: &Path, home: &Path, path: &[PathBuf]) -> [Vec<String>; 2] {
    let project = real(project);
    // A project that holds the home folder shows it, because that is what the user has chosen.
    let hidden: Vec<PathBuf> = [home].into_iter().chain(DRIVES.iter().map(Path::new))
        .filter(|p| p.is_absolute() && p.is_dir()).map(real).filter(|p| p.parent().is_some() && !p.starts_with(&project)).collect();
    // Nothing that would show a whole hidden place again.
    let all = |p: &Path| hidden.iter().any(|h| h.starts_with(p));
    let mut shown: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut show = |p: &Path| {
        // The folder can be a link. It has to be there under this name, and under its real one.
        let (Some(parent), Some(name), Ok(to)) = (p.parent(), p.file_name(), p.canonicalize()) else { return };
        let here = real(parent).join(name);
        for place in [here, to.clone()] {
            if hidden.iter().any(|h| place.starts_with(h)) && !all(&place) && !all(&to) && !shown.iter().any(|(_, s)| *s == place) {
                shown.push((to.clone(), place));
            }
        }
    };
    TOOLS.iter().for_each(|t| show(&home.join(t)));
    path.iter().filter(|p| p.is_absolute()).for_each(|p| show(p));
    // The Python that the environment of the project was made with.
    if let Some(python) = shell::venv(&project).and_then(|v| v.join("bin/python").canonicalize().ok())
        && let Some(all) = python.parent().filter(|p| p.ends_with("bin")).and_then(Path::parent)
    {
        show(all);
    }
    for p in repository(&project, &hidden) {
        show(&p);
    }
    let text = |p: &Path| p.display().to_string();
    let mut before: Vec<String> = hidden.iter().flat_map(|h| ["--tmpfs".into(), text(h)]).collect();
    before.extend(shown.iter().flat_map(|(from, to)| ["--ro-bind-try".into(), text(from), text(to)]));
    // What a command writes there would be lost, so it gets an error instead.
    [before, hidden.iter().flat_map(|h| ["--remount-ro".into(), text(h)]).collect()]
}

fn real(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_owned())
}

/// The rest of the repository that the project belongs to, and where git keeps its data.
fn repository(project: &Path, hidden: &[PathBuf]) -> Vec<PathBuf> {
    let Some(top) = project.ancestors().take_while(|p| !hidden.iter().any(|h| h.starts_with(p))).find(|p| p.join(".git").exists()) else {
        return Vec::new();
    };
    let mut all = if top == project { Vec::new() } else { vec![top.to_owned()] };
    // A copy for a task, a worktree or a submodule only has a file that names the place.
    if let Ok(link) = fs::read_to_string(top.join(".git"))
        && let Some(data) = link.trim().strip_prefix("gitdir:").map(|p| real(&top.join(p.trim())))
        && data.join("HEAD").is_file()
    {
        let common = fs::read_to_string(data.join("commondir")).map_or(data.clone(), |p| real(&data.join(p.trim())));
        // The file comes with the project, so it must not open just any folder.
        if common.join("HEAD").is_file() && common.join("objects").is_dir() && common.join("refs").is_dir() {
            all.extend([data, common]);
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("huli-sandbox-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    fn make(home: &Path, files: &[&str]) {
        for f in files {
            fs::create_dir_all(home.join(f).parent().unwrap()).unwrap();
            fs::write(home.join(f), "x").unwrap();
        }
    }

    fn shown(home: &Path, args: &[Vec<String>; 2]) -> Vec<String> {
        let all = args[0].split(|a| a == "--ro-bind-try").skip(1).map(|a| a[1].clone());
        let mut all: Vec<_> = all.map(|p| p.strip_prefix(&format!("{}/", home.display())).unwrap_or(&p).to_owned()).collect();
        all.sort();
        all
    }

    #[test]
    fn only_tools_and_the_repository_are_shown() {
        let home = place("tools");
        make(&home, &["secret.txt", ".ssh/id", ".cargo/credentials.toml", ".cargo/registry/a", "own/bin/tool", "code/den/src/a", "code/other/b", "real/fnm/c"]);
        make(&home, &["code/den/.git/HEAD"]);
        std::os::unix::fs::symlink(home.join("real/fnm"), home.join(".fnm")).unwrap();
        let path = [home.join("own/bin"), home.clone(), "/usr/bin".into(), "relative".into(), home.join("missing")];
        let args = around(&home.join("code/den/src"), &home, &path);
        assert_eq!(shown(&home, &args), [".cargo/registry", ".fnm", "code/den", "own/bin", "real/fnm"]);
        let h = home.display().to_string();
        assert_eq!((&args[0][..2], &args[1][..2]), (&["--tmpfs".to_owned(), h.clone()][..], &["--remount-ro".to_owned(), h][..]));
        // The user has opened the home folder itself.
        assert!(!around(&home, &home, &path).concat().contains(&home.display().to_string()));
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_git_file_opens_only_what_git_needs() {
        let home = place("git");
        make(&home, &["main/.git/HEAD", "main/.git/objects/a", "main/.git/refs/a", "main/notes.txt", ".ssh/id"]);
        make(&home, &["main/.git/worktrees/den/HEAD", "copy/den/a", "bad/a", "worse/a", "worse/git/HEAD"]);
        fs::write(home.join("main/.git/worktrees/den/commondir"), "../..\n").unwrap();
        fs::write(home.join("copy/den/.git"), format!("gitdir: {}\n", home.join("main/.git/worktrees/den").display())).unwrap();
        fs::write(home.join("bad/.git"), "gitdir: ../.ssh\n").unwrap();
        fs::write(home.join("worse/.git"), "gitdir: git\n").unwrap();
        fs::write(home.join("worse/git/commondir"), "../../.ssh\n").unwrap();
        let of = |p: &str| shown(&home, &around(&home.join(p), &home, &[]));
        assert_eq!(of("copy/den"), ["main/.git", "main/.git/worktrees/den"]);
        assert!(of("bad").is_empty() && of("worse").is_empty());
        fs::remove_dir_all(home).unwrap();
    }
}
