//! Active turns share a sweep cadence. A silent work-step timeout is
//! separate from transport failures and never interrupts sibling turns.
mod tools;

use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::watch,
    time::{Instant, Interval, MissedTickBehavior, interval_at},
};

const CHECK: Duration = Duration::from_secs(15);
const WARN: Duration = Duration::from_secs(90);
const STALL: Duration = Duration::from_secs(240);

#[derive(Clone, Copy)]
struct Beat {
    at: Instant,
    note: &'static str,
    waits: usize,
    patience: Duration,
    awaiting_first: bool,
}

impl Beat {
    fn status(self, now: Instant) -> &'static str {
        let age = now.saturating_duration_since(self.at);
        if self.waits > 0 || age < self.patience + WARN {
            ""
        } else if age < self.patience + STALL {
            "delayed"
        } else {
            "stalled"
        }
    }
}

fn timer(first: Instant) -> Interval {
    let mut ticks = interval_at(first, CHECK);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    ticks
}

struct Stats {
    active: usize,
    first_sweep: Option<Instant>,
    warnings: u64,
    stalls: u64,
    recent: VecDeque<Value>,
}

static STATS: Mutex<Stats> = Mutex::new(Stats {
    active: 0,
    first_sweep: None,
    warnings: 0,
    stalls: 0,
    recent: VecDeque::new(),
});

pub fn stats() -> Value {
    let s = STATS.lock().unwrap_or_else(|e| e.into_inner());
    json!({"warnAfterMs":WARN.as_millis(),"stallAfterMs":STALL.as_millis(),
        "activeTurns":s.active,"warnings":s.warnings,"stalls":s.stalls,"recentIncidents":s.recent})
}

fn has_block(row: &Value, kind: &str) -> bool {
    row["message"]["content"]
        .as_array()
        .is_some_and(|blocks| blocks.iter().any(|b| b["type"] == kind))
}

struct Active;

impl Drop for Active {
    fn drop(&mut self) {
        let mut stats = STATS.lock().unwrap_or_else(|e| e.into_inner());
        stats.active -= 1;
        if stats.active == 0 {
            stats.first_sweep = None;
        }
    }
}

/// A person decides about something. Ends when it is dropped.
pub struct Wait(Arc<TurnWatch>);

impl Drop for Wait {
    fn drop(&mut self) {
        self.0.pause(false);
    }
}

pub struct TurnWatch {
    delivery_started: AtomicBool,
    tool_started: AtomicBool,
    beat: watch::Sender<Beat>,
    tools: Mutex<tools::Tools>,
    stall: tokio::sync::Notify,
    limit: Option<Duration>,
    noticed: AtomicBool,
    meta: Value,
}

impl TurnWatch {
    pub fn new(room: &str, agent: &str, stage: &str, key: &str) -> Self {
        let (beat, _) = watch::channel(Beat {
            at: Instant::now(),
            note: "",
            waits: 0,
            patience: Duration::ZERO,
            awaiting_first: false,
        });
        Self {
            delivery_started: AtomicBool::new(false),
            tool_started: AtomicBool::new(false),
            beat,
            tools: Mutex::default(),
            stall: tokio::sync::Notify::new(),
            limit: None,
            noticed: AtomicBool::new(false),
            meta: json!({"roomId":room,"agent":agent,"stage":stage,"turnKey":key}),
        }
    }

    /// End the turn once it has been silent for so long. Without a limit the
    /// silence is only reported.
    pub fn ending_after(mut self, limit: Option<Duration>) -> Self {
        self.limit = limit;
        self
    }

    /// The time since the last sign of the turn.
    pub fn silence(&self) -> Duration {
        self.beat.borrow().at.elapsed()
    }

    /// The time until the limit, if nothing more comes.
    pub fn time_left(&self) -> Option<Duration> {
        let beat = *self.beat.borrow();
        let limit = self.limit.filter(|_| beat.waits == 0)?;
        Some((limit + beat.patience).saturating_sub(beat.at.elapsed()))
    }

    /// One turn asks for attention only once.
    pub fn first_notice(&self) -> bool {
        !self.noticed.swap(true, Ordering::AcqRel)
    }

    // Close before the first prompt byte, not after a successful write.
    // An interrupted pipe may already have delivered the entire request.
    pub fn close_retry_window(&self) {
        self.delivery_started.store(true, Ordering::Release);
    }

    /// Start the first-response clock only after a complete prompt write.
    /// A partial write, EOF or arbitrary provider error never fires this path.
    pub fn prompt_sent(&self) {
        self.beat.send_modify(|b| {
            b.at = Instant::now();
            b.awaiting_first = b.note.is_empty() && b.waits == 0;
        });
    }

    pub fn silent_stall(&self) -> bool {
        let b = *self.beat.borrow();
        b.awaiting_first && self.can_continue_quota() && b.status(Instant::now()) == "stalled"
    }

    /// Only the host can opt an eligible workflow step in at sweep time.
    pub fn interrupt_silent_step(&self) {
        if self.silent_stall() {
            self.stall.notify_one();
        }
    }

    /// Returns when the turn has to end because of its silence.
    pub async fn silent_interruption(&self) {
        let mut beats = self.beat.subscribe();
        loop {
            let left = self.time_left();
            if left == Some(Duration::ZERO) {
                return;
            }
            tokio::select! {
                _ = self.stall.notified() => if self.silent_stall() { return },
                _ = beats.changed() => {}
                _ = tokio::time::sleep(left.unwrap_or_default()), if left.is_some() => {}
            }
        }
    }

    pub fn tool_started(&self) {
        self.close_retry_window();
        self.tool_started.store(true, Ordering::Release);
    }

    /// Without a tool nothing has happened outside the provider, so the
    /// same turn may be sent once more.
    pub fn can_repeat(&self) -> bool {
        !self.tool_started.load(Ordering::Acquire)
    }

    pub fn can_continue_quota(&self) -> bool {
        self.delivery_started.load(Ordering::Acquire) && self.can_repeat()
    }

    pub fn can_reconnect(&self, reason: &str) -> bool {
        let beat = *self.beat.borrow();
        !self.delivery_started.load(Ordering::Acquire)
            && beat.waits == 0
            && beat.note.is_empty()
            && match reason {
                "DISCONNECTED" | "CLI_START" | "CLI_MISSING" | "QUOTA_LIMIT" => true,
                "TIMEOUT" => beat.at.elapsed() >= STALL,
                _ => false,
            }
    }

    /// Approval wait is human time. Several requests can be open at once, so
    /// a fresh silence budget starts only after the last of them.
    pub fn pause(&self, paused: bool) {
        self.beat.send_if_modified(|beat| {
            let before = beat.waits;
            beat.waits = if paused {
                before + 1
            } else {
                before.saturating_sub(1)
            };
            if (before == 0) == (beat.waits == 0) {
                return false;
            }
            beat.awaiting_first = false;
            beat.at = Instant::now();
            true
        });
    }

    /// Pause for as long as the returned value lives.
    pub fn wait(self: &Arc<Self>) -> Wait {
        self.pause(true);
        Wait(self.clone())
    }

    /// Ignore usage notifications, keepalives and traffic from another thread.
    /// Only fixed event classes are retained. Never copy the CLI payload.
    pub fn observe(&self, agent: &str, session: Option<&str>, row: &Value) {
        let p = &row["params"];
        let note = match agent {
            "anti"
                if row["method"] == "session/update"
                    && session.is_some()
                    && p["sessionId"].as_str() == session =>
            {
                match p["update"]["sessionUpdate"].as_str() {
                    Some("agent_message_chunk" | "agent_thought_chunk") => "message",
                    Some("tool_call" | "tool_call_update") => "tool",
                    Some("plan") => "plan",
                    _ => return,
                }
            }
            "codex" if session.is_some() && p["threadId"].as_str() == session => {
                match row["method"].as_str() {
                    Some("turn/started" | "item/started" | "item/completed") => "item",
                    Some("error") if p["willRetry"] == true => "item",
                    Some(
                        "item/agentMessage/delta"
                        | "item/reasoning/summaryTextDelta"
                        | "item/reasoning/textDelta"
                        | "item/reasoning/summaryPartAdded",
                    ) => "message",
                    Some(
                        "item/commandExecution/outputDelta"
                        | "item/fileChange/outputDelta"
                        | "item/mcpToolCall/progress"
                        | "turn/diff/updated",
                    ) => "tool",
                    Some("turn/plan/updated" | "item/plan/delta") => "plan",
                    _ => return,
                }
            }
            "claude"
                if session.is_none()
                    || row["session_id"].is_null()
                    || row["session_id"].as_str() == session =>
            {
                match row["type"].as_str() {
                    Some("assistant" | "result") => "message",
                    Some("user") if has_block(row, "tool_result") => "tool",
                    Some("stream_event")
                        if matches!(
                            row["event"]["type"].as_str(),
                            Some(
                                "content_block_start"
                                    | "content_block_delta"
                                    | "content_block_stop"
                                    | "message_start"
                                    | "message_delta"
                                    | "message_stop"
                            )
                        ) =>
                    {
                        "message"
                    }
                    Some("tool_progress") => "tool",
                    Some("system")
                        if matches!(
                            row["subtype"].as_str(),
                            Some("init" | "api_retry" | "task_started" | "task_progress")
                        ) =>
                    {
                        "item"
                    }
                    _ => return,
                }
            }
            _ => return,
        };
        if note == "tool"
            || (agent == "codex"
                && matches!(
                    p["item"]["type"].as_str(),
                    Some("commandExecution" | "fileChange" | "mcpToolCall" | "dynamicToolCall")
                ))
            || (agent == "claude"
                && (row["event"]["content_block"]["type"] == "tool_use"
                    || has_block(row, "tool_use")))
        {
            self.tool_started();
        }
        let patience = {
            let mut tools = self.tools.lock().unwrap_or_else(|e| e.into_inner());
            tools.note(agent, row);
            tools.patience()
        };
        self.beat.send_modify(|b| {
            b.at = Instant::now();
            b.note = note;
            b.patience = patience;
            // A new session or another attempt of the CLI is not an answer.
            b.awaiting_first &= match agent {
                "codex" => row["method"] == "turn/started" || row["method"] == "error",
                "claude" => {
                    row["type"] == "system"
                        && matches!(row["subtype"].as_str(), Some("init" | "api_retry"))
                }
                _ => false,
            };
        });
    }

    fn incident(&self, health: &str, beat: Beat, timestamp: String) {
        let mut row = self.meta.clone();
        let mut stats = STATS.lock().unwrap_or_else(|e| e.into_inner());
        row["level"] = if health == "stalled" {
            stats.stalls += 1;
            json!("stall")
        } else {
            stats.warnings += 1;
            json!("warn")
        };
        row["silenceMs"] = json!(beat.at.elapsed().as_millis());
        row["note"] = json!(beat.note);
        row["at"] = json!(timestamp);
        stats.recent.push_back(row);
        if stats.recent.len() > 30 {
            stats.recent.pop_front();
        }
    }

    pub async fn monitor<F: Future>(
        &self,
        run: F,
        timestamp: fn() -> String,
        on_change: impl FnMut(&'static str),
    ) -> F::Output {
        let first = {
            let mut stats = STATS.lock().unwrap_or_else(|e| e.into_inner());
            stats.active += 1;
            *stats
                .first_sweep
                .get_or_insert_with(|| Instant::now() + CHECK)
        };
        let _active = Active;
        self.monitor_ticks(run, timestamp, on_change, timer(first))
            .await
    }

    async fn monitor_ticks<F: Future>(
        &self,
        run: F,
        timestamp: fn() -> String,
        mut on_change: impl FnMut(&'static str),
        mut ticks: Interval,
    ) -> F::Output {
        let mut beats = self.beat.subscribe();
        tokio::pin!(run);
        let mut previous = "";
        loop {
            tokio::select! {
                biased;
                output = &mut run => {
                    if !previous.is_empty() { on_change(""); }
                    return output;
                },
                _ = beats.changed() => {
                    // Activity or a permission wait clears a stale warning
                    // immediately. Only a sweep can raise a new warning.
                    if !previous.is_empty() {
                        previous = "";
                        on_change("");
                    }
                },
                _ = ticks.tick() => {
                    let beat = *beats.borrow_and_update();
                    let health = beat.status(Instant::now());
                    if previous != health {
                        previous = health;
                        if !health.is_empty() {
                            self.incident(health, beat, timestamp());
                        }
                        on_change(health);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_recovery_stops_before_the_first_prompt_byte() {
        let watch = TurnWatch::new("r", "codex", "work", "t");
        assert!(watch.can_reconnect("DISCONNECTED"));
        assert!(!watch.can_reconnect("TIMEOUT"));
        assert!(!watch.can_reconnect("PERMISSION_REQUIRED"));
        watch.beat.send_modify(|b| b.at = Instant::now() - STALL);
        assert!(watch.can_reconnect("TIMEOUT"));
        watch.close_retry_window();
        assert!(watch.can_continue_quota());
        watch.tool_started();
        assert!(!watch.can_continue_quota());
        for reason in ["DISCONNECTED", "TIMEOUT", "QUOTA_LIMIT", "CLI_START"] {
            assert!(!watch.can_reconnect(reason));
        }
    }

    #[test]
    fn only_silence_after_a_complete_write_allows_one_scoped_interruption() {
        for (agent, init, output) in [
            (
                "codex",
                json!({"method":"turn/started","params":{"threadId":"s"}}),
                json!({"method":"item/agentMessage/delta","params":{"threadId":"s"}}),
            ),
            (
                "claude",
                json!({"type":"system","subtype":"init"}),
                json!({"type":"assistant"}),
            ),
            (
                "anti",
                json!({}),
                json!({"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"plan"}}}),
            ),
        ] {
            let watch = TurnWatch::new("r", agent, "work", "t");
            let age = || watch.beat.send_modify(|b| b.at = Instant::now() - STALL);
            watch.close_retry_window();
            age();
            assert!(!watch.silent_stall());
            watch.prompt_sent();
            watch.observe(agent, Some("s"), &init);
            assert!(!watch.silent_stall());
            age();
            assert!(watch.silent_stall());
            assert!(!watch.can_reconnect("DISCONNECTED"));
            watch.observe(agent, Some("s"), &output);
            watch.observe(agent, Some("s"), &init);
            age();
            assert!(!watch.silent_stall());
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn scoped_interruption_rechecks_the_live_turn_before_signalling() {
        let watch = TurnWatch::new("r", "codex", "work", "t");
        watch.close_retry_window();
        watch.prompt_sent();
        watch.beat.send_modify(|b| b.at = Instant::now() - STALL);
        watch.interrupt_silent_step();
        tokio::time::timeout(Duration::from_secs(1), watch.silent_interruption())
            .await
            .unwrap();
        watch.interrupt_silent_step();
        watch.tool_started();
        assert!(
            tokio::time::timeout(Duration::from_millis(2), watch.silent_interruption())
                .await
                .is_err()
        );
        watch.pause(true);
        watch.pause(false);
        assert!(!watch.beat.borrow().awaiting_first);
    }

    #[test]
    fn thresholds_pause_and_resume() {
        let watch = TurnWatch::new("r", "codex", "work", "t");
        let beat = *watch.beat.borrow();
        assert_eq!(beat.status(beat.at + WARN - Duration::from_millis(1)), "");
        assert_eq!(beat.status(beat.at + WARN), "delayed");
        assert_eq!(beat.status(beat.at + STALL), "stalled");
        watch.pause(true);
        assert_eq!(watch.beat.borrow().status(beat.at + STALL), "");
        watch.pause(false);
        let reset = *watch.beat.borrow();
        assert_eq!(reset.status(reset.at), "");
    }

    #[test]
    fn the_clock_starts_again_only_after_the_last_open_request() {
        let watch = Arc::new(TurnWatch::new("r", "codex", "work", "t"));
        let first = watch.wait();
        let second = watch.wait();
        drop(first);
        let late = Instant::now() + STALL;
        assert_eq!(watch.beat.borrow().status(late), "");
        drop(second);
        assert_eq!(watch.beat.borrow().status(late + STALL), "stalled");
    }

    #[test]
    fn a_running_command_is_not_the_silence_of_the_provider() {
        let codex = |method: &str, status: &str| {
            json!({"method":method,"params":{"threadId":"s",
                "item":{"type":"commandExecution","id":"c","status":status}}})
        };
        let claude = |kind: &str, block: Value| json!({"type":kind,"session_id":"s","message":{"content":[block]}});
        for (agent, start, end) in [
            (
                "codex",
                codex("item/started", "inProgress"),
                codex("item/completed", "completed"),
            ),
            (
                "claude",
                claude("assistant", json!({"type":"tool_use","id":"c"})),
                claude("user", json!({"type":"tool_result","tool_use_id":"c"})),
            ),
        ] {
            let watch = TurnWatch::new("r", agent, "work", "t");
            let age = |by: Duration| watch.beat.send_modify(|b| b.at = Instant::now() - by);
            let status = || watch.beat.borrow().status(Instant::now());
            watch.observe(agent, Some("s"), &start);
            age(tools::IN_FRONT);
            assert_eq!(status(), "", "{agent}");
            age(tools::IN_FRONT + STALL);
            assert_eq!(status(), "stalled", "{agent}");
            // The provider has had no time to answer yet.
            watch.observe(agent, Some("s"), &end);
            assert_eq!(status(), "", "{agent}");
            age(STALL);
            assert_eq!(status(), "stalled", "{agent}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_turn_ends_by_its_silence_only_with_a_limit() {
        const LIMIT: Duration = Duration::from_millis(30);
        let ends = async |watch: &TurnWatch| {
            tokio::time::timeout(LIMIT * 4, watch.silent_interruption())
                .await
                .is_ok()
        };
        let watch = || TurnWatch::new("r", "codex", "work", "t").ending_after(Some(LIMIT));
        let began = Instant::now();
        assert!(ends(&watch()).await);
        assert!(began.elapsed() >= LIMIT);
        assert!(!ends(&TurnWatch::new("r", "codex", "work", "t")).await);
        let asking = watch();
        asking.pause(true);
        assert!(!ends(&asking).await);
        asking.pause(false);
        assert!(ends(&asking).await);
        let testing = watch();
        testing.observe(
            "codex",
            Some("s"),
            &json!({"method":"item/started","params":{"threadId":"s",
                "item":{"type":"commandExecution","id":"c","status":"inProgress"}}}),
        );
        assert!(!ends(&testing).await);
        assert!(testing.time_left().unwrap() > tools::IN_FRONT - Duration::from_secs(1));
    }

    #[test]
    fn a_turn_asks_for_attention_once() {
        let watch = TurnWatch::new("r", "codex", "work", "t");
        assert!(watch.first_notice());
        assert!(!watch.first_notice());
    }

    #[test]
    fn only_session_activity_resets_silence() {
        for (agent, valid, noise) in [
            (
                "codex",
                json!({"method":"item/commandExecution/outputDelta","params":{"threadId":"s"}}),
                json!({"method":"thread/tokenUsage/updated","params":{"threadId":"s"}}),
            ),
            (
                "anti",
                json!({"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"plan"}}}),
                json!({"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"usage_update"}}}),
            ),
            (
                "claude",
                json!({"type":"stream_event","session_id":"s","event":{"type":"content_block_delta"}}),
                json!({"type":"stream_event","session_id":"s","event":{"type":"ping"}}),
            ),
        ] {
            let watch = TurnWatch::new("r", agent, "work", "t");
            watch.observe(agent, Some("s"), &noise);
            watch.observe(agent, Some("other"), &valid);
            assert_eq!(watch.beat.borrow().note, "");
            watch.observe(agent, Some("s"), &valid);
            assert!(!watch.beat.borrow().note.is_empty());
        }
    }

    #[test]
    fn another_attempt_of_the_cli_is_activity_but_not_an_answer() {
        for (agent, row) in [
            (
                "claude",
                json!({"type":"system","subtype":"api_retry","session_id":"s","error":"overloaded"}),
            ),
            (
                "codex",
                json!({"method":"error","params":{"threadId":"s","willRetry":true}}),
            ),
        ] {
            let watch = TurnWatch::new("r", agent, "work", "t");
            watch.close_retry_window();
            watch.prompt_sent();
            watch.beat.send_modify(|b| b.at = Instant::now() - STALL);
            watch.observe(agent, Some("s"), &row);
            let beat = *watch.beat.borrow();
            assert_eq!(beat.status(Instant::now()), "");
            assert!(beat.awaiting_first && watch.can_repeat());
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn monitor_recovers_without_restarting_the_turn() {
        let watch = TurnWatch::new("room", "codex", "work", "test-monitor");
        let regular = timer(Instant::now() + CHECK);
        assert_eq!(regular.period(), Duration::from_secs(15));
        assert_eq!(regular.missed_tick_behavior(), MissedTickBehavior::Skip);
        assert_eq!(WARN, Duration::from_secs(90));
        assert_eq!(STALL, Duration::from_secs(240));
        watch.beat.send_modify(|b| b.at = Instant::now() - WARN);
        // Accelerate the clock of the sweep alone. Changing the age silently
        // simulates continued silence, without issuing an artificial heartbeat.
        let ticks = interval_at(Instant::now(), Duration::from_millis(1));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let turn = async {
            assert_eq!(rx.recv().await, Some("delayed"));
            watch.beat.send_if_modified(|b| {
                b.at = Instant::now() - STALL;
                false
            });
            assert_eq!(rx.recv().await, Some("stalled"));
            watch.observe(
                "codex",
                Some("s"),
                &json!({"method":"item/started","params":{"threadId":"s","secret":"hidden"}}),
            );
            assert_eq!(rx.recv().await, Some(""));
            7
        };
        let value = tokio::time::timeout(
            Duration::from_secs(2),
            watch.monitor_ticks(turn, String::new, |health| tx.send(health).unwrap(), ticks),
        )
        .await
        .unwrap();
        assert_eq!(value, 7);
        assert!(!stats().to_string().contains("hidden"));
        assert_eq!(
            watch.monitor(async { 42 }, String::new, |_| panic!()).await,
            42
        );
        assert_eq!(stats()["activeTurns"], 0);
    }
}
