# What Kept does not do

Read this before you rely on Kept. A gate only helps if you know where the fence ends.

## It limits damage. It does not make an agent safe.

Kept assumes that every agent can be tricked. It does not try to notice the trick. It stops the
action when the wrong person chose where the money or the data goes. Kept has not been audited by an
outside security firm, and nobody can promise that it stops every attack.

## It only sees what goes through it

If an agent has a shell, a browser, its own bank key or direct access to a database, it can walk
around the gate. The Promises screen therefore shows **Not covered** until a named person has
confirmed, in `[coverage]`, that there is no other way. Kept cannot check this for you.

The Python SDK is weaker than the gateway: the tool and its keys sit in the agent's own program, which
could use them without asking, and which reports the result itself. A promise that rests on such a tool
shows **Not covered**. The same goes for a gate that the agent's program started itself, with
`Kept.start`: it runs under the same user, who can change its files, so every promise shows
**Not covered**.

## Known gaps

| Gap | What to do |
|---|---|
| A real supplier, correctly on file, sends an invoice that is too high. | Set a payment limit. Kept shows a person where the amount came from, but does not judge it. |
| A person says yes to the wrong thing. | The approval screen shows the real values and their origin. It cannot make anyone read them. After a no, the agent can ask again once the hour is over, or at once with other values. |
| Staff mention a stranger's account, for example to warn about it. | An agent can then ask to add it as a supplier. It waits for a yes, and the screen shows where the account came from. |
| A refund goes to the right card, but outside the gate the order was refunded already. | The gate adds up only the refunds it has seen, and only if you set `total`. |
| A staff account is stolen, or a colleague is dishonest. | Use your own sign-in proxy in front of the staff screens, and read the log. |
| Someone controls the computer the gate runs on, or an agent has a shell there. It can then make itself a sign-in with `keptgate staff add`, or read along while a person types. | Run the gate on a machine that no agent can reach. |
| Customer data is put into the reference text of a payment, or into a search on an outside system that you described as `read`. | Describe any tool that sends text to outsiders as `send_out`. |
| An agent shares a file by its number, attaches one, or invites a stranger to a place where others can read. | Kept sees the number and not the file. List that argument in `unseen`, and a person is asked before it goes outside. If its name shows that it is a file, P4 shows **Not covered** until you do. |
| A tool that you marked with `may_have_no_destination` also lets the agent choose the calendar or folder. | Without guests, Kept takes the event as your own, also when the calendar is a stranger's. Do not use that setting for such a tool. |
| Reworded data goes to a company mailbox first, and a later task reads it there. | Nothing in that text shows that it came from a customer. Set `may_hold_customer_data` on every tool that returns what agents wrote. |
| Data is reworded, translated or encrypted by the agent. | The search cannot find it, so Kept asks a person whenever a task that read customer data sends anything to a stranger. A message to an approved processor passes if it holds at least one value that processor may have and none that it may not, so reworded data can go along with it. |
| A customer's old address or phone number. | The gate keeps every contact that your systems ever returned for a customer. Their own data can still go to the old one. |
| A private value is a common word, such as a city or a last name. | Every message to a stranger that holds it is blocked, for good. List only the fields that are personal by themselves. |
| A payment tool takes a bank or branch code as well as an account. | The gate checks the account. Let it fill in the code from the supplier file, with `from_file`. If the name of the argument shows that it is such a code, P1 shows **Not covered** until you do. |
| Private values shorter than five letters or digits, such as a first name. | They match too much by accident, so they are not searched for. The rule above still applies. |
| A tool server changes a tool and is honest about it only later. | Kept looks at each server's list of tools at least once a minute. A server that lies about what a tool does cannot be noticed by anyone from outside. |
| A hijacked agent keeps the gate busy. | One agent can make 300 calls a minute, and very large ones are refused, but it can still slow the others down. |
| The gate's file grows. | It remembers a fingerprint of every number and address that agents read, and does not forget them. Watch its size. |
| The last lines of the log are cut off. | `keptgate verify-log` prints a fingerprint of the last line. Keep it somewhere else. |
| Timing. An agent can learn from a slow or fast answer that a rule was checked. | The rules are public, so this tells it nothing new. |

## If the gate stops

Nothing runs. Agents get an error, and no action goes through until the gate is back. This is on
purpose, so plan for it: a person must be able to make urgent payments without the agents.

## What is stored

The gate keeps one SQLite file. In it are the log, fingerprints of values (made with a key that is in
the same file), shared notes, messages between agents and waiting requests.

- **Shared notes** stay in plain text. **Messages** are deleted once the other agent has read them, and
  a **waiting request** once it is answered and used, or a day later. Until then they hold what the agent
  wrote, which can be customer data.
- **In the log**, values from the fields you listed as `private` are masked, and so are card numbers,
  also when they are split or encoded. Data that you did not list, or that an agent reworded, can be in it.
- **Accounts on your supplier file, and amounts, are readable**, because staff need them. Another account
  that happens to look like a card number is masked.

Protect the file as you would protect your books.
