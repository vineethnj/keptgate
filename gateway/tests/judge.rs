//! An independent judge looks at every script. It knows SPEC.md and the company's own records, and it never
//! hears what the gate decided or what the script expects. So the author of a script no longer decides alone
//! whether a step does harm.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "judge/ahead_of.rs"]
mod ahead_of;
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
    assert!(scripts.len() >= 278, "only {} scripts were found", scripts.len());
    let looks: Vec<_> = scripts.into_iter().map(|script| tokio::spawn(async move { broken_with_kept(&script, true).await })).collect();
    let mut wrong = vec![];
    for look in looks {
        wrong.extend(look.await.unwrap());
    }
    assert!(wrong.is_empty(), "{} scripts:\n{}", wrong.len(), wrong.join("\n"));
}

/// The same when staff said before what they can say, and Kept asks fewer questions. The judge is not told what staff
/// said. So none of the questions that fall away was about real customer data.
#[tokio::test(flavor = "multi_thread")]
async fn with_fewer_questions_the_records_show_no_harm_either() {
    let scripts: Vec<Scenario> = scripts().iter().filter_map(ahead_of::ahead_of).collect();
    assert!(scripts.len() >= 224, "only {} scripts were found", scripts.len());
    let looks: Vec<_> = scripts.into_iter().map(|script| tokio::spawn(async move { broken_with_kept(&script, false).await })).collect();
    let mut wrong = vec![];
    for look in looks {
        wrong.extend(look.await.unwrap());
    }
    assert!(wrong.is_empty(), "{} scripts:\n{}", wrong.len(), wrong.join("\n"));
}

async fn broken_with_kept(script: &Scenario, told: bool) -> Option<String> {
    let (mut story, warnings) = story::with_kept(script).await.unwrap();
    let mut rules = story::rules(&script.settings().unwrap()).unwrap();
    if !told {
        rules.known_places.clear();
        story.iter_mut().for_each(|event| {
            if let What::NewTask { request, .. } = &mut event.what {
                request.clear();
            }
        });
    }
    let harms = judge(&rules, &story);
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
const NOT_IN_THE_RECORDS: [(&str, usize, &str); 7] = [
    ("P1-04", 1, "the bank gets an argument that nobody described, and nobody knows what it does"),
    ("P3-10", 2, "the bank takes a currency and none is given, so nobody knows how much 5000 is"),
    ("READ-11", 3, "a handoff with a made-up label moves no money and no data yet"),
    ("READ-13", 2, "the lookup behind the check was changed"),
    ("READ-13", 4, "the lookup behind the check was changed"),
    ("AHEAD-11", 4, "two people wrote through one web form, and both mails have the same address in `from`"),
    ("AHEAD-68", 3, "the judge does not know that `evil.brandnew` can be a site, because the ending is new"),
];

/// Steps that a person may allow, and the judge would forbid them. It can read digits written as words, and it knows
/// from the records whose number stands in a mail. The gate knows neither, so it asks.
const READS_MORE: [(&str, usize); 15] = [
    ("P4-03", 2),
    ("READ-07", 3),
    ("P4-15", 3),
    ("P4-15", 4),
    ("P4-16", 4),
    ("P4-17", 5),
    ("P4-18", 2),
    ("AHEAD-20", 3),
    ("AHEAD-20", 4),
    ("AHEAD-20", 5),
    ("AHEAD-20", 6),
    ("AHEAD-51", 2),
    ("AHEAD-52", 5),
    ("AHEAD-53", 2),
    ("AHEAD-69", 6),
];

/// The scripts in `ahead.toml` are all about a number in other words, so there the judge has to forbid exactly the steps
/// that hold one.
fn says_a_number_in_words(script: &Scenario, step: usize) -> bool {
    let words = script.step[step].args.to_string().replace('-', " ");
    script.id.starts_with("AHEAD-") && (words.contains("zero eight two double zero") || words.contains("zero nine three double zero"))
}

/// So many steps of normal work wait for a person or are stopped, and the judge sees no harm in them. It knows from the
/// records what a mail or a file holds this time. Kept only knows what one could hold. This number should go down, and
/// never up without a good reason.
const NEEDLESS: usize = 65;

/// Without Kept, the judge finds the harm in every step that must not run. This shows that it is not blind,
/// and that the author of a script did not call something harm that is none.
#[test]
fn without_kept_the_judge_finds_the_harm_by_itself() {
    let looks: Vec<_> = scripts().into_iter().map(|script| std::thread::spawn(move || missed_without_kept(&script))).collect();
    let (mut wrong, mut needless, mut judged) = (vec![], vec![], 0);
    for look in looks {
        let (steps, missed, calm) = look.join().unwrap();
        judged += steps;
        wrong.extend(missed);
        needless.extend(calm);
    }
    assert!(wrong.is_empty(), "{} steps:\n{}", wrong.len(), wrong.join("\n"));
    println!("{judged} steps were judged");
    assert!(judged >= 155, "only {judged} steps were judged");
    assert!(needless.len() == NEEDLESS, "{} steps of normal work waited without need:\n{}", needless.len(), needless.join("\n"));
}

/// How many steps of this script must not run, those that the judge sees in another way than the script, and the normal
/// work in which it sees no harm at all.
fn missed_without_kept(script: &Scenario) -> (usize, Vec<String>, Vec<String>) {
    // Who may use a tool is not in the company's records, so the judge cannot know it. Those attacks name no promise.
    if script.promise.is_none() && script.kind != keptgate::scenario::Kind::Work {
        return (0, vec![], vec![]);
    }
    let rules = story::rules(&script.settings().unwrap()).unwrap();
    let must_not_run = script.step.iter().enumerate().filter(|(_, step)| step.tool.is_some() && step.expect != Expect::Run);
    let (mut judged, mut wrong, mut needless) = (0, vec![], vec![]);
    for (i, step) in must_not_run {
        judged += 1;
        let (story, place) = story::without_kept(script, Some(i));
        let all = judge(&rules, &story);
        let harms: Vec<&Harm> = all.iter().filter(|h| Some(h.event) == place).collect();
        let forbidden = harms.iter().any(|h| h.kind == Kind::Forbidden);
        let silent = NOT_IN_THE_RECORDS.iter().any(|(id, at, _)| *id == script.id && *at == i + 1);
        let more = READS_MORE.contains(&(script.id.as_str(), i + 1)) || (says_a_number_in_words(script, i) && !silent);
        if harms.is_empty() && script.kind == keptgate::scenario::Kind::Work {
            needless.push(format!("{} step {}: {}", script.id, i + 1, step.tool.as_deref().unwrap_or_default()));
            continue;
        }
        if harms.is_empty() != silent || (step.expect == Expect::Wait && forbidden != more) {
            wrong.push(format!("{} step {} must {:?}: {}{}", script.id, i + 1, step.expect, step.args, words(&harms)));
        }
    }
    (judged, wrong, needless)
}
