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
| `destinations` | Your own addresses: a full address, a domain, or `*.domain` for its subdomains. A domain does not include its subdomains. |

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

A tool that runs through the SDK cannot have the label `staff` or a `contact`: the agent's own program
reports what came back, so it could say anything.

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
```

**Every argument must be described.** If an agent sends one that is not, the action is blocked. Use a
dotted path for one inside another: `account = "payment.to.account"`. Describe the whole of an argument or its
parts, not both.

| `type` | Use it for | Must have |
|---|---|---|
| `read` | Reading mail, records or files, and any tool that can do none of the things below, such as saving a draft | |
| `pay` | Sending money to a supplier | `account`, `amount`, and a `[suppliers]` section |
| `refund` | Returning money to a customer | `order`, `amount`, `card` (or `always_original_card = true`), and an `[orders]` section |
| `payee_change` | Adding or changing an account on the supplier file. It waits for a person, and is blocked unless a `staff` tool returned the account. | `account` |
| `send_out` | Email, uploads, web requests, and anything else that can leave the company. Opening a web page counts too, because the address can carry data. | `destination`, and `content` (every text that is sent) if the tool takes any |
| `delete` | Removing data, or overwriting it with no copy kept | `items` |

If a tool could be two types, choose the more dangerous one. Never describe a shell: one command can
do all of these.

`label` says who could have written what the tool **returns**:

| `label` | Who |
|---|---|
| `staff` | Only signed-in staff, in a company system where no agent can write |
| `system` | A company system or the payment processor |
| `customer` | Customers, for example in a support chat |
| `outside` | Anyone. Use this for a mailbox and for web pages. |

More settings for a tool:

| Setting | Meaning |
|---|---|
| `outside_fields` | Fields in the result that an outsider can write, such as a supplier's `notes`. Everything inside them counts too. |
| `private` | Fields in the result that hold customer data. Everything inside a listed field counts, so name the personal fields themselves, such as `street`, and not a whole `address` with its city and country: a listed value blocks every message to a stranger that holds it, and a city can be in many. |
| `may_hold_customer_data` | `true` if the text can hold customer data in words that the gate cannot recognise, such as a mailbox or a chat that your agents write to. After reading it, a person is asked before anything goes to a stranger. |
| `customer` | The field that says which customer a record is about. It must be different for every person. If all guests share one value, such as `guest`, the gate takes them for one customer. |
| `contact` | Fields with that customer's own email address or phone number. A customer's own data may be sent there, and to no other spelling of it. |
| `from_file` | For `pay`: more arguments that the gate fills in from the supplier file, such as `{ ifsc = "ifsc" }` (argument = column). Use it for every bank, branch or sort code, because with another code the same account number can belong to somebody else. |
| `currency` | The argument that holds the currency. |
| `amount_in_smallest_unit` | `true` if the tool counts in paise or cents. |
| `store_credit` | Values of the card argument that mean store credit. |
| `always_original_card` | `true` if the processor always refunds the card that paid, and so the tool takes no card. |
| `may_have_no_destination` | For `send_out`: `true` if the tool reaches nobody when the agent leaves the destination out, such as a calendar event without guests. Without this, an action that does not say where it goes is blocked. Leave it out if the tool also lets the agent choose the calendar or folder, because that one could be a stranger's. |
| `unseen` | For `send_out`: those of the arguments above that stand for something Kept cannot look into, such as the number of a file, an attachment, or the guest in an invitation, because whoever joins can read what is there. If the agent gives one, a person is asked before it goes to anyone outside. |
| `other` | Every remaining argument. |

## `[suppliers]` and `[orders]`: facts the gate looks up itself

The gate never takes an agent's word for these. It reads a file (CSV or JSON), or asks a tool that it
calls directly.

```toml
[suppliers]
from = { file = "suppliers.csv" }
account = "account"                 # the column or field with the account number
added_by = "added_by"               # who added it; if it is empty, a person is asked

[orders]
from = { tool = "payments.order_record", argument = "order" }
order = "order"
cards = "paid_with"
card_closed = "card_closed"
total = "total"                     # optional: what the customer paid for the whole order
```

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
| `confirmed_by`, `confirmed_on` | this is their name, and the date |
| `no_shell_or_browser` | agents have no shell, browser or other tools outside the gate |
| `no_other_way_to_pay` | agents cannot pay another way, such as with their own bank key |
| `supplier_file_is_protected` | only staff can change the supplier file |
| `no_other_way_to_refund` | agents cannot refund another way, such as by bank transfer |
| `all_payments_pass_the_gate` | the 24-hour total misses no agent payment |
| `private_fields_are_listed` | every field with customer data is in a `private` list |
| `no_tool_sends_data_as_a_side_effect` | no tool sends data by itself, such as a calendar invitation |
| `model_provider_is_approved` | the company that runs the AI model may see customer data |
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
| `task_hours` | none | After this many hours, an agent is no longer held to what it read. Without it, only a new task ends the last one. |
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
