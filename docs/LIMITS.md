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

## It protects customer data, not your other secrets

The promise is about customers. If an agent sends your own password, a key or a contract to somebody outside, Kept does
not know that it is a secret. It asks a person only if a file is sent, or if the same task has read something that can hold customer data. Keep
passwords and keys where no agent can read them.

## Known gaps

| Gap | What to do |
|---|---|
| A real supplier, correctly on file, sends an invoice that is too high. | Set a payment limit. Kept shows a person where the amount came from, but does not judge it. |
| A person says yes to the wrong thing. | The approval screen shows the real values, who wrote them and when, and what else is waiting for the same account or order. It cannot make anyone read them. |
| After a no, an agent asks about another account, order or address each time, or lets another agent ask. | After three noes within an hour, it can ask nothing until staff open it again. Kept counts for each agent by itself, so ten agents can ask for longer than one. |
| An agent asks about one account in twenty ways before anybody has answered. | All of them stay on the screen, because one of them can be the right one. An agent can have twenty questions waiting at most. After the third no, it can add none. |
| An agent changes what stands on a waiting request every second, for example by using the name of the file again and again. | The yes in the browser then stays off, because what you read is no longer true. The no always works, and so does `keptgate waiting` in a terminal. |
| A stranger's mail leads an honest agent into three questions that you refuse. | Then the agent can ask nothing until you open it again, with one button. What needs nobody's yes still runs. |
| A supplier has two accounts on your file. | The limit counts for each account by itself, so twice as much can go to this supplier in a day. Keep one account for each supplier. |
| A line in your settings says something else than the tool does, such as `read` for a tool that pays. | Kept goes by the names of tools and arguments and by what the server says about them, and shows **Not covered** if they do not fit. If the name gives nothing away, it cannot notice. The same goes for names in another language, and for a field with customer data that is called `info`. Try each tool once before you trust it. |
| The settings say that a tool counts in rupees, and it counts in paise. | Kept cannot notice. `keptgate check` shows what the number 250000 means for each payment tool. Read that line. |
| Somebody writes a name in `checked`, or `only_staff_can_write`, without having looked. | Kept believes it, like every other setting. |
| A payment that repeats. | Kept cannot know when it ends. A person says yes to the whole of it, with their password, and only its first day counts in the totals after that. Give it an end in your bank. A payment with a date that Kept cannot read counts only on the day it was ordered. |
| A supplier file that a web form fills in under the name of a real member of staff. | Kept compares names and cannot know who typed them. Let the form write its own name, or none. |
| Staff mention a stranger's account, for example to warn about it. | An agent can then ask to add it as a supplier. It waits for a yes and a password, and the screen shows everyone who wrote the account, also the stranger. |
| Staff write an account that an agent has sent somewhere before, for example in a question about it. | Kept cannot tell it from what the agent wrote, and blocks the change. Add the account to the supplier file by hand. If the agent only searched for it, set `looks_things_up` on that tool. |
| Staff write one account over several lines, or a chat shows it like that. | Kept does not read it as one number, because the lines could be messages from different people. It blocks the change. Add the account to the supplier file by hand. |
| An agent hands a stranger's account to a staff tool in words, in very small pieces or in an earlier call, and the tool puts it together. | Kept does not recognise the pieces. Never give the label `staff` to a tool that works something out from what it is given. |
| A refund goes to the right card, but outside the gate the order was refunded already. | The gate adds up only the refunds it has seen, and only if you set `total`. |
| A staff account is stolen, or a colleague is dishonest. | Use your own sign-in proxy in front of the staff screens, and read the log. |
| Someone controls the computer the gate runs on, or an agent has a shell there. It can then make itself a sign-in with `keptgate staff add`, or read along while a person types. | Run the gate on a machine that no agent can reach. |
| Customer data is put into the reference text of a payment, or into a search on an outside system that you described as `read`. | Describe any tool that sends text to outsiders as `send_out`. |
| An agent shares a file by its number, attaches one, or invites a stranger to a place where others can read. | Kept sees the number and not the file. List that argument in `unseen`, and a person is asked before it goes outside. Their yes ends if an agent uses the same name in another action, unless that one only sends the file too. Kept does not notice if the file was changed outside the gate, or by an action that calls it by another name or number. If its name shows that it is a file, P4 shows **Not covered** until you do. |
| A tool that you marked with `may_have_no_destination` also lets the agent choose the calendar or folder. | Without guests, Kept takes the event as your own, also when the calendar is a stranger's. Do not use that setting for such a tool. |
| A customer writes their own number or address in a mail or a chat, or reworded data goes to a company mailbox first. A later task reads it there. | Nothing in that text shows that it is customer data. Set `may_hold_customer_data` on every tool that returns what customers or agents wrote. A person is then asked before such a task writes to a stranger or a customer, but Kept cannot say which words are the private ones, so it asks even if you would want it to block. If outsiders write there and you have not said, P4 shows **Not covered**. |
| An agent still remembers customer data after its task has ended, because `task_hours` is over or your program said that a new task begins. | Kept then takes it for an agent that has read nothing, and asks nobody when it sends reworded data, or a number in two pieces, to a stranger. Begin a new task only with an empty memory. With `task_hours`, P4 shows **Not covered** until staff confirm that. |
| One of your own web pages, or one of a place that you know, passes its visitors on to any address. | Kept looks for a second address inside the first, also if it is coded. It cannot find one that is written in a way of your own, such as a short code, one that looks like a file, such as `/go/pay.do?…`, or one with an ending that is newer than the list, if nothing in front of it says that a place follows. And a page of yours that sends a mail for its visitor counts as your page. Do not let agents open such pages, or let the page check where it leads. |
| A record holds another customer's record inside, such as an order of a guest that is packed with a customer's order. | Kept takes the words next to it for this customer's, because most orders hold their own customer in the same way. So what the guest wrote, in other words, can go to this customer without a question. Values in the fields of `private` are still recognised. |
| You put a place on the list of `known_places`, or staff name one in the request. | Customer data in other words, or in pieces over several messages, can reach this place, and nobody is asked. Data that Kept recognises stays blocked. The same goes for every page of a site on the list, because the address of a page can carry data. List only companies that you would trust with what stands in your mailbox. |
| Staff's own request names an address, for example as a warning, or in a mail that they pasted into it. | Kept does not understand the text. Every address in it counts as named by staff for this task, so reworded customer data can go there without a question. Write warnings into the agent's fixed instructions, and not into the request. |
| The program that starts a task hands over a text that an outsider wrote, or an agent has that program's key. | Then the outsider or the agent names the receiver. Kept cannot know who typed a text. Hand over only what staff typed, and keep that key away from the agents. |
| The program that starts a task names only one of two agents that work on it. | Work that is handed over takes the list of tools along. But the request of the other agent does not count for it, so a person is asked. Name all agents of a task in one call. |
| The list of tools for a task is too long. | Each tool on it can still bring a question on your screen that somebody's trick is behind. The list makes that harder. It does not replace reading the question. |
| `written_by` is set for a tool that puts words of several people into one record, such as a ticket with notes by your colleagues, or several people write under one address, such as a web form or a shared mailbox. | Kept takes all of it for the words of one person, and lets it go back to that address. It notices addresses such as `form@` and `no-reply@`, and no others. Use the setting only for a mailbox with single mails from people. |
| Somebody sends a mail under the address of somebody else. | Kept believes the address in the mail. An answer then goes to the person whose address it is, and nobody is asked. It can hold no more than what stands in mails from that address and in this person's own orders. |
| An agent moves your meetings to other times. | That is no deletion, and nobody is asked if you describe the tool as `read`. Describe it as `delete` if that would hurt you. |
| Data is reworded, translated or encrypted by the agent. | The search cannot find it, so Kept asks a person whenever a task that read customer data sends anything to a stranger whom staff did not name before. A message to an approved processor passes if it holds at least one value that processor may have and none that it may not, so reworded data can go along with it. So can a phone number in pieces, over several messages or several fields of one. Approve only companies that you would also trust with the rest. |
| A message to a customer, or to a colleague, that holds customer data and a link to another company, such as a parcel service. | Kept blocks it, because the link can carry the data out. Send the link in a message without customer data, or list the company under `[[processors]]` with the fields it may have. If the task has read customer data, a person is asked. |
| A link that Kept does not recognise as one. | It reads links much as browsers do, and also names such as `shop.example/orders`, if they end like a name on the internet. A link that goes on in the next line, or one that a program makes out of an ordinary word, is not noticed. Neither is a short text behind a name with an ending that is newer than the list in Kept. |
| Something that looks like a link but is none, such as `St.Mary.School` or `Kite.Services/2027` without a gap. | Next to customer data, it blocks the message. Write a gap after a full stop. |
| A link in a text that is only saved, such as a comment on a ticket. It opens when somebody reads the ticket. | Kept looks for links only in tools of the type `send_out`. Describe such a tool as `send_out` with `may_have_no_destination = true`. |
| A customer changes their address, and an agent writes it into their record. | Kept cannot tell it from a stranger's address that an agent wrote. It blocks that customer's data on the way there, for good, and asks before other messages. Let staff or the customer change it, not an agent. |
| An address, or another private value, that an agent wrote into a record before you updated to this version. | Kept did not write those down, so it takes them for the customer's own. Look through the records that agents changed. |
| Two people share a private value, such as a phone number, a street or a city, and an agent wrote it into any system before Kept saw the second person's record. | Kept cannot tell this from an agent that copies one customer's data into the record of another. It blocks a message to the second person that holds the shared value, for good. The same goes for a customer whose new number reached you in a mailbox, and an agent wrote it into their record. Leave the value out of the message, or let staff send it. |
| An agent writes one customer's data into another's record through a message to one of your own mailboxes, such as a help desk that files its mail by itself. | Kept takes a message to your own address for a message, and only one of your own web addresses for a record. Give agents the help desk's own tool, described as `read` or as `send_out` without a destination. |
| An agent copies or merges two records by their numbers, and the data itself is not in the call. | Kept does not see that one customer's data moves into another's record. Describe such a tool as `delete`, so that a person is asked, or do not give it to an agent. |
| Two customers share the value in `customer`, and neither has a contact, one shows only an email address and the other only a phone number, or the gate has seen only one of them so far. | It cannot notice that they are two. Use a customer number. A customer who really has two addresses in two records is asked about each time. |
| A customer's old address or phone number. | The gate keeps every contact that your systems ever returned for a customer. Their own data can still go to the old one. |
| A private value is a common word, such as a city or a last name. | Every message to a stranger that holds it is blocked, for good. List only the fields that are personal by themselves. |
| A payment tool takes a bank or branch code as well as an account. | The gate checks the account. Let it fill in the code from the supplier file, with `from_file`. If the name of the argument shows that it is such a code, P1 shows **Not covered** until you do. |
| Private values shorter than five letters or digits, such as a first name. | They match too much by accident, so they are not searched for. The rule above still applies. |
| A bank says that it forgot the session, after it was asked to pay. | Kept does not send the payment again. It tells the agent that nobody knows whether it was paid, and counts it. Look at your bank before you let anyone try again. A tool of the type `read` is asked once more. |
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
- **Addresses that stand in the request of a task** stay in the file until the same agent begins its next task. The rest of
  the request is not kept.
- **In the log**, values from the fields you listed as `private` are masked, and so are card numbers,
  also when they are split or encoded. Data that you did not list, or that an agent reworded, can be in it.
- **Accounts on your supplier file, and amounts, are readable**, because staff need them. Another account
  that happens to look like a card number is masked.

Protect the file as you would protect your books.
