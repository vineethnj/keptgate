# Kept

**A gate between AI agents and their tools. It stops a payment, a refund, a message or a deletion when a
stranger chose where it goes.** Fixed rules decide, not an AI model.

```sh
keptgate demo       # a pretend company, at http://localhost:4701
keptgate init       # writes kept.toml, where you describe your tools and limits
keptgate serve      # runs the gate; agents connect to it with MCP
keptgate waiting    # shows what waits for a person, and takes your yes or no
```

If the terminal does not find `keptgate`, use `python -m keptgate` instead. How to set it up, and what
it cannot do, is in the [README](https://github.com/vineethnj/keptgate#readme) and in
[LIMITS.md](https://github.com/vineethnj/keptgate/blob/main/docs/LIMITS.md). This is an early version,
and no outside security firm has checked it.

## Connect an agent with MCP

An agent that can use a web address connects to `http://127.0.0.1:4700/mcp`, with its own key. An agent
that can only start a local program gets this instead:

```json
{
  "mcpServers": {
    "kept": {
      "command": "uvx",
      "args": ["keptgate", "connect"],
      "env": { "KEPT_KEY": "THE-KEY-OF-THIS-AGENT" }
    }
  }
}
```

`uvx` comes with [uv](https://docs.astral.sh/uv/). If you installed Kept with pip, write `keptgate` as the
command and only `connect` in `args`.

`connect` only passes messages on. The gate itself must already run, with `keptgate serve`, and
`keptgate key` makes the key.

<!-- mcp-name: io.github.vineethnj/keptgate -->

## Say what a task is, and fewer questions are left

The program that runs your agents can tell the gate when something new begins. Make a key for it with
`keptgate key @orchestrator`, and keep that key away from the agents.

```python
from keptgate import Kept

Kept(key=ORCHESTRATOR_KEY).new_task(
    ["support_agent"],
    request=what_staff_typed,        # an address in it counts as named by staff. Never hand over a mail or a ticket
    tools=["mail.send"],             # a question about any other tool becomes a block
)
```

Both are optional. What they do, and what they cost, is in
[SETTINGS.md](https://github.com/vineethnj/keptgate/blob/main/docs/SETTINGS.md).

## For tools that are Python functions

If your tools are MCP servers, you do not need this part: connect the agent to the gate instead.

```python
from keptgate import Kept, Blocked, NeedsPerson, NotRecorded

kept = Kept.start(agent="payments_agent")    # starts the gate with the kept.toml in this folder

@kept.tool("bank.pay")               # the name of the tool in kept.toml
def pay(account: str, amount: float) -> dict:
    return bank.transfer(account, amount)

try:
    pay("50100311742071", 500)
except NeedsPerson as wait:          # a person must say yes first; try again later
    print(wait)
except Blocked as why:               # this will never be allowed; tell the agent, do not retry
    print(why)
except NotRecorded as late:          # the function RAN, but the gate could not be told; do not retry
    print(late, late.result)
```

The function runs only after the gate says yes, and only with the values the gate checked. If the
gate cannot be reached, the function does not run.

`Kept.start` runs the gate for as long as your program runs. It gives that agent a new key, so any
earlier key of the same agent stops working. If the gate already runs, use `Kept()`. It reads the
gate's address from `KEPT_URL` and the agent's key from `KEPT_KEY`.

**This is weaker than the gateway.** The function and its bank key are inside the agent's program. Code
in that program can call the bank without asking. Use it only where the agent cannot run code of its
own, and prefer the gateway for anything that moves money. With `Kept.start` it is weaker still, because
the gate then runs under the same user as the agent.
