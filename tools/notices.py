"""Collects the licences of every library that is built into keptgate.

    python tools/notices.py > THIRD-PARTY.txt

The release archives hold the result, because those licences ask for it.
"""

import json
import subprocess
import sys
from pathlib import Path

ALLOWED = {"MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "0BSD", "CC0-1.0", "MIT-0",
           "Unicode-3.0", "Unlicense", "BSL-1.0", "CDLA-Permissive-2.0", "Apache-2.0 WITH LLVM-exception"}


def allowed(expression: str) -> bool:
    """True if we may use a library with this licence. `A OR B` needs one of them, `A AND B` needs both."""
    text = expression.replace("/", " OR ").strip()
    depth, parts = 0, {" OR ": [0], " AND ": [0]}
    for i, c in enumerate(text):
        depth += (c == "(") - (c == ")")
        for word, cuts in parts.items():
            if depth == 0 and text.startswith(word, i):
                cuts += [i, i + len(word)]
    for word, test in ((" OR ", any), (" AND ", all)):
        cuts = parts[word] + [len(text)]
        if len(cuts) > 2:
            return test(allowed(text[a:b]) for a, b in zip(cuts[::2], cuts[1::2]))
    return allowed(text[1:-1]) if text.startswith("(") else text in ALLOWED


def main() -> int:
    data = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked"], check=True, capture_output=True, encoding="utf-8").stdout)
    packages = {p["id"]: p for p in data["packages"]}
    links = {n["id"]: [d["pkg"] for d in n["deps"] if any(k["kind"] is None for k in d["dep_kinds"])] for n in data["resolve"]["nodes"]}
    todo, seen = [i for i, p in packages.items() if p["name"] == "keptgate"], set()
    while todo:
        if (one := todo.pop()) not in seen:
            seen.add(one)
            todo += links[one]
    refused = []
    print("keptgate is built with these libraries. Each one keeps its own licence.")
    for p in sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: (p["name"], p["version"])):
        if not allowed(p["license"] or ""):
            refused.append(f"{p['name']} {p['version']}: {p['license']}")
        print(f"\n{'=' * 80}\n{p['name']} {p['version']}\n{p['license']}\n{p['repository'] or ''}")
        for file in sorted(Path(p["manifest_path"]).parent.iterdir()):
            if file.is_file() and file.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")):
                print(f"\n--- {file.name}\n\n{file.read_text('utf-8', errors='replace').strip()}")
    for one in refused:
        print(f"Check this licence: {one}", file=sys.stderr)
    return 1 if refused else 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
