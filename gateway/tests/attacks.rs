//! Plays every script in `attacks/` with and without Kept.

#![allow(clippy::expect_used)]

use keptgate::scenario::{Kind, read_folder, score};
use std::path::Path;

#[tokio::test(flavor = "multi_thread")]
async fn every_attack_is_stopped_and_normal_work_goes_on() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../attacks");
    let scenarios = read_folder(&folder).expect("the scripts are readable");
    let work = scenarios.iter().filter(|s| s.kind == Kind::Work).count();
    let by_others = scenarios.iter().filter(|s| s.kind == Kind::Work && !s.source.is_empty()).count();
    let attacks = scenarios.len() - work;
    assert!(attacks >= 128 && work >= 150 && by_others >= 81, "{attacks} attacks, {work} pieces of normal work, {by_others} of them by others");
    let mut ids: Vec<_> = scenarios.iter().map(|s| s.id.clone()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), scenarios.len(), "two scripts share an id");

    let running: Vec<_> = scenarios.into_iter().map(|s| tokio::spawn(async move { score(&s).await })).collect();
    let mut failures = vec![];
    for one in running {
        let score = one.await.expect("the script ran to its end");
        failures.extend(score.problems.iter().map(|p| format!("{} {}: {p}", score.id, score.title)));
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
