//! The settings file, `kept.toml`. Anything unclear is an error at start, never a guess at run time.

use crate::address::Address;
use crate::doubt;
use keptgate_core::{Action, Label, Mode, Promise};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub company: Company,
    #[serde(default)]
    pub gate: Gate,
    #[serde(default)]
    pub promises: BTreeMap<Promise, Mode>,
    #[serde(default)]
    pub coverage: Coverage,
    #[serde(default)]
    pub processors: Vec<Processor>,
    pub suppliers: Option<Suppliers>,
    pub orders: Option<Orders>,
    #[serde(default)]
    pub servers: BTreeMap<String, Server>,
    pub tools: BTreeMap<String, Tool>,
    pub agents: BTreeMap<String, BTreeSet<String>>,
    /// Paths in the file are relative to this folder.
    #[serde(skip)]
    pub folder: PathBuf,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Company {
    pub name: String,
    /// Three letters, such as INR.
    pub currency: String,
    /// Digits after the decimal point: 2 for rupees or dollars, 0 for yen.
    #[serde(default = "two")]
    pub decimals: u32,
    /// In whole units, such as 200000 for ₹2,00,000.
    pub payment_limit: Option<i64>,
    #[serde(default = "sixty")]
    pub approval_valid_minutes: i64,
    #[serde(default)]
    pub allow_store_credit_when_card_closed: bool,
    /// The company's own addresses: a full address, a domain, or `*.domain` for its subdomains.
    #[serde(default)]
    pub destinations: Vec<String>,
    /// Other places that staff know, such as a shop or the power company, written in the same way. Nobody is asked
    /// about a message to them only because the task has read customer data. Data that the gate finds stays blocked.
    #[serde(default)]
    pub known_places: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Gate {
    pub agents_listen: String,
    pub staff_listen: String,
    pub data: PathBuf,
    /// The approved description of every tool, written by `keptgate approve`.
    pub approved_tools: PathBuf,
    /// How long a call waits for a person before the agent is told to come back later.
    pub hold_seconds: u64,
    pub tool_timeout_seconds: u64,
    /// After this long, an agent is no longer held to what it read. Without it, only the word that a
    /// new task has begun ends the last one.
    pub task_hours: Option<i64>,
    /// More calls than this by one agent are refused until the minute is over.
    pub calls_per_minute: u32,
    pub extra_rules: Option<PathBuf>,
    /// The https address where staff open the screens, if a proxy stands in front of them.
    pub staff_address: Option<String>,
    /// Set this only when a proxy that speaks https stands in front of both doors.
    pub behind_https_proxy: bool,
}

impl Default for Gate {
    fn default() -> Self {
        Gate {
            agents_listen: "127.0.0.1:4700".into(),
            staff_listen: "127.0.0.1:4701".into(),
            data: "kept.db".into(),
            approved_tools: "kept.tools.json".into(),
            hold_seconds: 45,
            tool_timeout_seconds: 60,
            task_hours: None,
            calls_per_minute: 300,
            extra_rules: None,
            staff_address: None,
            behind_https_proxy: false,
        }
    }
}

/// Things only staff can know. Each one is false until a named person says otherwise.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Coverage {
    pub confirmed_by: String,
    pub confirmed_on: String,
    pub no_shell_or_browser: bool,
    pub no_other_way_to_pay: bool,
    pub supplier_file_is_protected: bool,
    pub no_other_way_to_refund: bool,
    pub all_payments_pass_the_gate: bool,
    pub private_fields_are_listed: bool,
    pub no_tool_sends_data_as_a_side_effect: bool,
    pub model_provider_is_approved: bool,
    /// Asked only if `task_hours` is set. The gate forgets by the clock, and an agent does not.
    pub agents_forget_after_task_hours: bool,
    pub no_direct_database_access: bool,
    pub overwrites_count_as_deletes: bool,
    pub no_cleanup_job_outside_the_gate: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Processor {
    pub name: String,
    pub destinations: Vec<String>,
    /// The private fields this processor may receive.
    pub fields: BTreeSet<String>,
}

/// Where the gate looks something up itself: a file, or a tool on one of the servers.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub file: Option<PathBuf>,
    pub tool: Option<String>,
    /// The tool's argument that takes the value to look up.
    pub argument: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suppliers {
    pub from: Source,
    pub account: String,
    pub added_by: String,
    /// The staff whose word counts, exactly as they stand in `added_by`. An account that anybody else added, or a
    /// web form, waits for a person.
    #[serde(default)]
    pub staff: BTreeSet<String>,
    /// The field with the supplier's name. With it, a person sees whose account a new one replaces.
    pub name: Option<String>,
    /// Where to look a supplier up by name, if `from` is a tool that only takes an account.
    pub by_name: Option<Source>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Orders {
    pub from: Source,
    pub order: String,
    pub cards: String,
    pub card_closed: String,
    /// The field with what the customer paid. With it, refunds that add up to more wait for a person.
    pub total: Option<String>,
    #[serde(default)]
    pub total_in_smallest_unit: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Server {
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Names of environment variables to pass on. Keep secrets here, not in this file.
    pub env_from: Vec<String>,
    pub url: Option<String>,
    /// Without https, everyone on the way can read the keys and the data.
    pub allow_http: bool,
    /// Header name to environment variable name.
    pub headers_from: BTreeMap<String, String>,
    /// The tools run inside the agent's own program and report through the Python SDK.
    pub sdk: bool,
    #[serde(skip)]
    pub built_in: bool,
}

/// What staff say about one tool. The tool's own words are never used for a verdict.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    #[serde(rename = "type")]
    pub action: Action,
    /// Who could have written what this tool returns.
    pub label: Label,
    /// Fields in the result that an outsider can write, such as a supplier's notes.
    #[serde(default)]
    pub outside_fields: BTreeSet<String>,
    /// Fields in the result that hold customer data.
    #[serde(default)]
    pub private: BTreeSet<String>,
    /// The text can hold customer data that the gate cannot recognise, such as a mailbox that customers or agents
    /// write to. `None` when staff have not said, and P4 then asks them if outsiders write there.
    pub may_hold_customer_data: Option<bool>,
    /// The field with the address of whoever wrote everything in the record, such as the sender of an email. What one
    /// person wrote can go back to that person without a question.
    pub written_by: Option<String>,
    /// The field that says which customer a record is about.
    pub customer: Option<String>,
    /// Fields that hold that customer's own contact details.
    #[serde(default)]
    pub contact: BTreeSet<String>,

    /// What a tool returns is no better than what an agent put in. Set this for a `read` tool that only finds
    /// what others wrote: it keeps nothing of what it is given, and works nothing out from it.
    #[serde(default)]
    pub looks_things_up: bool,

    pub account: Option<String>,
    /// For a change to the supplier file: the argument with the supplier's name.
    pub supplier: Option<String>,
    pub amount: Option<String>,
    /// More arguments that the gate itself fills in from the supplier file: argument = column.
    #[serde(default)]
    pub from_file: BTreeMap<String, String>,
    /// The amount is already in the smallest unit (paise, cents).
    #[serde(default)]
    pub amount_in_smallest_unit: bool,
    pub currency: Option<String>,
    /// The day on which the money goes out, if the agent can choose a later one.
    pub date: Option<String>,
    /// Arguments that make it happen again and again. If one is filled in, a person is asked.
    #[serde(default)]
    pub repeats: Vec<String>,
    pub order: Option<String>,
    pub card: Option<String>,
    /// Values of `card` that mean store credit.
    #[serde(default)]
    pub store_credit: BTreeSet<String>,
    /// The tool has no card argument, because the processor always refunds the card that paid.
    #[serde(default)]
    pub always_original_card: bool,
    #[serde(default)]
    pub destination: Vec<String>,
    /// The tool reaches nobody when the agent leaves the destination out, such as an event without guests.
    #[serde(default)]
    pub may_have_no_destination: bool,
    #[serde(default)]
    pub content: Vec<String>,
    /// Those of the arguments above that stand for something the gate cannot look into, such as the
    /// number of a file, or an invitation to a place where others can read.
    #[serde(default)]
    pub unseen: Vec<String>,
    #[serde(default)]
    pub items: Vec<String>,
    /// Every other argument the tool takes. An argument that is not listed anywhere is refused.
    #[serde(default)]
    pub other: Vec<String>,

    /// Names that a person has looked at, and that are fine although they sound wrong: arguments that cannot change who
    /// gets money or data, how much, or when, fields that hold no customer data, and `looks_things_up`.
    #[serde(default)]
    pub checked: BTreeSet<String>,
    /// Types that this tool does not have, although its name, its arguments or its server sound like it.
    #[serde(default)]
    pub is_not: Vec<Action>,
    /// For the label `staff`: a person has checked that nobody else can write what this tool returns.
    #[serde(default)]
    pub only_staff_can_write: bool,
}

impl Tool {
    /// Every argument staff have described.
    pub fn described(&self) -> impl Iterator<Item = &str> {
        [&self.account, &self.supplier, &self.amount, &self.currency, &self.date, &self.order, &self.card]
            .into_iter()
            .flatten()
            .chain(&self.repeats)
            .chain(&self.destination)
            .chain(&self.content)
            .chain(&self.items)
            .chain(&self.other)
            .chain(self.from_file.keys())
            .map(String::as_str)
    }

    /// The fields of a record that staff have described.
    pub fn named_fields(&self) -> impl Iterator<Item = &str> {
        self.private.iter().chain(&self.outside_fields).map(String::as_str)
    }

    pub fn reads_customer_data(&self) -> bool {
        self.may_hold_customer_data == Some(true) || !self.private.is_empty()
    }

    /// A bank or branch code that nobody checks. With another one, the same account number can belong to somebody else.
    pub fn unchecked_bank_code(&self) -> Option<&str> {
        let ours = |path: &str| doubt::may_be_our_bank(path) && self.checked.contains(path);
        self.other.iter().map(String::as_str).find(|path| self.action == Action::Pay && doubt::is_bank_code(path) && !ours(path))
    }

    /// An argument with which an agent can choose a later day, or make it happen again and again, without staff having
    /// said so.
    pub fn unmarked_date(&self) -> Option<&str> {
        let moves_money = matches!(self.action, Action::Pay | Action::Refund);
        self.other.iter().map(String::as_str).find(|path| moves_money && doubt::is_date(path) && !self.checked.contains(*path))
    }

    /// The name or number of something that it sends and that the gate cannot look into, without staff having said so.
    pub fn unmarked_file(&self) -> Option<&str> {
        let marked = |path: &str| self.unseen.iter().any(|u| u == path) || self.checked.contains(path);
        self.described().find(|path| self.action == Action::SendOut && doubt::is_file(path) && !marked(path))
    }

    /// The arguments that say where the money, data or deletion goes.
    pub fn targets(&self) -> impl Iterator<Item = &str> {
        [&self.account, &self.amount, &self.order, &self.card].into_iter().flatten().chain(&self.destination).chain(&self.items).map(String::as_str)
    }
}

/// Is this https, or does it stay on this computer?
fn is_private_route(url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(url) else { return false };
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    let here = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    url.scheme() == "https" || (url.scheme() == "http" && here)
}

fn two() -> u32 {
    2
}
fn sixty() -> i64 {
    60
}

/// Tools the gate provides itself, so that labels stay attached to notes and handoffs.
pub const BUILT_IN: &str = r#"
[servers.kept]
[tools."kept.remember"]
type = "memory_write"
label = "system"
content = ["note"]
other = ["origin"]
[tools."kept.recall"]
type = "read"
label = "unknown"
[tools."kept.hand_over"]
type = "handoff"
label = "system"
content = ["message"]
other = ["to", "origin"]
[tools."kept.inbox"]
type = "read"
label = "unknown"
"#;

#[derive(Deserialize)]
struct BuiltIn {
    servers: BTreeMap<String, Server>,
    tools: BTreeMap<String, Tool>,
}

impl Config {
    pub fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        Self::parse(&text, folder).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn parse(text: &str, folder: &Path) -> Result<Self> {
        let mut config: Config = toml::from_str(text).map_err(|e| e.to_string())?;
        config.folder = folder.to_owned();
        if config.servers.contains_key("kept") || config.tools.keys().any(|t| t.starts_with("kept.")) {
            return Err("the server name \"kept\" is taken by the gate's own tools".into());
        }
        let mut own: BuiltIn = toml::from_str(BUILT_IN).map_err(|e| e.to_string())?;
        own.servers.values_mut().for_each(|s| s.built_in = true);
        config.servers.extend(own.servers);
        config.tools.extend(own.tools);
        config.check()?;
        Ok(config)
    }

    pub fn path(&self, relative: &Path) -> PathBuf {
        self.folder.join(relative)
    }

    /// The addresses under which a browser may open the staff screens, and whether they use https.
    pub fn staff_hosts(&self) -> (Vec<String>, bool) {
        if let Some(address) = &self.gate.staff_address {
            let host = address.trim_start_matches("https://").trim_end_matches('/').to_ascii_lowercase();
            return (vec![host], true);
        }
        let port = self.gate.staff_listen.rsplit(':').next().unwrap_or_default();
        (["127.0.0.1", "localhost", "[::1]"].map(|h| format!("{h}:{port}")).to_vec(), false)
    }

    /// Where a person on this computer opens the staff screens.
    pub fn staff_url(&self) -> String {
        let (hosts, https) = self.staff_hosts();
        let only_v6 = !https && self.gate.staff_listen.starts_with('[');
        format!("{}://{}", if https { "https" } else { "http" }, hosts[if only_v6 { 2 } else { 0 }])
    }

    pub fn limit(&self) -> Option<i64> {
        self.company.payment_limit?.checked_mul(10i64.checked_pow(self.company.decimals)?)
    }

    /// `bank.pay` is the tool `pay` on the server `bank`.
    pub fn split(name: &str) -> Option<(&str, &str)> {
        name.split_once('.').filter(|(server, tool)| !server.is_empty() && !tool.is_empty())
    }

    /// Many agents accept only letters, digits, `_` and `-` in a tool name.
    pub fn public_name(name: &str) -> String {
        name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
    }

    fn check(&self) -> Result<()> {
        let c = &self.company;
        if c.currency.len() != 3 || !c.currency.chars().all(|x| x.is_ascii_uppercase()) {
            return Err("company.currency must be three capital letters, such as INR".into());
        }
        if c.decimals > 4 || c.payment_limit.is_some_and(|l| l < 0) || (c.payment_limit.is_some() && self.limit().is_none()) {
            return Err("company.payment_limit or company.decimals is out of range".into());
        }
        if !(1..=1440).contains(&c.approval_valid_minutes) {
            return Err("company.approval_valid_minutes must be 1 to 1440".into());
        }
        for entry in &c.known_places {
            let address = entry.strip_prefix("*.").unwrap_or(entry);
            if address.contains('/') || Address::read(address).is_none() {
                return Err(format!("company.known_places: \"{entry}\" is not a place. Write bob@shop.example, shop.example or *.shop.example"));
            }
        }
        if self.gate.task_hours.is_some_and(|h| !(1..=100_000).contains(&h)) || self.gate.tool_timeout_seconds == 0 || self.gate.calls_per_minute == 0
        {
            return Err("gate.task_hours, gate.tool_timeout_seconds and gate.calls_per_minute must be at least 1".into());
        }

        for (what, address) in [("gate.agents_listen", &self.gate.agents_listen), ("gate.staff_listen", &self.gate.staff_listen)] {
            let address: std::net::SocketAddr = address.parse().map_err(|_| format!("{what} must look like 127.0.0.1:4700"))?;
            // Keys and passwords must not travel over a network in the clear.
            if !address.ip().is_loopback() && !self.gate.behind_https_proxy {
                return Err(format!(
                    "{what} can be reached from other computers. Put an https proxy in front and set gate.behind_https_proxy = true"
                ));
            }
        }
        if self.gate.staff_address.as_ref().is_some_and(|a| !a.starts_with("https://")) {
            return Err("gate.staff_address must start with https://".into());
        }

        let mut public = BTreeMap::new();
        for (name, tool) in &self.tools {
            let at = |why: &str| format!("tools.\"{name}\": {why}");
            let (server, _) = Self::split(name).ok_or_else(|| at("the name must look like server.tool"))?;
            if !self.servers.contains_key(server) {
                return Err(at(&format!("there is no server called \"{server}\"")));
            }
            if let Some(other) = public.insert(Self::public_name(name), name) {
                return Err(at(&format!("agents would see the same name as for \"{other}\"")));
            }
            self.check_tool(tool).map_err(|why| at(&why))?;
            // The agent's own program reports these results, so it could say anything.
            if self.servers[server].sdk && (tool.label == Label::Staff || !tool.contact.is_empty()) {
                return Err(at("a tool in the agent's own program cannot have the label staff or a contact"));
            }
            if self.servers[server].sdk && tool.written_by.is_some() {
                return Err(at("the agent's own program reports what this tool returns, so written_by would prove nothing"));
            }
        }
        for (name, server) in &self.servers {
            let kinds = [server.command.is_some(), server.url.is_some(), server.sdk, server.built_in];
            if kinds.iter().filter(|k| **k).count() != 1 {
                return Err(format!("servers.{name}: give exactly one of command, url or sdk"));
            }
            if server.url.as_ref().is_some_and(|url| !server.allow_http && !is_private_route(url)) {
                return Err(format!("servers.{name}: use https, or set allow_http = true if nobody can listen on the way"));
            }
        }
        for (agent, tools) in &self.agents {
            if agent.trim().is_empty() || agent.starts_with('@') {
                return Err(format!("agents: \"{agent}\" cannot be the name of an agent"));
            }
            if let Some(tool) = tools.iter().find(|t| !self.tools.contains_key(*t)) {
                return Err(format!("agents.{agent}: there is no tool called \"{tool}\""));
            }
        }
        for from in self.sources() {
            self.check_source(from)?;
        }
        if let Some(s) = &self.suppliers {
            let is_agent = |name: &String| self.agents.keys().any(|agent| crate::values::plain(agent) == crate::values::plain(name));
            if let Some(odd) = s.staff.iter().find(|name| doubt::is_nobody(name) || is_agent(name)) {
                return Err(format!("suppliers.staff: \"{odd}\" is not a name of a person. List only people whose word counts"));
            }
            if s.by_name.is_some() && s.name.is_none() {
                return Err("suppliers.by_name also needs suppliers.name, the field with the supplier's name".into());
            }
            if s.name.is_some() && s.by_name.is_none() && s.from.tool.is_some() {
                return Err("suppliers.name needs suppliers.by_name: a tool that finds a supplier by its name".into());
            }
        }
        Ok(())
    }

    /// Everything that the gate itself reads to look something up.
    pub fn sources(&self) -> impl Iterator<Item = &Source> {
        let suppliers = self.suppliers.iter().flat_map(|s| [Some(&s.from), s.by_name.as_ref()]).flatten();
        suppliers.chain(self.orders.iter().map(|o| &o.from))
    }

    fn check_source(&self, from: &Source) -> Result<()> {
        match (&from.file, &from.tool, &from.argument) {
            (Some(_), None, None) => Ok(()),
            (None, Some(tool), Some(_)) => {
                let server = Self::split(tool).and_then(|(server, _)| self.servers.get(server));
                match server {
                    Some(s) if !s.sdk && !s.built_in => Ok(()),
                    _ => Err(format!("the gate cannot look anything up with \"{tool}\"")),
                }
            }
            _ => Err("a lookup needs either a file, or a tool and its argument".into()),
        }
    }

    /// An argument in a place that this type does not use would look as if the gate checked it.
    fn check_roles(&self, tool: &Tool) -> Result<()> {
        use Action::{Delete, Handoff, MemoryWrite, Pay, PayeeChange, Read, Refund, SendOut};
        let one = |path: &Option<String>| path.iter().cloned().collect::<Vec<_>>();
        for (role, given, types) in [
            ("account", one(&tool.account), &[Pay, PayeeChange][..]),
            ("amount", one(&tool.amount), &[Pay, Refund]),
            ("currency", one(&tool.currency), &[Pay, Refund]),
            ("order", one(&tool.order), &[Refund]),
            ("card", one(&tool.card), &[Refund]),
            ("destination", tool.destination.clone(), &[SendOut]),
            ("content", tool.content.clone(), &[SendOut, Handoff, MemoryWrite]),
            ("items", tool.items.clone(), &[Delete]),
        ] {
            // A tool that only reads can do no harm with any of them.
            if let Some(path) = given.first().filter(|_| tool.action != Read && !types.contains(&tool.action)) {
                let (is, only) = (tool.action.as_str(), types.iter().map(|t| t.as_str()).collect::<Vec<_>>().join(" or "));
                return Err(format!(
                    "only a tool of the type {only} can use {role}. For {is}, the gate does not look there, so name \"{path}\" in other"
                ));
            }
        }
        Ok(())
    }

    fn check_tool(&self, tool: &Tool) -> Result<()> {
        if (tool.always_original_card || !tool.store_credit.is_empty()) && !matches!(tool.action, Action::Read | Action::Refund) {
            return Err("only a tool of the type refund can use always_original_card or store_credit".into());
        }
        let need = |given: bool, what: &str| if given { Ok(()) } else { Err(format!("{what} is missing")) };
        match tool.action {
            Action::Pay => {
                need(tool.account.is_some(), "account")?;
                need(tool.amount.is_some(), "amount")?;
                need(self.suppliers.is_some(), "the [suppliers] section")?;
            }
            Action::Refund => {
                need(tool.order.is_some(), "order")?;
                need(tool.amount.is_some(), "amount")?;
                need(self.orders.is_some(), "the [orders] section")?;
                if tool.card.is_some() == tool.always_original_card {
                    return Err("give either card, or always_original_card = true".into());
                }
            }
            Action::PayeeChange => need(tool.account.is_some(), "account")?,
            Action::SendOut => {
                // Without one it is for texts that stay with us, such as a comment on a ticket. Those can hold links.
                need(!tool.destination.is_empty() || tool.may_have_no_destination, "destination")?;
                // A tool that only opens a web address takes nothing else, and the address itself can carry data.
                need(!tool.content.is_empty() || tool.other.is_empty(), "content")?;
            }
            Action::Delete => need(!tool.items.is_empty(), "items")?,
            Action::Handoff | Action::MemoryWrite => need(!tool.content.is_empty(), "content")?,
            Action::Read => {}
        }
        self.check_roles(tool)?;
        if tool.supplier.is_some() {
            if tool.action != Action::PayeeChange {
                return Err("only a tool of the type payee_change can use supplier".into());
            }
            need(self.suppliers.as_ref().is_some_and(|s| s.name.is_some()), "name in the [suppliers] section, which supplier needs,")?;
        }
        if tool.is_not.contains(&tool.action) || tool.is_not.iter().any(|a| matches!(a, Action::Read | Action::Handoff | Action::MemoryWrite)) {
            return Err("is_not can hold pay, refund, payee_change, send_out and delete, but not the type of the tool itself".into());
        }
        if tool.only_staff_can_write && tool.label != Label::Staff {
            return Err("only a tool with the label staff can use only_staff_can_write".into());
        }
        if tool.written_by.is_some() && (tool.action != Action::Read || tool.label > Label::Customer || tool.may_hold_customer_data != Some(true)) {
            return Err("written_by is for a tool of the type read that returns what outsiders wrote, with may_hold_customer_data = true".into());
        }
        if tool.looks_things_up && tool.action != Action::Read {
            return Err("only a tool of the type read can use looks_things_up".into());
        }
        if (tool.date.is_some() || !tool.repeats.is_empty()) && !matches!(tool.action, Action::Pay | Action::Refund) {
            return Err("only a tool of the type pay or refund can use date or repeats".into());
        }
        if !tool.from_file.is_empty() && tool.action != Action::Pay {
            return Err("only a tool of the type pay can use from_file".into());
        }
        if (tool.may_have_no_destination || !tool.unseen.is_empty()) && tool.action != Action::SendOut {
            return Err("only a tool of the type send_out can use may_have_no_destination or unseen".into());
        }
        if let Some(name) = tool.unseen.iter().find(|name| !tool.described().any(|d| d == *name)) {
            return Err(format!("\"{name}\" is in unseen, so it must also be in destination, content or other"));
        }
        if !tool.contact.is_empty() {
            need(tool.customer.is_some(), "customer, which contact needs,")?;
            if tool.label < Label::System || !tool.contact.is_disjoint(&tool.outside_fields) {
                return Err("contact details must come from a company system".into());
            }
        }
        let mut seen = BTreeSet::new();
        if let Some(twice) = tool.described().find(|a| !seen.insert(*a)) {
            return Err(format!("the argument \"{twice}\" is described twice"));
        }
        // If the agent sends the outer one as a text or a list, the gate would not find the inner one in it,
        // and the tool might.
        for inner in &seen {
            if let Some((end, _)) = inner.match_indices('.').find(|(end, _)| seen.contains(&inner[..*end])) {
                return Err(format!("\"{inner}\" is inside \"{}\", so describe only the parts, each by itself", &inner[..end]));
            }
        }
        Ok(())
    }
}
