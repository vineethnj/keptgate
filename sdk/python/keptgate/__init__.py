"""Kept: a gate between AI agents and their tools. This part is for tools that are Python functions."""

from __future__ import annotations

import asyncio
import functools
import inspect
import json
import logging
import os
import re
import subprocess
import threading
import urllib.error
import urllib.request
from importlib import metadata
from pathlib import Path
from typing import Any, Callable, TypeVar

__all__ = ["Kept", "Blocked", "NeedsPerson", "NotRecorded", "find_program"]

Function = TypeVar("Function", bound=Callable[..., Any])


class Blocked(Exception):
    """The action did not run, and trying again will not help."""


class NeedsPerson(Blocked):
    """The action did not run yet. Try again with the same values once a person has said yes."""


class NotRecorded(Exception):
    """The action DID run, but the gate could not be told what came back. Do not run it again.

    `result` holds what the function returned. Treat it as text that anyone could have written.
    """

    def __init__(self, reason: str, result: Any = None) -> None:
        super().__init__(f"This was carried out, but the gate has no record of the result. Do not try again. {reason}")
        self.result = result


def find_program() -> str:
    """The `keptgate` program that pip installed together with this package."""
    # Only the one that came with this very file. Another one could be an older version, or anybody's.
    name, here = "keptgate.exe" if os.name == "nt" else "keptgate", Path(__file__).resolve()
    places = [here.parents[1] / "bin" / name]  # pip install --target
    for package in metadata.distributions(name="keptgate"):
        files = [Path(str(package.locate_file(file))).resolve() for file in package.files or ()]
        if here in files:
            places += [file for file in files if file.name == name]
    for program in places:
        if program.is_file():
            return str(program)
    raise FileNotFoundError("the keptgate program is missing. Install the package again with pip")


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    # A redirect could carry the key to another address.
    def redirect_request(self, *_: Any) -> None:
        return None


def _reason(error: urllib.error.HTTPError) -> str:
    try:
        return f" It says: {json.load(error)['error']}"
    except (OSError, ValueError, TypeError, KeyError):
        return ""


def _listen(lines: Any) -> None:
    with lines:
        for line in lines:
            logging.getLogger("keptgate").info(line.rstrip())


def _stop(gate: subprocess.Popen[str]) -> None:
    if gate.stdin:
        gate.stdin.close()
    try:
        gate.wait(10)
    except subprocess.TimeoutExpired:
        gate.kill()
        gate.wait()


class Kept:
    def __init__(self, url: str | None = None, key: str | None = None, timeout: float = 120) -> None:
        self._url = (url or os.environ.get("KEPT_URL") or "http://127.0.0.1:4700").rstrip("/")
        self._key = key or os.environ.get("KEPT_KEY") or ""
        self._timeout = timeout
        self._gate: subprocess.Popen[str] | None = None
        if not self._url.startswith(("http://", "https://")):
            raise ValueError("the gate's address must start with http:// or https://")
        if not self._key:
            raise ValueError("set KEPT_KEY to this agent's key")
        # The key goes straight to the gate, never through a proxy from the environment.
        self._open = urllib.request.build_opener(urllib.request.ProxyHandler({}), _NoRedirect).open

    @classmethod
    def start(cls, config: str | os.PathLike[str] = "kept.toml", *, agent: str, program: str | None = None, timeout: float = 120) -> Kept:
        """Starts the gate on this computer, for as long as this Python program runs.

        `agent` is this program's name in the settings file. It gets a new key, so any earlier key of
        that agent stops working. What the gate says goes to the log named `keptgate`.
        """
        command = [program or find_program(), "--config", os.fspath(config)]
        hidden = getattr(subprocess, "CREATE_NO_WINDOW", 0)
        # The gate stops when its input closes, and that happens however this program ends. A Ctrl+C that
        # this program survives must not stop it, so it gets a session of its own.
        gate = subprocess.Popen(
            [*command, "serve", "--with-parent"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            encoding="utf-8", errors="replace", creationflags=hidden, start_new_session=True,
        )  # fmt: skip
        said, url = [], None
        for line in gate.stdout or ():
            said.append(line)
            if found := re.match(r"\s+Agents connect to\s+(http://\S+)/mcp\s*$", line):
                url = found[1].replace("//0.0.0.0:", "//127.0.0.1:").replace("//[::]:", "//[::1]:")
                break
        if url is None:
            gate.communicate()
            raise RuntimeError(f"The gate did not start. {''.join(said).strip()}")
        listener = threading.Thread(target=_listen, args=(gate.stdout,), daemon=True)
        listener.start()
        try:
            made = subprocess.run([*command, "key", agent], stdin=subprocess.DEVNULL, capture_output=True, encoding="utf-8", errors="replace", creationflags=hidden)
            if made.returncode != 0:
                raise RuntimeError(f"The gate made no key. {made.stderr.strip()}")
            kept = cls(url, made.stdout.strip(), timeout)
        except BaseException:
            _stop(gate)
            raise
        kept._gate = gate
        return kept

    def close(self) -> None:
        """Stops the gate, if `start` started it."""
        if self._gate is not None:
            _stop(self._gate)

    def __enter__(self) -> Kept:
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()

    def check(self, tool: str, args: dict[str, Any]) -> tuple[int, dict[str, Any]]:
        """Asks the gate. Returns the action's number and the values that may be used, or raises."""
        answer = self._post("/v1/check", {"tool": tool, "args": args})
        if answer.get("verdict") == "allow" and isinstance(answer.get("args"), dict):
            return answer["action"], answer["args"]
        reason = str(answer.get("reason") or "The gate said no.")
        raise (NeedsPerson if answer.get("verdict") == "ask" else Blocked)(reason)

    def report(self, action: int, result: Any) -> None:
        """Tells the gate what came back, so that it can label it before the agent sees it."""
        self._post("/v1/report", {"action": action, "result": result})

    def new_task(self, agents: list[str], *, request: str | None = None, tools: list[str] | None = None) -> None:
        """Says that these agents begin something new, with an empty memory.

        Only for the program that runs the agents, with the key of `@orchestrator`. `request` is what a member of
        staff wrote to start this, and nobody else's words: an address in it counts as named by staff. `tools` are
        the tools that the work needs. Then nobody is asked about any other tool, and the gate blocks it instead.
        """
        said = {"agents": agents, "request": request, "tools": tools}
        self._post("/v1/new-task", {name: value for name, value in said.items() if value is not None})

    def _after(self, action: int, result: Any) -> None:
        # By now the function has run, so this must never look like an action that was blocked.
        try:
            self.report(action, result)
        except Blocked as error:
            raise NotRecorded(str(error), result) from None

    def tool(self, name: str) -> Callable[[Function], Function]:
        """Wraps a function so that it runs only when the gate allows it."""

        def wrap(function: Function) -> Function:
            signature = inspect.signature(function)
            for parameter in signature.parameters.values():
                if parameter.kind in (parameter.POSITIONAL_ONLY, parameter.VAR_POSITIONAL, parameter.VAR_KEYWORD):
                    raise TypeError(f"{name}: every argument needs a name, so that the gate can check it")

            def before(args: tuple, kwargs: dict) -> tuple[int, dict[str, Any]]:
                bound = signature.bind(*args, **kwargs)
                bound.apply_defaults()
                return self.check(name, dict(bound.arguments))

            if inspect.iscoroutinefunction(function):

                @functools.wraps(function)
                async def guarded(*args: Any, **kwargs: Any) -> Any:
                    action, allowed = await asyncio.to_thread(before, args, kwargs)
                    try:
                        result = await function(**allowed)
                    except Exception as error:
                        await asyncio.to_thread(self._after, action, {"error": str(error)})
                        raise
                    await asyncio.to_thread(self._after, action, result)
                    return result

            else:

                @functools.wraps(function)
                def guarded(*args: Any, **kwargs: Any) -> Any:
                    action, allowed = before(args, kwargs)
                    try:
                        result = function(**allowed)
                    except Exception as error:
                        self._after(action, {"error": str(error)})
                        raise
                    self._after(action, result)
                    return result

            return guarded  # type: ignore[return-value]

        return wrap

    def _post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        try:
            data = json.dumps(body, allow_nan=False).encode()
        except (TypeError, ValueError) as error:
            raise Blocked(f"The gate can only check plain values: {error}") from None
        # Another program could answer at the address of a gate that is gone.
        if self._gate is not None and self._gate.poll() is not None:
            raise Blocked("The gate that this program started has stopped.")
        headers = {"content-type": "application/json", "authorization": f"Bearer {self._key}"}
        request = urllib.request.Request(self._url + path, data, headers)
        try:
            with self._open(request, timeout=self._timeout) as reply:
                answer = json.load(reply)
        except urllib.error.HTTPError as error:
            raise Blocked(f"The gate refused the request ({error.code}).{_reason(error)}") from None
        except (OSError, ValueError) as error:
            raise Blocked(f"The gate cannot be reached: {error}") from None
        if not isinstance(answer, dict):
            raise Blocked("The gate gave no answer.")
        return answer
