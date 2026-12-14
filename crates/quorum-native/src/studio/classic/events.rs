//! Authenticated event stream for the standard Studio client. Every reconnect
//! gets a fresh snapshot, including after a process restart or missed updates.
#[path = "events_journal.rs"]
mod journal;
use super::{Request, rooms, storage};
use crate::{
    projects::Project,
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
    let mut cursor = req.last_event_id;
    let mut prior_view = Value::Null;
    let mut out = String::new();
    frame(
        &mut out,
        "server-info",
        &json!({"version":req.version,"startedAt":req.host.started}),
    );
    tokio::spawn(async move {
        let mut previous = HashMap::new();
        let mut revisions = Vec::new();
        let mut selected = None;
        let mut ping = Instant::now();
        let mut interval = tokio::time::interval(Duration::from_millis(350));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut initial_preview = true;
        let mut last_jobs = None;
        let mut jobs_sent = Instant::now();
        loop {
            let preview_changed = tokio::select! {
                _=tx.closed()=>break,
                _=interval.tick()=>false,
                ready=async {
                    match &mut preview {
                        Some(sub)=>sub.changed().await,
                        None=>std::future::pending().await,
                    }
                }=>if ready {true} else {break},
            };
            let Ok(open) = projects.entries() else { break };
            let Ok(current) = open
                .iter()
                .map(|e| e.app.lock().map(|s| s.revision).map_err(|_| "STATE"))
                .collect::<crate::Result<Vec<_>>>()
            else {
                break;
            };
            let changed = current != revisions;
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
                let mut deleted = false;
                let view = |p: &Project| {
                    let s = p.app.lock().ok()?;
                    rooms::view(&s, &id).ok().map(|value| (s.revision, value))
                };
                if entry.app.lock().is_ok_and(|s| selected != Some(s.revision)) {
                    // A workspace transfer keeps the selected room and its stream.
                    if let Some((project, (revision, room))) =
                        open.iter().find_map(|p| view(p).map(|r| (p, r)))
                    {
                        selected = Some(revision);
                        entry = project.clone();
                        let data: Arc<str> = room.to_string().into();
                        let Ok(mut log) = journal.lock() else { break };
                        let (seq, replay) = log.publish(&id, data.clone(), cursor.take());
                        drop(log);
                        if !replay.is_empty() {
                            for (key, old) in replay {
                                journal::snapshot(&mut out, key, &old);
                            }
                        } else if let Some(changes) = journal::deltas(&mut prior_view, &room) {
                            use std::fmt::Write;
                            for delta in changes {
                                let _ = writeln!(&mut out, "id: {seq}");
                                frame(&mut out, "room-delta", &delta);
                            }
                        } else {
                            journal::snapshot(&mut out, seq, &data);
                        }
                        prior_view = room;
                    } else {
                        if let Ok(mut log) = journal.lock() {
                            log.forget(&id);
                        }
                        frame(&mut out, "room-deleted", &json!({"id":id}));
                        deleted = true;
                    }
                }
                if let Ok(Value::Array(list)) = rooms::list(&projects) {
                    let mut next = HashMap::new();
                    for item in list {
                        let Some(room) = item["id"].as_str() else {
                            continue;
                        };
                        if !revisions.is_empty() && previous.get(room) != Some(&item) {
                            frame(&mut out, "room-summary", &item);
                        }
                        next.insert(room.to_owned(), item);
                    }
                    for old in previous
                        .keys()
                        .filter(|k| !next.contains_key(*k) && **k != id)
                    {
                        frame(&mut out, "room-deleted", &json!({"id":old}));
                    }
                    previous = next;
                }
                if let Some(root) = devices.parent().filter(|_| active.is_none()) {
                    if let Ok(status) = storage::status(&projects, root) {
                        frame(&mut out, "storage", &status);
                    }
                }
                revisions = current;
                if deleted {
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
