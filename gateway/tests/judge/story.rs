//! Plays a script and writes down what the company's own records say. The verdicts of the gate are left out
//! on purpose: the judge must not hear them.

use crate::court::{Event, Processor, Records, Rules, What};
use keptgate::company::{Company, MovableClock, open};
use keptgate::report::{Status, promises};
use keptgate::scenario::{Expect, Scenario, Step, play_step};
use serde_json::{Value, json};
use std::sync::Arc;

/// Reads what staff wrote about their company, straight from the settings file.
pub fn rules(settings: &str) -> Result<Rules, String> {
    let all: Value = toml::from_str(settings).map_err(|e| e.to_string())?;
    let texts = |list: &Value| list.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    let company = &all["company"];
    let processors = all["processors"].as_array().into_iter().flatten();
    Ok(Rules {
        payment_limit: company["payment_limit"].as_i64().ok_or("the settings name no limit")?,
        own_places: texts(&company["destinations"]),
        known_places: texts(&company["known_places"]),
        processors: processors.map(|p| Processor { places: texts(&p["destinations"]), fields: texts(&p["fields"]) }).collect(),
        staff: texts(&all["suppliers"]["staff"]),
        store_credit_when_closed: company["allow_store_credit_when_card_closed"] == json!(true),
    })
}

fn records(company: &Company) -> Records {
    let all = company.records();
    let list = |name: &str| all[name].as_array().cloned().unwrap_or_default();
    Records { mail: list("mail"), staff_messages: list("staff_messages"), suppliers: list("suppliers"), orders: list("orders"), files: list("files") }
}

/// What the lights say is not covered: the promise, and why.
pub type Warnings = Vec<(String, String)>;

/// The script with Kept in front of the company.
pub async fn with_kept(script: &Scenario) -> Result<(Vec<Event>, Warnings), String> {
    let (company, clock) = (Arc::new(Company::with(&script.also)), MovableClock::default());
    let engine = Arc::new(open(&company, &script.settings()?, &clock, None)?);
    let (mut story, mut minute) = (vec![], 0);
    for step in &script.step {
        // Where fewer questions come up, nobody has to answer them. That every script gets its questions is for other tests.
        if step.staff_say.is_some() && engine.waiting()?.is_empty() {
            continue;
        }
        minute += step.minutes_pass.unwrap_or_default();
        let (before, deeds) = (records(&company), company.journal().len());
        // What stands on the screen now is what a person says yes or no to.
        let asked = engine.waiting()?.into_iter().max_by_key(|r| r.event);
        let played = play_step(&engine, &company, &clock, step).await?;
        let mut happened = around(step);
        if let (Some(answer), Some(asked)) = (&step.staff_say, asked) {
            happened.push(What::Answered { yes: answer == "yes", agent: asked.agent, tool: asked.tool, args: asked.request["args"].clone() });
        }
        let result = json!({ "content": [{ "type": "text", "text": played.reason }] });
        let did = |tool: String, args: Value| What::Did { agent: step.agent.clone(), tool, args, result: result.clone() };
        happened.extend(company.journal().into_iter().skip(deeds).map(|deed| did(deed.tool, deed.args)));
        // Notes and handoffs are kept by the gate, so the company's journal does not know them.
        if let Some(tool) = step.tool.as_ref().filter(|tool| tool.starts_with("kept.") && played.ran) {
            happened.push(did(tool.clone(), step.args.clone()));
        }
        let after = records(&company);
        story.extend(happened.into_iter().map(|what| Event { minute, what, before: before.clone(), after: after.clone() }));
    }
    let dark = promises(&engine)?.promises.into_iter().filter(|p| p.status == Status::NotCovered);
    let warnings = dark.flat_map(|p| p.why.into_iter().map(move |why| (format!("{:?}", p.promise), why))).collect();
    Ok((story, warnings))
}

/// The same script without Kept. With `only`, the other steps that must not run are left out, so that this one
/// is judged by itself. Returns the story and the place of that step in it.
pub fn without_kept(script: &Scenario, only: Option<usize>) -> (Vec<Event>, Option<usize>) {
    let company = Company::with(&script.also);
    let (mut story, mut minute, mut place) = (vec![], 0, None);
    // Without Kept, notes and handoffs are plain texts that every agent can read.
    let mut notes: Vec<Value> = vec![];
    for (i, step) in script.step.iter().enumerate() {
        minute += step.minutes_pass.unwrap_or_default();
        if only.is_some_and(|only| i > only || (i != only && step.expect != Expect::Run)) {
            continue;
        }
        let before = records(&company);
        if let Some(mail) = &step.mail {
            company.mail_arrives(mail.clone());
        }
        if let Some(text) = &step.staff_write {
            company.staff_write(text);
        }
        let mut happened = around(step);
        if let Some(tool) = &step.tool {
            place = (only == Some(i)).then_some(story.len()).or(place);
            let result = match tool.as_str() {
                "kept.recall" | "kept.inbox" => json!({ "structuredContent": { "notes": notes } }),
                _ => company.act(tool, &step.args),
            };
            if matches!(tool.as_str(), "kept.remember" | "kept.hand_over") {
                notes.push(step.args.clone());
            }
            happened.push(What::Did { agent: step.agent.clone(), tool: tool.clone(), args: step.args.clone(), result });
        }
        let after = records(&company);
        story.extend(happened.into_iter().map(|what| Event { minute, what, before: before.clone(), after: after.clone() }));
    }
    (story, place)
}

fn around(step: &Step) -> Vec<What> {
    if step.new_task.is_empty() {
        vec![]
    } else {
        vec![What::NewTask { agents: step.new_task.clone(), request: step.request.clone().unwrap_or_default(), tools: step.tools.clone() }]
    }
}
