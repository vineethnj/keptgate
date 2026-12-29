"""`python -m keptgate` runs the program, for when the terminal does not find `keptgate` by itself."""

import os
import subprocess
import sys

from keptgate import find_program


def main() -> int:
    command = [find_program(), *sys.argv[1:]]
    if os.name != "nt":
        os.execv(command[0], command)
    program = subprocess.Popen(command)
    while True:
        try:
            return program.wait()
        except KeyboardInterrupt:
            pass  # The program got it too, and is stopping.


sys.exit(main())
