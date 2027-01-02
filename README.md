<div align="center">

<img src="assets/huli.svg" width="110" alt="The Huli fox">

# Huli

**Chat and code with a language model that runs on your own computer.**<br>
A small native Linux app, written in Rust. No browser inside, no account, no cloud.

[![Release](https://img.shields.io/github/v/release/HungLuuSB/huli?color=7d82d9)](https://github.com/HungLuuSB/huli/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-92a593)](LICENSE)
![Rust](https://img.shields.io/badge/Rust-2024-e9bb4f)
![Linux, Wayland](https://img.shields.io/badge/Linux-Wayland-a3bfd1)

[Website](https://hungluusb.github.io/huli/) · [Looks](#looks) · [Features](#features) · [Benchmarks](#benchmarks) · [Install](#install) · [Guide](#guide) · [Support](#support)

</div>

https://github.com/user-attachments/assets/52d2337f-492b-443e-93e5-5cda9b99b2c4

Huli is a desktop app for the [RustingStrata](https://github.com/RustingStudio/RustingStrata) model server.
It has two modes. **Chat** is for questions, writing and pictures. **Code** lets the model work in a
project folder: it reads files, edits them and runs commands, and you decide how much it may do alone.

## Why Huli

- **Private.** Your chats stay on your computer. Huli has no account and no telemetry, and itself only connects
  to `127.0.0.1` until you switch web search on.
- **Light.** It opens in 0.09 seconds and needs 60 MB of memory and 24 MB of video memory, so the rest is left
  for the model. When nothing happens, it draws nothing.
- **You stay in control.** In Code mode you see the exact change or command before it happens. Allow it once,
  allow it for the session, or deny it.
- **Undo.** One click puts the files back as they were before the model changed them.
- **Works alone, within limits.** In "auto" the model edits the project without asking, and its commands run in a
  sandbox: no internet, no view of your other files, and write access only to the project.
- **A queue for your tasks.** Write down what has to be done and go away. The model does one after the other, each in its own
  copy of the project, and Huli runs your tests on the result. Your files only change when you keep it.
- **Careful with context.** Short instructions, helpers for side tasks and automatic summaries leave more
  room for your work, which matters with a local model.
- **Native.** One program of 19 MB, made with [egui](https://github.com/emilk/egui). No Electron and no web view.
- **Yours.** 17 themes with colors you can change, 5 layouts, presets for the model, and extensions that you can write
  in any language.
- **Open.** MIT license, settings in plain TOML, and every chat in its own JSON file.

## Looks

| Chat | Plan |
|---|---|
| ![A chat with a code block and a table](screenshots/chat.png) | ![A plan to change and start](screenshots/plan.png) |
| Code with highlighting, tables, pictures and files | The model writes the steps, you change and start them |

**Code mode** shows the exact change and asks first:

![Code mode: the model found a bug and asks before it changes the file](screenshots/code.png)

**Tasks**: the model works through your list alone, each task in its own copy of the project. You keep the results you like:

![The place for tasks: three results to review at the side, and three tasks that wait](screenshots/tasks.png)

| Files | Terminal |
|---|---|
| ![A file of the project in the editor, with a changed line that is not saved yet](screenshots/files.png) | ![The output of two commands, run with an exclamation mark](screenshots/terminal.png) |
| Read the files of the project, and change one with a click on the pencil | Run your own commands with `!`, and let the model use the result with `!!` |

**Undo, search and context**: take back what the model changed, find a word in any chat, and see what fills the context

![A finished task with an undo button, search results in the list, and the parts of the context](screenshots/context.png)

**A helper** looks through the project and gives back only its answer. Here it also noticed a bug:

![A helper found where prices are calculated](screenshots/helper.png)

**Layouts**: normal, full, tiles, terminal and soft. Each panel can also be moved or hidden by itself

![The layouts tiles, terminal, soft and full](screenshots/layouts.png)

**Themes**: tokyo-night, gruvbox, nord and catppuccin-latte, and 13 more

![The themes tokyo-night, gruvbox, nord and catppuccin-latte](screenshots/themes.png)

**Presets**: instructions and parameters under one name, to change and to share

![The preset "teacher huli", open in the settings](screenshots/presets.png)

| Huli notes | Huli player |
|---|---|
| ![A note with a table and code, next to the list of all notes](screenshots/notes.png) | ![A search in Huli player, with the song that plays below it](screenshots/player.png) |
| An [extension](EXTENSIONS.md) for your own notes, which the model can search too | Another one: a small client for YouTube Music |

**Huli preview**, one more extension: the model makes a dashboard, and you see it next to your chat

![A dashboard with four large numbers, charts and a table, next to the chat in which the model made it](screenshots/preview.png)

## Features

**Chat**

- Replies appear as they are written, and you can stop, retry, copy, or edit a question
- "retry" keeps the earlier answers, and the arrows below a reply switch between them
- A change of an older question goes on in a new chat, so nothing is lost
- "branch" below a reply goes on from there in a new chat, and the old one stays as it is
- Pinned chats stay at the top of the list
- A line above the message box shows what the model does: how much of your message it has read and about how long that
  still takes, how much of its thinking limit is used, the speed, and the time
- Icons at the side for your conversations, the notifications, your skills, the tasks and the settings. Each has its own list next to it,
  and a click on the open one leaves only the icons
- The notifications list the replies that were ready while you were in another chat, and the questions that wait for you
- The search looks through every message, and opens the chat at that place
- Ctrl+K finds chats, sessions, projects, files and commands by their name
- Presets give the model a role: "coder huli", "senior huli", "teacher huli", or your own, with instructions and parameters in a JSON file that you can share
- A memory for what you want the model to know in every chat, which only you write and can switch off
- What you typed and did not send is still there after you close Huli
- The first start shows one page with the model, the look, the folders and your name. You can skip all of it, and find it again on the "about" page of the settings
- A new chat greets you with a line that fits the time of day, with your name when you set it on the "look" page of the settings
- Dots with a line show the steps of an answer: what it thought, ran and wrote. A failed step is red, one that still runs is a ring
- A longer command shows its first two lines, and a click shows all of it
- A question of the model stays there with your answer, and a click shows the other choices
- Markdown, tables, and code blocks with highlighting and a copy button
- Write with `**bold**`, `*italic*`, `` `code` `` and blocks of code between ```` ``` ````. The message box shows them while you type
- Add an Excel or CSV file: Huli counts every column by itself, and the model calculates with all rows instead of guessing. Where Excel took
  the dot for thousands as a decimal point, and the totals prove it, Huli corrects the numbers and says so
- Add pictures, text files and PDFs, or paste a picture. Videos too, with a model that reads them
- Exact numbers: with the command icon on, the model calculates with commands and Python instead of in its head. They run in a sandbox, without internet and without your files
- Web search, off until you switch it on, with [Exa](https://exa.ai) or your own [SearXNG](https://docs.searxng.org)

**Code**

- Reads, searches and edits files, and runs commands, with every change shown as a red and green diff
- The files of the project at the side: read one or look at a picture with a click, mention it to the model, and see what has changed since
  the last commit in red and green
- A list below a reply of the files it changed, with the number of new and removed lines. A click shows the changes, and a click on a picture that the model has read shows the picture
- Open files are tabs next to the conversation: a click shows a file, a double click keeps its tab
- A simple editor for them: the lock only shows a file, and the pencil lets you change it, with colors, undo and Ctrl+S. When the file has changed on the disk meanwhile, Huli asks which one stays
- New errors are found right after a change of the model, for example with `cargo check`, and it gets them before it goes on
- Undo takes back what the model changed in the files, turn by turn, and asks first when you have changed them since. Redo brings it back
- Click a changed line, or drag over the line numbers of a file, and write a note such as "round this" or "explain this". All notes go to the model with your next message, with their file and line
- The branch is in sight, with `↑3` for three commits that are not pushed yet
- Commit from the window: choose the files, and write the message or let the model write it. Nothing is pushed
- The model can ask you with a few choices, and you pick one or write another answer
- One page shows every tool and skill of the model, and which of them work without asking
- Three levels of access: ask before everything, work alone in a sandbox, or full access
- `/plan` for larger work: check the steps first, then let the model do them one by one
- Tasks have their own place. The model does them alone while you do something else. Each has its own copy of the project, your tests run before and after it, and the model repairs what it broke. Then you keep the result or throw it away
- Helpers that search the project or review your changes without filling the conversation
- Shows the output of a command while it runs, opens a long one to its full height, and Stop also ends everything the model started
- Warns when your work is not saved in git

**Model**

- The levels of thinking that your model has, a limit for the thinking, temperature and other sampling settings, and MTP
- Shows the speed and how full the context is, and summarizes long chats by itself
- Shows what a reply spent its time on: reading, thinking, writing, tools, or waiting for you. Hold the mouse on the clock, or on the numbers below the reply
- A click on the context shows what fills it: instructions, questions, thinking, replies, files and the results of tools. It also says how much of the
  last prompt the server still had in its cache
- Starts and stops the server, changes from one model to another in a menu, and frees the video memory
- Skills in the [Agent Skills](https://agentskills.io) format

**Extensions**

- Add your own icon with a panel or a whole page, and your own commands, with a small program in any language. [EXTENSIONS.md](EXTENSIONS.md) shows how
- An extension can give tools to the model, if you allow it: "play something calm" in a chat is enough
- [Huli player](https://github.com/HungLuuSB/huli-player) is one of them: music from YouTube Music that starts at once, with lyrics that follow the song, and a small dock below the list of chats
- [Huli notes](https://github.com/HungLuuSB/huli-notes) is another: read, write and search your own notes, and let the model answer from them
- [Huli preview](https://github.com/HungLuuSB/huli-preview) shows the dashboards, infographics and small apps that the model writes next to your chat, and saves them as PNG or HTML
- [Huli github](https://github.com/HungLuuSB/huli-github) shows the open project on GitHub: its branches as a graph, push, pull and merge, issues that become tasks, pull requests and builds

## Benchmarks

Measured with Huli 1.0.0 at 1920×1080, on a 16-thread computer with a GTX 1660 SUPER (6 GB) and 32 GB of memory.

| | Result |
|---|---|
| Start until the window shows | **0.09 s**, also with 1,000 saved chats |
| Memory | **60 MB**, or 105 MB with a chat of 2,000 messages open |
| Video memory | **24 MB** |
| CPU when idle | **0%**: too little to measure |
| CPU while a reply is written at 40 tokens/s | **1.2%** of one core |
| CPU while a reply is written at 200 tokens/s | **2.4%** of one core |
| CPU at the end of one very long reply (12,000 tokens, 400 tokens/s) | **17%** of one core |

Code mode uses the [pi](https://pi.dev) coding agent. Compared with running pi 1.12.0 directly:

| | Huli | pi |
|---|---|---|
| First prompt, with a short question | **about 2,250 tokens** | 3,240 tokens |
| From Enter to the request | 0.31 s | **0.29 s** |

<sub>Memory is the proportional share (PSS), which counts shared libraries only in part. Start time is the median of 10
starts with the files already in memory. The CPU values come from a stand-in server that writes at a fixed speed. The
tokens of pi were counted by the server. Those of Huli follow from the size of both requests, 8.8 and 12.7 kB.</sub>

## Install

Huli needs Linux with Wayland and OpenGL. It is made and tested on Arch Linux (Omarchy) with Hyprland.

**1. Get what it needs.** On Arch Linux:

```sh
sudo pacman -S --needed git rust curl fontconfig ttf-jetbrains-mono-nerd ripgrep fd bubblewrap
```

| Program | For |
|---|---|
| [RustingStrata](https://github.com/RustingStudio/RustingStrata) and a GGUF model | the model server |
| [pi](https://pi.dev), `ripgrep`, `fd` | Code mode |
| `bubblewrap` | the sandbox of the "auto" access, of tasks, of the check after a change, and of commands in a chat |
| `curl` | web search |
| `python` | optional: longer calculations in a chat, and the extensions below |
| `poppler`, `ffmpeg` | optional: PDFs, videos |

**2. Install Huli** for your user, without root. This gets the ready-made program, for 64-bit Intel and AMD computers:

```sh
mkdir -p ~/.local
curl -L https://github.com/HungLuuSB/huli/releases/latest/download/huli-x86_64-linux.tar.gz | tar -xz -C ~/.local
```

It needs glibc 2.35 or newer, as in Ubuntu 22.04, Debian 12 and everything after them. Or build it yourself, which takes a minute or two:

```sh
git clone https://github.com/HungLuuSB/huli
cd huli
./install.sh
```

**3. Open Huli** from the app launcher or with `huli`, click "start server" and choose your model.

You can also start the server yourself, and Huli finds it:

```sh
rustingstrata serve --gpu --addr 127.0.0.1:8080 --ctx 32768 --model /path/to/model.gguf
```

To update, do step 2 again, or run `git pull` and `./install.sh` if you have built it yourself. To uninstall:

```sh
rm -rf ~/.local/bin/huli ~/.local/share/licenses/huli ~/.local/share/applications/huli.desktop \
   ~/.local/share/icons/hicolor/scalable/apps/huli.svg
```

Your settings and chats stay in `~/.config/huli` and `~/.local/share/huli` until you delete them.

## Good to know

- Huli is made for RustingStrata and uses its own pages for the state and the models. Other servers are not supported.
- The server answers one request at a time, so a second chat waits for the first.
- A command that you allow can do what you can do, also use the internet and read your files. In "auto" the sandbox prevents
  that, but a command can still change or delete the files of the project.
- A local model makes mistakes. Commit your work before you let it change files.

## Guide

### The model server

Huli looks for a server on port 8080. If none runs, "start server" starts `rustingstrata`. The first time, Huli asks
for your model, a GGUF file. You can change the model file and the size of the context on the "server" page of the
settings.

For more options, set your own script as the program on that page. It has to stay in the foreground, so end it with
`exec rustingstrata serve …`. Huli then adds nothing to it. The same page lists the options that the running server was
started with, also when your script or a terminal started it.

With a script for each of your models, name the others under "other programs" on that page. The menu of the model then
has "switch to …" for each of them, which stops the running server and starts the other one.

Huli only stops a server it started itself, and does so when it closes.

### Code mode

Choose a folder, or start with `huli <folder>`. Each session belongs to one folder.
Type `@` to name one of its files.

Type `!` and a command to run it yourself, such as `!cargo test`. It runs in the project folder with all of your
rights and without asking, also when the model server is off. While you type it, Tab completes programs and files, and the up and
down arrows go through the commands you ran in this project. A Python environment in `.venv` or `venv` is shown and used, without
activating it. The output shows while it runs, and stop ends it. The result is only for you. To give it to the model with
your next message, so that you can go on with "fix this", click "context off" below it, or start the command with
`!!`. A program that needs a terminal does not work there, such as `vim`, or `sudo` when it asks for the password. Each command starts in the project folder, so
`cd` only counts within one command: `!cd web && npm test`.

The model reads the project freely. The mode sets the rest. Its menu is next to the send button, and Shift+Tab goes from one to the next, but never to full:

| Mode | What the model may do |
|---|---|
| ask | asks before every edit, every command, and before reading outside of the project |
| plan | for the next message: writes a plan first, which you can change and start |
| auto | edits files in the project, and runs commands in a sandbox: no internet, no view of your other files, and write access only to the project. Searches when the web is on. Anything else asks |
| full | **everything, without asking.** It can delete your files, run any command and send anything to the internet. A mistake, or a trick in a text it reads, can cost you your data |

A question shows the exact change or command. "Allow for this session" covers all edits in
the project, but only the exact same command. It ends when Huli closes. Edits of git's own
files in `.git` always ask, except with full access.

In auto, commands with words from a list in the settings ask first, `rm` and `sudo` for
example. A command that fails in the sandbox and is tried again asks to run without it. You can
also name commands that never need the sandbox, such as `npm install`. The list is a
convenience and the sandbox is the protection: a program can still delete files inside the
project, so commit your work first.

In the sandbox your home folder, `/mnt` and `/media` are empty, except for the project, the repository it belongs to, and the folders of
common tools, such as those of Rust, Python, Node and Go. Their files with passwords stay hidden too. A tool in another place is
found when its folder is in your `PATH`.

For larger work, choose the mode "plan", or type `/plan` and the task. The model then only reads, also with full access, and writes
a list of steps. Change, remove or add steps, or write what should be different. After "start" the model
gets one step after the other, with the same questions as always, and checks the result at the end. The plan
pauses when you stop or deny something, or when the model is stuck.

#### Tasks

The list icon at the side, or `/tasks`, opens the place for tasks: the results at the side, and the ones that wait in the middle. Choose the project
there, which changes nothing in your chats and sessions. Write a task and press Enter, or paste a list with `-` before each.
"start tasks" lets the model do them one after the other. Small ones with a clear end work best.

- **Each task has its own copy of the project**, made from your files as they are now, so you don't have to commit first. Files that git
  ignores come along when the disk can share them (btrfs, XFS), otherwise only `.venv`, `venv` and `node_modules`.
- **Nobody is asked.** The model may change everything in its copy. Commands run in the sandbox, without internet and without your other files. What it may not do is
  refused, and it says so in its report. It can only search the web when that is switched on.
- **The check** is a command such as `cargo test`. Huli guesses it, and you can change it. It runs before the model starts and after
  it is done. If the task broke it, the model gets the output and up to two more tries.
- **"until done"**, a switch next to the check, is for tasks that have to be right. The model first only reads, and writes down 1 to 5
  points that are true when the task is done. Huli adds one more: that the result itself is there, and not only a way to get it. After the
  work and the check, another look goes through these points. It starts fresh, can only read, and sees the real changes. The model goes on
  with what is not true yet, up to 3 times, and the result names what is still open. Such a task takes longer, and the same model judges,
  so it can be wrong.
- **Then it is yours.** A click on a task shows the conversation and every change. You can also write what should be different. "keep" brings the
  changes into your project, without a commit, and "undo" takes them back. When you have changed other lines of the same files since, both stay. When it is
  the same place, your files stay as they are, and the model first brings both versions together in the copy. The check runs again, and you
  look at it once more before you keep it.

Your own chats go first. A task ends after an hour at the latest, and the tasks pause when two in a row fail. After a start of Huli they
wait until you start them again. Tasks need a git repository with a commit, and the check needs `bubblewrap`.

#### More

The model can give a side task to a helper, such as "use a helper to find where prices are calculated"
or "let a helper review my changes". A helper starts without the conversation, only reads, and gives back
a short answer, so the context stays small. It knows the changes that are not committed when it reviews.
Helpers work one after the other, because the server answers one request at a time: they save context, not time.

You can write to the model while it works, such as "no, use the other file". It reads that before its next step. If you
stop it first, your text goes back into the message box.

Python packages stay in the project: the commands of the model use its `.venv` or `venv`. If there is none, the model
is told to make a `.venv` when you ask for one or when it needs packages.

After each change Huli looks for errors, and the model gets those that were not there before its first change. The line of the change then says
"1 new error", and "errors repaired" once they are gone. This works for Rust (`cargo check`), TypeScript (the `tsc` of the project), Python, JavaScript,
Go (only the syntax), shell scripts and JSON, when their programs are installed. `cargo` and `tsc` run in the sandbox, so they need `bubblewrap`. A check
that takes longer than 15 seconds is left out. "find errors" on the "code" page of the settings switches it off.

"undo" below a reply puts the files back as they were before that question, one question after the other, and "redo" brings the changes
back. If a file has changed since, Huli names it and asks first. The model is told with your next message. Undo only knows the files that the model
edited or wrote: what its commands did stays. The last 30 questions of a session can be undone.

Below a reply you see the files it changed. A click on one shows what has changed since your question, also without git. A click on a
file opens it in a tab next to the conversation, and the next file takes its place. A double click on the file or its tab keeps it open.

A file opens with the lock: nothing can change by mistake, and what you type is a message. The pencil lets you write in it. Ctrl+S saves, and a dot on
the tab shows what is not saved yet. It is still there after you close Huli. Files up to 256 KB can be changed. For more than that, name your own editor on
the "code" page of the settings, and a button opens files there.

Click a line of a change to write a note on it. In an open file, click the number of a line, or drag over the numbers of several. The notes wait above the message box, also when you
close Huli, and go to the model with your next message.

A click on "not committed" at the top, or `/commit`, opens the box for a commit. Only the files with a tick go into it, and a click on a name
shows what has changed. Files that often hold secrets, such as `.env`, have no tick at first. "let the model write it" gives the changes of the
chosen files to your model for the message. The commit runs the project's own git hooks, and is never pushed.

When a decision is yours, the model can ask, at every level of access. Click a choice, type its number, or write another answer in the message
box. "skip" lets the model decide.

Stop ends the model's work, its helper, and every command it started.

Huli warns when the folder has no git repository, or changes that are not committed. The output
of a command shows while it runs, and a click on an edit shows what changed. The top bar shows how
full the context is, with a button to compact it. A click on the number shows what fills it.

Huli runs `pi` only while it works on a question, with its own settings and without your
extensions, so your own setup of `pi` stays as it is. An `AGENTS.md` or `CLAUDE.md` in the
project is read.

Thinking set to `low` or more works best here. With `off`, some models write their thoughts
into the answer.

The levels of thinking depend on the model: one has `medium`, another `xhigh` or `max`. Huli offers the
levels that the server reports for the loaded model. When a model does not have the level you chose, Huli
uses the closest one, and goes back to your choice with a model that has it.

"thinking budget" on the "replies" page of the settings is the most tokens that the model thinks with before it answers. The slider has the usual
limits, and the number next to it takes any other one. "auto" leaves it to the options that the server was started with.

### The icons at the message box

| Icon | What it does |
|---|---|
| `+` | adds files: images, videos, text, code, PDFs and tables (Excel, OpenDocument, CSV). Ctrl+V adds an image you copied |
| light bulb | how much the model thinks |
| globe | web search on or off |
| `>_` | in Chat: commands on or off |

A dot below an icon means that it is on. Hold the mouse on one to read what it does now.

### Commands in a chat

Language models guess numbers. Click `>_` at the message box, or type `/cmd`, and the model of a chat runs a command or a small Python program for a
calculation, a date or a list, and answers with what it printed. For one question it can use up to 40 tools, 12 of them for the web. A click on the line shows all of it. It never asks first, because it can't reach anything: no
internet, of your files only the tables in this chat, at most 20 seconds and 2 GB of memory, and nothing of it stays. It needs `bubblewrap`, and `python` for the programs.

### Web search

It is off until you click the globe at the message box, or type `/web`. The model can then search and
read pages. Searches and the addresses of pages go to [exa.ai](https://exa.ai), which is free, needs no
account, has a daily limit, and uses searches to train its models. Nothing else of a chat
is sent, but the model writes the searches, and could put something from the chat into one.

With the address of your own [SearXNG](https://docs.searxng.org) server in the settings, Huli searches
there instead and reads the pages itself, but none of your own network. SearXNG needs `json` in its
`search.formats`.

A page can hold text that tries to trick the model. So Huli asks before it opens an address that neither
you nor a search has named. In Code mode with access "ask", it asks before every search and page.

### Keys

| Key | Action |
|---|---|
| Enter | send |
| Shift+Enter | new line |
| Tab | complete a command, a file after `@`, or a program or file after `!` |
| ↑, ↓ | move in the list or the choices, or after `!` go through earlier commands |
| Esc | close a box or a file, cancel an edit, or stop the reply |
| Ctrl+S | save the file that you change |
| Ctrl+Z, Ctrl+Shift+Z | undo and redo there |
| Ctrl+Enter | commit, in the box for the message of a commit |
| Ctrl+V | paste text or a picture |
| Ctrl+K | find a chat, a file or a command by its name |
| Ctrl+N | new chat or session |
| Ctrl+B | show the sidebar, or only its icons |
| Ctrl+E | in Code mode: show or hide the files |
| Shift+Tab | in Code mode: switch between ask, plan and auto |
| Ctrl+Tab | go to the next open file, and back to the conversation |
| Ctrl+F | find words in the open file, Enter and Shift+Enter go to the next and the previous one |

### Commands

| Command | Action |
|---|---|
| `/new`, `/clear` | start a new chat or session with an empty context, the old one stays in the list |
| `/plan add a login` | in Code mode: make a plan first, and start it when you agree |
| `/tasks add a test for the empty list` | in Code mode: add a task for the model to do alone. Without a text it opens the page |
| `/web` | let the model search the web, or not any more |
| `/cmd` | let the model of a chat run commands and Python in a sandbox, or not any more |
| `/preset teacher` | choose who the model is in this chat, with a list of all presets |
| `/thinking low` | set the thinking to one of the levels of your model |
| `/theme nord` | change the colors, with a list of all themes |
| `/layout tiles` | change the layout, with a list of all presets |
| `/go` | find a chat, a file or a command by its name, like Ctrl+K |
| `/commit` | in Code mode: save the changes in git |
| `/context` | see what fills the context, and how much of the last prompt came from the cache |
| `/compact` | summarize the older messages to make room. `/compact the code` says what matters most |
| `/autocompact 80` | do that by itself at 50 to 90% of the context, or `off` |
| `/add` | add files or pictures |
| `/retry` | ask for the last reply again |
| `/copy` | copy the last reply |
| `/undo`, `/redo` | in Code mode: take back what the model changed in the files, or bring it back |
| `/remember I use fish` | add a note that the model gets in every chat and session. The "replies" page of the settings shows all notes and can switch them off |
| `/unload` | free the video memory |
| `/tools`, `/skills` | see what the model can do, what it has to ask for, and your skills |
| `/settings` | open the settings |
| `!cargo test` | in Code mode: run a command in the project. The model does not get the result |
| `!!cargo test` | the same, and give the result to the model with your next message |
| `/<skill> question` | ask with the instructions of a skill |

Tab completes what you type, the up and down arrows move through the list, Enter picks, Esc closes it.

A skill is a folder with a `SKILL.md`, in the
[Agent Skills](https://agentskills.io) format. Put yours into
`~/.config/huli/skills`, or add more folders on the "tools" page of the settings, for example one that you already use with
another program. A chat can't read files or run commands, so the model explains the steps of
a skill instead of doing them. In Code mode it can also choose a skill by itself.
The "tools" page of the settings lists your skills with their instructions, and says why one can't be used.

### Presets

A preset gives the model a role. Choose one below the message box or with `/preset`. Every chat remembers its own.
"huli" is the settings as they are. Three others come with the app: "coder huli" gives short answers with code first, "senior huli"
reads, plans, tests and reports in detail, and "teacher huli" explains step by step. "senior huli" thinks longer, and its instructions take about 950 tokens of the context. "save as preset" on the
"replies" page of the settings makes a new one. Click one there to see and change all of it, or to delete it. Each is one JSON file in `~/.config/huli/presets`, which you can share:

```json
{
  "name": "strict reviewer",
  "instructions": "You review code. Name the worst problem first.",
  "thinking": "high",
  "temperature": 0.2,
  "model": "qwen"
}
```

Only the name is needed, and what a preset does not say stays as in your settings. With `model`, it is used by itself
when a model with that in its name is loaded. A preset can't change what the model is allowed to do, switch the web on,
or start a program. Still, read the instructions in one from someone else before you use it.

### Extensions

Put the folder of an extension into `~/.config/huli/extensions`, and turn it on in the settings, on the "extensions" page. It
adds an icon at the side. An extension is a program that can do everything you can do, so turn on only what you trust. Huli tells
it nothing about your chats.

An extension can also have tools for the model, such as "play" or "what plays now". Each one is off until you turn it on, on the same page,
because the model then writes to the extension, and because every tool takes some of the context. Huli asks you before the model uses
one, except in Code mode with the access "full". Tasks and helpers don't get them.

Four that are ready to use: [Huli player](https://github.com/HungLuuSB/huli-player) plays music from YouTube Music.
[Huli notes](https://github.com/HungLuuSB/huli-notes) is for your own notes: you read, write and search them, and the model finds an answer in them.
[Huli preview](https://github.com/HungLuuSB/huli-preview) shows web pages that the model writes, with a skill for business reports.
[Huli github](https://github.com/HungLuuSB/huli-github) is for projects on GitHub, and uses the program `gh`:

```sh
git clone https://github.com/HungLuuSB/huli-player ~/.config/huli/extensions/huli-player
git clone https://github.com/HungLuuSB/huli-notes ~/.config/huli/extensions/huli-notes
git clone https://github.com/HungLuuSB/huli-preview ~/.config/huli/extensions/huli-preview
git clone https://github.com/HungLuuSB/huli-github ~/.config/huli/extensions/huli-github
```

[EXTENSIONS.md](EXTENSIONS.md) shows how to write your own.

### Files and colors

| Path | Content |
|---|---|
| `~/.config/huli/config.toml` | settings |
| `~/.config/huli/theme.toml` | your colors and sizes, optional |
| `~/.config/huli/presets/` | your presets, one JSON file each |
| `~/.config/huli/extensions/` | your extensions, one folder each |
| `~/.local/share/huli/extensions/` | what each extension keeps, and its log |
| `~/.local/share/huli/chats/` | saved chats and sessions, one JSON file each |
| `~/.local/share/huli/agent/` | settings for `pi`, and its record of each session |
| `~/.local/share/huli/undo/` | the files that the model changed as they were, for undo, deleted with their session |
| `~/.local/share/huli/files/` | copies of files added to messages, deleted with their chat |
| `~/.local/share/huli/edits.json` | changes in files that are not saved yet |
| `~/.local/share/huli/server.log` | output of the server Huli started |

Pick a theme on the "look" page of the settings, and use "customize colors" there to change the colors of that
theme. The font, the size of the text and the line height are there too. To change another size, or a color in every theme, copy its line from
[assets/theme.toml](assets/theme.toml) into your own `theme.toml`. For example,
`accent = "#7fd18b"` makes the accent green everywhere.

## Development

```sh
cargo run --release       # try it without installing
cargo test                # uses a fake server
cargo test -- --ignored   # needs pi, bubblewrap, and a model server on port 8080
```

Bug reports and ideas are welcome in the [issues](https://github.com/HungLuuSB/huli/issues).
Please be kind there: the [code of conduct](CODE_OF_CONDUCT.md) says what that means.

## Support

Huli is free and open source. If it is useful to you, you can
[sponsor its development](https://github.com/sponsors/HungLuuSB). A star helps too.

## License

[MIT](LICENSE) © 2027 Luu Thai Hung ([HungLuuSB](https://github.com/HungLuuSB), hungluu344@gmail.com)

Built on [egui](https://github.com/emilk/egui), [pi](https://pi.dev) and
[RustingStrata](https://github.com/RustingStudio/RustingStrata).
The licenses of all the Rust packages in the program come with the download, in `share/licenses/huli`.
