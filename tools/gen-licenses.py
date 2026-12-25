#!/usr/bin/env python3
"""Write licenses/THIRD-PARTY.txt: the licences of the crates in the TV build.

Reads them from cargo's own copy of each crate. Run it after changing Cargo.lock.
"""
import json
import pathlib
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = "armv7-unknown-linux-gnueabi"
OURS = {"homecraft", "homecraft-core", "homecraft-ui"}
# Crates that ship no licence file: the standard text and who holds the copyright.
MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""

meta = json.loads(subprocess.run(
    ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET],
    cwd=ROOT, capture_output=True, text=True, check=True).stdout)
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

# What ends up in the binary: normal dependencies, all the way down.
seen, todo = set(), [i for i, p in packages.items() if p["name"] == "homecraft"]
while todo:
    i = todo.pop()
    if i in seen:
        continue
    seen.add(i)
    for d in nodes[i]["deps"]:
        if any(k["kind"] is None for k in d["dep_kinds"]):
            todo.append(d["pkg"])

texts: dict[str, list[str]] = {}
missing = []
for p in sorted((packages[i] for i in seen), key=lambda p: (p["name"], p["version"])):
    if p["name"] in OURS:
        continue
    where = pathlib.Path(p["manifest_path"]).parent
    names = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "COPYRIGHT")
    files = sorted(f for f in where.iterdir() if f.is_file() and f.name.upper().startswith(names))
    title = f"{p['name']} {p['version']} ({p['license']})"
    if not files:
        licence = p["license"] or ""
        authors = ", ".join(a.split(" <")[0] for a in p["authors"]) or f"the {p['name']} authors"
        if "MIT" in licence:
            texts.setdefault(f"Copyright (c) {authors}\n\n{MIT}", []).append(title)
        elif licence == "Apache-2.0":
            texts.setdefault("APACHE", []).append(title)
        else:
            missing.append(title)
    for f in files:
        texts.setdefault(f.read_text(encoding="utf-8", errors="replace").strip(), []).append(title)
if missing:
    raise SystemExit("no licence text for: " + ", ".join(missing))
if "APACHE" in texts:
    full = next(t for t in texts if t.startswith("Apache License") and "END OF TERMS" in t)
    texts[full] = sorted(set(texts[full]) | set(texts.pop("APACHE")))

parts = ["Homecraft includes these Rust crates, under their own licences.\n"]
for text, who in sorted(texts.items(), key=lambda t: t[1][0]):
    parts.append("=" * 78 + "\n" + "\n".join(sorted(set(who))) + "\n" + "-" * 78 + "\n" + text + "\n")
(ROOT / "licenses/THIRD-PARTY.txt").write_text("\n".join(parts), encoding="utf-8")
print(f"{len(seen) - len(OURS)} crates, {len(texts)} texts")
