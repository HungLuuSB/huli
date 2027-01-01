"""Huli player, an extension for Huli, which is also an example for others.

Huli starts this program when it is turned on. Each line of the input is an event, such as
{"event": "click", "id": "play"}, and each line of the output is what the panel shows.

It controls every player of the desktop over MPRIS: a browser, Spotify, and others. It plays files
of yours with mpv. It has no account and no password: music of YouTube plays in your browser, where
you are signed in, and is controlled from here.
"""

import json
import os
import select
import shutil
import socket
import subprocess
import sys
import time
from pathlib import Path

DATA = Path(os.environ.get("HULI_DATA", "."))
SOUNDS = {".mp3", ".flac", ".ogg", ".opus", ".m4a", ".aac", ".wav", ".wma", ".aiff"}
MPRIS = "org.mpris.MediaPlayer2"
YOUTUBE = "https://music.youtube.com"


def say(**what):
    print(json.dumps(what), flush=True)


def readable(name):
    """Whether a name is valid text. Linux allows others for files."""
    try:
        return bool(name.encode())
    except UnicodeEncodeError:
        return False


def clock(seconds):
    return f"{int(seconds) // 60}:{int(seconds) % 60:02}"


# Players of the desktop.


def busctl(*args):
    """Calls a method on the session bus. Nothing when that fails."""
    run = ["busctl", "--user", "--json=short", "--timeout=2", "call", *args]
    try:
        out = subprocess.run(run, capture_output=True, timeout=4, check=True).stdout
        return json.loads(out)["data"] if out.strip() else []
    except (OSError, subprocess.SubprocessError, ValueError, KeyError):
        return None


def plain(value):
    """Takes the types out of an answer of busctl."""
    if isinstance(value, dict):
        if set(value) == {"type", "data"}:
            return plain(value["data"])
        return {k: plain(v) for k, v in value.items()}
    return [plain(v) for v in value] if isinstance(value, list) else value


class Desktop:
    """A player that another program offers."""

    def __init__(self, bus):
        self.bus = bus
        self.id = bus
        self.name = bus.removeprefix(MPRIS + ".").split(".")[0]
        self.state = {}

    def look(self):
        path = "/" + MPRIS.replace(".", "/")
        all = busctl(self.bus, path, "org.freedesktop.DBus.Properties", "GetAll", "s", MPRIS + ".Player")
        found = plain(all[0]) if all else None
        self.state = self.read(found) if found else {}
        return bool(self.state)

    @staticmethod
    def read(found):
        about = found.get("Metadata") or {}
        artist = about.get("xesam:artist") or []
        return {
            "playing": found.get("PlaybackStatus") == "Playing",
            "title": about.get("xesam:title") or "",
            "artist": ", ".join(artist) if isinstance(artist, list) else str(artist),
            "at": (found.get("Position") or 0) / 1e6,
            "length": (about.get("mpris:length") or 0) / 1e6,
            "track": about.get("mpris:trackid") or "",
            "volume": found.get("Volume"),
        }

    def call(self, method, *args):
        busctl(self.bus, "/" + MPRIS.replace(".", "/"), MPRIS + ".Player", method, *args)

    def toggle(self):
        self.call("PlayPause")

    def pause(self):
        self.call("Pause")

    def next(self):
        self.call("Next")

    def back(self):
        self.call("Previous")

    def seek(self, at):
        if self.state.get("track"):
            self.call("SetPosition", "ox", self.state["track"], str(int(at * 1e6)))

    def loud(self, volume):
        path = "/" + MPRIS.replace(".", "/")
        busctl(self.bus, path, "org.freedesktop.DBus.Properties", "Set", "ssv", MPRIS + ".Player", "Volume", "d", str(volume))


def desktop_players():
    names = busctl("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames")
    # playerctld only repeats another one.
    return [Desktop(n) for n in sorted(names[0]) if n.startswith(MPRIS + ".") and not n.endswith(".playerctld")] if names else []


# Files of the user.


class Mpv:
    """Plays files with mpv, which starts with the first one."""

    id = "mpv"
    name = "your music"

    def __init__(self):
        self.state = {}
        self.process = None
        self.socket = None
        self.rest = b""

    def start(self):
        if self.process and self.process.poll() is None:
            return
        address = DATA / "mpv.sock"
        address.unlink(missing_ok=True)
        run = ["mpv", "--no-config", "--load-scripts=no", "--no-video", "--no-terminal", "--idle=yes", f"--input-ipc-server={address}"]
        self.process = subprocess.Popen(run, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
        for _ in range(100):
            try:
                self.socket = socket.socket(socket.AF_UNIX)
                self.socket.settimeout(1)
                self.socket.connect(str(address))
                self.rest = b""
                return
            except OSError:
                time.sleep(0.03)
        raise OSError("mpv did not start")

    def ask(self, *command):
        """Sends a command, and returns its answer."""
        if not self.socket:
            return None
        try:
            self.socket.sendall(json.dumps({"command": command, "request_id": 7}).encode() + b"\n")
            while True:
                while b"\n" not in self.rest:
                    more = self.socket.recv(65536)
                    if not more:
                        raise OSError("mpv has ended")
                    self.rest += more
                line, self.rest = self.rest.split(b"\n", 1)
                answer = json.loads(line)
                # The others are events.
                if answer.get("request_id") == 7:
                    return answer.get("data")
        except (OSError, ValueError):
            self.socket = None
            return None

    def play(self, files):
        self.start()
        for i, file in enumerate(files):
            self.ask("loadfile", str(file), "append" if i else "replace")
        self.ask("set_property", "pause", False)

    def look(self):
        file = self.ask("get_property", "path")
        if not file:
            self.state = {}
            return False
        get = lambda name: self.ask("get_property", name)
        title = get("media-title")
        self.state = {
            "playing": get("pause") is False,
            # A file without a title has its name there.
            "title": title if title and title != Path(file).name else Path(file).stem,
            "artist": get("metadata/by-key/artist") or "",
            "at": get("time-pos") or 0,
            "length": get("duration") or 0,
            "file": file,
            "volume": (get("volume") or 0) / 100,
        }
        return True

    def toggle(self):
        self.ask("cycle", "pause")

    def pause(self):
        self.ask("set_property", "pause", True)

    def next(self):
        self.ask("playlist-next")

    def back(self):
        self.ask("playlist-prev")

    def seek(self, at):
        self.ask("seek", at, "absolute")

    def loud(self, volume):
        self.ask("set_property", "volume", volume * 100)


class Player:
    def __init__(self):
        self.mpv = Mpv()
        self.players = []
        self.chosen = None
        self.words = ""
        self.note = ""
        self.keep = DATA / "folder"
        self.folder = Path(self.keep.read_text().strip()) if self.keep.is_file() else self.music()
        self.files = []

    @staticmethod
    def music():
        try:
            out = subprocess.run(["xdg-user-dir", "MUSIC"], capture_output=True, text=True, timeout=2).stdout.strip()
        except (OSError, subprocess.SubprocessError):
            out = ""
        # Without an own folder for music, it names the home folder.
        return Path(out) if out and Path(out) != Path.home() else Path.home() / "Music"

    def find(self):
        found = []
        for folder, inner, files in os.walk(self.folder):
            inner[:] = sorted(d for d in inner if not d.startswith("."))
            found += [Path(folder) / f for f in sorted(files) if Path(f).suffix.lower() in SOUNDS and readable(f)]
            if len(found) > 5000:
                break
        self.files = found

    def fits(self, words=None):
        words = (self.words if words is None else words).lower().split()
        return [f for f in self.files if all(w in str(f.relative_to(self.folder)).lower() for w in words)]

    def look(self):
        """Finds the players, and the one to control: the chosen one, or the one that plays."""
        self.players = [p for p in [self.mpv, *desktop_players()] if p.look()]
        now = next((p for p in self.players if p.id == self.chosen), None)
        playing = next((p for p in self.players if p.state["playing"]), None)
        return now or playing or next(iter(self.players), None)

    def show(self):
        now = self.look()
        items = []
        if now:
            s = now.state
            items += [
                {"type": "text", "text": s["title"] or "no title", "style": "title"},
                {"type": "text", "text": " · ".join(filter(None, [s["artist"], now.name])), "style": "dim"},
            ]
            if s["length"] > 0:
                at = min(s["at"], s["length"])
                items.append({"type": "slider", "id": "seek", "value": at, "max": s["length"], "from": clock(at), "to": clock(s["length"])})
            items.append({"type": "row", "items": [
                {"type": "button", "id": "back", "icon": "back", "text": ""},
                {"type": "button", "id": "toggle", "icon": "pause" if s["playing"] else "play", "text": "pause" if s["playing"] else "play"},
                {"type": "button", "id": "next", "icon": "next", "text": ""},
            ]})
            if s["volume"] is not None:
                items.append({"type": "slider", "id": "volume", "value": min(s["volume"], 1), "max": 1, "from": "volume", "to": f"{round(s['volume'] * 100)}%"})
        else:
            items.append({"type": "text", "text": "nothing plays. start something in your browser or another player, or choose a file below", "style": "dim"})
        if len(self.players) > 1:
            entries = [{"id": p.id, "text": p.name, "note": "plays" if p.state["playing"] else "", "on": p is now} for p in self.players]
            items += [{"type": "line"}, {"type": "list", "id": "player", "items": entries}]
        items += [{"type": "line"}, {"type": "button", "id": "youtube", "icon": "link", "text": "YouTube Music"}, {"type": "line"}]
        if shutil.which("mpv"):
            items.append({"type": "input", "id": "search", "hint": "search, or ~/folder"})
            fits = self.fits()
            playing = self.mpv.state.get("file")
            entries = [{"id": str(f), "text": f.stem, "on": str(f) == playing} for f in fits[:200]]
            items.append({"type": "list", "id": "file", "items": entries})
            if not fits:
                items.append({"type": "text", "text": f"no music in {self.folder}" + (" with these words" if self.files else ""), "style": "dim"})
        else:
            items.append({"type": "text", "text": "install mpv to play your own files here", "style": "dim"})
        if self.note:
            items.append({"type": "text", "text": self.note, "style": "error"})
        say(show=items)

    def play(self, files):
        for p in self.players:
            if p is not self.mpv and p.state.get("playing"):
                p.pause()
        self.mpv.play(files[:200])
        self.chosen = self.mpv.id

    def search(self, words, done):
        if not words.startswith(("/", "~")):
            self.words = words
        elif done:
            folder = Path(words).expanduser()
            if folder.is_dir():
                self.folder, self.words = folder, ""
                self.keep.write_text(str(folder))
                self.find()
            else:
                self.note = f"there is no folder {folder}"

    def handle(self, event):
        kind, id, value = event.get("event"), event.get("id"), event.get("value")
        self.note = ""
        now = self.look() if kind in ("click", "change", "command") else None
        if kind == "open":
            self.find()
        elif id == "search":
            self.search(value.strip(), kind == "submit")
        elif kind == "click" and id == "youtube":
            subprocess.Popen(["xdg-open", YOUTUBE], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        elif kind == "click" and id == "player":
            self.chosen = value
        elif kind == "click" and id == "file":
            fits = self.fits()
            if Path(value) in fits:
                # And then those after it.
                self.play(fits[fits.index(Path(value)):])
        elif kind == "command" and id == "play" and value:
            self.find()
            fits = self.fits(value)
            if fits:
                self.play(fits)
            say(say=f"plays {fits[0].stem}" if fits else f"no music with “{value}” in its name")
        elif kind == "command" and not now:
            say(say="nothing plays")
        elif kind == "command" and id == "play":
            if not now.state["playing"]:
                now.toggle()
        elif kind == "command" and id == "pause":
            now.pause()
        elif now and id in ("toggle", "next", "back"):
            getattr(now, id)()
        elif now and kind == "change" and id == "seek":
            now.seek(value)
        elif now and kind == "change" and id == "volume":
            now.loud(value)


def main():
    player, opened, rest = Player(), False, b""
    while True:
        # While the panel is closed, there is nothing to do.
        ready, _, _ = select.select([0], [], [], 1 if opened else None)
        if ready:
            more = os.read(0, 65536)
            if not more:
                break
            *lines, rest = (rest + more).split(b"\n")
            for line in lines:
                event = json.loads(line)
                opened = {"open": True, "close": False}.get(event.get("event"), opened)
                try:
                    player.handle(event)
                except OSError as e:
                    player.note = str(e)
            # A player needs a moment until it says what has changed.
            time.sleep(0.1)
        if opened or ready:
            player.show()
    if player.mpv.process:
        player.mpv.process.terminate()


if __name__ == "__main__":
    sys.exit(main())
