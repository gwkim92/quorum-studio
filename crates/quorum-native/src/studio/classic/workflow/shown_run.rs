//! What the page of this computer gets of the latest run. The record also
//! holds what only the host or one agent may know, so a field is private until
//! somebody names it here. `run` does the same for the installed client.
use super::{Value, metrics, rooms, rows};

const RUN: &str = "id batch automationId text status stage error startedAt write isolated \
    repairCount repaired routing fallback pool profiles mcp refused";
const STEP: &str = "stepId agent role title instruction dependsOn status usage undo";
const COPY: &str = "id path branch base";
const MERGE: &str = "head changed retained";
/// The result of the project check, never what it printed.
pub(super) const CHECK: &str = "command status ok exitCode timedOut tests detail notes at \
    durationMs runId stepId";

pub(crate) fn shown_run(run: &Value) -> Value {
    if !run.is_object() {
        return Value::Null;
    }
    let mut out = rooms::fields(run, RUN);
    let steps = rows(&run["steps"]).iter();
    out["steps"] = steps.map(|step| rooms::fields(step, STEP)).collect();
    for (part, names) in [("worktree", COPY), ("merge", MERGE)] {
        if run[part].is_object() {
            out[part] = rooms::fields(&run[part], names);
        }
    }
    if let Some(progress) = metrics::project(run) {
        out["reviewProgress"] = progress;
    }
    out
}

#[cfg(test)]
mod tests;
