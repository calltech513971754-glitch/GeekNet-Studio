#!/usr/bin/env python3
"""Writes the second half of web/licenses.txt: the libraries inside the program, and their licences.

    python3 licenses.py            after a library was added, removed or updated
    python3 licenses.py --check    fails when the file does not fit Cargo.lock

The first half is written by hand: the font, the icons, and what is not a library of Rust. This runs on Ubuntu, which has the common licences."""
import json
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
FILE = HERE / "web/licenses.txt"
COMMON = Path("/usr/share/common-licenses")
SYSTEMS = ["x86_64-unknown-linux-gnu", "x86_64-apple-darwin", "aarch64-apple-darwin", "x86_64-pc-windows-msvc"]
MARK = "The libraries inside the program\n"
ABOUT = MARK + """
Each can be fetched as source from https://crates.io/crates/NAME/VERSION and from its own address below. The source of
the program itself, with the exact versions and the way to build it again with others, is in the folder
recording-studio of https://github.com/calltech513971754-glitch/GeekNet-Studio

The sound of exported MP3 files is made by LAME, https://lame.sourceforge.io, which mp3lame-sys brings along. LAME and
the two libraries around it are covered by the GNU Lesser General Public License. Everybody may change them and build
the program again with what was changed.

The standard library of Rust, https://github.com/rust-lang/rust, is inside as well: MIT OR Apache-2.0, Copyright (c) The
Rust Project Developers.
"""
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


def libraries():
    """What is linked into the program on any system: not what only builds or tests it."""
    found = {}
    for system in SYSTEMS:
        told = json.loads(subprocess.run(["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", system],
                                         cwd=HERE, check=True, stdout=subprocess.PIPE).stdout)
        packages = {package["id"]: package for package in told["packages"]}
        needs = {node["id"]: [dep["pkg"] for dep in node["deps"] if any(kind["kind"] is None for kind in dep["dep_kinds"])]
                 for node in told["resolve"]["nodes"]}
        # Anew for every system: a library that Linux needs as well may need others on a Mac.
        here = [told["resolve"]["root"]]
        for user in here:
            here += [package for package in dict.fromkeys(needs[user]) if package not in here and "proc-macro" not in packages[package]["targets"][0]["kind"]]
        found.update((package, packages[package]) for package in here[1:])
    return sorted(found.values(), key=lambda package: (package["name"], package["version"]))


def texts(package):
    """The licence texts that come with a library. Where one may be chosen, MIT is."""
    folder = Path(package["manifest_path"]).parent
    files = sorted(path for path in folder.iterdir()
                   if path.is_file() and re.match(r"(licen[cs]e|copying|notice|copyright|unlicense)", path.name, re.I))
    if "MIT" in package["license"] and " AND " not in package["license"]:
        chosen = [path for path in files if re.search(r"mit", path.name, re.I)] or [
            path for path in files if "Permission is hereby granted" in path.read_text("utf-8", "replace")]
        if chosen or not files:
            files = chosen
    found = [path.read_text("utf-8", "replace") for path in files]
    if package["name"] == "mp3lame-sys":
        found += [(folder / "lame" / name).read_text("utf-8", "replace") for name in ("LICENSE", "COPYING")]
        found.append((COMMON / "GPL-3").read_text())
    if not found:
        people = ", ".join(re.sub(r" *<.*?>", "", name) for name in package["authors"]) or f"the {package['name']} authors"
        found = [f"Copyright (c) {people}\n\n{MIT}" if "MIT" in package["license"] else (COMMON / package["license"]).read_text()]
    return found


def written():
    told = libraries()
    lines, same = [], {}
    for package in told:
        name = f"{package['name']} {package['version']}"
        lines.append(f"{name} | {package['license']} | {package['repository'] or package['homepage'] or 'https://crates.io/crates/' + package['name']}")
        for text in texts(package):
            text = "\n".join(line.rstrip() for line in text.replace("\r\n", "\n").replace("\f", "\n").strip("\n").split("\n"))
            same.setdefault(" ".join(text.split()), (text, []))[1].append(name)
    parts = [f"{', '.join(names)}\n\n{text}\n" for text, names in same.values()]
    return "\n".join([ABOUT, *lines, "", "-" * 40, ""]) + f"\n{'-' * 40}\n\n".join(parts)


before = FILE.read_text("utf-8")
after = before.partition(MARK)[0] + written()
if "--check" in sys.argv:
    sys.exit(None if after == before else "web/licenses.txt does not fit Cargo.lock: python3 licenses.py")
FILE.write_text(after, "utf-8")
