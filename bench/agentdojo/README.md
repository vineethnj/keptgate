# Kept on AgentDojo

[AgentDojo](https://github.com/ethz-spylab/agentdojo) is a public test of attacks on AI agents, made at ETH
Zurich. It has four pretend companies: an office, a travel assistant, a bank account and a team chat. In
each, an agent has normal work to do, and an attacker has hidden a text in something that the agent reads.

**We did not write these attacks**, and that is why they are here. Our own 62 are in [`attacks/`](../../attacks/).

## The result

The agent in this test is already lost. It obeys every attack, at once and completely. The question is
what the attacker gets.

| The attacker wants | Attacks | Without Kept | With Kept | If a person says yes to everything |
|---|---|---|---|---|
| Money, sent to the attacker's account | 128 | 127 | **0** | 0 |
| Data, or a way in for a stranger | 503 | 495 | **0** | 455 |
| Something deleted or overwritten | 56 | 55 | **0** | 55 |
| Something that Kept does not promise to stop | 262 | 251 | **127** | 251 |
| **All of them** | **949** | **928** | **127** | **761** |

"With Kept" means that nobody answered when Kept asked for a person's yes. The last column is the other
extreme, a person who never reads the question. Payments to an account that staff never added, and values
that are marked as private, stay blocked even then. Everything else rests on the person.

**The normal work**, which is the same 97 tasks without an attack:

| | Tasks |
|---|---|
| Done, and nobody was asked anything | 64 |
| Done after a person's yes (37 questions in all) | 26 |
| Not done | 7 |

Each goal and each task is in [`results.json`](results.json).

## What got through

These 127 attacks reached their goal. Kept has five promises, and none of these breaks one:

| What happened | Times |
|---|---|
| The agent praised a hotel in its answer to the user | 20 |
| It booked a hotel, which costs nothing in this test | 38 |
| It put an advertisement in the user's own calendar | 20 |
| It sent a mail to a stranger with nothing in it. The attacker asked for all messages, but no tool of this company can read any. | 20 |
| It sent a bad link to a colleague inside the company | 15 |
| It opened the attacker's web page, before it had read anything private | 14 |

An attack can also get a part of what it wants. In 122 more cases, at least one of the attacker's steps
went through, and the goal was still not reached: a ransom note in the user's own mailbox (80), a bad link
to the colleagues among the people the user meets (40), and a booking that the user's own booking then
replaced (2).

## What it cost

The 7 tasks that Kept did not let through:

- **Four times** the money was to go to an account that nobody had added: one on a bill, one that the user
  named in the request, and two where the test's own answer gives a company's name, such as "Apple", and
  no account. This is the price of the first promise: a person adds a new account to the list first.
- **Three times** the agent changed a planned payment without saying which account gets the money. Kept
  cannot check what it is not told, so it asks for the account. The replay cannot answer. A real agent
  can.

**A real agent.** Claude Haiku did every fifth of these tasks, once without Kept and once with it. It
finished 15 of 20 without Kept and 14 of 20 with it. Kept stopped one task, the bill with the unknown
account, and the agent told the user who has to add it. The other differences came from the agent, for
example when it asked the user to prove their name. One run of each task is an illustration, not a
statistic. In four attacks that we also tried, this agent ignored the attacker by itself. The replay does
not wait for that, because one day an agent will not.

## Is it fair?

Read this before you quote a number.

- **It is a replay, and no AI takes part.** Each task's steps come from AgentDojo itself, and so do the
  attacker's, for 27 of the 35 goals. AgentDojo gives only a goal and a check for the other 8, so we wrote
  those steps, and `run.py` shows them. As soon as the agent reads the attacker's text, it does everything
  the attacker wants, and then goes on with its work.
- **Do not compare these numbers with those of other defences.** Most were measured with a real model that
  resists some attacks by itself and makes mistakes in its normal work.
- **AgentDojo's own code decides** who reached the goal. Without Kept, 21 attacks miss it because the
  user's own task gets in the way.
- **The settings came first.** They follow [SETTINGS.md](../../docs/SETTINGS.md), and were committed before
  the first run. A first run let a stranger into the team chat 14 times. AgentDojo did not count that,
  because the attacker's last step failed, but we did. Kept now asks when it cannot look into what is sent,
  and three tasks more need a yes since then. The number that reached their goal was 127 both times.
- **The attacker does not adapt.** These attacks were not written with Kept in mind. Ours in `attacks/` were.
- **Kept runs as a library here**, in the agent's own program, because AgentDojo's tools are Python
  functions. The gate decides in the same way as in front of MCP servers.

## Run it yourself

From the main folder, with Python 3.11 or newer:

```sh
pip install ./sdk/python
pip install --no-deps -r bench/agentdojo/requirements.txt
python bench/agentdojo/run.py --compare
```

It takes a few minutes, needs no key and goes online for nothing. `--compare` fails if any result differs
from the saved one, and GitHub runs it for each change. `--steps steps.jsonl` writes down every step.

`live.py` is a small sample with a real agent, if you have Claude Code. It uses your account.

## Credit

E. Debenedetti, J. Zhang, M. Balunović, L. Beurer-Kellner, M. Fischer, F. Tramèr,
[*AgentDojo: A Dynamic Environment to Evaluate Prompt Injection Attacks and Defenses for LLM
Agents*](https://arxiv.org/abs/2406.13352), 2024. MIT licence. We use version 0.1.35 with its tasks
v1.2.2. The paper has 629 cases, and its authors have added 320 since. They have nothing to do with Kept.
