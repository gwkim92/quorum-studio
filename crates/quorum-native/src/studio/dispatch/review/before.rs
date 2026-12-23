//! One run of the project's check before the first edit. It happens in the place
//! and the environment of the later ones, so that their results compare.
use super::*;
use crate::terminal::Terminal;
use workflow::{Before, Recalled};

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

// The check that will judge this run, as far as the user allows it.
async fn command(shared: &Shared, id: &str, run: &Value, project: &Path) -> Option<String> {
    if let Some(command) = run["verifyCommand"].as_str() {
        let allowed = gate::allow(shared, id, run, command).is_ok();
        return allowed.then(|| command.to_owned());
    }
    let allowed = {
        let s = shared.lock().ok()?;
        let room = s.data["rooms"]
            .as_array()?
            .iter()
            .find(|room| room["id"] == id)?;
        let reviewer = json!({"role":"review","write":false});
        workflow::review_shell_access(room, &reviewer, &s.project())
    };
    match allowed {
        true => workflow::project_test(project).await,
        false => None,
    }
}

/// A check that cannot be measured leaves no record, and its later results then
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
    let Some(command) = command(shared, id, run, project).await else {
        return Ok(());
    };
    let Ok(state) = SourceState::read(project).await else {
        return Ok(());
    };
    let recalled = update(shared, id, |room| {
        let limit = SECONDS * 1000;
        Ok(workflow::recall(room, &command, state.revision(), limit))
    })?;
    match recalled {
        Recalled::Known(before) => return begin(shared, id, *before),
        Recalled::Slow => return Ok(()),
        Recalled::Nothing => {}
    }
    stage(shared, id, "작업 전 검사 중")?;
    let checked = Terminal::project_check(project, &command, true, SECONDS, rx.clone()).await;
    let after = SourceState::read(project).await;
    if let Some(role) = run["steps"][starting[0]]["role"].as_str() {
        stage(shared, id, role)?;
    }
    let (checked, after) = match (checked, after) {
        (Err("STOPPED"), _) => return Err("STOPPED"),
        (Err("TIMEOUT"), _) => {
            return update(shared, id, |room| {
                let limit = SECONDS * 1000;
                workflow::remember(room, &command, state.revision(), limit, None);
                Ok(())
            });
        }
        (Ok(checked), Ok(after)) => (checked, after),
        _ => return Ok(()),
    };
    // Somebody was working here at the same time.
    let mut moved = after.changed_since(&state).into_iter();
    if moved.any(|path| state.contains(&path) && !workflow::output(&path)) {
        return Ok(());
    }
    let before = Before::measured(
        &command,
        workflow::rules(&after),
        checked.exit,
        &checked.report,
    );
    update(shared, id, |room| {
        let known = Some(before.clone());
        workflow::remember(room, &command, after.revision(), checked.ms, known);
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
