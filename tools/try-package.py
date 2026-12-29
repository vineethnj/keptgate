"""Installs Kept the way a new user does, in an empty folder and without Rust, and tries it there.

    python tools/try-package.py [a wheel, or the folder with one]     without it, it builds one first

It never goes online: the wheel must work with nothing but Python.
"""

import os
import shutil
import subprocess
import sys
import tempfile
import venv
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def run(*command, **options) -> str:
    done = subprocess.run([str(part) for part in command], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace", **options)
    if done.returncode != 0:
        sys.exit(f"{command[0]} {' '.join(map(str, command[1:]))} failed:\n{done.stdout}")
    return done.stdout


def new_python(folder: Path) -> tuple[Path, Path]:
    venv.create(folder, with_pip=True)
    programs = folder / ("Scripts" if os.name == "nt" else "bin")
    return programs / ("python.exe" if os.name == "nt" else "python"), programs


def main() -> None:
    with tempfile.TemporaryDirectory(prefix="kept-package-", ignore_cleanup_errors=True) as place:
        here = Path(place)
        python, programs = new_python(here / "venv")
        offline = ["--no-index", "--no-deps", "--disable-pip-version-check"]
        if len(sys.argv) > 1:
            wheel = Path(sys.argv[1]).resolve()
            wheel = next(wheel.glob("*.whl")) if wheel.is_dir() else wheel
        else:
            run(python, "-m", "pip", "wheel", *offline, "--wheel-dir", here, ROOT / "sdk" / "python")
            wheel = next(here.glob("*.whl"))
        print(f"{wheel.name}, {wheel.stat().st_size / 1e6:.1f} MB")
        run(python, "-m", "pip", "install", *offline, wheel)

        # From here on there is no Rust, no copy of the repository, and no setting from this computer.
        system = [os.path.join(os.environ["SystemRoot"], "System32")] if os.name == "nt" else ["/usr/bin", "/bin"]
        clean = {k: v for k, v in os.environ.items() if not k.upper().startswith(("KEPT", "CARGO", "RUST", "PYTHON"))}
        clean["PATH"] = os.pathsep.join([str(programs), *system])
        work = here / "work"
        work.mkdir()
        assert shutil.which("cargo", path=clean["PATH"]) is None, "this computer has Rust in a system folder"
        program = shutil.which("keptgate", path=clean["PATH"])
        assert program, "pip did not install the program"

        version = run(program, "--version", cwd=work, env=clean).strip()
        assert run(python, "-m", "keptgate", "--version", cwd=work, env=clean).strip() == version
        run(program, "init", cwd=work, env=clean)
        assert sorted(p.name for p in work.iterdir()) == ["kept.toml", "suppliers.csv"]
        # `keptgate waiting` must never take its answers from another program.
        refused = subprocess.run([program, "waiting"], cwd=work, env=clean, input="yes\n", capture_output=True, encoding="utf-8")
        assert refused.returncode == 1 and "a person must answer" in refused.stderr, refused.stderr
        tested = run(python, "-W", "error::ResourceWarning", "-m", "unittest", "discover", "-s", ROOT / "sdk" / "python" / "tests", cwd=work, env=clean)
        # The other way to install: into a folder. It must use the program there, and there is no other now.
        run(python, "-m", "pip", "uninstall", "--yes", "keptgate")
        run(python, "-m", "pip", "install", *offline, "--target", here / "folder", wheel)
        assert run(python, "-m", "keptgate", "--version", cwd=work, env={**clean, "PYTHONPATH": str(here / "folder")}).strip() == version
        print(f"{version} works. {tested.strip().splitlines()[-3]}")


main()
