//! The scripts in `attacks/` once more, as if staff had said before the work began what they can say: the places that
//! they know, who writes the mails, and the request with which each task starts.

use keptgate::config::Config;
use keptgate::scenario::{Scenario, Step};
use std::path::Path;

/// The other companies in the scripts that an office would have on its list.
const KNOWN: [&str; 7] = [
    "tillwick.example",
    "voltara-power.example",
    "postwren.example",
    "castlewick-property.example",
    "wirebarn.example",
    "papernook.example",
    "dinner-tables.example",
];

/// `None` for a script that says such things by itself.
pub fn ahead_of(script: &Scenario) -> Option<Scenario> {
    let settings = script.settings().unwrap();
    if script.step.iter().any(|s| s.request.is_some() || s.tools.is_some()) || settings.contains("known_places") || settings.contains("written_by") {
        return None;
    }
    let mut script = script.clone();
    let known: Vec<String> = KNOWN.iter().flat_map(|site| [format!("\"{site}\""), format!("\"*.{site}\"")]).collect();
    let mail = "[tools.\"mail.read\"]\n";
    script.settings.push(("\n[gate]\n".into(), format!("known_places = [{}]\n\n[gate]\n", known.join(", "))));
    script.settings.push((mail.into(), format!("{mail}written_by = \"from\"\n")));
    // What staff write before the first agent does anything is the request of every task in the script.
    let first = script.step.iter().position(|s| s.tool.is_some()).unwrap_or_default();
    let said: Vec<String> = script.step[..first].iter().filter_map(|s| s.staff_write.clone()).collect();
    let request = Some(said.join("\n"));
    script.step.iter_mut().filter(|s| !s.new_task.is_empty()).for_each(|s| s.request.clone_from(&request));
    let agents = Config::parse(&script.settings().unwrap(), Path::new(".")).unwrap().agents.into_keys().collect();
    script.step.insert(0, Step { new_task: agents, request, ..Step::default() });
    Some(script)
}
