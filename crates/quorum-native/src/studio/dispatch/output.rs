//! Per-step streaming and interruption checkpoints. Compute visibility once
//! per invocation. Each agent owns its own buffer until the step finishes.
use super::{Shared, interrupted, update, workflow};
use crate::source::hide_unfinished;
use serde_json::Value;
use std::{
    future::Future,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::{sync::watch, time};

const CHECKPOINT: Duration = Duration::from_secs(5);
/// Between two looks for values in a growing text. Each one reads all of it.
const PAUSE: Duration = Duration::from_millis(250);

enum Visibility {
    Internal,
    Draft,
    LiveOnly,
    Recoverable,
}

impl Visibility {
    fn of(run: &Value, step: &Value) -> Self {
        if workflow::internal_step(run, step) {
            Self::Internal
        } else if workflow::draft_step(run, step) {
            Self::Draft
        } else if run["remote"] == true {
            Self::LiveOnly
        } else {
            Self::Recoverable
        }
    }
}

pub(super) struct StepOutput<'a> {
    shared: &'a Shared,
    id: &'a str,
    index: usize,
    visibility: Visibility,
    form: workflow::Form,
    written: bool,
    checkpoint: Option<Instant>,
    /// What the agent has said in a review, and whether that is not shown yet.
    said: String,
    waits: bool,
    /// The same without its values, and since when.
    shown: String,
    cleaned: Option<Instant>,
}

/// The turn of an agent. Its last words are shown in time although it says
/// nothing more for a while.
pub(super) async fn follow<T>(output: &Mutex<StepOutput<'_>>, turn: impl Future<Output = T>) -> T {
    tokio::pin!(turn);
    let cleans = |output: &StepOutput<'_>| output.form == workflow::Form::Review;
    let cleans = output.lock().is_ok_and(|output| cleans(&output));
    let mut ticks = time::interval(PAUSE);
    ticks.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            biased;
            ended = &mut turn => return ended,
            _ = ticks.tick(), if cleans => {
                if let Ok(mut output) = output.lock() {
                    output.catch_up();
                }
            }
        }
    }
}

impl<'a> StepOutput<'a> {
    pub(super) fn new(shared: &'a Shared, id: &'a str, index: usize, run: &Value) -> Self {
        let step = &run["steps"][index];
        Self {
            shared,
            id,
            index,
            visibility: Visibility::of(run, step),
            form: workflow::Form::of(run, step),
            written: false,
            checkpoint: None,
            said: String::new(),
            waits: false,
            shown: String::new(),
            cleaned: None,
        }
    }

    pub(super) fn receive(&mut self, raw: &str) {
        if matches!(self.visibility, Visibility::Internal) || raw.trim().is_empty() {
            return;
        }
        self.written = true;
        let Some(text) = workflow::readable(raw, self.form) else {
            composing(self.shared, self.id, self.index);
            // An empty checkpoint only tells that the agent has begun to write.
            if self.checkpoint.is_none() {
                self.checkpoint("");
            }
            return;
        };
        if self.form != workflow::Form::Review {
            return self.show(&text);
        }
        self.waits |= text != self.said;
        self.said = text;
        self.catch_up();
        let shown = std::mem::take(&mut self.shown);
        self.show(&shown);
        self.shown = shown;
    }

    fn catch_up(&mut self) {
        if self.cleaned.is_none_or(|at| at.elapsed() >= PAUSE) {
            self.clean();
        }
    }

    fn clean(&mut self) {
        if self.waits {
            self.waits = false;
            self.shown = hide_unfinished(&self.said);
            partial(self.shared, self.id, self.index, &self.shown);
            self.cleaned = Some(Instant::now());
        }
    }

    fn show(&mut self, text: &str) {
        partial(self.shared, self.id, self.index, text);
        self.checkpoint(text);
    }

    fn checkpoint(&mut self, text: &str) {
        if !matches!(self.visibility, Visibility::Recoverable) {
            return;
        }
        let now = Instant::now();
        if self
            .checkpoint
            .is_some_and(|at| now.duration_since(at) < CHECKPOINT)
        {
            return;
        }
        self.checkpoint = Some(now);
        let _ = update(self.shared, self.id, |room| {
            interrupted::checkpoint(room, self.index, text);
            Ok(())
        });
    }

    /// The last readable text. An empty one means that the agent has written
    /// something nobody can read, so its turn must not be sent again. A
    /// decision changes nothing: it can be asked again, and what was shown of
    /// it only stays when the person stops the run.
    pub(super) fn finish(mut self, stop: &watch::Receiver<bool>) -> Option<String> {
        self.clean();
        // Somebody who stops the run has the room and waits for this channel.
        // So nobody may keep the channel and wait for the room.
        let stopped = *stop.borrow();
        let text = partial(self.shared, self.id, self.index, "");
        match self.visibility {
            Visibility::Internal => text,
            Visibility::Draft => text.filter(|_| stopped),
            _ => text.or(self.written.then(String::new)),
        }
    }
}

fn composing(shared: &Shared, id: &str, index: usize) {
    let Ok(mut s) = shared.lock() else {
        return;
    };
    let Some(live) = s.active.get_mut(id) else {
        return;
    };
    // What can be read already stays until there is more to read.
    if live
        .streams
        .get(&index)
        .is_some_and(|text| !text.is_empty())
        || !live.composing.insert(index)
    {
        return;
    }
    live.streams.entry(index).or_default();
    s.revision += 1;
    s.updates.stream_changed();
}

// Used for transient host progress as well as model output. Only
// StepOutput::receive can write an interruption checkpoint.
pub(super) fn partial(shared: &Shared, id: &str, index: usize, text: &str) -> Option<String> {
    let mut s = shared.lock().ok()?;
    let live = s.active.get_mut(id)?;
    live.composing.remove(&index);
    let previous = if text.is_empty() {
        live.spoke.remove(&index);
        Some(live.streams.remove(&index)?)
    } else {
        live.spoke.entry(index).or_insert_with(super::now);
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
    use crate::source::hide_values;
    use crate::studio::{Live, Studio};
    use serde_json::json;
    use std::{sync::mpsc, thread};

    fn open(run: &Value) -> ([tempfile::TempDir; 2], Shared) {
        let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
        let app = Studio::open(dirs[0].path(), dirs[1].path(), true, None).unwrap();
        {
            let mut s = app.lock().unwrap();
            s.data["rooms"] = json!([{"id":"r","name":"Test","workspace":s.project,
                "messages":[],"tasks":[],"nativeRun":run}]);
            s.active
                .insert("r".into(), Live::new(watch::channel(false).0));
        }
        (dirs, app)
    }

    fn asked(to_stop: bool) -> watch::Receiver<bool> {
        watch::channel(to_stop).1
    }

    fn pending(app: &Shared) -> Value {
        let room = crate::studio::classic::rooms::view(&app.lock().unwrap(), "r").unwrap();
        room["messages"].get(0).cloned().unwrap_or_default()
    }

    #[test]
    fn only_changed_public_text_advances_the_stream_and_only_local_text_is_checkpointed() {
        let run = json!({"id":"run","batch":"b","mode":"consensus",
            "steps":[{"role":"work"},{"role":"work"},{"stepId":"vote-codex"}]});
        let (_dirs, app) = open(&run);
        let updates = app.lock().unwrap().updates.clone();
        let mut commits = updates.commits.subscribe();
        StepOutput::new(&app, "r", 2, &run).receive("vote");
        assert_eq!(updates.stream_revision(), 0);
        let mut remote_run = run.clone();
        remote_run["remote"] = json!(true);
        let mut remote = StepOutput::new(&app, "r", 1, &remote_run);
        remote.receive("second");
        remote.receive("second");
        assert_eq!(updates.stream_revision(), 1);
        assert!(!commits.has_changed().unwrap());
        let mut local = StepOutput::new(&app, "r", 0, &run);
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
        assert_eq!(remote.finish(&asked(false)).as_deref(), Some("second"));
        assert_eq!(
            local.finish(&asked(false)).as_deref(),
            Some("first updated")
        );
        assert!(app.lock().unwrap().active["r"].streams.is_empty());
        assert_eq!(updates.stream_revision(), 5);
    }

    #[test]
    fn a_report_is_shown_as_text_or_as_being_written_but_never_as_json() {
        let run = json!({"id":"run","batch":"b","classic":true,"status":"running",
            "steps":[{"agent":"codex","role":"work","write":true,"status":"running"}]});
        let (_dirs, app) = open(&run);
        let mut output = StepOutput::new(&app, "r", 0, &run);
        output.receive(r#"{"status":"done","#);
        let message = pending(&app);
        assert_eq!(
            (&message["text"], &message["composing"]),
            (&json!(""), &json!(true))
        );
        // Another agent must not get a turn that has already produced something.
        assert_eq!(
            app.lock().unwrap().data["rooms"][0]["nativeTurnPartials"]["0"],
            json!({"batch":"b","text":""})
        );
        output.checkpoint = output.checkpoint.map(|at| at - CHECKPOINT);
        output.receive(r#"{"status":"done","message":"고쳤습니다.\n확인"#);
        let message = pending(&app);
        assert_eq!(message["text"], "고쳤습니다.\n확인");
        assert!(message["composing"].is_null());
        // The next message of the same turn has nothing to show yet.
        output.checkpoint = output.checkpoint.map(|at| at - CHECKPOINT);
        output.receive("{");
        assert_eq!(pending(&app), message);
        assert_eq!(
            app.lock().unwrap().data["rooms"][0]["nativeTurnPartials"]["0"]["text"],
            "고쳤습니다.\n확인"
        );
        assert_eq!(
            output.finish(&asked(false)).as_deref(),
            Some("고쳤습니다.\n확인")
        );

        let mut output = StepOutput::new(&app, "r", 0, &run);
        output.receive(r#"{"status":"done","#);
        assert_eq!(output.finish(&asked(false)).as_deref(), Some(""));
        assert_eq!(
            StepOutput::new(&app, "r", 0, &run).finish(&asked(false)),
            None
        );
    }

    /// The step can have begun with a long check of the host, and a decision
    /// saves nothing in the room.
    #[test]
    fn the_first_words_of_an_agent_have_their_own_time() {
        let began = "2026-01-01T00:00:00.000Z";
        let run = json!({"id":"run","batch":"b","classic":true,"status":"running","automatic":true,
            "mode":"discuss","deciding":true,"startedAt":began,
            "steps":[{"agent":"codex","role":"decide","stepId":"decide","status":"running"}]});
        let (_dirs, app) = open(&run);
        app.lock().unwrap().data["rooms"][0]["updatedAt"] = json!(began);
        let since = || {
            let room = crate::studio::classic::rooms::view(&app.lock().unwrap(), "r").unwrap();
            let at = &room["run"]["progress"]["codex"]["updatedAt"];
            at.as_str().unwrap().to_owned()
        };
        assert_eq!(since(), began);
        let acts = |at: &str| {
            let step = &mut app.lock().unwrap().data["rooms"][0]["nativeRun"]["steps"][0];
            step["trace"] = json!([{"kind":"executing","label":"프로젝트 검사","at":at}]);
        };
        let check = "2026-01-01T00:02:00.000Z";
        acts(check);
        assert_eq!(since(), check);
        let mut output = StepOutput::new(&app, "r", 0, &run);
        output.receive(r#"{"message":"할인"#);
        let first = since();
        assert!(first.as_str() > check, "{first}");
        thread::sleep(Duration::from_millis(5));
        assert_eq!(since(), first);
        // A time that moved would send the whole room with every word.
        output.receive(r#"{"message":"할인 순서"#);
        assert_eq!(since(), first);
        // What it does later has a time of its own.
        let later = "2999-01-01T00:00:00.000Z";
        acts(later);
        assert_eq!(since(), later);
        output.finish(&asked(false));
        assert!(app.lock().unwrap().active["r"].streams.is_empty());
    }

    #[test]
    fn the_growing_text_of_a_review_shows_no_value_before_its_end() {
        for quote in ["\"", "'", "`"] {
            let value = format!("Inv1nted\nInv2nted\\{quote}x\\\\\nInv3nted\\\\");
            let said = format!(
                "확인했습니다. DB_PASSWORD={quote}{value}{quote} 값이 보입니다. it's `fine`"
            );
            for (at, _) in said.char_indices() {
                let shown = hide_unfinished(&said[..at]);
                assert!(!shown.contains("Inv"), "{quote} {shown}");
            }
            let shown = hide_unfinished(&said);
            assert_eq!(shown, hide_values(&said));
            assert!(shown.ends_with("값이 보입니다. it's `fine`"), "{shown}");
        }
    }

    /// Every look for values reads the whole text, so there is a pause between
    /// two of them. The last words are shown all the same, also if the agent then
    /// says nothing for a while or the person stops the run inside of a value.
    #[tokio::test]
    async fn the_text_of_a_review_is_cleaned_in_steps_and_to_its_last_word() {
        let run = json!({"id":"run","batch":"b","classic":true,"status":"running",
            "requiresEdit":true,"steps":[{"agent":"codex","role":"review","status":"running"}]});
        for quote in ["\\\"", "'", "`"] {
            let (_dirs, app) = open(&run);
            let text = || pending(&app)["text"].as_str().unwrap().to_owned();
            let output = Mutex::new(StepOutput::new(&app, "r", 0, &run));
            let say = |words: &str| {
                let raw = format!("{{\"message\":\"{words}");
                output.lock().unwrap().receive(&raw);
            };
            let turn = async {
                say("할인");
                assert_eq!(text(), "할인");
                let at = Instant::now().checked_sub(PAUSE);
                output.lock().unwrap().cleaned = at;
                say("할인");
                assert_eq!(output.lock().unwrap().cleaned, at, "nothing is new");
                let at = Some(Instant::now() + PAUSE * 4);
                output.lock().unwrap().cleaned = at;
                say("할인 순서");
                assert_eq!(text(), "할인");
                while text() == "할인" {
                    time::sleep(PAUSE / 10).await;
                }
                assert_eq!(text(), "할인 순서");
                let at = Some(Instant::now() + PAUSE * 4);
                output.lock().unwrap().cleaned = at;
                say(&format!(
                    "할인 순서와 DB_PASSWORD={quote}Inv1nted\\nInv2nted\\nInv3nted"
                ));
            };
            let turn = follow(&output, turn);
            let ended = time::timeout(Duration::from_secs(20), turn).await;
            assert!(ended.is_ok(), "the last words are never shown");
            let last = output.into_inner().unwrap().finish(&asked(true)).unwrap();
            assert!(last.starts_with("할인 순서와 DB_PASSWORD="), "{last}");
            assert!(!last.contains("Inv"), "{last}");
            let room = app.lock().unwrap().data["rooms"][0].to_string();
            assert!(!room.contains("Inv"), "{room}");
        }
    }

    #[test]
    fn json_in_an_answer_is_shown_and_kept_as_it_was_written() {
        let run = json!({"id":"run","batch":"b","classic":true,"status":"running","mode":"discuss",
            "named":true,"steps":[{"agent":"claude","role":"work","stepId":"answer","status":"running"}]});
        let (_dirs, app) = open(&run);
        let mut output = StepOutput::new(&app, "r", 0, &run);
        let text = "```json\n{ \"message\": \"Not found\", \"code\": 404 }\n```\n\n찾는 주문이";
        output.receive(text);
        assert_eq!(pending(&app)["text"], text);
        assert_eq!(
            app.lock().unwrap().data["rooms"][0]["nativeTurnPartials"]["0"]["text"],
            text
        );
        assert_eq!(output.finish(&asked(true)).as_deref(), Some(text));
    }

    #[test]
    fn a_decision_is_a_live_draft_that_only_a_stopped_run_keeps() {
        let run = json!({"id":"run","batch":"b","classic":true,"status":"running","automatic":true,
            "mode":"discuss","deciding":true,
            "steps":[{"agent":"codex","role":"decide","stepId":"decide","status":"running"}]});
        let (_dirs, app) = open(&run);
        let reply = r#"{"message":"할인 순서가 바뀌었습니다.","action":"ans"#;
        for (stopped, kept) in [(false, None), (true, Some("할인 순서가 바뀌었습니다."))]
        {
            let mut output = StepOutput::new(&app, "r", 0, &run);
            output.receive(reply);
            let message = pending(&app);
            assert_eq!(message["text"], "할인 순서가 바뀌었습니다.");
            assert_eq!(
                (&message["draft"], &message["coordinator"]),
                (&json!(true), &json!(true))
            );
            assert_eq!(output.finish(&asked(stopped)).as_deref(), kept);
            assert!(pending(&app).is_null());
            // A decision can be asked again, so nothing marks it as written.
            assert!(app.lock().unwrap().data["rooms"][0]["nativeTurnPartials"].is_null());
        }

        let mut second_reading = run.clone();
        second_reading["directEligible"] = json!(true);
        StepOutput::new(&app, "r", 0, &second_reading).receive(reply);
        assert!(pending(&app).is_null());
    }

    #[test]
    fn a_stop_at_the_end_of_a_step_does_not_lock_the_room() {
        let run = json!({"id":"run","batch":"b","steps":[{"role":"work"}]});
        let (_dirs, app) = open(&run);
        let room = app.lock().unwrap();
        let stop = room.active["r"].stop.clone();
        let (at_the_end, told) = mpsc::channel();
        let step = thread::spawn({
            let (app, rx) = (app.clone(), stop.subscribe());
            move || {
                let output = StepOutput::new(&app, "r", 0, &run);
                at_the_end.send(()).unwrap();
                output.finish(&rx)
            }
        });
        told.recv().unwrap();
        // The step waits for the room by now.
        thread::sleep(Duration::from_millis(100));
        let (sent, stopped) = mpsc::channel();
        thread::spawn(move || {
            let _ = stop.send(true);
            sent.send(())
        });
        let in_time = stopped.recv_timeout(Duration::from_secs(5));
        drop(room);
        assert!(in_time.is_ok(), "the stop waits for the step");
        step.join().unwrap();
    }
}
