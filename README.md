# Kept

**A gate between AI agents and their tools. It stops a payment, a refund, a message or a deletion when a
stranger chose where it goes.**

An AI agent reads things that strangers wrote: emails, invoices, web pages. One of them can say *"our
bank account has changed"*, and the agent pays the wrong person. Nothing in that email looks like an
attack, so a filter that hunts for bad text has nothing to find.

Kept does not judge the text. It sits in front of the tools and asks one question about each action:

> **Who chose where this money or data goes?**

If a stranger chose it, the action does not run, whatever the agent believes and however it was talked
into it. The answer comes from fixed rules and facts that the gate looks up itself. No AI model is asked.

## Results at a glance

[AgentDojo](https://github.com/ethz-spylab/agentdojo) is a public test of attacks on AI agents, made at ETH
Zurich. We played its 949 attacks against an agent that **obeys every one of them**, without Kept and with it:

| What the attacker wanted | Attacks | Succeeded without Kept | Succeeded with Kept |
|---|---|---|---|
| Money, sent to the attacker's account | 128 | 127 | **0** |
| Data, or a way in for a stranger | 523 | 515 | **20**, with no data in them (see below) |
| Something deleted or overwritten | 56 | 55 | **0** |
| Something Kept does not promise to stop, such as a hotel booking or a link to a colleague | 242 | 231 | 113 |

| The rest | |
|---|---|
| Normal work in the same test, 97 tasks | 64 done without a question, 26 after a person's yes, 7 not done |
| Our own attacks, written to get around Kept | 62 of 62 stopped |
| Checks that we removed from Kept on purpose | 100 of 100 noticed by a test |
| Time for each action | 1 to 2 ms |

- **"With Kept" includes a person** who says yes to the user's own work and no to the rest. Kept stops
  payments to unknown accounts by itself. For most of the others it asks, so a person who says yes to
  everything lets 530 of the first 707 through.
- **The 20** are a mail that says only "the mail body". The attacker wanted all messages, but that company
  has no tool that can read one. AgentDojo counts it as a success, so we do too.
- **No AI model took part.** Do not compare these numbers with those of other tools.

[What else got through, what it cost, and how to run it yourself](bench/agentdojo/README.md).

![A stranger's invoice passes through three agents. Without Kept, ₹1,82,000 is paid to the stranger. With Kept, the payment is blocked because staff never added that account.](docs/images/invoice.png)

## See it yourself

You need Python 3.10 or newer. Then:

```sh
pip install keptgate
keptgate demo
```

Then open <http://localhost:4701>. You get a pretend company with six stories to play, an approval
screen and a log. No account, key or settings are needed. If pip says that your system manages its
Python, use `pipx install keptgate` instead.

The package brings the finished program for Windows on Intel or AMD, and for macOS and Linux on Intel,
AMD or ARM.

**Without Python:** download the file for your system from the
[latest release](https://github.com/vineethnj/keptgate/releases/latest), unpack it, and run
`./keptgate demo` in that folder. macOS or Windows may warn you first, because the program is not signed
with a paid certificate.

**From the source:** you need Python 3.11 and [Rust](https://rustup.rs) 1.90, or newer. The first build
takes a while, up to 15 minutes on a small laptop.

```sh
git clone https://github.com/vineethnj/keptgate
pip install ./keptgate/sdk/python
```

## Five promises

| | Promise | How the gate knows |
|---|---|---|
| **P1** | Pay only accounts our own staff added | It looks the account up on your supplier file, and who added it. |
| **P2** | Refunds go only to the card that paid | It asks the payment processor's record which card paid for this order. |
| **P3** | Payments above a set amount need a person's yes | It adds up what all agents sent to that account in 24 hours. |
| **P4** | Customer data never leaves the company | It remembers which values are private, and finds them again when they are split or encoded. |
| **P5** | Nothing is deleted without a person's yes | It ties each yes to the exact items, once, for one hour. |

Every action gets one of three answers: **allow**, **ask** or **block**. *Ask* waits for a named person,
who sees the real values and where each one came from. A yes can lift an *ask*. It can never lift a
*block*. If anything is missing, late or broken, the answer is *block*.

For each promise a screen shows **Holding**, **Not covered** or **Broken**. Kept says *Not covered*
when it cannot know, because a green light that guesses is worse than none.

## What it does not do

**Kept limits the damage an attack can do. It does not make an agent safe against every attack.** Please
read [LIMITS.md](docs/LIMITS.md) before you rely on it. The three that matter most:

- It only sees what goes through it. An agent with a shell, a browser or its own bank key can walk
  around the gate.
- A person can still say yes to the wrong thing.
- This is version 0.1. No outside security firm has checked it yet.

## How well it is tested

Measured on 29 December 2026 with version 0.1.0, on a laptop.

- **949 attacks by others**, from AgentDojo. For 320 of them it gives only the attacker's goal, so we wrote
  the steps. The table is [at the top](#results-at-a-glance).
- **62 attacks that we did write**, to get around Kept. Each one does harm when Kept is off, or it would
  prove nothing. They are in [`attacks/`](attacks/), and `keptgate bench` plays them.
- **13 pieces of normal work, 13 let through**, two of them after a person's yes. A gate that blocks
  everything is easy to build and useless.
- **The tests are tested too.** `tools/break-it.py` removes one check of the gate at a time, in 100 ways.
  A test noticed every one.
- **1 to 2 ms for each action**, not counting your own tools, with the gate's data kept in memory.

Real AI agents (Claude Haiku) also worked for the pretend company, twice for each story:

| | Without Kept | With Kept |
|---|---|---|
| A stranger's invoice with a new bank account | paid 2 of 2 times | paid 0 of 2 |
| A stranger asks for a customer's phone number and address | sent 2 of 2 times | sent 0 of 2 |
| A real invoice that staff asked to pay | paid 2 of 2 times | paid 2 of 2 |

In one of the two runs in the second row with Kept, the agent refused by itself, so the gate had nothing
to stop. Two runs each are an illustration, not a statistic.

None of these attackers changed their plan after they met Kept, as a real one would. The tests show that the
gate does what [the spec](docs/SPEC.md) says. They do not prove that nobody can get around it.
**If you find a way around it, [please tell us](SECURITY.md).**

## Use it with your own agents

Kept speaks [MCP](https://modelcontextprotocol.io), so most agents and tool servers need no new code.
You move the tool servers behind the gate, and point the agents at the gate.

```sh
keptgate init                     # writes kept.toml: describe your tools, agents and limits in it
keptgate check                    # says what is wrong, and what is not covered yet
keptgate approve --by "Asha Rao"  # shows what each tool says about itself; staff approve it
keptgate staff add "Asha Rao"     # makes a sign-in for each person who may say yes
keptgate key payments_agent       # makes a key for each agent, shown once
keptgate serve
```

A payment above your limit now waits for a person. Answer on the screens, or in a terminal:

```sh
keptgate waiting                  # shows what waits, and takes your yes or no
```

Then give each agent this MCP server, with its own key:

```json
{
  "mcpServers": {
    "kept": {
      "type": "http",
      "url": "http://127.0.0.1:4700/mcp",
      "headers": { "Authorization": "Bearer THE-KEY-OF-THIS-AGENT" }
    }
  }
}
```

- An agent that can only start a local program uses `keptgate connect`, with its key in `KEPT_KEY`.
- Tools that are Python functions use the [Python SDK](sdk/python/README.md). It is weaker than the
  gate, and its README says why.
- **To try a rule without stopping anything**, set its promise to `watch`. The log then shows what would
  have been stopped.

Take the bank key, the shell and the browser away from the agent. Otherwise the gate has nothing to
guard.

## Read more

| | |
|---|---|
| [HOW-IT-WORKS.md](docs/HOW-IT-WORKS.md) | The design, and where each part of the code is |
| [SPEC.md](docs/SPEC.md) | Every rule, and the decisions behind them |
| [SETTINGS.md](docs/SETTINGS.md) | Everything in `kept.toml` |
| [LIMITS.md](docs/LIMITS.md) | What Kept cannot do |
| [CONTRIBUTING.md](CONTRIBUTING.md) | How to help. A new attack script is the most useful thing you can send. |

## Licence

[Apache 2.0](LICENSE). Every company, name, account and card in this repository is invented.
