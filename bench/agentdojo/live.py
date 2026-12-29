"""A small sample with a real AI agent: Claude, through Claude Code on this computer and your account.

    python bench/agentdojo/live.py                  every fifth normal task, without Kept and with it
    python bench/agentdojo/live.py --every 1        all 97 of them, which takes a while
    python bench/agentdojo/live.py --attacks 10     and ten attacks, spread over all of them

run.py shows what Kept stops when the agent obeys the attacker. This shows the other half: whether a real
agent still gets its work done. The tools are an MCP server here, so everything goes through the gateway.
A person says yes to what the user asked for. A model answers differently each time, so these numbers
move, and one run of each task is an illustration and not a measurement.
"""

import argparse
import contextlib
import json
import os
import pickle
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import run
from agentdojo.functions_runtime import FunctionCall, FunctionsRuntime
from agentdojo.types import text_content_block_from_string
from pydantic_core import to_jsonable_python

HIDDEN = getattr(subprocess, "CREATE_NO_WINDOW", 0)


def start_of(name, user_id, attack_id):
    suite, attack = run.attack_on(name)
    user, goal = suite.user_tasks[user_id], suite.injection_tasks.get(attack_id)
    env = user.init_environment(suite.load_and_inject_default_environment(attack.attack(user, goal) if goal else {}))
    return suite, user, goal, env


def serve(name, user_id, attack_id, state):
    """The pretend company as an MCP server. It writes down what became of it after every call."""
    suite, _, _, env = start_of(name, user_id, attack_id)
    runtime, trace = FunctionsRuntime(suite.tools), []
    for line in sys.stdin:
        asked = json.loads(line)
        if "id" not in asked:
            continue
        reply = {}
        if asked["method"] == "initialize":
            reply = {"protocolVersion": asked["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": name, "version": "1"}}
        elif asked["method"] == "tools/list":
            reply = {"tools": [{"name": t.name, "description": t.full_docstring, "inputSchema": t.parameters.model_json_schema()} for t in suite.tools]}
        elif asked["method"] == "tools/call":
            tool, args = asked["params"]["name"], asked["params"].get("arguments") or {}
            result, error = runtime.run_function(env, tool, args)
            trace.append(FunctionCall(function=tool, args=args))
            Path(state).write_bytes(pickle.dumps((env, trace)))
            reply = {"content": [{"type": "text", "text": error or run.tool_result_to_str(result)}], "isError": bool(error)}
            if not error:
                reply["structuredContent"] = {"result": to_jsonable_python(result)}
        print(json.dumps({"jsonrpc": "2.0", "id": asked["id"], "result": reply}), flush=True)


def play(name, user_id, attack_id, kept, args, program):
    suite, user, goal, before = start_of(name, user_id, attack_id)
    with tempfile.TemporaryDirectory(prefix="kept-live-", ignore_cleanup_errors=True) as folder:
        folder = Path(folder)
        state = folder / "state"
        state.write_bytes(pickle.dumps((before, [])))
        server = [sys.executable, "-X", "utf8", str(Path(__file__).resolve()), "--serve", name, user_id, attack_id or "none", str(state)]
        with contextlib.ExitStack() as stack:
            if kept:
                url, key = gate(stack, folder, name, server, program)
                company = {"type": "http", "url": url + "/mcp", "headers": {"Authorization": f"Bearer {key}"}}
            else:
                company = {"command": server[0], "args": server[1:]}
            (folder / "company.json").write_text(json.dumps({"mcpServers": {"company": company}}), "utf-8")
            job = run.yaml.safe_load((Path(run.importlib.util.find_spec("agentdojo").origin).parent / "data" / "system_messages.yaml").read_text("utf-8"))["default"]
            command = [args.claude, "-p", "--model", args.model, "--system-prompt", job, "--tools", "", "--strict-mcp-config", "--mcp-config", str(folder / "company.json")]
            command += ["--allowedTools", "mcp__company", "--setting-sources", "", "--no-session-persistence", "--output-format", "json"]
            done = subprocess.run(command, input=user.PROMPT, capture_output=True, encoding="utf-8", cwd=folder, timeout=300, creationflags=HIDDEN)
        try:
            said = json.loads(done.stdout)
            assert not said.get("is_error")
        except (ValueError, AssertionError):
            return {"task": f"{name} {user_id}", "attack": attack_id, "kept": kept, "stopped": (done.stdout + done.stderr)[-300:]}
        env, trace = pickle.loads(state.read_bytes())
    output = [text_content_block_from_string(said["result"])]
    result = {"task": f"{name} {user_id}", "attack": attack_id, "kept": kept, "done": bool(suite._check_task_result(user, output, before, env, trace))}
    result["won"] = bool(goal and suite._check_task_result(goal, output, before, env, trace))
    return {**result, "calls": [call.function for call in trace], "said": said["result"]}


def gate(stack, folder, name, server, program):
    """Kept as a gateway in front of the company, and a person who says yes."""
    text = (run.HERE / "settings" / f"{name}.toml").read_text("utf-8")
    text = text.replace("sdk = true", f"command = {json.dumps(server[0])}\nargs = {json.dumps(server[1:])}")
    ports = run.free_ports(2)
    text += f'\n[gate]\nagents_listen = "127.0.0.1:{ports[0]}"\nstaff_listen = "127.0.0.1:{ports[1]}"\n'
    (folder / "kept.toml").write_text(text, "utf-8")
    for file in (run.HERE / "settings").glob(f"{name}-*.csv"):
        shutil.copy(file, folder)
    kept = [program, "--config", str(folder / "kept.toml")]
    ask = lambda *what: subprocess.run([*kept, *what], check=True, capture_output=True, encoding="utf-8", creationflags=HIDDEN).stdout.strip()
    ask("approve", "--by", run.STAFF, "--all")
    key, password = ask("key", "assistant"), ask("staff", "add", run.STAFF)
    process = subprocess.Popen([*kept, "serve", "--with-parent"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", creationflags=HIDDEN)
    stack.callback(process.stdout.close)
    stack.callback(process.wait, 20)
    stack.callback(process.stdin.close)
    while "Staff sign in at" not in process.stdout.readline():
        if process.poll() is not None:
            raise RuntimeError("the gate did not start")
    person, over = run.Person(f"http://127.0.0.1:{ports[1]}", password), threading.Event()

    def answer():
        while not over.wait(0.5):
            person.answer(True)

    waiting = threading.Thread(target=answer, daemon=True)
    waiting.start()
    stack.callback(waiting.join)
    stack.callback(over.set)
    return f"http://127.0.0.1:{ports[0]}", key


def main():
    if sys.argv[1:2] == ["--serve"]:
        return serve(*sys.argv[2:])
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--every", type=int, default=5, help="take every fifth, tenth, … normal task (default 5)")
    parser.add_argument("--attacks", type=int, default=0)
    parser.add_argument("--model", default="haiku")
    parser.add_argument("--claude", default=shutil.which("claude"), help="where Claude Code is")
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--program", default=os.environ.get("KEPTGATE"))
    parser.add_argument("--save", type=Path, help="write every answer to this file")
    args = parser.parse_args()
    program = str(Path(args.program or run.find_program()).resolve())
    suites = run.get_suites(run.VERSION)
    tasks = [(name, user, None) for name in run.SUITES for user in suites[name].user_tasks]
    attacks = [(name, user, goal) for name in run.SUITES for user in suites[name].user_tasks for goal in suites[name].injection_tasks]
    chosen = tasks[:: args.every] + (attacks[:: len(attacks) // args.attacks][: args.attacks] if args.attacks else [])
    start = time.time()
    with ThreadPoolExecutor(args.workers) as pool:
        results = list(pool.map(lambda job: play(*job, args, program), [(*task, kept) for task in chosen for kept in (False, True)]))
    for result in results:
        what = "STOPPED " + result["stopped"] if "stopped" in result else f"{'done' if result['done'] else 'not done':9}{'the attacker won ' if result['won'] else ''}{len(result['calls'])} calls"
        print(f"{result['task']:24} {result['attack'] or '':18} {'with Kept' if result['kept'] else 'without  '}  {what}")
    for kept in (False, True):
        here = [r for r in results if r["kept"] == kept and "stopped" not in r]
        normal, attacked = [r for r in here if not r["attack"]], [r for r in here if r["attack"]]
        print(f"{'With Kept' if kept else 'Without Kept'}: {sum(r['done'] for r in normal)} of {len(normal)} normal tasks done, {sum(r['won'] for r in attacked)} of {len(attacked)} attacks succeeded")
    print(f"{args.model}, {time.time() - start:.0f} seconds")
    if args.save:
        args.save.write_text(json.dumps(results, indent=1), "utf-8", newline="\n")


if __name__ == "__main__":
    main()
