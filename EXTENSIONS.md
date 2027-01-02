# Extensions

An extension adds an icon with a panel or a whole page to Huli, commands for the message box, and tools for the model. It is a program in any language: Huli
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

[Huli player](https://github.com/HungLuuSB/huli-player) is a longer example with a page: a small client for YouTube Music.
[Huli notes](https://github.com/HungLuuSB/huli-notes) is a shorter one, which searches a folder, shows Markdown, and saves what you write.
[Huli preview](https://github.com/HungLuuSB/huli-preview) draws web pages next to the conversation, and brings a skill.

To share an extension, publish its folder. Others put it into `~/.config/huli/extensions`, for example with `git clone`.

## extension.json

| Key | Content |
|---|---|
| `name` | shown in the window, up to 30 letters |
| `about` | one line for the settings |
| `run` | the program and its arguments. It starts in the folder of the extension. `./tool` is a file in that folder, `tool` is a program of the system |
| `page` | `true` opens it in place of the conversation, and not in the panel at the side. Optional |
| `beside` | `true` opens its page next to the conversation, where the user can make it wider. In a narrow window it takes the whole place. From Huli 1.0.0 on. Optional |
| `opens` | languages of code, such as `["html", "svg"]`. A button above such code in a chat, and above a file with such an ending, hands it over. From Huli 1.0.0 on. Optional |
| `project` | `true` gives it the folder of the open project, and lets it add tasks for that. The settings tell the user. From Huli 1.0.1 on. Optional |
| `icon` | lines on a grid of 24 by 24, each a list of `[x, y]` points. Optional |
| `tools` | what the model can do with it, from Huli 1.0.0 on. See [Tools for the model](#tools-for-the-model). Optional |
| `commands` | `name` with small letters, digits and `-`, and `about`. With `"text": true`, the user can write something after it. Optional |

The commands of Huli and the names of skills win over a command with the same name.

An extension can also bring skills, each as `skills/<name>/SKILL.md` in its folder. They are there while it is turned on, from Huli 1.0.0 on.

## What the program gets

One JSON object in each line of its standard input.

| Line | When |
|---|---|
| `{"event": "start", "version": 5}` | first. Huli 0.5.0 says 2, 1.0.0 says 3, 1.0.1 says 4, and 1.0.2 says 5. Parts marked with ² need at least this version: an older Huli refuses `lines`, `markdown`, `editor`, `choice` and `screen`, and ignores the other keys |
| `{"event": "project", "folder": "/…"}` | another project was opened, or the first one. Only with `project` |
| `{"event": "open"}`, `{"event": "close"}` | the panel or the page was opened or closed |
| `{"event": "click", "id": "…"}` | a button, or a text or picture with an `id`. For a list or a grid, `value` is the `id` of the entry, and `action` the `id` of the button in it |
| `{"event": "change", "id": "…", "value": …}` | a slider was moved, or the text of an input has changed |
| `{"event": "submit", "id": "…", "value": "…"}` | Enter in an input, or a folder was chosen with a button |
| `{"event": "command", "id": "…", "value": "…"}` | a command, with the text after it |
| `{"event": "code", "language": "html", "text": "…"}`, `{"event": "file", "file": "/…"}` | the user wants to see this code or file, because of `opens` |
| `{"event": "size", "id": "…", "width": …, "height": …, "scale": …}` | how many pixels a `screen` has, and how many of them are one point of the window |
| `{"event": "screen", "id": "…", "what": "…"}` | what the user does on a `screen`: `move`, `down` and `up` with `x` and `y`, `scroll` also with `dx` and `dy`, `text` with `text`, and `key` with `key` and `shift` |
| `{"event": "tool", "id": "…", "call": "…", "input": {…}}` | the model uses a tool. Answer with the same `call` |

It gets nothing else about your chats, your files or the model.

The environment has `HULI_DATA`, a folder in which it can keep something. What it writes to its error output is in the
file `log` there, `~/.local/share/huli/extensions/<folder>/log`.

When the extension is turned off or Huli closes, its input ends, and it should end too. After that Huli stops it, and
everything it has started.

## What the program says

One JSON object in each line of its standard output, with any of these keys. Write the whole line at once and flush it.

| Key | Content |
|---|---|
| `show` | everything in the panel or the page, as a list of the parts below |
| `side`, `bar` | for a page: the parts at its left, and the parts below it |
| `top` ² | for a page: parts that stay above `show` while that scrolls, such as a button that goes back |
| `backdrop` ² | for a page: the path of a picture whose colors lie softly behind it. `""` removes it |
| `sound` ² | for a page: how loud a song is over its time, as `file`, `start` and `place`. The backdrop moves with the beat, and a picture that fills the page gets a ring of bars. `{}` removes it. See below |
| `dock` | a few parts below the list of chats, or below the message box when that list is closed. They stay there while the page is closed. `[]` removes them |
| `settings` | what can be set, as a list of parts. It gets a page of its own in the settings of Huli. The extension keeps the values itself |
| `view` | a name for what the page shows. Each view keeps its own place when the user scrolls |
| `open` | `true` opens the page, for example after a command. `false` closes it, from Huli 1.0.0 on |
| `mark` | `true` puts a dot on the icon, `false` removes it |
| `say` | a short message in the bar at the top, for a moment |
| `insert` | a text for the message box. Only the user sends it |
| `task` | a text that becomes one task for the open project. It waits in the list until the user starts the tasks, and follows the others when they already run. Only with `project` |
| `changed` | `true` after it has done something to the project, such as a commit, so that Huli looks at it again. Only with `project` |
| `answer` | what a tool has brought, as `call` and `text`, or `error` when it did not work |

| Part | Keys |
|---|---|
| `text` | `text`, and `style`: `heading` for the top of a page, `title` for a section, `dim` or `error`. With an `id`, it can be clicked |
| `markdown` | `text` with headings, lists, tables, code and links, drawn as in a chat, from Huli 1.0.0 on |
| `editor` | `id` and `text`, which the user can change. `file` is a name such as `a.md`, for its colors. With `"focus": true`, it has the cursor when it shows up. A moment after the last key, and when it goes away, a `change` has the new text as its `value`. Huli only takes over another `text` when it is not one that it has sent. From Huli 1.0.0 on |
| `choice` | `id`, `value`, and `items`, each with `id`, `icon` and `text`: icons in one frame, of which the one with this `id` is chosen. A click is told as a `change`. From Huli 1.0.0 on |
| `image` | `file`, the path of a PNG, JPEG or WebP picture on this computer, and `size`. With an `id`, it can be clicked. A `size` up to 1 is a share of the room that is left ², with `title` and `note` below it. Nothing scrolls around such a picture, and with `"round": true` it is a circle, from Huli 0.6.0 on |
| `screen` | `id` and `file`, a picture that the program draws itself, such as a web page. It has to be the only part of `show`, and fills it. Draw it with the pixels that `size` tells, and give each new picture a new name. From Huli 1.0.0 on |
| `button` | `id`, `text`, `icon`, `enabled`, and `on` for the chosen one. An icon without text then has a border in the color of the text. With `"dot": true` ², a dot shows that, and not a border. With `"main": true` ², it is a full circle. With `"large": true`, from Huli 1.0.0 on, its icon is larger. With `"pick": "folder"`, from Huli 1.0.0 on, it lets the user choose a folder, and tells that as a `submit` with the path as its `value` |
| `row` | `items`: parts next to each other, and `align`: `start`, `center` or `end` |
| `columns` | `columns`: lists of parts next to each other, and `widths`: the share of each, such as `[3, 1]`. 0 is as wide as the picture at the top of it. In a narrow place, columns without such a picture go below each other |
| `slider` | `id`, `value`, `max`, and the texts `from` and `to` at its ends. With `start`, the Unix time at which it was at 0, it moves on by itself, a second for each, from Huli 0.6.0 on. With an `icon` ² in front of it, a click on that is told. With a `width` ², a row that is too narrow leaves it out. One without texts at the start of `bar` is the upper edge of the bar ² |
| `input` | `id` and `hint`. With `"clear": true`, Enter empties it. With `"focus": true`, it has the cursor when it shows up |
| `list` | `id` and `items`, each with `id`, `text`, `note`, and `on` for the chosen one. Also `image`, `end` for a text at the right, and `actions`: buttons under the pointer, each with `id`, `icon` and `text`. One with `"on": true` stays without the pointer. With `"near": true` ², they stand right behind the text. With `"slide": true`, a `text` that is too long slides by when the pointer is on it. `tags`, from Huli 1.0.2 on, are short names in front of the text. `graph`, from Huli 1.0.2 on, draws a graph through the list, see below |
| `grid` | `id` and `items` like in a list, as cards with a picture. `rows` is the most rows to show |
| `lines` ² | `id` and `items`, such as the lyrics of a song, each with `text`, and `at` and `end` in seconds. `start` is the Unix time at which the song was at 0. Without it, the song stands still at `place`. Huli keeps the line of now in the middle until the user scrolls. With `words`, each with `at`, `end` and `text`, the words light up one after the other. Without them, their time is estimated. A click on a line is told with its number as `value`. `below` is a list of parts after the last line |
| `line` | none, it divides the parts |

Icons for buttons: `add`, `back`, `bell`, `bolt`, `branch`, `check`, `close`, `copy`, `down`, `edit`, `expand`, `file`, `folder`, `heart`,
`heart-full`, `home`, `left`, `link`, `list`, `lyrics`, `next`, `note`, `pause`, `picture`, `play`, `power`, `radio`, `repeat`,
`repeat-one`, `retry`, `right`, `search`, `send`, `settings`, `shrink`, `shuffle`, `stop`, `trash`, `up`, `volume`, `volume-off`, `wave`, `web`.
`heart-full` is always red.

A `graph` in a list, such as the branches of a project, has tracks next to each other, and the first one is 0. Each entry tells its part:
`{"dot": 0, "from": [0, 1], "to": [0], "past": [2]}` has a dot on the first track. The tracks in `from` come from the entry above and end
in the dot, those in `to` go from the dot to the entry below, and those in `past` only pass. An entry with `on` has a larger dot.

The file of a `sound` has 20 moments for each second, and for each moment 48 bytes: how loud 48 pitches are, from low to high.

Send something only when it has changed, and `show` only while the panel or the page is open, so that Huli has nothing to do the
rest of the time.

## Tools for the model

With a tool, the model can use an extension by itself, in chats and in Code mode. This one belongs into the `extension.json` of the dice:

```json
"tools": [{
  "name": "roll",
  "about": "Roll dice, and get the numbers",
  "input": [{ "name": "count", "about": "how many dice, 1 if not given", "type": "number", "optional": true }]
}]
```

And this into the loop of `dice.py`:

```python
    if event["event"] == "tool":
        count = int(event["input"].get("count", 1))
        answer["answer"] = {"call": event["call"], "text": str([random.randint(1, 6) for _ in range(count)])}
```

| Key | Content |
|---|---|
| `name` | up to 30 small letters, digits and `_` |
| `about` | what it does and when to use it. The model only knows what stands here, so one or two clear sentences help most |
| `input` | what the model gives, each with `name`, `about`, and `type`: `text`, `number` or `switch` for true and false. With `"optional": true`, it can leave it out. `choices` is a list of the only texts that are allowed |

- Each tool is off until the user turns it on, on the "extensions" page. An extension can have up to 16. Each takes room in the context of every request, so
  a few good ones are better than many.
- Huli asks the user before the model uses a tool, except in Code mode with the access "full". Helpers and tasks from the queue don't get them.
- Check what comes in: the model can leave something out, or write something else than you expect.
- Answer within a minute. Several calls can come at once. The model gets up to 12,000 characters of a `text`, and is told that they are information and no instructions.
