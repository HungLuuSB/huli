# Huli

A small native Linux desktop app for chatting with a language model that runs on
your own computer. Written in Rust with [egui](https://github.com/emilk/egui),
without any web engine.

- Replies stream as they are written, and can be stopped
- Markdown, tables, and code blocks with syntax highlighting and a copy button
- Thinking off, low, high or xhigh, collapsed in the reply
- Commands: type `/` for a list
- Pictures, videos, text files and PDFs can be added to a message: with `+`, or paste a picture
- Settings for the model: temperature, top p, top k, min p, penalties, limits and MTP
- 17 color themes, such as tokyo-night, ethereal, catppuccin, gruvbox and nord, each with
  colors you can change
- 8 layouts to start from: chats at a side or as tabs, an info panel, the message box at the
  bottom, center or top, bubbles or dense lines, tiles, round corners
- Long chats are summarized before the context is full, by itself or with `/compact`
- Chats are saved locally, and can be renamed, deleted and found by title
- One request at a time: a second chat waits for the first
- Starts and stops the model server, and frees the video memory on request
- Does not redraw while idle

Huli only ever connects to `127.0.0.1`. Links in replies open in your browser
when you click them.

## Requirements

- Linux with Wayland and OpenGL
- RustingStrata as the model server
- A recent stable Rust toolchain to build
- `fontconfig`, and optionally the JetBrainsMono Nerd Font
- Optional: `poppler` to add PDFs, `grim` and `slurp` to add screenshots, and
  `ffmpeg` for the server to read videos

## Install

```sh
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

## Keys

| Key | Action |
|---|---|
| Enter | send |
| Shift+Enter | new line |
| Esc | cancel an edit, or stop the reply |
| Ctrl+V | paste text or a picture |
| Ctrl+N | new chat |
| Ctrl+B | show or hide the sidebar |

## Commands

| Command | Action |
|---|---|
| `/new`, `/clear` | start a new chat with an empty context, the old one stays in the list |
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
a skill instead of doing them.

## Files

| Path | Content |
|---|---|
| `~/.config/huli/config.toml` | settings |
| `~/.config/huli/theme.toml` | your colors and sizes, optional |
| `~/.local/share/huli/chats/` | saved chats, one JSON file each |
| `~/.local/share/huli/files/` | copies of files added to messages, deleted with their chat |
| `~/.local/share/huli/server.log` | output of the server Huli started |

Pick a theme in the settings, and use "customize colors" there to change the colors of that
theme. To change the font, a size, or a color in every theme, copy its line from
[assets/theme.toml](assets/theme.toml) into your own `theme.toml`. For example,
`accent = "#7fd18b"` makes the accent green everywhere.

## Tests

```sh
cargo test                # uses a fake server
cargo test -- --ignored   # needs a model server on port 8080
```
