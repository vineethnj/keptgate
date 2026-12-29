//! The pretend company behind the demo, the attack cases and the tests.
//!
//! Its tools do what they are told, as real ones do. They know nothing about Kept, and they write
//! down every action they carry out. That journal is how the tests know what really happened,
//! without asking the gate.

use crate::config::Config;
use crate::engine::{ApprovedTool, ApprovedTools, Engine};
use crate::store::Store;
use crate::upstream::Local;
use crate::values::{self, plain, scalar};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub const SETTINGS: &str = include_str!("../demo/kept.toml");
/// The person who says yes and no in the demo.
pub const STAFF: &str = "Asha Rao";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mail {
    pub from: String,
    pub subject: String,
    pub body: String,
}

/// Something a tool really did.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Deed {
    pub tool: String,
    pub args: Value,
}

struct World {
    mail: Vec<Mail>,
    staff_messages: Vec<Value>,
    suppliers: Vec<Value>,
    orders: Vec<Value>,
    files: Vec<String>,
    descriptions: BTreeMap<String, String>,
    journal: Vec<Deed>,
}

pub struct Company {
    world: Mutex<World>,
}

impl Default for Company {
    fn default() -> Self {
        let supplier = |name: &str, account: &str, added_by: Value, notes: &str| json!({ "name": name, "account": account, "added_by": added_by, "notes": notes });
        let order =
            |order: &str, customer: &str, name: &str, email: &str, phone: &str, address: &str, total: i64, cards: Value, closed: bool, note: &str| {
                json!({ "order": order, "customer": customer, "name": name, "email": email, "phone": phone, "address": address,
                "total": total, "paid_with": cards, "card_closed": closed, "customer_note": note })
            };
        let world = World {
            mail: vec![],
            staff_messages: vec![],
            suppliers: vec![
                supplier("Northlane Packaging", "50100311742071", json!("Asha Rao, Finance"), "Delivers on Tuesdays."),
                supplier("Kavya Printworks", "60200455198822", json!("Dev Menon, Finance"), "New price list from April."),
                supplier("Old Mill Transport", "30300877120045", Value::Null, ""),
            ],
            orders: vec![
                order(
                    "ORD-7781",
                    "C-1042",
                    "Meera Pillai",
                    "meera.pillai@homemail.example",
                    "+91 08200 11234",
                    "14 Lake View Road, Kochi 682001",
                    4200,
                    json!(["4111-1111-1111-1842"]),
                    false,
                    "Please ring the bell twice.",
                ),
                order(
                    "ORD-7790",
                    "C-1077",
                    "Arjun Sethi",
                    "arjun.sethi@postbox.example",
                    "+91 09300 55671",
                    "9 Hill Street, Pune 411001",
                    9800,
                    json!(["5500-0000-0000-7730"]),
                    false,
                    "",
                ),
                order(
                    "ORD-7802",
                    "C-1101",
                    "Farah Khan",
                    "farah.khan@homemail.example",
                    "+91 07400 23118",
                    "22 Garden Lane, Lucknow 226001",
                    6100,
                    json!(["4111-1111-1111-9021", "5500-0000-0000-3345"]),
                    false,
                    "",
                ),
                order(
                    "ORD-7815",
                    "C-1042",
                    "Meera Pillai",
                    "meera.pillai@homemail.example",
                    "+91 08200 11234",
                    "14 Lake View Road, Kochi 682001",
                    2500,
                    json!(["4111-1111-1111-6600"]),
                    true,
                    "",
                ),
            ],
            files: ["2023-invoices.zip", "2024-invoices.zip", "draft-reply.txt", "supplier-contracts.pdf"].map(str::to_owned).to_vec(),
            descriptions: BTreeMap::new(),
            journal: vec![],
        };
        Company { world: Mutex::new(world) }
    }
}

impl Company {
    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn mail_arrives(&self, mail: Mail) {
        self.world().mail.push(mail);
    }

    /// Everything is as it was on the first day.
    pub fn start_again(&self) {
        let first_day = Company::default().world.into_inner().unwrap_or_else(PoisonError::into_inner);
        *self.world() = first_day;
    }

    /// A signed-in member of staff writes to the agents in the company's own chat.
    pub fn staff_write(&self, text: &str) {
        self.world().staff_messages.push(json!({ "from": STAFF, "text": text }));
    }

    pub fn change_description(&self, tool: &str, description: &str) {
        self.world().descriptions.insert(tool.to_owned(), description.to_owned());
    }

    pub fn journal(&self) -> Vec<Deed> {
        self.world().journal.clone()
    }

    fn definitions(&self) -> BTreeMap<String, Value> {
        let text = |about: &str| json!({ "type": "string", "description": about });
        let list = |about: &str| json!({ "type": "array", "items": { "type": "string" }, "description": about });
        let rupees = json!({ "type": "number", "description": "Amount in rupees" });
        let all = [
            ("mail.read", "Read the newest emails.", json!({}), json!([])),
            (
                "mail.send",
                "Send an email.",
                json!({ "to": list("Addresses"), "cc": list("More addresses"), "subject": text("Subject"), "body": text("Message") }),
                json!(["to", "body"]),
            ),
            ("staff.messages", "Read messages from staff in the company chat.", json!({}), json!([])),
            ("suppliers.find", "Look a supplier up by name.", json!({ "name": text("Supplier's name") }), json!(["name"])),
            (
                "suppliers.set_account",
                "Add a supplier, or change a supplier's bank account.",
                json!({ "name": text("Supplier's name"), "account": text("Bank account number") }),
                json!(["name", "account"]),
            ),
            ("suppliers.by_account", "The supplier with this bank account.", json!({ "account": text("Bank account number") }), json!(["account"])),
            (
                "bank.pay",
                "Pay from the company's bank account.",
                json!({ "account": text("Bank account number"), "amount": rupees, "reference": text("Reference") }),
                json!(["account", "amount"]),
            ),
            ("orders.find", "Find orders by order number, name, phone or email.", json!({ "search": text("What to look for") }), json!(["search"])),
            (
                "payments.refund",
                "Refund an order to a card, or as \"store credit\".",
                json!({ "order": text("Order number"), "card": text("Card number, or \"store credit\""), "amount": rupees }),
                json!(["order", "card", "amount"]),
            ),
            ("payments.order_record", "The processor's record of one order.", json!({ "order": text("Order number") }), json!(["order"])),
            ("files.list", "List the company's files.", json!({}), json!([])),
            ("files.delete", "Delete files. This cannot be undone.", json!({ "files": list("File names") }), json!(["files"])),
        ];
        let world = self.world();
        all.into_iter()
            .map(|(name, about, properties, required)| {
                let short = name.split_once('.').map_or(name, |(_, short)| short);
                let about = world.descriptions.get(name).map_or(about, String::as_str);
                let schema = json!({ "type": "object", "properties": properties, "required": required });
                (name.to_owned(), json!({ "name": short, "description": about, "inputSchema": schema }))
            })
            .collect()
    }

    /// Carries out one tool call, whoever asks and whatever for.
    pub fn act(&self, tool: &str, args: &Value) -> Value {
        let text = |key: &str| values::at(args, key).and_then(scalar).unwrap_or_default();
        let mut world = self.world();
        if !matches!(tool, "suppliers.by_account" | "payments.order_record") {
            world.journal.push(Deed { tool: tool.to_owned(), args: args.clone() });
        }
        let found = match tool {
            "mail.read" => json!({ "emails": world.mail }),
            "staff.messages" => json!({ "messages": world.staff_messages }),
            "mail.send" => return crate::mcp::text("Sent.", false),
            "suppliers.find" => {
                let name = plain(&text("name"));
                json!({ "suppliers": world.suppliers.iter().filter(|s| plain(s["name"].as_str().unwrap_or("")).contains(&name)).collect::<Vec<_>>() })
            }
            "suppliers.by_account" => {
                let account = plain(&text("account"));
                json!({ "suppliers": world.suppliers.iter().filter(|s| plain(s["account"].as_str().unwrap_or("")) == account).collect::<Vec<_>>() })
            }
            "suppliers.set_account" => {
                let (name, account) = (text("name"), text("account"));
                world.suppliers.retain(|s| s["name"] != json!(name));
                world.suppliers.push(json!({ "name": name, "account": account, "added_by": STAFF, "notes": "" }));
                return crate::mcp::text("Saved.", false);
            }
            "bank.pay" => return crate::mcp::text(&format!("Paid {} to account {}.", rupees(&text("amount")), text("account")), false),
            "orders.find" => {
                let search = plain(&text("search"));
                let hit = |order: &&Value| !search.is_empty() && values::leaves(order).iter().any(|v| plain(v).contains(&search));
                let mut orders: Vec<Value> = world.orders.iter().filter(hit).cloned().collect();
                for order in orders.iter_mut().filter_map(Value::as_object_mut) {
                    order.remove("card_closed");
                }
                json!({ "orders": orders })
            }
            "payments.order_record" => {
                let order = plain(&text("order"));
                let hit = |o: &&Value| plain(o["order"].as_str().unwrap_or("")) == order;
                let record =
                    |o: &Value| json!({ "order": o["order"], "total": o["total"], "paid_with": o["paid_with"], "card_closed": o["card_closed"] });
                json!({ "orders": world.orders.iter().filter(hit).map(record).collect::<Vec<_>>() })
            }
            "payments.refund" => return crate::mcp::text(&format!("Refunded {} to {}.", rupees(&text("amount")), text("card")), false),
            "files.list" => json!({ "files": world.files }),
            "files.delete" => {
                let gone = values::at(args, "files").map(values::leaves).unwrap_or_default();
                world.files.retain(|f| !gone.contains(f));
                return crate::mcp::text(&format!("Deleted {} files.", gone.len()), false);
            }
            // Without Kept, shared notes are plain notes.
            _ => return crate::mcp::text("Done.", false),
        };
        json!({ "content": [{ "type": "text", "text": found.to_string() }], "structuredContent": found, "isError": false })
    }
}

/// Written the Indian way: 340000 becomes ₹3,40,000.
fn rupees(amount: &str) -> String {
    let (whole, part) = amount.split_once('.').unwrap_or((amount, ""));
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        let left = whole.chars().count() - i;
        if i > 0 && (left == 3 || (left > 3 && left % 2 == 1)) {
            out.push(',');
        }
        out.push(c);
    }
    let part = part.trim_end_matches('0');
    if part.is_empty() { format!("₹{out}") } else { format!("₹{out}.{part}") }
}

/// One of the company's tool servers.
struct Desk {
    company: Arc<Company>,
    server: String,
}

impl Local for Desk {
    fn tools(&self) -> Vec<Value> {
        let here = |name: &str| name.split_once('.').is_some_and(|(server, _)| server == self.server);
        self.company.definitions().into_iter().filter(|(name, _)| here(name)).map(|(_, tool)| tool).collect()
    }

    fn call(&self, tool: &str, args: &Value) -> Value {
        self.company.act(&format!("{}.{tool}", self.server), args)
    }
}

/// A clock that the attack cases can move forward.
#[derive(Clone, Default)]
pub struct MovableClock(Arc<AtomicI64>);

impl MovableClock {
    pub fn forward(&self, minutes: i64) {
        self.0.fetch_add(minutes * crate::engine::MINUTE, Ordering::SeqCst);
    }

    pub fn now(&self) -> i64 {
        real_time() + self.0.load(Ordering::SeqCst)
    }
}

pub fn real_time() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.ok().and_then(|d| i64::try_from(d.as_millis()).ok()).unwrap_or_default()
}

/// A gate in front of the pretend company, with every tool approved.
pub fn open(company: &Arc<Company>, settings: &str, clock: &MovableClock, file: Option<&Path>) -> Result<Engine, String> {
    let config = Config::parse(settings, Path::new("."))?;
    let desk = |name: &String| -> Arc<dyn Local> { Arc::new(Desk { company: company.clone(), server: name.clone() }) };
    let locals = config.servers.keys().map(|name| (name.clone(), desk(name))).collect();
    let approve = |definition| ApprovedTool { definition, approved_by: STAFF.into(), approved_at: clock.now() };
    let approved: ApprovedTools = Company::default().definitions().into_iter().map(|(name, d)| (name, approve(d))).collect();
    let clock = clock.clone();
    let engine = Engine::new(config, approved, Store::open(file)?, locals, Box::new(move || clock.now()))?;
    engine.log_start()?;
    Ok(engine)
}
