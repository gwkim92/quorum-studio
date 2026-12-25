//! One run of the project's check before the first edit. It happens in the place
//! and the environment of the later ones, so that their results compare.
use super::measure::OwnCheck;
use super::*;
use workflow::{Before, Declared};

// The first edit waits for this long at most.
const SECONDS: u64 = 60;

/// Nobody has touched a file of this run, and that is what starts now.
fn begins_to_edit(run: &Value, starting: &[usize]) -> bool {
    let steps = || run["steps"].as_array().into_iter().flatten();
    let edits = |step: &Value| step["role"] == "work" && step["write"] == true;
    run["classic"] == true
        && run["write"] == true
        && run["retry"] != true
        && starting.iter().any(|&i| edits(&run["steps"][i]))
        && steps().all(|step| !edits(step) || step["editedFiles"].is_null())
}

/// Only a run that gets a review can use the result. A check that cannot be
/// measured leaves none, and its later ones then speak for themselves. Only the
/// user's stop ends the run.
pub(in super::super) async fn measure(
    shared: &Shared,
    id: &str,
    run: &Value,
    starting: &[usize],
    project: &Path,
    rx: &watch::Receiver<bool>,
) -> Result<()> {
    if !begins_to_edit(run, starting) {
        return Ok(());
    }
    if run["declaredBefore"].is_null() {
        let declared = Declared::record(project, &run["verifyCommand"]).await;
        update(shared, id, |room| {
            workflow::declare(&mut room["nativeRun"], &declared);
            Ok(())
        })?;
    }
    let mut steps = run["steps"].as_array().into_iter().flatten();
    let reviewed = steps.any(|step| step["role"] == "review");
    if !reviewed || run["testsBefore"].is_object() {
        return Ok(());
    }
    let Some(own) = OwnCheck::allowed(shared, id, run, project, rx).await else {
        return Ok(());
    };
    let own = own.within(SECONDS);
    let Ok(state) = SourceState::read(project).await else {
        return Ok(());
    };
    if own.known_slow()? {
        return Ok(());
    }
    stage(shared, id, "baseline")?;
    let checked = own.execute().await;
    let after = SourceState::read(project).await;
    let role = &run["steps"][starting[0]]["role"];
    update(shared, id, |room| {
        room["nativeRun"]["stage"] = role.clone();
        workflow::start_clock(room, starting)
    })?;
    let (checked, after) = match (checked, after) {
        (Err("STOPPED"), _) => return Err("STOPPED"),
        (Err("TIMEOUT"), _) => return own.remember_slow(),
        (Ok(checked), Ok(after)) => (checked, after),
        _ => return Ok(()),
    };
    let moved = after.changed_since(&state).into_iter().collect();
    own.note_writes(&moved)?;
    // Somebody was working here at the same time.
    let written = |path: &String| workflow::output(path) || workflow::data(path);
    if moved
        .iter()
        .any(|path| state.contains(path) && !written(path))
    {
        return Ok(());
    }
    let before = Before::measured(&own.command, checked.exit, &checked.report)
        .missed(checked.missed.as_deref());
    update(shared, id, |room| {
        room["nativeRun"]["testsBefore"] = json!(before);
        Ok(())
    })
}
