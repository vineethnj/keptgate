# Changes

## 0.1.4

**Your settings from 0.1.3 still work, and nothing has to be added.** A few more messages can wait for a person, see "What is
stricter". If an agent is in the middle of a task when you update, Kept asks as before until its next task begins.

**Fewer questions, if you say a little more.** All of this is off until you set it. An agent can set none of it.

- `known_places` is a list of places that your staff know, such as shops and the power company. Kept no longer asks there only
  because the agent has read a mailbox. Customer data that Kept recognises stays blocked, and a file still needs a yes. The
  price: customer data in other words could reach a place on your list without a question.
- The program that runs your agents can hand Kept the request with which staff started a task (`Kept.new_task` in Python,
  `/v1/new-task` for others). A mail address or a web page that stands in it needs no question of that kind either.
- It can also name the tools that the task needs. A question about any other tool then becomes a block, so nobody can say yes
  to it by mistake. Work that one agent hands over to another takes the list along.
- `written_by` says which field of a mail names its sender. An answer to the only person whose words the agent has read then needs
  no question.

**What is stricter, also without any new setting:**

- Kept looks for a second place inside the address of a page or a link, because some pages pass their visitors on:
  `https://ours.example/go/other.example/…` counts as a link to both.
  An ordinary file or a word to sort by, such as `/bill.do?order=7781` or `?sort=order.date`, is no place.
- It finds customer data in a text that was coded twice, in base64 with other signs around it, and in the codes of a web page.
- A page of your own company can show customer data, so after opening one, the task counts as having read some. `Reply-To` in
  a hidden line of a subject counts as a receiver.
- If a tool with `private` fields also gives a record in which Kept finds no customer, the task counts as having read about
  somebody unknown. So a mail to a customer can need a yes where it did not before.
- If a customer has two addresses in the records, a person is asked also when the message goes to somebody else as well.

**The tests:**

- **Normal work: 124 pieces instead of 22.** 81 are made from tasks that other people published. Kept lets 118 through, 50 of them
  after a person's yes. Six are not done, and each one says why. [The list](attacks/README.md)
- **47 more attacks and 26 more pieces of normal work**, all about the new settings. A Claude that had read all of the code wrote
  them. What it found is fixed, or stands in [LIMITS.md](docs/LIMITS.md).
- **With the new settings, 49 questions are left of 95** in the 124 pieces. In AgentDojo, a person who says yes to everything lets
  30 attacks through and not 530, if Kept knows the task. [What that costs](bench/agentdojo/README.md)
- `keptgate bench` names the normal work that is not done, and no longer counts it as let through.
- The pretend company has an office agent with more tools: files that can be read and archived, a calendar, web pages and
  payments for a later day.
- The judge also counts questions that were not needed: 65 of the 101 steps of normal work that waited or were stopped.
- [SETTINGS.md](docs/SETTINGS.md) says that moving something to an archive counts as deleting it, and
  [LIMITS.md](docs/LIMITS.md) says that Kept does not know your own passwords and keys.

## 0.1.3

**Before you update: add `staff` to `[suppliers]`**, a list of the people who may add a supplier. Without it, every payment waits
for a person. If a payment tool takes a date or can repeat a payment, name those arguments in `date` and `repeats`.

**Promises that showed Holding can show Not covered after the update.** Nothing is allowed or blocked differently because of
that. Run `keptgate check`: it says which line is missing, mostly `checked` next to `other`, and `only_staff_can_write` next to
the label `staff`.

**Two kinds of settings no longer start**, because they only looked safe: an argument in a place that the type of the tool does
not use, such as `destination` for a payment, and a list of `staff` with `n/a`, `web form` or the name of an agent in it.

What runs without a person:

- An account counts as added by staff only if the name next to it is on that list. Before, any text would do, also `-` or
  the name of a web form.
- A payment that repeats waits for a person and needs their password, whatever the amount. Payments for one day are added up,
  also if they were ordered weeks apart. A date in any other form than 2027-02-01 waits for a person.
- A link inside a message counts as a destination. A message with customer data and a link to a place that is not on your lists is
  blocked, also if the message goes to a colleague. Without customer data, a person is asked if the task has read some. A Chinese or
  Japanese full stop in the name of a place counts as a dot, as it does for a browser.
- An address that an agent wrote into a customer's record is not that customer's contact, so customer data cannot go there. For a tool
  that finds customers by their address, set `looks_things_up = true`. `keptgate check` lists these tools.
- One customer's data does not become another customer's because an agent wrote it into their record, also through one of your own web
  addresses. **This can block more than
  before**, for example if two people share a phone number. See [LIMITS.md](docs/LIMITS.md).
- If two records of one customer show different addresses, a person is asked, because they could be two people with one name.
- A refund goes out with the order and the card exactly as the processor wrote them. If the agent's words could mean two of
  them, it is blocked.
- If a server says that it forgot the session, only a tool of the type `read` is asked again. Kept never repeats a payment by itself.
- P1, P3 and P4 show **Not covered** without a list of staff, with a date or a repeat that the settings do not name, and if customers are
  told apart by their name.
- A tool of the type `send_out` may leave out `destination` if it has `may_have_no_destination = true`. Use this for a tool that saves
  a text which people open later, such as a comment on a ticket, so that its links are checked.

Settings that say something else than the tools do:

- P1 to P4 show **Not covered** as long as a tool that pays, refunds or sends has an argument under `other` that nobody has looked at.
  The screen names the argument and what it sounds like, such as a second account or a currency. If a person has looked at it, name it
  in `checked`.
- The same happens for a tool that sounds like another type than the one in the settings, for `gmail.com` or `*.com` in a list of
  addresses, for a currency with the wrong number of decimals, and for `looks_things_up` on a tool that sounds as if it changes something.
- The same happens for a private field that no record has, and for a field such as `email` in a record if no line says that it is private.
- If an agent can add accounts to the supplier file, P1 shows **Not covered** until a person has set `only_staff_can_write` for each
  tool with the label `staff`.
- **Set `may_hold_customer_data` for every mailbox, chat or web page.** P4 shows **Not covered** until each tool with the label `outside` or
  `customer` says `true` or `false`. Before, nobody was told that a phone number in a customer's own mail is not protected
  without this line. With `true`, a person is asked before a task that has read there writes to a stranger or a customer.
- With `task_hours`, P4 shows **Not covered** until staff confirm `agents_forget_after_task_hours`: the gate forgets by the clock, and an agent may not.
- `confirmed_on` must be a real date, not older than a year. If a tool was approved more than a day later, look through the list again.
- `keptgate check` shows what the number 250000 means for each payment tool, because only a person can notice a wrong unit.

What a person sees before they say yes, and what that yes covers:

- A yes now covers the reasons on the screen as well as the values. If a new reason comes up, or something
  on the screen changed, a person is asked again and told that the earlier yes has ended.
- A question about customer data says that the message leaves the company, or goes to one customer, because an address can look like your own.
- Requests for the same account or order are added up, so two harmless questions cannot hide a harmful whole.
- Both screens show who wrote every value and when. For a target that is always the first writer and the
  least trusted one, however long ago.
- A request for a new account says which account it replaces, and needs the password again. Set `name` in
  `[suppliers]` and `supplier` on the tool for it.
- A yes for a file or for something to delete ends when an agent uses the same name in another action.
- A value never becomes more trusted by going through a tool. **This can block more than before:** if an agent
  sent an account somewhere before staff wrote it, staff add it to the supplier file by hand. For a tool that
  only searches, set `looks_things_up = true`.
- The same goes for what a tool with the label `staff` returns: it counts as from staff only if everything it is
  given does. Set `looks_things_up = true` for a search in what staff wrote. `keptgate check` lists these tools.
- If a request changes while it is on the screen, it says so, and takes no yes for two seconds.
  The same happens if the request above it goes away, so that a double click cannot answer two, and to every request that
  comes in while the page is open. Those take no "no" either.
- Digits on several lines are no longer read as one number, because a chat shows the messages of different people
  below each other. A lookup that answers with an error blocks the action, even if it repeats the question.
- After a no, an agent cannot ask about the same account, order, address or item for an hour, whatever else it changes. After three noes
  within an hour, it can ask nothing until staff let it, with one button in the browser or one word in `keptgate waiting`.
- New accounts and payments stand above everything else that waits. The button says what it does, such as "Yes, pay ₹3,00,000".
- Kept no longer hangs if the program that started it does not read what it prints.
- `keptgate check` also names columns in the settings that the supplier or order file does not have.
- A yes that was given before the update and not used yet is asked for again.

## 0.1.2

The gate decides exactly as before.

- New screens. Every screen now shows the same picture: the company on the left, the outside world on the
  right, and the gate between them. A line shows a value on its way, and its colour says who wrote it.
- The screens are white and black. Colour is left for what needs attention.
- The gate is drawn as five strokes, one for each promise. A promise that does not hold leaves a gap, also in
  the small mark at the top of every screen.
- The screens have their own typeface, Anek Latin, built into the program. Nothing is loaded from the internet.

## 0.1.1

The gate decides exactly as in 0.1.0.

- Kept can be listed in the [MCP Registry](https://registry.modelcontextprotocol.io), where programs look
  for MCP servers. `server.json` describes it, and each release registers itself.
- The text on PyPI shows how to connect an agent that can only start a local program.

## 0.1.0

The first version.

- The gate: MCP in both directions, five promises, approvals by named staff, a log that shows if it was
  changed, and a watch mode that stops nothing.
- The screens: stories, promises, waiting requests, activity, and trying a change on past activity.
- Yes or no in a terminal, with `keptgate waiting`, for staff who do not want to open the screens.
- A Python package with the program inside, so `pip` installs Kept without Rust. It also has the part for
  tools that are Python functions, and can start the gate itself.
- `may_have_no_destination` for tools such as a calendar event without guests, and `unseen` for files and
  invitations that the gate cannot look into. Both came out of testing Kept on AgentDojo.
- AgentDojo, a public test: 949 attacks and 97 normal tasks, with every result saved and compared.
- Attack scripts, normal work, and a tool that breaks the gate on purpose to test the tests.

Settings, the file format of the log and the screens can still change before 1.0.
