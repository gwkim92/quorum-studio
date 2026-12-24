//! One run of the project's check before the first edit. It happens in the place
//! and the environment of the later ones, so that their results compare.
use super::measure::OwnCheck;
use super::*;
use workflow::{Before, Declared, Recalled};

// The first edit waits for this long at most.
const SECONDS: u64 = 60;

/// Only a run that edits and then gets a review can use the result, and only
/// before anybody touched a file.
fn due(run: &Value, starting: &[usize]) -> bool {
    let steps = || run["steps"].as_array().into_iter().flatten();
    let edits = |step: &Value| step["role"] == "work" && step["write"] == true;
    run["classic"] == true
        && run["write"] == true
        && run["retry"] != true
        && run["testsBefore"].is_null()
        && starting.iter().any(|&i| edits(&run["steps"][i]))
        && steps().all(|step| !edits(step) || step["editedFiles"].is_null())
        && steps().any(|step| step["role"] == "review")
}

/// A check that cannot be measured leaves no result, and its later ones then
/// speak for themselves. Only the user's stop ends the run.
pub(in super::super) async fn measure(
    shared: &Shared,
    id: &str,
    run: &Value,
    starting: &[usize],
    project: &Path,
    rx: &watch::Receiver<bool>,
) -> Result<()> {
    if !due(run, starting) {
        return Ok(());
    }
    let mut declared = None;
    if run["declaredBefore"].is_null() {
        declared = Declared::read(project).await;
        // The project was busy. Without this record nobody misses its tests.
        if declared.is_none() {
            declared = Declared::read(project).await;
        }
    }
    if let Some(declared) = declared {
        update(shared, id, |room| {
            workflow::declare(room, declared);
            Ok(())
        })?;
    }
    let Some(own) = OwnCheck::allowed(shared, id, run, project, rx).await else {
        return Ok(());
    };
    let own = own.within(SECONDS);
    let Ok(state) = SourceState::read(project).await else {
        return Ok(());
    };
    match own.recall(&state)? {
        Recalled::Known(before) => return begin(shared, id, *before),
        Recalled::Slow => return Ok(()),
        Recalled::Nothing => {}
    }
    stage(shared, id, "작업 전 검사 중")?;
    let checked = own.execute().await;
    let after = SourceState::read(project).await;
    if let Some(role) = run["steps"][starting[0]]["role"].as_str() {
        stage(shared, id, role)?;
    }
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
    let before = Before::measured(
        &own.command,
        workflow::rules(&after),
        checked.exit,
        &checked.report,
    );
    update(shared, id, |room| {
        let known = Some(before.clone());
        workflow::remember(room, &own.command, after.revision(), checked.ms, known);
        Ok(())
    })?;
    begin(shared, id, before)
}

fn begin(shared: &Shared, id: &str, before: Before) -> Result<()> {
    update(shared, id, |room| {
        workflow::begin(room, before);
        Ok(())
    })
}
