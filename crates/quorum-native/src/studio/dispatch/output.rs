//! Per-step streaming and interruption checkpoints. Compute visibility once
//! per invocation. Each agent owns its own buffer until the step finishes.
use super::{Shared, interrupted, update, workflow};
use serde_json::Value;
use std::time::{Duration, Instant};

enum Visibility {
    Internal,
    LiveOnly,
    Recoverable,
}

pub(super) struct StepOutput<'a> {
    shared: &'a Shared,
    id: &'a str,
    index: usize,
    visibility: Visibility,
    checkpoint: Option<Instant>,
}

impl<'a> StepOutput<'a> {
    pub(super) fn new(
        shared: &'a Shared,
        id: &'a str,
        index: usize,
        run: &Value,
        planning: bool,
    ) -> Self {
        let visibility = if planning || workflow::protocol_step(run, &run["steps"][index]) {
            Visibility::Internal
        } else if run["remote"] == true {
            Visibility::LiveOnly
        } else {
            Visibility::Recoverable
        };
        Self {
            shared,
            id,
            index,
            visibility,
            checkpoint: None,
        }
    }

    pub(super) fn receive(&mut self, text: &str) {
        if matches!(self.visibility, Visibility::Internal) {
            return;
        }
        partial(self.shared, self.id, self.index, text);
        if !matches!(self.visibility, Visibility::Recoverable) || text.is_empty() {
            return;
        }
        let now = Instant::now();
        if self
            .checkpoint
            .is_some_and(|at| now.duration_since(at) < Duration::from_secs(5))
        {
            return;
        }
        self.checkpoint = Some(now);
        let _ = update(self.shared, self.id, |room| {
            interrupted::checkpoint(room, self.index, text);
            Ok(())
        });
    }

    pub(super) fn finish(self) -> Option<String> {
        partial(self.shared, self.id, self.index, "")
    }
}
// Used for transient host progress as well as model output. Only
// StepOutput::receive can write an interruption checkpoint.
pub(super) fn partial(shared: &Shared, id: &str, index: usize, text: &str) -> Option<String> {
    let mut s = shared.lock().ok()?;
    let live = s.active.get_mut(id)?;
    let previous = if text.is_empty() {
        Some(live.streams.remove(&index)?)
    } else {
        let current = live.streams.entry(index).or_default();
        if current == text {
            return None;
        }
        text.clone_into(current);
        None
    };
    // Coalesce model output. Durable writes and approval changes
    // wake subscribers immediately through Studio::changed.
    s.revision += 1;
    s.updates.stream_changed();
    previous
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::{Live, Studio};
    use serde_json::json;
    use tokio::sync::watch;

    #[test]
    fn only_changed_public_text_advances_the_stream_and_only_local_text_is_checkpointed() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let app = Studio::open(data.path(), project.path(), true, None).unwrap();
        let run = json!({"id":"run","batch":"b","steps":[{"role":"work"},{"role":"work"},{"role":"decide"}]});
        let updates = {
            let mut s = app.lock().unwrap();
            s.data["rooms"] =
                json!([{"id":"r","name":"Test","messages":[],"tasks":[],"nativeRun":run}]);
            s.active
                .insert("r".into(), Live::new(watch::channel(false).0));
            s.updates.clone()
        };
        let mut commits = updates.commits.subscribe();
        StepOutput::new(&app, "r", 0, &run, true).receive("plan");
        StepOutput::new(&app, "r", 2, &run, false).receive("decision");
        assert_eq!(updates.stream_revision(), 0);
        let mut remote_run = run.clone();
        remote_run["remote"] = json!(true);
        let mut remote = StepOutput::new(&app, "r", 1, &remote_run, false);
        remote.receive("second");
        remote.receive("second");
        assert_eq!(updates.stream_revision(), 1);
        assert!(!commits.has_changed().unwrap());
        let mut local = StepOutput::new(&app, "r", 0, &run, false);
        local.receive("first");
        assert!(commits.has_changed().unwrap());
        commits.borrow_and_update();
        local.receive("first updated");
        assert!(!commits.has_changed().unwrap());
        {
            let s = app.lock().unwrap();
            assert_eq!(s.active["r"].combined(), "first updated\n\nsecond");
            assert_eq!(
                s.data["rooms"][0]["nativeTurnPartials"],
                json!({"0":{"batch":"b","text":"first"}})
            );
        }
        assert_eq!(remote.finish().as_deref(), Some("second"));
        assert_eq!(local.finish().as_deref(), Some("first updated"));
        assert!(app.lock().unwrap().active["r"].streams.is_empty());
        assert_eq!(updates.stream_revision(), 5);
    }
}
