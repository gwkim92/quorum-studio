//! Authenticated event stream for the standard Studio client. Every reconnect
//! gets a fresh snapshot, including after a process restart or missed updates.
#[path = "events_journal.rs"]
mod journal;
use super::{Request, rooms, storage};
use crate::{
    projects::{Project, Projects},
    web::{Reply, reply},
};
use http_body_util::BodyExt;
use hyper::body::{Body, Bytes, Frame};
pub(crate) use journal::Journal;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    convert::Infallible,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);
static SENT: AtomicUsize = AtomicUsize::new(0);
static DROPPED: AtomicUsize = AtomicUsize::new(0);

pub(super) fn stats() -> Value {
    json!({"connections":CONNECTIONS.load(Relaxed),"eventsSent":SENT.load(Relaxed),"backpressureDrops":DROPPED.load(Relaxed)})
}

const MAX_QUEUED: usize = 2_000_000;
struct Stream(mpsc::UnboundedReceiver<Bytes>, Arc<AtomicUsize>);
fn enqueue(tx: &mpsc::UnboundedSender<Bytes>, queued: &AtomicUsize, chunk: Bytes) -> bool {
    let size = chunk.len();
    // A single initial snapshot may itself be larger than the stream budget.
    // Limit already queued bytes, as in lib/runtime-diagnostics.js.
    if queued.load(Relaxed) > MAX_QUEUED {
        return false;
    }
    queued.fetch_add(size, Relaxed);
    if tx.send(chunk).is_err() {
        queued.fetch_sub(size, Relaxed);
        return false;
    }
    true
}

impl Drop for Stream {
    fn drop(&mut self) {
        CONNECTIONS.fetch_sub(1, Relaxed);
    }
}
impl Body for Stream {
    type Data = Bytes;
    type Error = Infallible;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<std::result::Result<Frame<Bytes>, Infallible>>> {
        self.0.poll_recv(cx).map(|item| {
            item.map(|data| {
                self.1.fetch_sub(data.len(), Relaxed);
                Ok(Frame::data(data))
            })
        })
    }
}

fn frame(out: &mut String, name: &str, data: &Value) {
    use std::fmt::Write;
    let _ = writeln!(out, "event: {name}\ndata: {data}\n");
    SENT.fetch_add(1, Relaxed);
}

fn summaries(out: &mut String, id: &str, previous: &mut HashMap<String, Value>, list: Vec<Value>) {
    let mut next = HashMap::with_capacity(list.len());
    for item in list {
        let Some(room) = item["id"].as_str() else {
            continue;
        };
        if !previous.is_empty() && previous.get(room) != Some(&item) {
            frame(out, "room-summary", &item);
        }
        next.insert(room.to_owned(), item);
    }
    for old in previous
        .keys()
        .filter(|k| !next.contains_key(*k) && k.as_str() != id)
    {
        frame(out, "room-deleted", &json!({"id":old}));
    }
    *previous = next;
}

struct Subscription {
    revision: Option<u64>,
    prior: Option<rooms::Frame>,
    cursor: Option<u64>,
}

impl Subscription {
    // Stay on the selected project for ordinary changes. Search other
    // projects only after a move, without holding two studio locks.
    fn refresh(
        &mut self,
        projects: &Projects,
        entry: &mut Arc<Project>,
        id: &str,
        journal: &std::sync::Mutex<Journal>,
        out: &mut String,
    ) -> crate::Result<bool> {
        let current = {
            let mut s = entry.app.lock().map_err(|_| "STATE")?;
            if self.revision == Some(s.revision) {
                return Ok(true);
            }
            rooms::Frame::read(&mut s, id).map(|room| (s.revision, room))
        };
        let (revision, room) = match current {
            Ok(current) => current,
            Err("ROOM_NOT_FOUND") => {
                let mut moved = None;
                for p in projects.entries()? {
                    let mut s = p.app.lock().map_err(|_| "STATE")?;
                    match rooms::Frame::read(&mut s, id) {
                        Ok(room) => {
                            *entry = p.clone();
                            moved = Some((s.revision, room));
                            break;
                        }
                        Err("ROOM_NOT_FOUND") => continue,
                        Err(e) => return Err(e),
                    }
                }
                let Some(moved) = moved else {
                    journal.lock().map_err(|_| "STATE")?.forget(id);
                    frame(out, "room-deleted", &json!({"id":id}));
                    return Ok(false);
                };
                moved
            }
            Err(e) => return Err(e),
        };
        self.revision = Some(revision);
        self.emit(id, journal, out, room)?;
        Ok(true)
    }

    fn emit(
        &mut self,
        id: &str,
        journal: &std::sync::Mutex<Journal>,
        out: &mut String,
        room: rooms::Frame,
    ) -> crate::Result<()> {
        let data: Arc<str> = serde_json::to_string(&room).map_err(|_| "STATE")?.into();
        let (seq, replay) =
            journal
                .lock()
                .map_err(|_| "STATE")?
                .publish(id, data.clone(), self.cursor.take());
        if !replay.is_empty() {
            for (key, old) in replay {
                journal::snapshot(out, key, &old);
            }
        } else if let Some(changes) = self
            .prior
            .as_mut()
            .filter(|old| old.same_history(&room))
            .and_then(|old| journal::deltas(&mut old.current, &room.current))
        {
            use std::fmt::Write;
            for delta in changes {
                let _ = writeln!(out, "id: {seq}");
                frame(out, "room-delta", &delta);
            }
        } else {
            journal::snapshot(out, seq, &data);
        }
        self.prior = Some(room);
        Ok(())
    }
}

pub(super) fn open(req: &Request<'_>, mut entry: Arc<Project>, id: String) -> Reply {
    let mut res = reply(200, "text/event-stream; charset=utf-8", Bytes::new());
    let (tx, rx) = mpsc::unbounded_channel();
    let queued = Arc::new(AtomicUsize::new(0));
    *res.body_mut() = Stream(rx, queued.clone()).boxed_unsync();
    CONNECTIONS.fetch_add(1, Relaxed);
    let devices = req.host.browsers.clone();
    let pass = req.pass.to_owned();
    let key = req.key.to_owned();
    let active = req.active_device.clone();
    let projects = req.projects.clone();
    let journal = req.host.events.clone();
    let mut preview = if active.is_none() {
        crate::browser::preview::subscribe(&id)
    } else {
        None
    };
    let mut selected = Subscription {
        revision: None,
        prior: None,
        cursor: req.last_event_id,
    };
    let mut out = String::new();
    frame(
        &mut out,
        "server-info",
        &json!({"version":req.version,"startedAt":req.host.started}),
    );
    tokio::spawn(async move {
        let mut previous = HashMap::new();
        let mut commits = projects.updates.commits.subscribe();
        let mut streams = projects.updates.stream_revision();
        let mut ping = Instant::now();
        let mut interval = tokio::time::interval(Duration::from_millis(150));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut initial_preview = true;
        let mut last_jobs = None;
        let mut jobs_sent = Instant::now();
        loop {
            let mut committed = selected.revision.is_none();
            let preview_changed = tokio::select! {
                ready=commits.changed()=>{
                    if ready.is_err() { break; }
                    committed = true;
                    false
                },
                _=tx.closed()=>break,
                _=interval.tick()=>false,
                ready=async {
                    match &mut preview {
                        Some(sub)=>sub.changed().await,
                        None=>std::future::pending().await,
                    }
                }=>if ready {true} else {break},
            };
            let current = projects.updates.stream_revision();
            let changed = committed || current != streams;
            streams = current;
            let heartbeat = ping.elapsed() >= Duration::from_secs(15);
            // Process output changes independently of the durable room store.
            let jobs_due = active.is_none()
                && (last_jobs.is_none() || jobs_sent.elapsed() >= Duration::from_millis(800));
            if active.as_ref().is_some_and(|check| !check()) {
                break;
            }
            if !changed && !heartbeat && !preview_changed && !initial_preview && !jobs_due {
                continue;
            }
            if !active.as_ref().map_or_else(
                || crate::installed_auth::readable(&devices, &key, &pass),
                |check| check(),
            ) {
                break;
            }
            if changed {
                let Ok(present) = selected.refresh(&projects, &mut entry, &id, &journal, &mut out)
                else {
                    break;
                };
                // Plain text updates affect neither the sidebar nor storage.
                if committed {
                    if let Ok(Value::Array(list)) = rooms::list(&projects) {
                        summaries(&mut out, &id, &mut previous, list);
                    }
                    if let Some(root) = devices.parent().filter(|_| active.is_none()) {
                        if let Ok(status) = storage::status(&projects, root) {
                            frame(&mut out, "storage", &status);
                        }
                    }
                }
                if !present {
                    let _ = enqueue(&tx, &queued, out.into());
                    break;
                }
            }
            if jobs_due {
                let Ok(jobs) = entry.terminal.room_jobs(&id) else {
                    break;
                };
                if last_jobs.as_ref() != Some(&jobs) {
                    frame(&mut out, "room-daemons", &jobs);
                    last_jobs = Some(jobs);
                }
                jobs_sent = Instant::now();
            }
            // Live screenshots have no event ID and no journal entry. A
            // reconnect gets only the current room's latest frame or reset.
            if initial_preview || preview_changed {
                initial_preview = false;
                if let Some(sub) = &mut preview {
                    frame(&mut out, "room-browser", &sub.snapshot());
                }
            }
            if heartbeat {
                frame(
                    &mut out,
                    "ping",
                    &json!({"at":time::OffsetDateTime::now_utc().unix_timestamp()*1000}),
                );
                ping = Instant::now();
            }
            if !out.is_empty() && !enqueue(&tx, &queued, std::mem::take(&mut out).into()) {
                DROPPED.fetch_add(1, Relaxed);
                break;
            }
        }
    });
    res
}
