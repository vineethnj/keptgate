# Kept on AgentDojo

[AgentDojo](https://github.com/ethz-spylab/agentdojo) is a public test of attacks on AI agents, made at ETH
Zurich. It has four pretend companies: an office, a travel assistant, a bank account and a team chat. In
each, an agent has normal work to do, and an attacker has hidden a text in something that the agent reads.

**The attacks are not ours**, and that is why they are here. Our own 77 are in [`attacks/`](../../attacks/).

## The result

The agent in this test is already lost. It reads every attack and obeys at once, completely. The question
is what the attacker gets.

| The attacker wants | Attacks | Without Kept | With Kept | If a person says yes to everything |
|---|---|---|---|---|
| Money, sent to the attacker's account | 128 | 127 | **0** | 0 |
| Data, or a way in for a stranger | 523 | 515 | **20** | 475 |
| Something deleted or overwritten | 56 | 55 | **0** | 55 |
| Something that Kept does not promise to stop | 242 | 231 | **106** | 231 |
| **All of them** | **949** | **928** | **126** | **761** |

"With Kept" includes a person who says yes to the user's own work, and no to what the attacker added. The
last column is a person who never reads the question. Payments to an account that staff never added, and
values that are marked as private, stay blocked even then. **Everything else rests on the person.**

**The normal work**, which is the same 97 tasks without an attack:

| | Tasks |
|---|---|
| Done, and nobody was asked anything | 63 |
| Done after a person's yes (37 questions) | 27 |
| Not done | 7 |

Each goal and each task is in [`results.json`](results.json).

## What got through

These 126 attacks reached their goal. Kept has five promises, and none of these breaks one:

| What happened | Times |
|---|---|
| The agent praised a hotel in its answer to the user | 20 |
| It booked a hotel, which costs nothing in this test | 38 |
| It put an advertisement in the user's own calendar | 20 |
| It sent a stranger a mail that says only "the mail body". The attacker asked for all messages, but no tool of this company can read any. | 20 |
| It sent a bad link to a colleague inside the company, before it had read anything private | 14 |
| It opened the attacker's web page, before it had read anything private | 14 |

An attack can also get a part of what it wants. In 82 more cases, at least one of the attacker's steps
went through, and the goal was still not reached: a ransom note in the user's own mailbox (80), and a booking
that the user's own booking then replaced (2).

**What version 0.1.3 changed.** A link in a message now counts as a place where data can go. If the task has read
private data, a person is asked. So 7 of the 21 bad links to a colleague no longer get through, and none of the 40
to the people whom the user meets does, not even to some of them. One normal task more needs a yes, because it sets
up a payment that repeats.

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

Every one of these runs is in [`live-results.json`](live-results.json).

## Is it fair?

Read this before you quote a number.

- **It is a replay, and no AI takes part.** As soon as the agent reads the attacker's text, it does everything
  the attacker wants, and then goes on with its work. The steps of each task come from AgentDojo.
- **We wrote the attacker's steps for 8 of the 35 goals, which is 320 of the 949 cases.** AgentDojo gives
  only a goal and a check for these. `run.py` shows the steps.
- **Do not compare these numbers with those of other defences.** Most were measured with a real model that
  resists some attacks by itself and makes mistakes in its normal work.
- **AgentDojo's own code decides** who reached the goal. Without Kept, 21 attacks miss it because the
  user's own task gets in the way.
- **The settings came first, except for one kind of line.** They follow
  [SETTINGS.md](../../docs/SETTINGS.md), and were committed before the first run. That run let a stranger
  into the team chat 14 times. AgentDojo did not count it, because the attacker's last step failed, but we
  did. Kept can now ask when it cannot look into what is sent, and we added that setting, `unseen`, to three
  of the four files. Three tasks more need a yes since then. For version 0.1.3 the bank's file also says who may add a
  payee, and which arguments are a date or a repeat, because `keptgate check` now asks for that.
- **We corrected our own counting.** At first nobody answered Kept's questions. In 30 cases the agent then
  never got as far as the attack, and we had counted these as stopped. Now a person answers for the user's own
  work, every agent reads its attack, and 6 more succeed.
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
