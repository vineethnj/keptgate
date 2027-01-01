# Contributing

Thank you for helping. Kept guards money and customer data, so a few things are stricter than usual.

## Before you change a rule

[`docs/SPEC.md`](docs/SPEC.md) and [`docs/verdicts.yaml`](docs/verdicts.yaml) say what Kept must do.
Code follows them, never the other way round. If you think a verdict should be different, open an
issue about the spec first. Agents and tools may propose changes to it, but a person decides.

## Set up

You need [Rust](https://rustup.rs) 1.90 or newer, Python 3.11 or newer, and
[Node.js](https://nodejs.org) 20 or newer. Node only runs the approval screen in the tests.

```sh
cargo test                    # the rules, the gate and every attack
cargo run -- demo             # the screens, with a pretend company
python tools/break-it.py      # breaks the gate on purpose and checks that a test notices
```

`python bench/agentdojo/run.py --compare` plays a public test of 949 attacks. If your change moves a result on
purpose, run it with `--save` and explain the change. [Its README](bench/agentdojo/README.md) says how to set
it up.

To test the Python part, point it at a gate you built:

```sh
cargo build
cd sdk/python
KEPTGATE=../../target/debug/keptgate python -m unittest discover tests
```

`python tools/try-package.py` builds the pip package and tries it in an empty folder, without Rust and
without this repository. It needs Python 3.11 or newer, because `sdk/python/_build.py` does the packing.

## What a good change looks like

- **A new attack.** Add a script to `attacks/`. It must work without Kept, or it proves nothing. The judge in `gateway/tests/judge/` must see the harm too.
  This is the most useful thing you can send. If it gets through, report it privately instead
  (see [SECURITY.md](SECURITY.md)).
- **A fix.** Add the test that would have caught it.
- **A new check in the gate.** Add a line to `tools/break-it.py` that removes it.
- No new dependency without a reason in the pull request.
- Anything missing, unreadable or late must end in block.

By sending a change you agree that it is released under the Apache License 2.0.
