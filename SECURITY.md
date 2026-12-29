# Security

**Found a way around the gate? Please report it privately**, with GitHub's "Report a vulnerability"
button on the Security tab. Do not open a public issue for it.

Tell us what an attacker controls, what they get, and how to repeat it. A script in the format of
[`attacks/`](attacks/) is the clearest report there is: it plays against the real gate, and it
becomes a test once the hole is closed.

We count these as security problems:

- an action that runs although [the spec](docs/SPEC.md) says it must be blocked, or must wait
- an agent that can read the log, the staff screens, another agent's key or customer data in the
  gate's own file
- a promise that shows **Holding** when the gate has reason to know that it does not

These are known limits, and are listed in [LIMITS.md](docs/LIMITS.md).

Only the newest release gets fixes for now.
