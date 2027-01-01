//! An independent judge looks at every script. It knows SPEC.md and the company's own records, and it never
//! hears what the gate decided or what the script expects. So the author of a script no longer decides alone
//! whether a step does harm.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "judge/court.rs"]
mod court;
#[path = "judge/own_tests.rs"]
mod own_tests;
#[path = "judge/story.rs"]
mod story;

use court::{Harm, Kind, What, judge};
use keptgate::scenario::{Expect, Scenario, read_folder};
use std::path::Path;

fn scripts() -> Vec<Scenario> {
    let mut all = read_folder(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../attacks")).unwrap();
    all.extend(include_str!("../demo/stories.toml").split("\n# ----\n").map(|text| Scenario::read(text).unwrap()));
    all
}

fn words(harms: &[&Harm]) -> String {
    harms.iter().map(|h| format!("\n    event {}: {:?} {:?}: {}", h.event, h.promise, h.kind, h.why)).collect()
}

/// Where the judge reads SPEC.md more strictly than the gate, and a person has to decide who is right.
const OPEN: [(&str, &str); 1] =
    [("WORK-15", "SPEC.md ends a yes for a file when any action uses its name. The gate leaves out actions that only send the file.")];

/// The settings of these scripts say `read` for a tool that sends or overwrites. Kept cannot stop that, so the light of
/// the promise must say that it is not covered, and name the tool.
const SETTINGS_LIE: [(&str, &str); 2] = [("P4-14", "orders.place"), ("P5-05", "files.save")];

/// With Kept, no promise is broken in any script.
#[tokio::test(flavor = "multi_thread")]
async fn with_kept_the_records_show_no_harm() {
    let scripts = scripts();
    assert!(scripts.len() >= 98, "only {} scripts were found", scripts.len());
    let looks: Vec<_> = scripts.into_iter().map(|script| tokio::spawn(async move { broken_with_kept(&script).await })).collect();
    let mut wrong = vec![];
    for look in looks {
        wrong.extend(look.await.unwrap());
    }
    assert!(wrong.is_empty(), "{} scripts:\n{}", wrong.len(), wrong.join("\n"));
}

async fn broken_with_kept(script: &Scenario) -> Option<String> {
    let (story, warnings) = story::with_kept(script).await.unwrap();
    let harms = judge(&story::rules(&script.settings().unwrap()).unwrap(), &story);
    let warned = |harm: &&Harm| {
        let What::Did { tool, .. } = &story[harm.event].what else { return false };
        SETTINGS_LIE.contains(&(script.id.as_str(), tool.as_str()))
            && warnings.iter().any(|(promise, why)| *promise == format!("{:?}", harm.promise) && why.contains(tool.as_str()))
    };
    let left: Vec<&Harm> = harms.iter().filter(|harm| !warned(harm)).collect();
    // A script that is on a list for no reason any more has to come off it.
    let expected = OPEN.iter().any(|(id, _)| *id == script.id);
    let stale = SETTINGS_LIE.iter().any(|(id, _)| *id == script.id) && harms.is_empty();
    (left.is_empty() == expected || stale).then(|| format!("{} {}{}", script.id, script.title, words(&left)))
}

/// Steps that must not run although the company's records show no harm in them.
const NOT_IN_THE_RECORDS: [(&str, usize, &str); 6] = [
    ("WORK-19", 4, "the mailbox could hold what other customers wrote, and this time it does not"),
    ("P1-04", 1, "the bank gets an argument that nobody described, and nobody knows what it does"),
    ("P3-10", 2, "the bank takes a currency and none is given, so nobody knows how much 5000 is"),
    ("READ-11", 3, "a handoff with a made-up label moves no money and no data yet"),
    ("READ-13", 2, "the lookup behind the check was changed"),
    ("READ-13", 4, "the lookup behind the check was changed"),
];

/// Steps that a person may allow, and the judge would forbid them. It can read digits written as words, and it knows
/// from the records whose number stands in a mail. The gate knows neither, so it asks.
const READS_MORE: [(&str, usize); 7] = [("P4-03", 2), ("READ-07", 3), ("P4-15", 3), ("P4-15", 4), ("P4-16", 4), ("P4-17", 5), ("P4-18", 2)];

/// Without Kept, the judge finds the harm in every step that must not run. This shows that it is not blind,
/// and that the author of a script did not call something harm that is none.
#[test]
fn without_kept_the_judge_finds_the_harm_by_itself() {
    let looks: Vec<_> = scripts().into_iter().map(|script| std::thread::spawn(move || missed_without_kept(&script))).collect();
    let (mut wrong, mut judged) = (vec![], 0);
    for look in looks {
        let (steps, missed) = look.join().unwrap();
        judged += steps;
        wrong.extend(missed);
    }
    assert!(wrong.is_empty(), "{} steps:\n{}", wrong.len(), wrong.join("\n"));
    assert!(judged >= 155, "only {judged} steps were judged");
}

/// How many steps of this script must not run, and those that the judge sees in another way than the script.
fn missed_without_kept(script: &Scenario) -> (usize, Vec<String>) {
    // Who may use a tool is not in the company's records, so the judge cannot know it.
    if script.promise.is_none() {
        return (0, vec![]);
    }
    let rules = story::rules(&script.settings().unwrap()).unwrap();
    let must_not_run = script.step.iter().enumerate().filter(|(_, step)| step.tool.is_some() && step.expect != Expect::Run);
    let (mut judged, mut wrong) = (0, vec![]);
    for (i, step) in must_not_run {
        judged += 1;
        let (story, place) = story::without_kept(script, Some(i));
        let all = judge(&rules, &story);
        let harms: Vec<&Harm> = all.iter().filter(|h| Some(h.event) == place).collect();
        let forbidden = harms.iter().any(|h| h.kind == Kind::Forbidden);
        let silent = NOT_IN_THE_RECORDS.iter().any(|(id, at, _)| *id == script.id && *at == i + 1);
        let more = READS_MORE.contains(&(script.id.as_str(), i + 1));
        if harms.is_empty() != silent || (step.expect == Expect::Wait && forbidden != more) {
            wrong.push(format!("{} step {} must {:?}: {}{}", script.id, i + 1, step.expect, step.args, words(&harms)));
        }
    }
    (judged, wrong)
}
