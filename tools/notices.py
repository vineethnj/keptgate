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


# The systems we make programs for. Libraries for others, such as Android, are not built in.
SYSTEMS = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl", "x86_64-apple-darwin", "aarch64-apple-darwin", "x86_64-pc-windows-msvc"]
APACHE = "Used under the Apache License 2.0. Its text is in the file LICENSE that comes with keptgate."
FONT = (Path(__file__).parent.parent / "app" / "anek-OFL.txt").read_text(encoding="utf-8")
# Built in too, but not as libraries that cargo knows.
OTHERS = f"""
{'=' * 80}
Anek Latin, the typeface of the screens
OFL-1.1
https://github.com/EkType/Anek

{FONT}
{'=' * 80}
The Rust standard library
MIT OR Apache-2.0
https://github.com/rust-lang/rust

{APACHE}

{'=' * 80}
musl, in the programs for Linux
MIT
https://musl.libc.org

Copyright (c) 2005-2020 Rich Felker, et al.

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the
following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial
portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT
LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO
EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR
THE USE OR OTHER DEALINGS IN THE SOFTWARE."""


def main() -> int:
    command = ["cargo", "metadata", "--format-version", "1", "--locked", *(f"--filter-platform={system}" for system in SYSTEMS)]
    data = json.loads(subprocess.run(command, check=True, capture_output=True, encoding="utf-8").stdout)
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
        texts = [f for f in sorted(Path(p["manifest_path"]).parent.iterdir()) if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"))]
        for file in texts:
            print(f"\n--- {file.name}\n\n{file.read_text('utf-8', errors='replace').strip()}")
        if not texts and "Apache-2.0" in (p["license"] or "").replace("/", " OR ").split(" OR "):
            print(f"\n{APACHE}")
        elif not texts:
            refused.append(f"{p['name']} {p['version']} comes without its licence text")
    print(OTHERS)
    for one in refused:
        print(f"Check this licence: {one}", file=sys.stderr)
    return 1 if refused else 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
