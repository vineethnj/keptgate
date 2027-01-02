# How Kept works

This page is for people who want to check the design or change the code. The exact rules are in
[SPEC.md](SPEC.md), and what Kept cannot do is in [LIMITS.md](LIMITS.md).

## The idea

An AI agent reads things that strangers wrote: emails, invoices, web pages. A stranger can write text
that makes the agent do something else. Many products try to spot that text. Kept does not. It assumes
that the trick has already worked, and asks one question about the action itself:

> **Who chose where this money or data goes?**

If a stranger chose it, the action does not run. That question has an answer the gate can look up, so
no AI model is needed to decide, and clever wording changes nothing.

## The way of one action

```mermaid
flowchart LR
  A[Agent] -->|tool call| D[Door]
  subgraph Gate
    D --> L[Look up the facts]
    L --> R{Fixed rules}
    R -->|allow| T[Run the tool]
    R -->|ask| P[Wait for a person]
    P -->|yes| T
    T --> W[Label what came back]
  end
  R -->|block| X[Tell the agent why]
  P -->|no| X
  T --> S[(Bank, mail, files)]
```

1. **Door** (`gateway/src/agents.rs`). The agent proves who it is with its own key. It speaks MCP, in
   the 2026 version and the older ones.
2. **Facts** (`gateway/src/engine.rs`). The gate finds out for itself: is the tool unchanged since
   staff approved it? Is this account on the supplier file, and who put it there? Which card paid for
   this order? How much went to this account in the last 24 hours, or goes there on the same day? What has this agent read?
3. **Rules** (`core/`). The facts go to a small library with [Cedar](https://www.cedarpolicy.com)
   rules. It reads no files, no clock and no network, so the same facts always give the same answer.
   The strictest answer wins.
4. **Write it down, then run.** The decision, the used-up yes and the amount are saved in one step
   *before* the tool runs. If that fails, the tool does not run. If the gate stops half-way, the
   amount stays counted: too careful, never too generous.
5. **Label the result.** Every value in what the tool returns is remembered with the label of the
   people who could have written it.

## Labels

The gate remembers a fingerprint of each value it has seen, and who could have written it: `staff`,
`system`, `customer`, `outside` or `unknown`. Spaces, punctuation and look-alike digits are removed
first, so `5010 0311-7420 71` and `50100311742071` are the same value.

- Agents never set labels. A claim such as "checked by Finance" is just text.
- Text keeps the **least** trusted label of everything in it, and of everything the agent has read.
- A value the gate has never seen is `unknown`, the lowest of all. A part of a longer number does not
  count as that number.
- What a tool says when it fails is labelled like any other result.
- A value that a tool only repeats, because the agent sent it in the same call, gets no better label
  from that. Otherwise a search for a number would turn it into something staff wrote.
- Notes and handoffs go through the gate's own tools, so a label follows a value from agent to agent.
- A value that an agent sent to any other tool, such as a chat, comes back with the label it had. What a
  staff tool makes out of a stranger's value is not from staff either.

For the riskiest facts, a label is not enough. An account is looked up on the supplier file and a card
in the payment processor's record, each time. A new account for that file must come from a tool that
only staff can write to, and then still waits for a person's yes. Addresses are the exception to loose
comparing: one moved dot can make an address somebody else's, so they must match exactly.

## A person's yes

The approval screen is on another port than the agents' door, and needs a named person's password. It
shows the real values and where each one came from, never the agent's own explanation. A yes is tied to
a fingerprint of the exact values, works once and expires after an hour. It can turn *wait* into
*allow*. It cannot lift a block.

The world can change while a person reads, and between their yes and the action. So the fingerprint that
the screen sends back also stands for everything else it showed: the reasons, the totals with all other
open requests, who added the account, what a new one replaces, and whether the name of a file was used
again. When the agent uses the yes, the gate looks at all of that once more. If something got worse, the
yes ends, and the person is asked again and told why they see it twice.

An agent can also wait until a stranger's email is old news. The screen therefore always shows the first
writer of a value and the least trusted one, with the date, however many others wrote it since.

`keptgate waiting` shows the same in a terminal. It signs in at the same door as a browser and has no
rights of its own. A terminal obeys codes that are hidden in text, so those are shown by name, and every
line of somebody else's text stands behind a bar. A yes there needs a number that is shown with the
request, so a yes that was typed too early does not count for the next one. A request that is too long
for a terminal can only be allowed on the screens.

## Fewer questions, without trusting the agent

Kept cannot see whether a harmless sentence holds customer data in other words. So once an agent has read a mailbox, every
message to an outsider is a question. Most of these are needless, and somebody who is asked all day stops reading.

Three things can answer that one question before it comes up, and none of them comes from an agent:

- **The settings**: a list of places that staff know (`known_places`).
- **The program that starts a task** (`gateway/src/request.rs`): it hands over the words with which staff started it. The gate takes only
  exact addresses out of them, and does not try to understand the text.
- **What was read** (`writers_in` in `gateway/src/engine.rs`): if everything in the task was written by one person, this person
  learns nothing new from an answer.

That program can also name the tools that the task needs. A question about any other tool then becomes a block. All of this
is decided in `core/policies/rules.cedar`, and no rule that blocks looks at it.

## When something goes wrong

Anything missing, unreadable, late or crashing ends in block. A few examples: the supplier file cannot
be read, a tool server is down, the disk is full, two answers disagree, a rule cannot be worked out.

If a tool was started and its answer never came, or was an error that can happen half-way, the gate
cannot know whether the money moved. It says so in the log and to the agent, and still counts the
amount. Only a clear "I did not do this" is passed on as a no.

## The log

Every decision is a line in the log, and each line holds a fingerprint of the line before it. Changing
or removing one breaks the chain, which `keptgate verify-log` and the Promises screen both notice.
Customer data and card numbers are masked before a line is written. Searches in customer records are
never written down, because they can hold data that the gate has not seen yet.

## Where things are

| Folder | What is in it |
|---|---|
| `core/` | The rules and the library that applies them |
| `gateway/` | The gate: both doors, labels, storage, tool servers and the commands |
| `app/` | The staff screens: plain HTML, CSS and JavaScript, and one typeface, built into the program |
| `sdk/python/` | The pip package: the program, and the part for tools that are Python functions |
| `attacks/` | Scripts that try to break each promise, and normal work that must go through |
| `bench/agentdojo/` | A public test of attacks, played against Kept, with its results |
| `docs/` | The spec, its 30 worked examples, the settings and the limits |

## How it is tested

- **The spec twice.** The 30 examples in `verdicts.yaml` run against the rules. A second version of
  the spec, written in plain Rust, must agree with the rules on thousands of random cases.
- **Attack scripts.** Each one plays against the real gate and a pretend company whose tools write
  down what they really did. Each must also do harm *without* Kept, or it proves nothing.
- **A judge of its own.** `gateway/tests/judge/` reads what the pretend company wrote down, and never what Kept
  said. It was written from the spec by a Claude that had not seen the code. It must find the harm in every
  attack without Kept, and none with Kept. The exceptions stand in `gateway/tests/judge.rs`, each with its reason.
- **With fewer questions, too.** `gateway/tests/ahead.rs` plays every script once more with known places and with staff's own
  request. No attack may get another answer, and the number of questions that are left is written down.
- **Attacks by others.** [`bench/agentdojo/`](../bench/agentdojo/README.md) plays 949 public attacks and 97
  normal tasks. GitHub compares every result with the saved one.
- **Real connections.** Tests use the doors as agents and browsers do: wrong keys, web pages from
  elsewhere, two payments in the same moment, a log that cannot be written.
- **Breaking it on purpose.** `tools/break-it.py` removes one check at a time and expects a test to
  fail. A check that can be removed without anyone noticing is not tested.
- **Real agents.** `cargo run --example live` lets Claude agents work for the pretend company, with
  and without Kept.
