# Extensions

An extension adds an icon with a panel to Huli, and commands for the message box. It is a program in any language: Huli
tells it what you do, and it tells Huli what to show. Huli draws everything itself, so an extension looks like the rest of
the window in every theme.

Extensions are off until you turn them on in the settings, on the "extensions" page. An extension is a program that can do
everything you can do. Turn on only what you trust.

## A first one

Make a folder `~/.config/huli/extensions/dice` with two files.

`extension.json`

```json
{
  "name": "dice",
  "about": "rolls a die",
  "icon": [[[4, 4], [20, 4], [20, 20], [4, 20], [4, 4]], [[11, 12], [13, 12]]],
  "run": ["python3", "dice.py"],
  "commands": [{ "name": "roll", "about": "roll the die, and write the number into the message" }]
}
```

`dice.py`

```python
import json, random, sys

number = None

for line in sys.stdin:
    event = json.loads(line)
    answer = {}
    if event.get("id") == "roll":
        number = random.randint(1, 6)
        if event["event"] == "command":
            answer["insert"] = f"I rolled {number}. "
    answer["show"] = [
        {"type": "text", "text": str(number or "not rolled yet"), "style": "title"},
        {"type": "button", "id": "roll", "text": "roll", "icon": "retry"},
    ]
    print(json.dumps(answer), flush=True)
```

It shows up on the "extensions" page right away. When you change `extension.json`, Huli starts the program again. After a
change in the program itself, turn the extension off and on.

[Huli player](assets/extensions/huli-player), which comes with Huli, is a longer example.

To share an extension, publish its folder. Others put it into `~/.config/huli/extensions`, for example with `git clone`. A
folder with the name of a built-in extension takes its place.

## extension.json

| Key | Content |
|---|---|
| `name` | shown in the window, up to 30 letters |
| `about` | one line for the settings |
| `run` | the program and its arguments. It starts in the folder of the extension. `./tool` is a file in that folder, `tool` is a program of the system |
| `icon` | lines on a grid of 24 by 24, each a list of `[x, y]` points. Optional |
| `commands` | `name` with small letters, digits and `-`, and `about`. With `"text": true`, the user can write something after it. Optional |

The commands of Huli and the names of skills win over a command with the same name.

## What the program gets

One JSON object in each line of its standard input.

| Line | When |
|---|---|
| `{"event": "start", "version": 1}` | first |
| `{"event": "open"}`, `{"event": "close"}` | the panel was opened or closed |
| `{"event": "click", "id": "…"}` | a button. For a list, `value` is the `id` of the entry |
| `{"event": "change", "id": "…", "value": …}` | a slider was moved, or the text of an input has changed |
| `{"event": "submit", "id": "…", "value": "…"}` | Enter in an input |
| `{"event": "command", "id": "…", "value": "…"}` | a command, with the text after it |

It gets nothing about your chats, your files or the model.

The environment has `HULI_DATA`, a folder in which it can keep something. What it writes to its error output is in the
file `log` there, `~/.local/share/huli/extensions/<folder>/log`.

When the extension is turned off or Huli closes, its input ends, and it should end too. After that Huli stops it, and
everything it has started.

## What the program says

One JSON object in each line of its standard output, with any of these keys. Write the whole line at once and flush it.

| Key | Content |
|---|---|
| `show` | everything in the panel, as a list of the parts below |
| `mark` | `true` puts a dot on the icon, `false` removes it |
| `say` | a short message in the bar at the top, for a moment |
| `insert` | a text for the message box. Only the user sends it |

| Part | Keys |
|---|---|
| `text` | `text`, and `style`: `title`, `dim` or `error` |
| `button` | `id`, `text`, `icon`, and `enabled` |
| `row` | `items`: parts next to each other |
| `slider` | `id`, `value`, `max`, and the texts `from` and `to` below its ends |
| `input` | `id` and `hint` |
| `list` | `id` and `items`, each with `id`, `text`, `note`, and `on` for the chosen one |
| `line` | none, it divides the parts |

Icons for buttons: `add`, `back`, `bell`, `bolt`, `check`, `close`, `copy`, `down`, `edit`, `file`, `folder`, `link`, `next`,
`pause`, `play`, `power`, `retry`, `right`, `send`, `settings`, `stop`, `trash`.

Send `show` only while the panel is open, and when something has changed, so that Huli has nothing to do the rest of the time.
