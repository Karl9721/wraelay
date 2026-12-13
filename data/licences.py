#!/usr/bin/env python3
"""Collects the licence texts of everything that is linked into a program.

  cargo metadata --format-version 1 --filter-platform TARGET | python3 -I data/licences.py [NAME=FILE ...] > licences/libraries.txt

NAME=FILE adds the text of something that is not a crate, such as the C library.
The same text is written once, with the names of all who use it.
"""
import json, pathlib, re, sys

WANTED = re.compile(r"^(un)?licen[cs]e|^copying|^copyright|^notice", re.I)
SKIP = {"tests", "test", "testdata", "doc", "docs", "demos", "examples", "fuzz", "benches"}
NOT_TEXT = {".rs", ".py", ".sh", ".html", ".h", ".c", ".json", ".toml", ".yml", ".spdx"}


def texts(folder, depth=3):
    """Licence files of a crate and of the C code inside it."""
    for f in sorted(folder.iterdir()):
        if f.is_dir():
            if depth > 1 and f.name.lower() not in SKIP and not f.name.startswith("."):
                yield from texts(f, depth - 1)
        elif WANTED.match(f.name) and f.suffix.lower() not in NOT_TEXT and f.stat().st_size < 100_000:
            yield f.read_text("utf-8", "replace")


meta = json.load(sys.stdin)
own = set(meta["workspace_members"])
# Only what is linked: normal dependencies, not the tools that run while building.
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
todo, linked = list(own), set()
while todo:
    i = todo.pop()
    if i in linked:
        continue
    linked.add(i)
    todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    # The C code of a library comes from crates that its build script uses.
    todo += [d["pkg"] for d in nodes[i]["deps"] if re.search(r"[-_]src\b", d["name"] + " ")]

groups, without = {}, []
packages = sorted((p for p in meta["packages"] if p["id"] in linked - own), key=lambda p: p["name"])
for p in packages:
    label = f'{p["name"]} {p["version"]}'
    found = False
    for t in texts(pathlib.Path(p["manifest_path"]).parent):
        found = True
        groups.setdefault(" ".join(t.split()), [t.strip(), []])[1].append(label)
    if not found:
        without.append((label, p.get("license"), ", ".join(p.get("authors") or []) or "its contributors", p.get("repository") or ""))
for a in sys.argv[1:]:
    name, path = a.split("=", 1)
    t = pathlib.Path(path).read_text("utf-8", "replace")
    groups.setdefault(" ".join(t.split()), [t.strip(), []])[1].append(name)

line = "=" * 78
print("This program contains the following free software. The texts of the licences are below.\n")
for p in packages:
    print(f'{p["name"]} {p["version"]}: {p.get("license") or "see below"}' + (f' ({p["repository"]})' if p.get("repository") else ""))
if without:
    print("\nThese came without a separate licence text:\n")
    for label, licence, who, where in without:
        print(f"{label}: {licence}, copyright {re.sub(r' *<[^>]*>', '', who)}")
for text, users in groups.values():
    print(f"\n{line}\n{', '.join(sorted(set(users)))}\n{line}\n\n{text}")
