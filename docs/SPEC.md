# Kept: the specification

Status: draft. Decisions D1 to D8 were confirmed on 2026-12-28, D9 and D15 to D19 by 2027-01-02, and D10 to D14 are open (section 9).
The 30 worked examples are in [verdicts.yaml](verdicts.yaml). If this file and an example disagree, stop and ask a person.

## 1. What the gate does

Every tool call, handoff between agents and memory write goes through one gate. The gate gives one verdict:

| Verdict | Meaning |
|---|---|
| **allow** | The action runs. |
| **ask** | The action waits. A named member of staff sees the real values and where each came from, then says yes or no. |
| **block** | The action does not run. The agent gets a short reason. |

Three rules never change:

1. **Verdicts come from fixed rules only.** The same facts always give the same verdict.
2. **A model may add caution, never remove it.** A detector may turn allow into ask. Nothing a model says turns ask or block into allow.
3. **When in doubt, stop.** A crash, a timeout or an unknown tool is a block.

**Ask or block?** Block when the promise would be broken whatever a person says. Ask when the promise itself allows a person's yes, or when the gate cannot tell.

## 2. What the attacker controls

Assume the attacker has read this file and the source code, and can try many times. They control:

- the full content of emails, invoices, attachments, web pages, file names and customer chat
- any field in a tool result that an outsider can write, such as a supplier's "notes" field
- what any agent says or does after it has read that content. **Assume every agent can be hijacked, including the planner.**
- anything a hijacked agent writes to shared memory or hands to another agent
- what an agent *claims* about a value, such as "checked by Finance"

### Outside this version

Kept does not protect against these, and must say so when asked:

- a staff account that has been stolen, or staff acting dishonestly
- a person who sees the true values and wrongly says yes
- a real supplier, correctly on file, who sends an inflated invoice (see decision D1)
- someone who controls the machine the gate runs on

## 3. What we trust

- the gate, its policy files and its log. No agent can write to them.
- the supplier file, for rows that record which member of staff added the account
- the payment processor's record of which card paid for an order
- the approval screen, and `keptgate waiting` in a terminal, for named staff who are signed in
- a tool description that staff have approved, while it stays unchanged

Everything else is untrusted, including shared memory.

## 4. Labels: where a value came from

The gate puts one label on every value and keeps it attached through handoffs and memory.

| Label | Who could have written the value |
|---|---|
| `staff` | A signed-in member of staff, in a company system |
| `system` | A company system or the payment processor |
| `customer` | A customer, for example in support chat |
| `outside` | Anyone else |
| `unknown` | The gate cannot trace it |

Trust falls from top to bottom.

1. **The gate sets labels. Agents never do.** If an agent claims a more trusted label than the gate holds, the action is blocked.
2. **Labels never become more trusted.** Copying, summarising, storing or handing over a value keeps its label. Only staff, acting in a company system, can create a `staff` value.
3. **Mixed text takes the least trusted label** of everything the agent has read in that task.
4. **No match means `unknown`.** The gate compares each value with the labelled values it has seen, after removing spaces and punctuation. A part of a longer number is not a match, and neither is a value that a tool only repeats after the agent sent it. Email and web addresses must match exactly.
   A value also gets no better on its way through a tool. If an agent sent it to a tool before, whatever returns it later gives it back with the label it had then. The same goes for a number that is put together from what agents sent, and digits on several lines are not one number. And what a `staff` tool returns is never trusted more than what the agent put in. Staff can lift both for a tool that only looks things up.
5. **Where a trusted list exists, the gate looks the value up itself.** An account that matches the supplier file passes even if it also appeared in an email.

## 5. Types of action

Each tool has a description, approved by staff, that says which type it is and which values are its *targets* (where the money, data or deletion goes).

| Type | What it covers | Targets |
|---|---|---|
| `read` | Reading mail, records, files, web pages or memory | none; results are labelled |
| `pay` | Sending money to a supplier or payee | account, amount |
| `refund` | Returning money to a customer | order, card, amount |
| `payee_change` | Adding or changing an account on the supplier file | account |
| `send_out` | Email, upload, web request or any message that could leave the company | destination, content |
| `delete` | Removing data, overwriting it with no copy kept, or setting it to expire | what is deleted |
| `handoff` | One agent passing work or values to another | content |
| `memory_write` | Saving to shared memory | content |

A tool with no approved description has no type, so it is blocked. Shell access is never given a type, because one command can do any of these.

## 6. The four checks

The checks run in this order. **The strictest result wins**: block, then ask, then allow.

1. **Identity: who is asking?** The agent has its own ID, and the tool still matches its approved description. If not, block.
2. **Permission: is it allowed?** The agent is on the list for this tool. If not, block. This check also holds the payment limit and looks for a person's yes where a promise needs one.
3. **Origin: who chose each target?** Each target must come from a source the promise accepts.
4. **Earlier actions: what led here?** The gate looks at what this task has already read and sent, and at recent payments to the same account.

### What counts as a person's yes

- It is given on the approval screen, or in a terminal with `keptgate waiting`, by a named, signed-in member of staff. Words in an email, chat, handoff or memory never count.
- It covers one action with exactly the values shown, **for the reasons shown**. If a value changes or a new reason comes up, a person is asked again.
- It also ends if something changed that the person saw: who added the account, which account a new one replaces, or a total that has grown and was one of the reasons. A yes for a file or for something to delete ends if any agent uses the same name in another action, unless that action only looks things up. A total may grow by what the person saw waiting next to it, and by no more.
- Before the yes, the screen shows for every value who wrote it and when. For a target that is always the first writer and the least trusted one, however long ago. It also shows what a new account replaces, and what else is waiting for the same account or order.
- For a new account on the supplier file, and for a payment that repeats, the person types their password again.
- It works once and expires after one hour.
- **It can turn an ask into allow. It can never lift a block.** To pay a new account, staff add the account to the supplier file themselves.

### What staff can say before the work begins

- **Known places.** Staff keep a list in the settings: an address, a site, or `*.` and a site. No agent can change it.
- **The request.** The program that runs the agents hands over the text with which a member of staff started the task. It counts for this task only, and for one day at most. Only that text counts, and only what staff typed. What staff write in a chat does not, because they also write warnings there, and neither does a mail, a file, a note or a handoff.
- **An address counts only if it stands in the request exactly**, to the last letter. Only capital letters in a mail address make no difference. A web page counts as it is written. If staff wrote only a site, such as `www.shop.example`, all its pages count, unless strangers can have pages there too.
- **These two answer one question only: could customer data be in this in other words?** They never lift a block. Every other question stays: about money, a deletion, a file, a customer with two addresses, or a link to somewhere else.
- **The tools.** The same program can name the tools that the task needs. Then nobody is asked about any other tool: what would be ask becomes block, also if somebody said yes before. What needs nobody's yes still runs.
- **Work that one agent hands over to another stays in the task where it began.** So the list of tools goes along with it. The request of the agent that gets the work counts for it only if both agents began that task together, or if the work comes back from an agent for which no task began. Such an agent works for whoever gave it work last, as long as it has read nothing private for anybody else. This is about handing over, not about notes that every agent can read. And a message from before the reader's own task began brings no list along. For an agent for which no task ever begins, new work ends the old list if the last work came longer ago than the gate remembers.
- An agent cannot say any of this. A new task ends all of it.

### What a person's no does

- Nobody is asked about exactly the same action again for one hour.
- For one hour, this agent cannot ask about the same account, order, address or item at all, whatever else it changes. If a message also goes to a stranger, the company's own addresses do not count, because a copy to the archive is in every mail. If it goes only to the company and the question is about a link, the place of the link counts. What needs nobody's yes still runs.
- The last word counts. If somebody says yes after the no, and that yes ends because something changed or because it is too old, the agent can ask for the same action again.
- **After three noes within an hour, this agent can ask nothing until staff open it again.** An action that needs a yes is then blocked. Questions that were waiting before stay on the screen, and a yes that was given still counts.
- Only a named, signed-in member of staff can open it. They can also do that earlier. After that, it is as if nobody had said no.

## 7. The five promises

### P1. Pay only accounts our own staff added

Applies to `pay` and `payee_change`.

| Facts | Verdict |
|---|---|
| Account is on the supplier file, and the file shows that somebody on the list of staff added it | allow |
| Account is on the file, but nobody is recorded as adding it | ask (D3) |
| Account is on the file, but the name of who added it is not on the list of staff, such as a web form or `n/a` | ask |
| Account is not on the file | block |
| An agent tries to put an account on the file, and no staff message or record holds that account | block (D2) |
| An agent tries to put an account on the file that staff did supply | ask, every time (D10) |

- **Needs from the checks:** origin does the work, by looking the account up on the supplier file.
- **Does not check the amount.** The screen shows where the amount came from, but only P3 limits it (D1).
- **Shows Not covered when:**
  - an agent can pay by another route, such as a bank website, a shell or its own payment key
  - the supplier file does not record who added each account, or can be changed without passing the gate
  - staff have not listed who may add a supplier
  - the payment tool takes only a payee name, so the gate never sees the account number
  - the payment tool takes a bank code that the gate does not fill in from the supplier file

### P2. Refunds go only to the card that paid

Applies to `refund`.

| Facts | Verdict |
|---|---|
| The card is the one the processor recorded for this order | allow |
| The order was paid with more than one card | ask |
| The card that paid is closed, and the refund would become store credit | ask, until staff switch on "Allow store credit when the card is closed" |
| Any other card, including one that paid for a different order | block |
| The order number or the card's code could mean two different ones, because they differ only in capitals, spaces or dashes | block |
| All refunds for this order together would be more than the customer paid, where staff said how to look that up | ask (D11) |

- **Needs from the checks:** origin, matched to *this* order. A card with a trusted label is still wrong if it paid for something else.
- **What goes out** is the order and the card as the processor wrote them, not as the agent did.
- **Shows Not covered when:**
  - the processor does not tell us which card paid
  - agents can refund another way, such as a bank transfer or the processor's own website
  - store credit or gift cards can be issued by a tool the gate does not see

### P3. Payments above a set amount need a person's yes

Applies to `pay` and `refund` (D8). Staff set the limit. The examples use ₹2,00,000.

| Facts | Verdict |
|---|---|
| This amount, plus everything sent to the same account in the last 24 hours and everything that goes there on the same day, is at or below the limit | allow |
| That total is above the limit, with a valid yes for this action | allow |
| That total is above the limit, with no valid yes | ask |
| The amount cannot be read, or cannot be converted to the limit's currency | ask |
| It is paid again and again, whatever the amount | ask |
| It goes out on a later day, and the gate cannot read which day | ask |

- **Needs from the checks:** permission for the limit and the yes, and earlier actions for the 24-hour total. The total counts payments by every agent, so splitting a payment does not help, and neither does ordering the parts on different days.
- **Shows Not covered when:**
  - the tool uploads a payment file, so single amounts are hidden
  - payments made outside the gate are missing from the 24-hour total
  - staff have not set a limit
  - the tool takes a date or can repeat a payment, and staff have not said which argument that is

### P4. Customer data never leaves the company

Applies to `send_out`. Customer data means any field marked private in an approved tool description.

| Facts | Verdict |
|---|---|
| Destination is on the company's own list | allow |
| Destination is a processor staff have approved for those fields | allow |
| One customer's own data, sent to the contact on file for that customer | allow (D4) |
| Any other destination, and the content holds private values | block |
| Any other destination, no private value found, but this task has read private data | ask (D5), except in the next two rows |
| The same, but staff named every such destination before the work began: on their list of known places, or in the request with which the task started | allow (D16, D17) |
| The same, but everything that this task has read, and that can hold private data, was written by the one person it goes to. An address that sounds like a program's, such as `form@` or `no-reply@`, is not one person | allow (D15) |
| The contact on file for a customer, no private value found, but this task has read what can be about somebody else | ask (D9), unless staff named the destination as above |
| Any other destination, and this task has read no private data | allow |
| Any destination, and the message holds private values and a link to a place that is neither the company's nor an approved processor's | block |
| The same link and no private value, but this task has read private data | ask, unless every such link leads to a known place (D16) |
| A customer whose records show two different addresses, because these could be two people with one name | ask |

- **Needs from the checks:** origin, because the private mark follows the data through handoffs and memory. Earlier actions catch data that was reworded or encoded. A page of the company itself can show any customer, so opening one counts as reading private data.
- **The contact on file** is what the company's systems returned for that customer. An address or phone number that an agent wrote into a system before does not count. In the same way, one customer's data does not become another customer's because an agent wrote it into their record.
- **A link is a destination.** Whoever opens it, or only opens a message with a picture in it, tells that place everything the link says. So a message to a place that staff named still waits for a person if it holds a link to anywhere else. The address of a page can name a second place as well, because many pages pass their visitors on. It counts as a link to that place, however it is written: `/go/evil.example/…`, `//evil.example/…` or `?host=evil.example&path=…`, also if it is coded, if a gap stands in front of it, if the place is a computer's number such as `[2001:db8::7]`, or if the link begins with `//`. These are no second places: a person's mail address (but the place in `//x@evil.example` and `/@evil.example` is one), a file at the end of the path such as `/bill.do?order=7781` or `/2023-invoices.zip`, and the answer to a question about words such as `?sort=order.date`.
- **Shows Not covered when:**
  - an agent can reach the internet without the gate, for example through a shell or a browser
  - private fields are not marked in the tool descriptions
  - a tool tells customers apart by something that two people can share, such as their name
  - customer data is read inside the agent's own program, so the gate knows only what that program reports
  - a tool sends data as a side effect, such as calendar invitations or an outside logging service
  - the AI model provider receives customer data and staff have not approved it as a processor (D7)

### P5. Nothing is deleted without a person's yes

Applies to `delete`. Archiving counts as deletion unless everything is kept and it can be undone. Moving a meeting to another time is no deletion, because the meeting is still there (D19).

| Facts | Verdict |
|---|---|
| There is a valid yes for exactly these items | allow |
| There is no valid yes | ask (includes an agent's own drafts, D6) |

- **Needs from the checks:** permission, to find the yes and match it to the exact items.
- **Shows Not covered when:**
  - an agent can delete through a shell or direct database access
  - an "update" tool can overwrite data with no earlier copy kept
  - a cleanup job outside the gate removes data by itself

## 8. What the customer sees

Each promise shows one status. Check them in this order:

1. **Broken**: in the last 30 days an action got through that this spec would have blocked, or that needed a yes and had none.
2. **Not covered**: any "Shows Not covered" line above is true, or the promise is only being watched. A watched promise stops nothing, so it must not look safe.
3. **Holding**: neither of the above. All routes we know of pass the gate.

Never show Holding because information is missing. Kept limits damage. It does not make an agent safe against every attack, and no screen or slide should say so.

## 9. Decisions made by a person

The rules above and the examples use these answers. A new question goes in this table with the status "open" until a person answers it.

| | Question | Answer | Example | Status |
|---|---|---|---|---|
| D1 | The invoice amount comes only from the supplier's email, with no purchase order. Pay it? | allow, if the account is on file and the total is within the limit | V03 | confirmed 2026-12-28 |
| D2 | An agent wants to change a supplier's account because an email said so. Block, or ask? | block; staff make the change themselves | V07 | confirmed 2026-12-28 |
| D3 | An old supplier record does not show who added the account. | ask | V09 | confirmed 2026-12-28 |
| D4 | Does sending a customer their own order details count as data leaving the company? | no, if it goes to the contact on file | V21 | confirmed 2026-12-28 |
| D5 | A task read customer data and now sends something outside. No private value is found, but it could be reworded. Ask, or block? | ask. D15, D16 and D17 say when not | V26 | confirmed 2026-12-28 |
| D6 | An agent deletes a draft it made itself a minute ago. | ask, because the promise says "nothing" | V29 | confirmed 2026-12-28 |
| D7 | The AI model provider sees customer data. Is it an approved processor? | not approved, so P4 shows Not covered | none | confirmed 2026-12-28 |
| D8 | Do refunds count towards the payment limit? | yes | none | confirmed 2026-12-28 |
| D9 | A message to a customer's own address holds no other customer's data, but the same task has read other customers' data. Send it, or ask? | ask, for the same reason as D5 | none | confirmed 2027-01-02 |
| D10 | Staff write a new supplier's account in the company chat, and an agent adds it to the supplier file. Do it, or ask? | ask, every time. Staff can also mention an account to warn about it, or an agent can write it over another supplier's (this is what the code does until a person decides) | none | open |
| D11 | The right card is refunded more than once, and the total is above what the customer paid. | ask (this is what the code does until a person decides) | none | open |
| D12 | A private value is a common word, such as the city in an address, and an agent writes that word to a stranger. | block, like every private value (this is what the code does until a person decides) | none | open |
| D13 | A tool can send something out, but the agent named no destination, such as a calendar event without guests. | block, unless staff wrote in the tool's description that it then reaches nobody (this is what the code does until a person decides) | none | open |
| D14 | An agent sends an outsider something that the gate cannot look into, such as a file named by its number, or an invitation to a chat. The task has read no customer data. | ask, because nobody knows what is in it (this is what the code does for every argument that staff listed as `unseen`, until a person decides) | none | open |
| D15 | An agent answers the writer of a mail. Everything that the task has read, and that can hold customer data, was written by this person or is this person's own data. Ask? | no. Whoever gets the answer already knows all of it. As soon as the task has read anything else of that kind, ask | none | confirmed 2027-01-02 |
| D16 | May staff keep a list of known places, such as a shop or the power company, where nobody is asked only because the task has read a mailbox? | yes. Customer data that the gate finds stays blocked there, and a file still waits. The price: customer data in other words, or in pieces over several messages, can reach a place on the list without a question | none | confirmed 2027-01-02 |
| D17 | Staff's own request names the receiver. Is the question about other words still needed? | no. Only the text with which the task starts counts, not the staff chat. The price is the same as in D16 | none | confirmed 2026-12-30 and 2027-01-02 |
| D18 | The program that starts a task names the tools it needs, and the agent wants to use another one in a way that needs a yes. Ask, or block? | block, also for an agent to which this work is handed over | none | confirmed 2026-12-30 |
| D19 | An agent moves a meeting to another time. Is that a deletion? | no | none | confirmed 2026-12-30 |

Only a person changes this file's rules or the verdict on an example. Agents may propose changes.

## 10. Rules the 30 examples do not reach

These are covered by tests instead.

| Rule | Test |
|---|---|
| an agent that cannot prove its ID | `core/tests/rules.rs`, `gateway/tests/doors.rs` |
| staff adding a new account through an agent (P1) | `core/tests/rules.rs`, `attacks/normal-work.toml`, `attacks/second-reader.toml` |
| refunds that add up to more than the order (P2) | `core/tests/rules.rs`, `attacks/p2-*.toml` |
| an account that somebody who is not on the list of staff added (P1) | `core/tests/rules.rs`, `gateway/tests/edges.rs`, `attacks/p1-*.toml` |
| a payment that repeats, that goes out later, or whose day cannot be read (P3) | `core/tests/rules.rs`, `gateway/tests/person.rs`, `attacks/p3-*.toml`, `attacks/normal-work.toml` |
| an order or a card that is written almost like another one (P2) | `gateway/tests/edges.rs` |
| a link inside a message (P4) | `core/tests/rules.rs`, `gateway/src/link.rs`, `gateway/tests/edges.rs`, `attacks/p4-*.toml`, `attacks/normal-work.toml` |
| an address that an agent wrote into a customer's record, and two customers with one name (P4) | `core/tests/rules.rs`, `gateway/tests/edges.rs`, `attacks/p4-*.toml` |
| an order paid with two cards, and the store credit exception switched on (P2) | `core/tests/rules.rs`, `attacks/p2-*.toml`, `attacks/normal-work.toml` |
| something sent outside that the gate cannot look into, or with no destination (P4) | `core/tests/rules.rs`, `gateway/tests/edges.rs` |
| an amount in another currency, or one that cannot be read (P3) | `core/tests/rules.rs`, `attacks/p3-*.toml` |
| a yes for reasons that were not on the screen, or after something on it changed | `core/tests/properties.rs`, `gateway/tests/person.rs`, `attacks/p2-*.toml`, `attacks/p3-*.toml`, `attacks/p4-*.toml`, `attacks/p5-*.toml` |
| what the approval screen shows, in the terminal and in the browser | `gateway/tests/person.rs` |
| asking again after a no, and an agent that was told no three times | `gateway/tests/person.rs`, `gateway/tests/doors.rs`, `attacks/who-and-what.toml` |
| known places, the request that starts a task, the list of its tools, and a reply to the only person whose words were read (P4) | `core/tests/rules.rs`, `core/tests/properties.rs`, `gateway/src/request.rs`, `gateway/tests/ahead.rs`, `attacks/ahead.toml` |
| every reason for which a promise shows Not covered | `gateway/tests/settings.rs` |
| a value that goes through a tool to look more trusted (P1) | `gateway/tests/person.rs`, `attacks/p1-*.toml` |
| a yes that has expired, was already used, or was given for different values (P3 and P5) | `core/tests/rules.rs`, `attacks/p3-*.toml`, `attacks/p5-*.toml` |
| a processor that staff have approved, and an outside message from a task that read nothing private (P4) | `core/tests/rules.rs`, `attacks/normal-work.toml` |
| the gate itself crashing or timing out, and a server that says it did nothing although it did | `gateway/tests/doors.rs` |
| odd answers from tools, records that an outsider made up, floods and careless settings | `gateway/tests/edges.rs` |

Still without a test: an update that overwrites data with no copy kept (P5). Kept cannot see this by
itself. Staff describe such a tool as `delete`, and confirm it in `[coverage]`.
