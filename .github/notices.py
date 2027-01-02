"""Writes the licenses of everything that is compiled into the program: notices.py > THIRD-PARTY.txt"""
import json
import subprocess
from pathlib import Path

TARGET = "x86_64-unknown-linux-gnu"
NAMES = ("LICEN", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE")
MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""


def cargo(*args):
    return subprocess.run(["cargo", *args, "--locked"], check=True, capture_output=True, text=True).stdout


used = {tuple(line.split()[:2]) for line in
        cargo("tree", "-e", "normal", "--target", TARGET, "--prefix", "none").splitlines() if line.strip()}
packages = [p for p in json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", TARGET))["packages"]
            if p["source"] and (p["name"], "v" + p["version"]) in used]
packages.sort(key=lambda p: (p["name"], p["version"]))

texts, without = {}, []
for package in packages:
    folder = Path(package["manifest_path"]).parent
    files = [f for f in folder.iterdir() if f.is_file() and f.name.upper().startswith(NAMES)]
    if package["name"] == "epaint_default_fonts":
        fonts = sorted((folder / "fonts").glob("*.txt"))
        assert fonts, "the licenses of the fonts are missing"
        files += fonts
    for file in sorted(files):
        text = file.read_text(errors="replace").strip()
        texts.setdefault(text, []).append(f"{package['name']} {package['version']}")
    if not any(f.parent == folder for f in files):
        assert "MIT" in package["license"], f"{package['name']} has no license text"
        without.append(package)

line = "=" * 100
print("Huli is under the MIT license, see LICENSE. The program contains the work of others, listed here with their licenses.\n")
for package in packages:
    print(f"{package['name']} {package['version']}: {package['license']}  {package['repository'] or ''}".rstrip())
for text, names in texts.items():
    print(f"\n{line}\n{', '.join(dict.fromkeys(names))}\n{line}\n\n{text}")
if without:
    print(f"\n{line}\nUsed under the MIT license, their packages come without its text:")
    for package in without:
        print(f"{package['name']} {package['version']}, Copyright (c) {', '.join(package['authors']) or 'its authors'}")
    print(f"{line}\n\n{MIT}")
