# Huli

A small native Linux desktop app for chatting and working on code with a language
model that runs on your own computer. Written in Rust with [egui](https://github.com/emilk/egui),
without any web engine.

![Code mode: the model found a bug and asks before it changes the file](screenshots/code.png)

- Chat mode for conversations, without any tools
- Code mode for work in a project: the model reads, edits and runs commands. You choose if it
  asks before every change, works alone in a sandbox, or has complete power
- Replies stream as they are written, and can be stopped
- Markdown, tables, and code blocks with syntax highlighting and a copy button
- Thinking off, low, high or xhigh, collapsed in the reply
- Commands: type `/` for a list
- Pictures, videos, text files and PDFs can be added to a message: with `+`, or paste a picture
- Settings for the model: temperature, top p, top k, min p, penalties, limits and MTP
- 17 color themes: ethereal by default, and others such as tokyo-night, catppuccin, gruvbox and
  nord, each with colors you can change
- 8 layouts to start from: chats at a side or as tabs, an info panel, the message box at the
  bottom, center or top, bubbles or dense lines, tiles, round corners
- Long chats are summarized before the context is full, by itself or with `/compact`
- Chats are saved locally, and can be renamed, deleted and found by title
- Plans: the model reads and writes the steps, you change and start them
- Helpers: a second agent searches or reviews with a fresh view, and gives back only its answer
- Web search, when you switch it on
- One request at a time: a second chat waits for the first
- Starts and stops the model server, and frees the video memory on request
- Does not redraw while idle

| Chat | Plan |
|---|---|
| ![A chat with a code block and a table](screenshots/chat.png) | ![A plan to change and start](screenshots/plan.png) |

![The themes tokyo-night, gruvbox, nord and catppuccin-latte](screenshots/themes.png)

Huli only connects to `127.0.0.1`, unless you switch the web on. Commands that you allow in Code mode can do more.
Links in replies open in your browser when you click them.

## Light

The memory of the computer and the graphics card belongs to the model. Measured with version 0.1.0 at
1920×1080 on a 16-thread computer with a GTX 1660 SUPER:

| | |
|---|---|
| Start to first picture | 0.09 s, also with 1,000 saved chats |
| Memory (PSS) | 51 MB, or 90 MB with a chat of 2,000 messages open |
| Video memory | 26 MB |
| Idle | no measurable CPU use |
| While a reply streams at 40 tokens/s | 1.2% of one CPU core |

## Requirements

- Linux with Wayland and OpenGL
- RustingStrata as the model server
- A recent stable Rust toolchain to build
- `fontconfig`, and optionally the JetBrainsMono Nerd Font
- For Code mode: the [pi](https://pi.dev) coding agent, `ripgrep` and `fd`, and
  `bubblewrap` for the sandbox
- For web search: `curl`
- Optional: `poppler` to add PDFs, `grim` and `slurp` to add screenshots, and
  `ffmpeg` for the server to read videos

## Install

```sh
git clone https://github.com/HungLuuSB/huli
cd huli
./install.sh
```

This builds Huli and installs it for your user: the `huli` command in
`~/.local/bin`, a launcher entry and an icon. Run it again to update. To try
Huli without installing, use `cargo run --release`.

To uninstall:

```sh
rm ~/.local/bin/huli ~/.local/share/applications/huli.desktop \
   ~/.local/share/icons/hicolor/scalable/apps/huli.svg
```

## The model server

Huli looks for a server on port 8080. If none runs, "start server" runs the
program set in the settings, `~/.local/bin/qwenrs` by default. That program has
to stay in the foreground: a script should end with `exec rustingstrata serve …`.
Huli only stops a server it started itself, and does so when it closes.

## Web search

It is off until you click "web off" at the message box, or type `/web`. The model can then search and
read pages. Searches and the addresses of pages go to [exa.ai](https://exa.ai), which is free, needs no
account, has a daily limit, and uses searches to train its models. Nothing else of a chat
is sent, but the model writes the searches, and could put something from the chat into one.

With the address of your own [SearXNG](https://docs.searxng.org) server in the settings, Huli searches
there instead and reads the pages itself, but none of your own network. SearXNG needs `json` in its
`search.formats`.

A page can hold text that tries to trick the model. So Huli asks before it opens an address that neither
you nor a search has named. In Code mode with access "ask", it asks before every search and page.

## Code mode

Choose a folder, or start with `huli <folder>`. Each session belongs to one folder.
Type `@` to name one of its files.

The model reads the project freely. The access menu next to the message box sets the rest:

| Access | What the model may do |
|---|---|
| ask | asks before every edit, every command, and before reading outside of the project |
| auto | edits files in the project, and runs commands in a sandbox: no internet, and write access only to the project. Searches when the web is on. Anything else asks |
| full | **everything, without asking.** It can delete your files, run any command and send anything to the internet. A mistake, or a trick in a text it reads, can cost you your data |

A question shows the exact change or command. "Allow for this session" covers all edits in
the project, but only the exact same command. It ends when Huli closes. Edits of git's own
files in `.git` always ask, except with full access.

In auto, commands with words from a list in the settings ask first, `rm` and `sudo` for
example. A command that fails in the sandbox and is tried again asks to run without it. You can
also name commands that never need the sandbox, such as `npm install`. The list is a
convenience and the sandbox is the protection: a program can still delete files inside the
project, so commit your work first.

For larger work, type `/plan` and the task. The model then only reads, also with full access, and writes
a list of steps. Change, remove or add steps, or write what should be different. After "start" the model
gets one step after the other, with the same questions as always, and checks the result at the end. The plan
pauses when you stop or deny something, or when the model is stuck.

The model can give a side task to a helper, such as "use a helper to find where prices are calculated"
or "let a helper review my changes". A helper starts without the conversation, only reads, and gives back
a short answer, so the context stays small. It knows the changes that are not committed when it reviews.
Helpers work one after the other, because the server answers one request at a time: they save context, not time.

Stop ends the model's work, its helper, and every command it started.

Huli warns when the folder has no git repository, or changes that are not committed. The output
of a command shows while it runs, and a click on an edit shows what changed. The top bar shows how
full the context is, with a button to compact it.

Huli runs `pi` only while it works on a question, with its own settings and without your
extensions, so your own setup of `pi` stays as it is. An `AGENTS.md` or `CLAUDE.md` in the
project is read.

Thinking set to `low` or more works best here. With `off`, some models write their thoughts
into the answer.

## Keys

| Key | Action |
|---|---|
| Enter | send |
| Shift+Enter | new line |
| Esc | cancel an edit, or stop the reply |
| Ctrl+V | paste text or a picture |
| Ctrl+N | new chat or session |
| Ctrl+B | show or hide the sidebar |

## Commands

| Command | Action |
|---|---|
| `/new`, `/clear` | start a new chat or session with an empty context, the old one stays in the list |
| `/thinking low` | set the thinking: `off`, `low`, `high` or `xhigh` |
| `/theme nord` | change the colors, with a list of all themes |
| `/layout tiles` | change the layout, with a list of all presets |
| `/compact` | summarize the older messages to make room. `/compact the code` says what matters most |
| `/autocompact 80` | do that by itself at 50 to 90% of the context, or `off` |
| `/add` | add files or pictures |
| `/retry` | ask for the last reply again |
| `/copy` | copy the last reply |
| `/unload` | free the video memory |
| `/settings` | open the settings |
| `/<skill> question` | ask with the instructions of a skill |

Tab and Shift+Tab move through the list, Enter picks, Esc closes it.

A skill is a folder with a `SKILL.md`, in the
[Agent Skills](https://agentskills.io) format. Put yours into
`~/.config/huli/skills`. A chat has no tools, so the model explains the steps of
a skill instead of doing them. In Code mode it can also choose a skill by itself.

## Files

| Path | Content |
|---|---|
| `~/.config/huli/config.toml` | settings |
| `~/.config/huli/theme.toml` | your colors and sizes, optional |
| `~/.local/share/huli/chats/` | saved chats and sessions, one JSON file each |
| `~/.local/share/huli/agent/` | settings for `pi`, and its record of each session |
| `~/.local/share/huli/files/` | copies of files added to messages, deleted with their chat |
| `~/.local/share/huli/server.log` | output of the server Huli started |

Pick a theme on the "look" page of the settings, and use "customize colors" there to change the colors of that
theme. To change the font, a size, or a color in every theme, copy its line from
[assets/theme.toml](assets/theme.toml) into your own `theme.toml`. For example,
`accent = "#7fd18b"` makes the accent green everywhere.

## Tests

```sh
cargo test                # uses a fake server
cargo test -- --ignored   # needs pi, bubblewrap, and a model server on port 8080
```

## Author and license

Made by Luu Thai Hung ([HungLuuSB](https://github.com/HungLuuSB), hungluu344@gmail.com).
Huli is free to use, change and share under the [MIT license](LICENSE).
