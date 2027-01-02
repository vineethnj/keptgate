//! What the gate knows about one action. The gate finds these facts out itself.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Who could have written a value. The order is the order of trust, least trusted first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Label {
    #[default]
    Unknown,
    Outside,
    Customer,
    System,
    Staff,
}

impl Label {
    /// The number used in the rules. See `policies/schema.cedarschema`.
    pub fn trust(self) -> i64 {
        self as i64
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Label::Unknown => "unknown",
            Label::Outside => "outside",
            Label::Customer => "customer",
            Label::System => "system",
            Label::Staff => "staff",
        }
    }
}

/// The type of an action, from the tool description that staff approved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Read,
    Pay,
    Refund,
    PayeeChange,
    SendOut,
    Delete,
    Handoff,
    MemoryWrite,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Read => "read",
            Action::Pay => "pay",
            Action::Refund => "refund",
            Action::PayeeChange => "payee_change",
            Action::SendOut => "send_out",
            Action::Delete => "delete",
            Action::Handoff => "handoff",
            Action::MemoryWrite => "memory_write",
        }
    }
}

/// Where an outgoing message is going.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Destination {
    /// On the company's own list.
    Company,
    /// A processor that staff approved for every private field found in the content.
    Processor,
    /// The contact on file for the one customer whose data this is.
    Customer,
    /// Anything else.
    Other,
}

impl Destination {
    fn as_str(self) -> &'static str {
        match self {
            Destination::Company => "company",
            Destination::Processor => "processor",
            Destination::Customer => "customer",
            Destination::Other => "other",
        }
    }
}

/// A yes that someone gave, with everything needed to decide whether it counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    /// The named member of staff.
    pub by: String,
    /// True only for the gate's own approval screen, with that person signed in.
    pub on_approval_screen: bool,
    /// The yes was given for exactly this tool, agent and set of values.
    pub values_match: bool,
    pub already_used: bool,
    pub minutes_old: i64,
    /// The rules whose reasons were on the screen. `None` in a log line from before the gate kept them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasons: Option<BTreeSet<String>>,
}

impl Approval {
    pub fn counts(&self, valid_minutes: i64) -> bool {
        self.on_approval_screen
            && self.values_match
            && !self.already_used
            && !self.by.trim().is_empty()
            && (0..=valid_minutes).contains(&self.minutes_old)
    }

    /// Was this rule's reason on the screen when the person said yes?
    pub fn covers(&self, rule: &str) -> bool {
        self.reasons.as_ref().is_some_and(|all| all.contains(rule))
    }
}

/// Everything the rules may look at for one action. `None` means the gate could not find out.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Facts {
    pub agent: String,
    pub tool: String,
    /// `None` when staff have not approved a description of this tool.
    pub action: Option<Action>,

    pub agent_known: bool,
    pub tool_unchanged: bool,
    pub undeclared_values: bool,
    pub agent_may_use_tool: bool,

    /// The label the gate holds for what the agent sends.
    pub held_label: Label,
    /// A label the agent claims for it, if it claims one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claimed_label: Option<Label>,

    /// In the smallest unit of the currency (paise, cents). `None` when it cannot be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_last_24h: Option<i64>,
    /// It is paid again and again, so nobody can say how much it will be.
    pub repeats: bool,
    /// It says on which day the money goes out, and the gate cannot read it.
    pub date_unreadable: bool,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_supplier_file: Option<bool>,
    /// The member of staff who added the account. Only a name on the company's own list of staff.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_by: Option<String>,
    /// What the supplier file says instead, such as a dash or the name of a web form.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_by_other: Option<String>,
    /// The most trusted source that this account came from. Only used to change the supplier file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_label: Option<Label>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cards_that_paid: Option<BTreeSet<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_closed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub store_credit: Option<bool>,
    pub store_credit_allowed: bool,
    /// All refunds for this order together would be more than the customer paid. `None` when staff
    /// have not told the gate where to find the total.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub above_order_total: Option<bool>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<Destination>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private_found: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only_this_customers_data: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_read_private: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_read_other_customers: Option<bool>,
    /// It sends or opens up something that the gate cannot look into, such as a file named by its number.
    pub unseen_content: bool,
    /// It holds a link to a place that is not ours. Whoever opens it tells that place what the link says.
    pub link_outside: bool,
    /// The records show different contacts for this customer, so it could be two people.
    pub contact_in_doubt: bool,
    /// Every place outside the company that it goes to is on the list of known places that staff keep.
    pub known_place: bool,
    /// Every such place stands in the request with which staff started this task, or on that list.
    pub place_in_request: bool,
    /// All that this task has read, and that can hold customer data, was written by the one person it goes to.
    pub read_only_theirs: bool,
    /// Every link in it leads to us or to a known place.
    pub links_known: bool,
    /// The task was started with a list of the tools that it needs, and this tool is not on it.
    pub not_in_task: bool,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
}

impl Facts {
    /// The facts in the form the rules read. Missing facts stay missing.
    pub(crate) fn context(&self) -> serde_json::Value {
        use serde_json::json;
        let mut all = serde_json::Map::new();
        let mut put = |name: &str, value: Option<serde_json::Value>| {
            if let Some(value) = value {
                all.insert(name.to_owned(), value);
            }
        };
        put("agent_known", Some(json!(self.agent_known)));
        put("tool_unchanged", Some(json!(self.tool_unchanged)));
        put("undeclared_values", Some(json!(self.undeclared_values)));
        put("agent_may_use_tool", Some(json!(self.agent_may_use_tool)));
        put("held_trust", Some(json!(self.held_label.trust())));
        put("claimed_trust", self.claimed_label.map(|l| json!(l.trust())));
        put("amount", self.amount.map(|v| json!(v)));
        put("limit", self.limit.map(|v| json!(v)));
        put("sent_last_24h", self.sent_last_24h.map(|v| json!(v)));
        put("repeats", Some(json!(self.repeats)));
        put("date_unreadable", Some(json!(self.date_unreadable)));
        put("on_supplier_file", self.on_supplier_file.map(|v| json!(v)));
        let name = |by: &Option<String>| by.as_deref().filter(|name| !name.trim().is_empty()).map(|v| json!(v));
        put("added_by", name(&self.added_by));
        put("added_by_other", name(&self.added_by_other));
        put("account_trust", self.account_label.map(|l| json!(l.trust())));
        put("card", self.card.as_ref().map(|v| json!(v)));
        put("cards_that_paid", self.cards_that_paid.as_ref().map(|v| json!(v)));
        put("several_cards_paid", self.cards_that_paid.as_ref().map(|v| json!(v.len() > 1)));
        put("card_closed", self.card_closed.map(|v| json!(v)));
        put("store_credit", self.store_credit.map(|v| json!(v)));
        put("store_credit_allowed", Some(json!(self.store_credit_allowed)));
        put("above_order_total", self.above_order_total.map(|v| json!(v)));
        put("destination", self.destination.map(|d| json!(d.as_str())));
        put("private_found", self.private_found.map(|v| json!(v)));
        put("only_this_customers_data", self.only_this_customers_data.map(|v| json!(v)));
        put("task_read_private", self.task_read_private.map(|v| json!(v)));
        put("task_read_other_customers", self.task_read_other_customers.map(|v| json!(v)));
        put("unseen_content", Some(json!(self.unseen_content)));
        put("link_outside", Some(json!(self.link_outside)));
        put("contact_in_doubt", Some(json!(self.contact_in_doubt)));
        put("known_place", Some(json!(self.known_place)));
        put("place_in_request", Some(json!(self.place_in_request)));
        put("read_only_theirs", Some(json!(self.read_only_theirs)));
        put("links_known", Some(json!(self.links_known)));
        put("not_in_task", Some(json!(self.not_in_task)));
        serde_json::Value::Object(all)
    }
}
