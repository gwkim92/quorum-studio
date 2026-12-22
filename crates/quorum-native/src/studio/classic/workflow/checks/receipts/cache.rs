//! This cache belongs to one live room reservation. Never deserialize it
//! from a room, transfer it to another launch, or cache console output.
use super::*;

#[derive(Clone, Default)]
pub(crate) struct ReviewCache(Arc<Mutex<Vec<Pass>>>);

struct Pass {
    request: [u8; 32],
    suite: Suite,
    all: String,
    count: u64,
    recorded: std::time::Instant,
}

impl ReviewCache {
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
        let pass = entries.iter().find(|p| {
            p.request == request
                && p.suite.check == target.check
                && p.suite.revision == stamp.own
                && p.all == stamp.all
                && p.recorded.elapsed().as_secs() < 900
        })?;
        let suite = pass.suite.clone();
        if view.failures.iter().any(|s| s.same_command(&suite)) {
            return None;
        }
        // Issue a new invocation-local ID, never a recovery of a skipped case.
        let id = uuid();
        let verification = json!({"complete":true,"recovered":false,"id":id,"reason":"","passed":pass.count,"failed":0,"skipped":0});
        let result = json!({"command":suite.command,"cwd":primary,"reused":true,"ok":true,"exitCode":0,"verification":verification});
        view.receipts.retain(|r| !r.suite.same_command(&suite));
        view.executions.insert(
            suite.key(),
            Execution {
                after: Some(stamp.clone()),
                args: target.args.clone(),
                failed: false,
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
