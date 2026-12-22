//! The watchdog and the post-exit recovery path must agree on the grants
//! held by the invocation. Only reconnect::claim can authorize a replay.
use super::*;
use quorum_process::child::watchdog::TurnWatch;
use std::time::Duration;

pub(super) struct RetryScope {
    scoped: bool,
    allow_acp_startup: bool,
    pub private_session: bool,
}

impl RetryScope {
    pub(super) fn new(options: &agent::Options, continued: bool, external: bool) -> Self {
        let fresh = !continued && !external;
        let private_session = options.resume.is_some();
        Self {
            scoped: fresh && !options.full_access && !options.test_shell,
            allow_acp_startup: fresh && !private_session,
            private_session,
        }
    }

    fn may_reconnect(&self, run: &Value, step: &Value, reason: &str) -> bool {
        (self.scoped || self.allow_acp_startup && reconnect::acp_startup(run, step, reason))
            && (!self.private_session
                || (step["reconnected"] != true
                    && matches!(reason, "DISCONNECTED" | "TIMEOUT" | "CLI_START")))
    }

    fn may_handoff(&self, agent: &str, latest: Option<&str>) -> bool {
        self.scoped && !self.private_session && (latest.is_none() || agent == "anti")
    }
}

impl Attempt<'_> {
    pub(super) fn health(
        &self,
        retry: &RetryScope,
        watch: &TurnWatch,
        before: Option<&Result<undo::Snapshot>>,
        health: &str,
    ) {
        let Self { index, run, .. } = *self;
        let Ok(mut studio) = self.shared.lock() else {
            return;
        };
        let interruptible = health == "stalled"
            && self.write
            && retry.scoped
            && !retry.private_session
            && !*self.rx.borrow()
            && before.is_some_and(|s| s.as_ref().is_ok_and(undo::Snapshot::complete))
            && !studio.fault
            && studio.edits
            && studio.project == self.project
            && studio.data["rooms"]
                .as_array()
                .and_then(|r| r.iter().find(|r| r["id"] == self.id))
                .is_some_and(|r| !studio.remote_room(r));
        let Ok(room) = find(&mut studio.data, self.id) else {
            return;
        };
        if room["nativeRun"]["batch"] == run["batch"]
            && room["nativeRun"]["steps"][index]["status"] == "running"
        {
            if interruptible && reconnect::can_interrupt(room, index) {
                watch.interrupt_silent_step();
            }
            room["nativeRun"]["steps"][index]["health"] = json!(health);
            studio.changed();
        }
    }

    fn recover(
        &self,
        retry: &RetryScope,
        watch: &TurnWatch,
        reason: &str,
        unchanged: bool,
        latest: Option<&str>,
    ) -> Result<()> {
        let Self {
            index, run, step, ..
        } = *self;
        if reason == "SILENT_STALL" {
            // The child has been reaped. Re-check the snapshot and live room before
            // claiming a single recovery, without ever changing the task owner.
            if unchanged
                && retry.scoped
                && !retry.private_session
                && !*self.rx.borrow()
                && latest.is_none()
                && watch.silent_stall()
                && reconnect::claim(self.shared, self.id, run, index, "SILENT_STALL", None)?
            {
                return Err("RESUME_SILENT");
            }
            return Err("TIMEOUT");
        }

        if unchanged
            && retry.may_reconnect(run, step, reason)
            && !*self.rx.borrow()
            && latest.is_none()
            && watch.can_reconnect(reason)
            && reconnect::claim(self.shared, self.id, run, index, reason, None)?
        {
            return Err("RETRY_UNSENT");
        }
        let failure = match reason {
            "QUOTA_LIMIT" => "QUOTA_INTERRUPTED",
            "PROVIDER_ERROR" | "LOGIN_REQUIRED" | "OVERLOADED" | "OFFLINE" | "CONTEXT_FULL"
            | "MODEL_UNAVAILABLE" => "PROVIDER_REJECTED",
            _ => return Ok(()),
        };
        if unchanged
            && retry.may_handoff(self.agent, latest)
            && !*self.rx.borrow()
            && watch.can_continue_quota()
            && reconnect::claim(self.shared, self.id, run, index, failure, latest)?
        {
            return Err("HANDOFF_INTERRUPTED");
        }
        Ok(())
    }

    async fn record_quota(
        &self,
        retry: &RetryScope,
        watch: &TurnWatch,
        unchanged: bool,
    ) -> Result<()> {
        let Self { index, run, .. } = *self;
        if !self.remote && !*self.rx.borrow() {
            update(self.shared, self.id, |room| {
                classic::recovery::mark_quota_limited(room, self.agent);
                Ok(())
            })?;
        }
        if unchanged && retry.scoped && watch.can_continue_quota() && !*self.rx.borrow() {
            let opted_in = {
                let s = self.shared.lock().map_err(|_| "STATE")?;
                !automation::disabled()
                    && s.data["rooms"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|r| r["id"] == self.id)
                        .is_some_and(|r| {
                            r["nativeClassicResume"]["continueInterrupted"] == true
                                && classic::rooms::auto_resume(r, &s.project)
                                && !s.remote_room(r)
                        })
            };
            let observed = if opted_in {
                classic::accounts::interruption(run, self.agent).await
            } else {
                None
            };
            update(self.shared, self.id, |room| {
                if room["nativeRun"]["id"] == run["id"]
                    && room["nativeRun"]["steps"][index]["status"] == "running"
                {
                    room["nativeRun"]["steps"][index]["quotaObserved"] = json!(observed.is_some());
                    if let Some(snapshot) = observed {
                        snapshot.store(&mut room["nativeRun"], self.agent);
                    }
                    room["nativeRun"]["steps"][index]["quotaInterrupted"] = json!(true);
                }
                Ok(())
            })?;
        }

        Ok(())
    }

    pub(super) async fn check_result(
        &self,
        retry: &RetryScope,
        watch: &TurnWatch,
        result: Result<agent::Answer>,
        unchanged: bool,
        latest: Option<String>,
        elapsed: Duration,
    ) -> Result<agent::Answer> {
        if let Err(reason) = &result {
            self.recover(retry, watch, reason, unchanged, latest.as_deref())?;
            if *reason == "QUOTA_LIMIT" {
                self.record_quota(retry, watch, unchanged).await?;
            }
        }
        if let Some(latest) =
            latest.filter(|_| !self.remote && (result.is_err() || *self.rx.borrow()))
        {
            let reason = if *self.rx.borrow() {
                "STOPPED"
            } else {
                result.as_ref().err().copied().unwrap_or("INCOMPLETE")
            };
            update(self.shared, self.id, |room| {
                interrupted::checkpoint(room, self.index, &latest);
                interrupted::save(room, self.index, reason)
            })?;
        }
        if matches!(
            result,
            Err("PROVIDER_ERROR"
                | "OVERLOADED"
                | "INCOMPLETE"
                | "TIMEOUT"
                | "EMPTY_RESPONSE"
                | "INVALID_RESPONSE"
                | "OUTPUT_LIMIT")
        ) && !*self.rx.borrow()
            && !self.remote
        {
            update(self.shared, self.id, |room| {
                routing::observe(room, self.index, false, elapsed, None);
                Ok(())
            })?;
        }

        let answer = result?;
        if *self.rx.borrow() {
            return Err("STOPPED");
        }
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuation_and_external_tools_block_every_replay() {
        let run = json!({"retry":true});
        let step =
            json!({"agent":"anti","role":"work","taskId":"t","write":true,"freshSession":true});
        let options = agent::Options {
            full_access: true,
            ..Default::default()
        };
        let scope = RetryScope::new(&options, false, false);
        assert!(scope.may_reconnect(&run, &step, "TIMEOUT"));
        assert!(!scope.may_reconnect(&run, &step, "DISCONNECTED"));
        assert!(!scope.may_handoff("anti", None));
        for (continued, external) in [(true, false), (false, true)] {
            let scope = RetryScope::new(&agent::Options::default(), continued, external);
            assert!(!scope.may_reconnect(&run, &step, "TIMEOUT"));
            assert!(!scope.may_handoff("anti", None));
        }
    }

    #[test]
    fn private_sessions_only_retry_unsent_once_and_never_handoff() {
        let options = agent::Options {
            resume: Some("private".into()),
            ..Default::default()
        };
        let scope = RetryScope::new(&options, false, false);
        assert!(scope.may_reconnect(&Value::Null, &json!({}), "CLI_START"));
        assert!(!scope.may_reconnect(&Value::Null, &json!({"reconnected":true}), "CLI_START"));
        assert!(!scope.may_reconnect(&Value::Null, &json!({}), "QUOTA_LIMIT"));
        assert!(!scope.may_handoff("anti", None));
        let scope = RetryScope::new(&agent::Options::default(), false, false);
        assert!(scope.may_handoff("anti", Some("partial")));
        assert!(!scope.may_handoff("codex", Some("partial")));
        assert!(scope.may_handoff("codex", None));
    }
}
