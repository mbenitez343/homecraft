#!/usr/bin/env python3
"""Build data/categories.json from a checkout of webosbrew/apps-repo.

Its published apps.json has the category too. This file is for sources that offer
one of those apps without it.
Usage: tools/gen-categories.py <apps-repo checkout>
"""
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
if len(sys.argv) != 2:
    raise SystemExit(__doc__)
known = set(re.findall(r'^\s+"([a-z]+)" => Category::', (ROOT / "crates/core/src/category.rs").read_text(), re.M))
out = {}
for yml in sorted(pathlib.Path(sys.argv[1], "packages").glob("*.yml")):
    m = re.search(r"^category:\s*[\"']?([\w-]+)", yml.read_text(encoding="utf-8"), re.M)
    if m:
        out[yml.stem] = m.group(1)
if not out:
    raise SystemExit("no packages with a category there: nothing written")
if new := set(out.values()) - known:
    raise SystemExit(f"categories Homecraft does not know: {', '.join(sorted(new))}. Add them to category.rs first")
text = json.dumps(out, indent=1, sort_keys=True) + "\n"
(ROOT / "data/categories.json").write_text(text, encoding="utf-8")
print(f"{len(out)} apps")
