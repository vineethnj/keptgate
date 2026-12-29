"""Send an agent's own Python tools through a Kept gate. See README.md."""

from __future__ import annotations

import asyncio
import functools
import inspect
import json
import os
import urllib.error
import urllib.request
from typing import Any, Callable, TypeVar

__all__ = ["Kept", "Blocked", "NeedsPerson", "NotRecorded"]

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


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    # A redirect could carry the key to another address.
    def redirect_request(self, *_: Any) -> None:
        return None


class Kept:
    def __init__(self, url: str | None = None, key: str | None = None, timeout: float = 120) -> None:
        self._url = (url or os.environ.get("KEPT_URL") or "http://127.0.0.1:4700").rstrip("/")
        self._key = key or os.environ.get("KEPT_KEY") or ""
        self._timeout = timeout
        if not self._url.startswith(("http://", "https://")):
            raise ValueError("the gate's address must start with http:// or https://")
        if not self._key:
            raise ValueError("set KEPT_KEY to this agent's key")
        # The key goes straight to the gate, never through a proxy from the environment.
        self._open = urllib.request.build_opener(urllib.request.ProxyHandler({}), _NoRedirect).open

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
        headers = {"content-type": "application/json", "authorization": f"Bearer {self._key}"}
        request = urllib.request.Request(self._url + path, data, headers)
        try:
            with self._open(request, timeout=self._timeout) as reply:
                answer = json.load(reply)
        except urllib.error.HTTPError as error:
            raise Blocked(f"The gate refused the request ({error.code}).") from None
        except (OSError, ValueError) as error:
            raise Blocked(f"The gate cannot be reached: {error}") from None
        if not isinstance(answer, dict):
            raise Blocked("The gate gave no answer.")
        return answer
