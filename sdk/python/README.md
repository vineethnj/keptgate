# keptgate for Python

Use this when an agent's tools are Python functions in your own program. If your tools are MCP
servers, you do not need it: connect the agent to the gate instead.

```python
from keptgate import Kept, Blocked, NeedsPerson, NotRecorded

kept = Kept()                        # reads KEPT_URL and KEPT_KEY from the environment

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

**This is weaker than the gateway.** The function and its bank key are inside the agent's program. Code
in that program can call the bank without asking. Use it only where the agent cannot run code of its
own, and prefer the gateway for anything that moves money.
