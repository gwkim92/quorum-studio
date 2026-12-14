use crate::session::{Provider, Route, Sessions};
use crate::{Event, Result};
use serde_json::Value;
use std::io::{self, BufRead, Read, Write};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStderr, ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot};

// The host can send attachments, and CLI responses may include tool results.
const MAX_FRAME: u64 = 32 * 1024 * 1024;
const QUEUE: usize = 8;

// Dedicated blocking threads keep OS stdio out of Tokio's blocking pool. A
// dead CLI must not leave shutdown waiting for another host line indefinitely.
pub(super) fn host_input() -> (mpsc::Receiver<Result<Value>>, oneshot::Receiver<()>) {
    let (tx, rx) = mpsc::channel(QUEUE);
    let (closed, disconnected) = oneshot::channel();
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        loop {
            let mut bytes = Vec::new();
            match input
                .by_ref()
                .take(MAX_FRAME + 1)
                .read_until(b'\n', &mut bytes)
            {
                Ok(0) | Err(_) => break,
                Ok(n) if n as u64 > MAX_FRAME => {
                    let _ = tx.blocking_send(Err("host frame too large"));
                    break;
                }
                _ => {}
            }
            let frame = serde_json::from_slice(&bytes).map_err(|_| "invalid host frame");
            if tx.blocking_send(frame).is_err() {
                break;
            }
        }
        let _ = closed.send(());
    });
    (rx, disconnected)
}

pub(super) fn host_output() -> (mpsc::Sender<Event>, oneshot::Receiver<()>) {
    let (tx, mut rx) = mpsc::channel(QUEUE);
    let (done, flushed) = oneshot::channel();
    std::thread::spawn(move || {
        let mut output = io::BufWriter::new(io::stdout().lock());
        while let Some(event) = rx.blocking_recv() {
            if serde_json::to_writer(&mut output, &event).is_err()
                || output.write_all(b"\n").is_err()
                || output.flush().is_err()
            {
                return;
            }
        }
        let _ = done.send(());
    });
    (tx, flushed)
}

pub(super) async fn stderr_tail(mut stderr: ChildStderr) -> String {
    // Keep diagnostics bounded even if a provider emits a single enormous line.
    const CAP: usize = 10_000;
    let mut buf = [0; 8192];
    let mut tail = Vec::new();
    while let Ok(n) = stderr.read(&mut buf).await {
        if n == 0 {
            break;
        }
        tail.extend_from_slice(&buf[..n]);
        tail.drain(..tail.len().saturating_sub(CAP));
    }
    let text = String::from_utf8_lossy(&tail);
    let start = text.char_indices().rev().nth(2499).map_or(0, |(i, _)| i);
    text[start..].to_owned()
}

async fn send(input: &mut ChildStdin, data: &[u8]) -> Result<()> {
    input.write_all(data).await.map_err(|_| "CLI input closed")
}

pub(super) async fn relay(
    provider: Provider,
    mut host: mpsc::Receiver<Result<Value>>,
    out: mpsc::Sender<Event>,
    stdin: ChildStdin,
    stdout: ChildStdout,
) -> Result<()> {
    let mut agent = BufReader::new(stdout);
    let mut stdin = Some(stdin);
    let mut sessions = Sessions::new(provider);
    let mut line = Vec::new();
    loop {
        // read_until retains partial bytes when the host wins the select.
        let budget = MAX_FRAME + 1 - line.len() as u64;
        let mut limited = (&mut agent).take(budget);
        let route = tokio::select! {
            n = limited.read_until(b'\n', &mut line) => {
                let n = n.map_err(|_| "CLI output failed")?;
                if line.len() as u64 > MAX_FRAME { return Err("CLI frame too large"); }
                if n == 0 && line.is_empty() { return Ok(()); }
                let value = serde_json::from_slice::<Value>(&line);
                line.clear();
                // Some CLIs also print banners on stdout. Like processLines,
                // only JSON objects are part of the provider protocol.
                let Ok(value @ Value::Object(_)) = value else { continue };
                sessions.from_agent(value)?
            }
            command = host.recv() => {
                let value = command.ok_or("host disconnected")??;
                if provider == Provider::Claude {
                    let prompt = value.as_str().ok_or("invalid prompt")?;
                    let mut input = stdin.take().ok_or("duplicate prompt")?;
                    send(&mut input, prompt.as_bytes()).await?;
                    // Claude consumes a single prompt ending at EOF. The host
                    // channel stays open for cancellation and liveness.
                    drop(input);
                    continue;
                }
                if !value.is_object() { return Err("invalid RPC message"); }
                sessions.from_host(value)?
            }
        };
        match route {
            Route::Ignore => continue,
            Route::Agent(value) => {
                let mut frame = serde_json::to_vec(&value).map_err(|_| "invalid RPC frame")?;
                frame.push(b'\n');
                send(stdin.as_mut().ok_or("CLI input closed")?, &frame).await?;
            }
            Route::Host(value) => {
                out.send(Event::Line { value })
                    .await
                    .map_err(|_| "host disconnected")?;
            }
        }
    }
}
