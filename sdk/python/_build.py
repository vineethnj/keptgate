"""Packs the `keptgate` program and its Python part into one wheel. pip runs this.

It needs nothing but Python 3.11 and cargo, so building Kept downloads no build tools.

KEPTGATE_PROGRAM   a program that is already built (full path). Without it, cargo builds one.
KEPTGATE_PLATFORM  the systems that program runs on, as pip names them, if they are not this one.
"""

import base64
import hashlib
import json
import os
import platform
import re
import subprocess
import sys
import sysconfig
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def _project() -> dict:
    import tomllib  # Python 3.11

    project = tomllib.loads((HERE / "pyproject.toml").read_text("utf-8"))["project"]
    rust = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]
    if project["version"] != rust["version"]:
        raise SystemExit(f"pyproject.toml says version {project['version']}, but Cargo.toml says {rust['version']}")
    listed = json.loads((ROOT / "server.json").read_text("utf-8"))  # The entry in the MCP Registry.
    if {listed["version"], *(package["version"] for package in listed["packages"])} != {project["version"]}:
        raise SystemExit(f"server.json must say version {project['version']}, in both places")
    if f"<!-- mcp-name: {listed['name']} -->" not in (HERE / project["readme"]).read_text("utf-8"):
        raise SystemExit(f"{project['readme']} must hold the name from server.json, or the registry refuses the package")
    return project


def _program() -> Path:
    if ready := os.environ.get("KEPTGATE_PROGRAM"):
        return Path(ready)
    environment = dict(os.environ)
    if os.name == "nt":  # The program then runs on a computer without Microsoft's C++ files.
        environment["RUSTFLAGS"] = f"{environment.get('RUSTFLAGS', '')} -C target-feature=+crt-static".strip()
    command = ["cargo", "build", "--release", "--locked", "--package", "keptgate", "--bin", "keptgate"]
    try:
        done = subprocess.run([*command, "--message-format=json-render-diagnostics"], cwd=ROOT, env=environment, stdout=subprocess.PIPE, check=True)
    except FileNotFoundError:
        raise SystemExit("Building Kept from its source needs Rust: https://rustup.rs") from None
    built = [json.loads(line).get("executable") for line in done.stdout.splitlines() if line.startswith(b"{")]
    return Path([path for path in built if path][-1])


def _platform() -> str:
    # Without a name, the wheel is for the Python that builds it: pip installs no other.
    if named := os.environ.get("KEPTGATE_PLATFORM"):
        return named
    if sys.platform == "darwin":  # The oldest macOS that Rust builds for.
        return "macosx_11_0_arm64" if platform.machine() == "arm64" else "macosx_10_12_x86_64"
    return re.sub(r"[-.]", "_", sysconfig.get_platform())


def _metadata(project: dict) -> str:
    lines = ["Metadata-Version: 2.4", f"Name: {project['name']}", f"Version: {project['version']}", f"Summary: {project['description']}"]
    lines += [f"License-Expression: {project['license']}", "License-File: LICENSE", "License-File: THIRD-PARTY.txt"]
    lines += [f"Requires-Python: {project['requires-python']}"]
    lines += [f"Project-URL: {name}, {url}" for name, url in project["urls"].items()]
    lines += [f"Classifier: {name}" for name in project["classifiers"]]
    readme = (HERE / project["readme"]).read_text("utf-8")
    return "\n".join([*lines, "Description-Content-Type: text/markdown", "", readme])


def build_wheel(wheel_directory, config_settings=None, metadata_directory=None) -> str:
    project, program, tag = _project(), _program(), f"py3-none-{_platform()}"
    base = f"{project['name']}-{project['version']}"
    notices = subprocess.run([sys.executable, "-X", "utf8", "tools/notices.py"], cwd=ROOT, stdout=subprocess.PIPE, check=True).stdout
    # A wheel may name several systems, joined with dots. Its WHEEL file has a line for each of them.
    tags = "".join(f"Tag: py3-none-{system}\n" for system in _platform().split("."))
    files = {f"keptgate/{file.name}": file.read_bytes() for file in sorted((HERE / "keptgate").iterdir()) if file.suffix in (".py", ".typed")}
    files |= {
        f"{base}.data/scripts/keptgate{'.exe' if _platform().startswith('win') else ''}": program.read_bytes(),
        f"{base}.dist-info/METADATA": _metadata(project).encode(),
        f"{base}.dist-info/WHEEL": f"Wheel-Version: 1.0\nGenerator: kept\nRoot-Is-Purelib: false\n{tags}".encode(),
        f"{base}.dist-info/licenses/LICENSE": (ROOT / "LICENSE").read_bytes(),
        f"{base}.dist-info/licenses/THIRD-PARTY.txt": notices,
    }
    record = f"{base}.dist-info/RECORD"
    sums = {name: base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode() for name, data in files.items()}
    files[record] = "".join([*(f"{name},sha256={sums[name]},{len(data)}\n" for name, data in files.items() if name != record), f"{record},,\n"]).encode()
    wheel = f"{base}-{tag}.whl"
    with zipfile.ZipFile(Path(wheel_directory) / wheel, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as packed:
        for name, data in files.items():
            info = zipfile.ZipInfo(name)  # Without the time, so the same files always give the same wheel.
            info.compress_type, info.create_system = zipfile.ZIP_DEFLATED, 3
            info.external_attr = (0o100755 if "/scripts/" in name else 0o100644) << 16
            packed.writestr(info, data)
    return wheel


def build_sdist(sdist_directory, config_settings=None) -> str:
    raise SystemExit("Kept has no source package, because most of its source is Rust. Build a wheel, from a copy of the repository.")
