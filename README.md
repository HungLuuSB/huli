# Huli

A small native Linux desktop app for chatting with a language model that runs on
your own computer. Written in Rust with [egui](https://github.com/emilk/egui),
without any web engine.

- Replies stream as they are written, and can be stopped
- Markdown, tables, and code blocks with syntax highlighting and a copy button
- Optional thinking, collapsed by default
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
| Esc | stop the reply |
| Ctrl+N | new chat |
| Ctrl+B | show or hide the sidebar |

## Files

| Path | Content |
|---|---|
| `~/.config/huli/config.toml` | settings |
| `~/.config/huli/theme.toml` | your colors and sizes, optional |
| `~/.local/share/huli/chats/` | saved chats, one JSON file each |
| `~/.local/share/huli/server.log` | output of the server Huli started |

To change a color, copy its line from [assets/theme.toml](assets/theme.toml) into
your own `theme.toml`. For example, `accent = "#7fd18b"` makes the accent green.

## Tests

```sh
cargo test                # uses a fake server
cargo test -- --ignored   # needs a model server on port 8080
```
