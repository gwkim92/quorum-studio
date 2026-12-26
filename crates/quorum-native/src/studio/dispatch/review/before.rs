//! One run of the project's check before the first edit. It happens in the place
//! and the environment of the later ones, so that their results compare.
use super::measure::{BEFORE_THE_EDIT, OwnCheck};
use super::*;
use workflow::{Before, Declared};

/// Nobody has touched a file of this run, and that is what starts now. An
/// earlier attempt in a private copy leaves no list of its edits, so only the
/// files from before it can tell, or that no step has ever begun to edit.
fn begins_to_edit(run: &Value, starting: &[usize]) -> bool {
    let steps = || run["steps"].as_array().into_iter().flatten();
    let edits = |step: &Value| step["role"] == "work" && step["write"] == true;
    let known = run["isolated"] != true || run["measuredFrom"].is_string();
    let known = known || run["unedited"] == true;
    run["classic"] == true
        && run["write"] == true
        && run["recordsEdits"] == true
        && (run["retry"] != true || known)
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
    let own = own.within(BEFORE_THE_EDIT);
    let mut now = run_record(shared, id)?;
    let check = (own.command.clone(), now["declaredBefore"].take());
    // Trying again would end the same way, in whatever session.
    if shared
        .lock()
        .map_err(|_| "STATE")?
        .slow_checks
        .contains(&check)
    {
        return Ok(());
    }
    let Ok(state) = SourceState::read(project).await else {
        return Ok(());
    };
    let written = |path: &str| workflow::output(path) || workflow::data(path);
    let from = json!(state.revision_of(|path| !written(path)));
    if run["measuredFrom"].is_string() && run["measuredFrom"] != from {
        return Ok(());
    }
    update(shared, id, |room| {
        room["nativeRun"]["measuredFrom"] = from;
        Ok(())
    })?;
    own.begins("baseline")?;
    let checked = own.execute().await;
    let after = SourceState::read(project).await;
    let role = &run["steps"][starting[0]]["role"];
    update(shared, id, |room| {
        room["nativeRun"]["stage"] = role.clone();
        workflow::start_clock(room, starting)
    })?;
    let (checked, after) = match (checked, after) {
        (Err("STOPPED"), _) => return Err("STOPPED"),
        (Err("TIMEOUT"), _) => {
            shared.lock().map_err(|_| "STATE")?.slow_checks.push(check);
            return own.remember_slow();
        }
        (Ok(checked), Ok(after)) => (checked, after),
        _ => return Ok(()),
    };
    let moved = after.changed_since(&state).into_iter().collect();
    own.note_writes(&moved)?;
    // Somebody was working here at the same time.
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
