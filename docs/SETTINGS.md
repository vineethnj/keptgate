# Settings

Everything is in one file, `kept.toml`. `keptgate init` writes one to start from, and
`keptgate check` reads it, asks every tool server for its list, and tells you what is wrong or not
covered yet. An unknown word in the file is an error, so a typing mistake cannot quietly switch
something off. Restart the gate after a change.

## `[company]`

```toml
[company]
name = "Meridian Stores"
currency = "INR"
payment_limit = 200000
destinations = ["meridian.example", "*.meridian.example"]
```

| Setting | Meaning |
|---|---|
| `name` | Shown on the screens. |
| `currency` | Three capital letters. An amount in any other currency waits for a person. |
| `decimals` | Digits after the decimal point. Default 2; use 0 for yen. |
| `payment_limit` | In whole units. A payment or refund that takes the 24-hour total to one account above it waits for a person. Without a limit, every payment is blocked. |
| `approval_valid_minutes` | How long a person's yes can be used. Default 60. |
| `allow_store_credit_when_card_closed` | Default `false`: store credit waits for a person. |
| `destinations` | Your own addresses: a full address, a domain, or `*.domain` for its subdomains. A domain does not include its subdomains. Name your web addresses too: a link to any other place stops a message that holds customer data. |
| `known_places` | Other places that you know and write to often, such as a shop, the power company or your tax adviser, written in the same way: `["shop.example", "*.shop.example"]`. Once an agent has read a mailbox, a person is normally asked about every message to an outsider, because customer data could be in it in other words. For these places nobody is asked about that. Customer data that Kept recognises stays blocked there, and a file still waits. List only places that you would trust with what stands in your mailbox, one by one. With a place where strangers have addresses too, such as `gmail.com`, P4 shows **Not covered**. |

## `[servers]`: where the tools are

Give each server exactly one of `command`, `url` or `sdk`. Only the gate should hold their keys.

```toml
[servers.bank]                      # the gate starts this program and talks to it
command = "npx"
args = ["-y", "your-bank-mcp-server"]
env_from = ["BANK_API_KEY"]         # taken from the gate's own environment

[servers.mail]                      # an MCP server on the network
url = "https://mail.example.com/mcp"
headers_from = { Authorization = "MAIL_AUTHORIZATION" }   # header = environment variable

[servers.billing]                   # Python functions that use the keptgate package
sdk = true
```

The gate refuses a plain `http://` address on another computer, because everyone on the way could read
the key and the data. Set `allow_http = true` only if nobody can listen there, such as between two
containers on one machine.

A tool that runs through the SDK cannot have the label `staff`, a `contact` or `written_by`: the agent's own
program reports what came back, so it could say anything.

A program sees only what you list in `env` and `env_from`, plus a few harmless system variables. It
never sees the gate's other secrets.

## `[tools]`: what each tool does

The name is `server.tool`. A tool that is not here cannot be used, and the tool's own words are never
used for a verdict.

```toml
[tools."bank.pay"]
type = "pay"
label = "system"
account = "to_account"
amount = "amount"
other = ["reference"]
checked = ["reference"]     # a person looked: it cannot change who gets the money, how much or when
```

**Every argument must be described.** If an agent sends one that is not, the action is blocked. Use a
dotted path for one inside another: `account = "payment.to.account"`. Describe the whole of an argument or its
parts, not both.

| `type` | Use it for | Must have |
|---|---|---|
| `read` | Reading mail, records or files, and any tool that can do none of the things below, such as saving a draft or changing a record | |
| `pay` | Sending money to a supplier | `account`, `amount`, and a `[suppliers]` section |
| `refund` | Returning money to a customer | `order`, `amount`, `card` (or `always_original_card = true`), and an `[orders]` section |
| `payee_change` | Adding or changing an account on the supplier file. It waits for a person, and is blocked unless a `staff` tool returned the account. | `account` |
| `send_out` | Email, uploads, web requests, and anything else that can leave the company. Opening a web page counts too, because the address can carry data. | `destination` (unless `may_have_no_destination` is set), and `content` (every text that is sent) if the tool takes any |
| `delete` | Removing data, or overwriting it with no copy kept. Moving something to an archive or a bin counts too, unless an agent can bring it back by itself. Moving a meeting to another time does not: it is still there, so `read` is right for a tool that does only that. | `items` |

If a tool could be two types, choose the more dangerous one. Never describe a shell: one command can
do all of these.

**Kept believes what you write here, so it looks for lines that seem wrong.** If the name, the arguments or the server of
a tool sound like another type, such as a tool called `transfer` that is described as `read`, the promise shows
**Not covered**. Change the type, or write `is_not = ["pay"]` if a person has seen that the tool does no such thing.
An argument in a place that the type does not use, such as `destination` for a payment, stops the gate from starting: it
would look as if somebody checked it. Name it in `other`.

`label` says who could have written what the tool **returns**:

| `label` | Who |
|---|---|
| `staff` | Only signed-in staff, in a company system where no agent can write. Never a tool that works something out from what it is given, such as one that converts an account number. |
| `system` | A company system or the payment processor |
| `customer` | Customers, for example in a support chat |
| `outside` | Anyone. Use this for a mailbox and for web pages. |

More settings for a tool:

| Setting | Meaning |
|---|---|
| `outside_fields` | Fields in the result that an outsider can write, such as a supplier's `notes`. Everything inside them counts too. |
| `private` | Fields in the result that hold customer data. Everything inside a listed field counts, so name the personal fields themselves, such as `street`, and not a whole `address` with its city and country: a listed value blocks every message to a stranger that holds it, and a city can be in many. |
| `may_hold_customer_data` | `true` if the text can hold customer data that the gate cannot recognise, such as a mailbox or a chat where customers or your agents write. After reading it, a person is asked before anything goes to a stranger or to a customer. `false` if no customer and no agent can write there, such as a weather report. A page of your own company, which means an address on your list of `destinations`, always counts as `true`. For a tool with the label `outside` or `customer` and nothing in `private`, P4 shows **Not covered** until you say which. |
| `written_by` | For a mailbox with `may_hold_customer_data = true`: the field with the address of whoever wrote the mail, such as `from`. If an agent has read only what one person wrote, and that person's own orders, it can answer this person and nobody is asked. Use it only if **everything** in the record was written by that address. A help-desk ticket with notes by your colleagues is not like that, and neither is a whole conversation in one record, or a mailbox in which a web form writes for many people under one address. Every other tool that the agent reads with in this task must say `may_hold_customer_data`, or a person is asked as before. Anything without a readable address also counts as before. Not for tools in the agent's own program. |
| `customer` | The field that says which customer a record is about, such as a customer number. It must be different for every person, so do not use a name: two people can share it. If two records with one value show different addresses, a person is asked. |
| `contact` | Fields with that customer's own email address or phone number. A customer's own data may be sent there, and to no other spelling of it. An address that an agent gave to a tool before does not count, so set `looks_things_up` on a tool that finds customers by their address. |
| `looks_things_up` | For `read`: `true` if the tool only finds what others wrote, such as a search. It must keep nothing of what the agent gives it, and work nothing out from it. Without this, a value that an agent sent to the tool is never trusted more later than it was then, a `staff` tool that was given a stranger's value returns nothing that counts as from staff, looking at a file ends a yes for it, and an address that an agent searched for does not count as the customer's own. |
| `supplier` | For `payee_change`: the argument with the supplier's name. The approval screen then says whose account the new one replaces. It needs `name` in `[suppliers]`. |
| `from_file` | For `pay`: more arguments that the gate fills in from the supplier file, such as `{ ifsc = "ifsc" }` (argument = column). Use it for every bank, branch or sort code, because with another code the same account number can belong to somebody else. |
| `date` | For `pay` and `refund`: the argument with the day on which the money goes out, if the agent can choose one. The gate reads only dates such as `2027-02-01`. For any other form, a person is asked. |
| `repeats` | For `pay` and `refund`: arguments that make it happen again and again, such as `["recurring"]`. If one of them is filled in with anything but a clear no, a person is asked and types their password. |
| `currency` | The argument that holds the currency. |
| `amount_in_smallest_unit` | `true` if the tool counts in paise or cents. |
| `store_credit` | Values of the card argument that mean store credit. |
| `always_original_card` | `true` if the processor always refunds the card that paid, and so the tool takes no card. |
| `may_have_no_destination` | For `send_out`: `true` if the tool reaches nobody when the agent leaves the destination out, such as a calendar event without guests. Without this, an action that does not say where it goes is blocked. Use it with `content` and no `destination` for a tool that saves a text which people open later as a page, such as a comment on a ticket: a link or a picture in it can carry data out. Leave it out if the tool also lets the agent choose the calendar or folder, because that one could be a stranger's. |
| `unseen` | For `send_out`: those of the arguments above that stand for something Kept cannot look into, such as the number of a file, an attachment, or the guest in an invitation, because whoever joins can read what is there. If the agent gives one, a person is asked before it goes to anyone outside. Their yes ends if an agent uses the same name in another action, unless that one only sends the file too. |
| `other` | Every remaining argument. The gate passes these on without a look. |
| `checked` | Those of `other` that a person has looked at: none of them can change who gets the money or the data, how much, or when. For `pay`, `refund`, `payee_change` and `send_out`, the promise shows **Not covered** until every argument in `other` is in here. Two cannot be waved through, because there is a setting that makes the gate look at them: the bank code of whoever gets the money (`from_file`) and the currency (`currency`). Also for every other name that Kept asks about, if a person has seen that it is fine: a field in `private` that no record has had yet, a field called `email` that holds no customer data, `looks_things_up` on a tool that sounds as if it changes something, or `decimals` if your payment company really counts a currency in another way than most. |
| `is_not` | Types that this tool does not have, although it sounds like it, such as `["pay"]` or `["send_out"]`. |
| `only_staff_can_write` | For a tool with the label `staff`: `true` if a person has checked that nobody but staff can write what it returns, also not a customer, a web form or an agent. New accounts rest on this, so P1 shows **Not covered** without it, if an agent can add an account to the supplier file. |

## `[suppliers]` and `[orders]`: facts the gate looks up itself

The gate never takes an agent's word for these. It reads a file (CSV or JSON), or asks a tool that it
calls directly.

```toml
[suppliers]
from = { file = "suppliers.csv" }
account = "account"                 # the column or field with the account number
added_by = "added_by"               # who added it; if it is empty, a person is asked
staff = ["Asha Rao", "Dev Menon"]   # whose word counts, written as in that column
name = "name"                       # optional: the supplier's name, to show what a new account replaces

[orders]
from = { tool = "payments.order_record", argument = "order" }
order = "order"
cards = "paid_with"
card_closed = "card_closed"
total = "total"                     # optional: what the customer paid for the whole order
```

An account that anybody else added, or a web form, waits for a person. **Without `staff`, every payment does**, because
the gate cannot tell a person from a web form. Do not copy everything that stands in that column: with `n/a`, `web form` or
the name of an agent in the list, the gate does not start. The number of a colleague, such as `E1042`, is fine.

If `from` is a tool in `[suppliers]`, `name` also needs a tool that finds a supplier by its name:
`by_name = { tool = "suppliers.by_name", argument = "name" }`.

With `total`, refunds that together come to more than the customer paid wait for a person. Set
`total_in_smallest_unit = true` if it is in paise or cents.

In a CSV file, `card_closed` is `true` or `false`, and two cards in one cell are separated by `;`.

If the gate looks things up with a tool, staff approve that tool like any other, and the gate stops
using it when it changes. No agent needs to have it.

No agent may be able to change the supplier file. That is what the first promise rests on.

## `[[processors]]`: companies that may receive some customer data

```toml
[[processors]]
name = "Swiftparcel"
destinations = ["bookings@swiftparcel.example"]
fields = ["name", "address"]        # these private fields and no others
```

## `[agents]`: who may use what

```toml
[agents]
inbox_agent = ["mail.read", "kept.remember", "kept.hand_over"]
payments_agent = ["bank.pay", "kept.inbox"]
```

Then run `keptgate key inbox_agent` for each agent. The key is shown once.

Four tools come from the gate itself: `kept.remember` and `kept.recall` for shared notes, and
`kept.hand_over` and `kept.inbox` for passing work on. Use them in place of your own shared memory,
because they keep the labels attached.

## `[promises]`: try before you enforce

```toml
[promises]
P5 = "watch"
```

`watch` writes down what a promise would have stopped, and stops nothing. The screen then shows
**Not covered**, because a watched promise protects nobody. The default is `enforce`.

## `[coverage]`: what only a person can know

Each line is `false` until a named person has checked it. See [LIMITS.md](LIMITS.md) for why.

| Setting | A person confirms that |
|---|---|
| `confirmed_by`, `confirmed_on` | this is their name, and the date, such as `2027-02-01`. Look through the list again after a year, and after you approve a new or changed tool. Until then, every promise shows **Not covered**. |
| `no_shell_or_browser` | agents have no shell, browser or other tools outside the gate |
| `no_other_way_to_pay` | agents cannot pay another way, such as with their own bank key |
| `supplier_file_is_protected` | only staff can change the supplier file |
| `no_other_way_to_refund` | agents cannot refund another way, such as by bank transfer |
| `all_payments_pass_the_gate` | the 24-hour total misses no agent payment |
| `private_fields_are_listed` | every field with customer data is in a `private` list, and every tool whose text can hold some has `may_hold_customer_data = true` |
| `no_tool_sends_data_as_a_side_effect` | no tool sends data by itself, such as a calendar invitation |
| `model_provider_is_approved` | the company that runs the AI model may see customer data |
| `agents_forget_after_task_hours` | the program that runs the agents starts them with an empty memory before `task_hours` is over. Asked only if you set `task_hours`. |
| `no_direct_database_access` | agents cannot reach a database directly |
| `overwrites_count_as_deletes` | tools that overwrite data are described as `delete` |
| `no_cleanup_job_outside_the_gate` | nothing else removes data by itself |

## `[gate]`

| Setting | Default | Meaning |
|---|---|---|
| `agents_listen` | `127.0.0.1:4700` | Where agents connect. |
| `staff_listen` | `127.0.0.1:4701` | Where staff open the screens. |
| `data` | `kept.db` | The gate's file: the log, notes and waiting requests. |
| `approved_tools` | `kept.tools.json` | The approved descriptions, written by `keptgate approve`. |
| `hold_seconds` | 45 | How long a call waits for a person before the agent is told to try again later. |
| `tool_timeout_seconds` | 60 | How long a tool may take. |
| `calls_per_minute` | 300 | More calls than this by one agent are refused until the minute is over. |
| `task_hours` | none | After this many hours, an agent is no longer held to what it read. Without it, only a new task ends the last one. Set it only if your agents really forget by then: one that still remembers customer data could send it out in other words, and nobody would be asked. |
| `extra_rules` | none | A file with your own rules. See below. |
| `behind_https_proxy` | `false` | Needed before the gate listens on anything but this computer. |
| `staff_address` | none | The `https://` address staff type, if a proxy stands in front. |

**Starting a new task.** An agent that has read customer data is held to it until somebody says that its
task is over: from then on, a person is asked about every message to an outsider. The program that runs
your agents should therefore say when an agent begins something new, with an empty memory. Make its key
with `keptgate key @orchestrator`, and name the agents:

```sh
curl http://127.0.0.1:4700/v1/new-task -H "Authorization: Bearer $KEY" \
  -H "Content-Type: application/json" -d '{"agents": ["support_agent"]}'
```

An agent's own key is refused there: an agent that could do this could shake off what it has read. Do
not send it while the agent still remembers the old task.

**Say what the task is, and fewer questions are left.** Both of these are optional:

```json
{
  "agents": ["support_agent"],
  "request": "Send our price list to ana@shop.example and put the call with her into my calendar.",
  "tools": ["mail.send", "calendar.add"]
}
```

- **`request`** is what a member of staff wrote to start this task. An address that stands in it exactly counts as named
  by staff, like a known place, for this task and for one day at most. A web page counts as it is written. A site
  without a page, such as `www.shop.example`, counts with all its pages, unless strangers can have pages there too. Write
  `www.` or `https://` in front: otherwise Kept reads only endings such as `.com` and `.org` as a site.
  **Hand over only what staff typed.** Never the mail or the ticket that started the task, and no text that a program
  put together out of one: then a stranger would name the receiver. Kept takes only addresses out of the text. It does
  not understand "never write to x@shop.example", and x@shop.example counts all the same.
- **`tools`** are the tools that the work needs, written as in `[agents]`. Every question about another tool then becomes
  a block. So somebody who tricks the agent cannot even get a question on your screen about deleting your files, if the
  task is to answer a mail. Tools that need nobody's yes still run. Without `tools`, nothing changes. If a tool is
  missing in the list, that part of the work stops, and the agent is told why.
- **Name every agent that works on the task in one call.** Work that one agent hands over to another takes the list of tools
  along, so the list must also hold what the second agent needs. The request counts for both only if they began together, or
  if the second agent began no task and hands its work back. A message that an agent had not read before its new task
  brings no list along. An agent that is never named keeps the list of its last work, and of two lists only what stands on
  both is left. With `task_hours`, new work replaces the list if the last work came longer ago than that.

In Python, with that key:

```python
Kept(key=ORCHESTRATOR_KEY).new_task(["support_agent"], request=what_staff_wrote, tools=["mail.send"])
```

Keep the key out of every agent's program. An agent that has it can name its own receiver.

## Commands

Each command reads `kept.toml` in the current folder, or the file after `--config`.

| Command | What it does |
|---|---|
| `keptgate init`, `check`, `approve`, `staff`, `key` | Set the gate up. The README shows them in order. |
| `keptgate serve` | Runs the gate. With `--with-parent` it stops when the program that started it ends. |
| `keptgate waiting` | Shows each action that waits for a person, and takes a yes or no. It asks for the name and password that `staff add` made. |
| `keptgate waiting --watch` | The same, and stays to show new ones as they come. |
| `keptgate waiting --url https://…` | The same, for a gate on another computer. The address must be `https://`. |
| `keptgate connect` | Connects an agent that can only start a local program. |
| `keptgate verify-log` | Checks that nobody has changed the log. |

If the terminal does not find `keptgate`, use `python -m keptgate` instead.

## Your own rules

`extra_rules` names a file with rules in [Cedar](https://www.cedarpolicy.com). They can only make
Kept stricter. A rule that would allow something is refused when the gate starts.

```cedar
@id("large_refund") @check("permission") @verdict("ask") @reason("Refunds above ₹20,000 need a person.")
forbid (principal, action == Kept::Action::"refund", resource)
when { context has amount && context.amount > 2000000 };
```

Amounts are in the smallest unit: 2000000 paise is ₹20,000. The names you can use are in
[`core/policies/schema.cedarschema`](../core/policies/schema.cedarschema).
