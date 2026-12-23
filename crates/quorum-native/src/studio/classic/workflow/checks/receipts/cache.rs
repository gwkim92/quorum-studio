//! This cache belongs to one live room reservation. Never deserialize it
//! from a room, transfer it to another launch, or cache console output.
use super::*;

#[derive(Clone, Default)]
pub(crate) struct ReviewCache(Arc<Mutex<Entries>>);

#[derive(Default)]
struct Entries {
    passes: Vec<Pass>,
    turns: Vec<(Owner, Turn)>,
    // What the last project check was measured on.
    checked: Option<(Owner, Arc<SourceState>)>,
}

/// What a review knew at the end of a turn that another one continues.
#[derive(Clone)]
pub(crate) struct Turn {
    pub(crate) state: Arc<SourceState>,
    pub(super) view: ProofView,
}

/// The run and the step of a review.
type Owner = [String; 2];

fn owner(run: &Value, step: &Value) -> Option<Owner> {
    Some([
        run["id"].as_str()?.to_owned(),
        step["stepId"].as_str()?.to_owned(),
    ])
}

struct Pass {
    request: [u8; 32],
    suite: Suite,
    all: String,
    count: u64,
    recorded: std::time::Instant,
}

impl ReviewCache {
    /// Keep what a review knows until its next turn.
    pub(crate) fn hold(&self, run: &Value, step: &Value, state: Arc<SourceState>, view: ProofView) {
        if let (Some(owner), Ok(mut entries)) = (owner(run, step), self.0.lock()) {
            entries.turns.retain(|(held, _)| *held != owner);
            entries.turns.push((owner, Turn { state, view }));
        }
    }

    /// The turn before this one, if this review continues it.
    pub(crate) fn continued(&self, run: &Value, step: &Value) -> Option<Turn> {
        if !continues(run, step) {
            return None;
        }
        let owner = owner(run, step)?;
        let entries = self.0.lock().ok()?;
        let turn = entries.turns.iter().find(|(held, _)| *held == owner)?;
        Some(turn.1.clone())
    }

    /// The checkout that the project check of this review ran on.
    pub(crate) fn checked(&self, run: &Value, step: &Value) -> Option<Arc<SourceState>> {
        let owner = owner(run, step)?;
        let entries = self.0.lock().ok()?;
        let (held, state) = entries.checked.as_ref()?;
        (*held == owner).then(|| state.clone())
    }

    pub(crate) fn keep_checked(&self, run: &Value, step: &Value, state: Option<Arc<SourceState>>) {
        if let Ok(mut entries) = self.0.lock() {
            entries.checked = owner(run, step).zip(state);
        }
    }

    /// A new project check may contradict a pass that is kept here.
    pub(crate) fn forget_passes(&self) {
        if let Ok(mut entries) = self.0.lock() {
            entries.passes.clear();
        }
    }

    pub(super) fn observe(
        &self,
        suite: &Suite,
        all: Option<String>,
        request: Option<[u8; 32]>,
        count: Option<u64>,
    ) {
        let Ok(mut entries) = self.0.lock() else {
            return;
        };
        let entries = &mut entries.passes;
        entries.retain(|p| p.suite.cwd != suite.cwd || p.suite.command != suite.command);
        if let (Some(all), Some(request), Some(count)) = (all, request, count) {
            if entries.len() >= 64 {
                entries.remove(0);
            }
            entries.push(Pass {
                request,
                suite: suite.clone(),
                all,
                count,
                recorded: std::time::Instant::now(),
            });
        }
    }

    pub(super) fn restore(
        &self,
        view: &mut ProofView,
        target: &Target,
        stamp: &Stamp,
        primary: &Path,
    ) -> Option<Value> {
        if !target.cwd.is_empty()
            || view.receipts.len() + view.pending.len() >= 64
            || view.missing(&target.check)
        {
            return None;
        }
        let entries = self.0.lock().ok()?;
        let request = target.request?;
        let pass = entries.passes.iter().find(|p| {
            p.request == request
                && p.suite.revision == stamp.revision
                && p.all == stamp.all
                && p.recorded.elapsed().as_secs() < 900
        })?;
        let mut suite = pass.suite.clone();
        suite.check.clone_from(&target.check);
        if view.failures.iter().any(|s| s.same_run(&suite)) {
            return None;
        }
        // Issue a new invocation-local ID, never a recovery of a skipped case.
        let id = uuid();
        let verification = json!({"complete":true,"recovered":false,"id":id,"reason":"","passed":pass.count,"failed":0,"skipped":0});
        let result = json!({"command":suite.command,"cwd":primary,"reused":true,"ok":true,"exitCode":0,"verification":verification});
        view.receipts.retain(|r| !r.suite.same_command(&suite));
        view.executions.insert(
            view.slot(&suite),
            Execution {
                after: Some(stamp.clone()),
                args: target.args.clone(),
                failed: false,
                tally: Tally::all_passed(pass.count),
            },
        );
        view.receipts.push(Receipt {
            id,
            suite,
            labels: None,
            recovered: false,
            discharged: false,
            completed: Some((request, verification)),
        });
        Some(result)
    }
}
