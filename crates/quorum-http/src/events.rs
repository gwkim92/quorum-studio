//! On the private socket a record is "sequence<TAB>name<TAB>JSON<LF>".
//! Only the prefix is buffered. Large room snapshots and split UTF-8 sequences
//! can pass through without collecting a whole SSE event or re-parsing JSON.
use hyper::body::Bytes;
use std::future::Future;
use std::io::{Error, ErrorKind};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::time::{Duration, Instant, Sleep, sleep};

pub(crate) const MEDIA_TYPE: &str = "application/x-quorum-events";
const HEARTBEAT: Duration = Duration::from_secs(20);
const PREFIX_LIMIT: usize = 80;

fn malformed() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid internal event")
}

#[derive(Default)]
struct Encoder {
    prefix: Vec<u8>,
    payload: bool,
}

impl Encoder {
    fn between_records(&self) -> bool {
        !self.payload && self.prefix.is_empty()
    }

    fn encode(&mut self, mut input: &[u8]) -> Result<Bytes, Error> {
        let mut out = Vec::with_capacity(input.len() + 24);
        while !input.is_empty() {
            if self.payload {
                let end = input
                    .iter()
                    .position(|b| matches!(b, b'\n' | b'\r'))
                    .unwrap_or(input.len());
                out.extend_from_slice(&input[..end]);
                input = &input[end..];
                if let Some((&first, rest)) = input.split_first() {
                    if first == b'\r' {
                        return Err(malformed());
                    }
                    out.extend_from_slice(b"\n\n");
                    input = rest;
                    self.payload = false;
                }
                continue;
            }

            let b = input[0];
            input = &input[1..];
            if b != b'\t' || !self.prefix.contains(&b'\t') {
                if self.prefix.len() >= PREFIX_LIMIT || matches!(b, b'\r' | b'\n') {
                    return Err(malformed());
                }
                self.prefix.push(b);
                continue;
            }
            let header = std::str::from_utf8(&self.prefix).map_err(|_| malformed())?;
            let (seq, event) = header.split_once('\t').ok_or_else(malformed)?;
            if event.is_empty()
                || !event.bytes().all(|c| c.is_ascii_lowercase() || c == b'-')
                || !seq.bytes().all(|c| c.is_ascii_digit())
            {
                return Err(malformed());
            }
            if seq.parse::<u64>().map_err(|_| malformed())? > 0 {
                out.extend_from_slice(b"id: ");
                out.extend_from_slice(seq.as_bytes());
                out.push(b'\n');
            }
            out.extend_from_slice(b"event: ");
            out.extend_from_slice(event.as_bytes());
            out.extend_from_slice(b"\ndata: ");
            self.prefix.clear();
            self.payload = true;
        }
        Ok(out.into())
    }
}

pub(crate) struct Events {
    encoder: Encoder,
    ping: Pin<Box<Sleep>>,
}

impl Events {
    pub(crate) fn new() -> Self {
        Self {
            encoder: Encoder::default(),
            ping: Box::pin(sleep(HEARTBEAT)),
        }
    }
    pub(crate) fn encode(&mut self, block: &[u8]) -> Result<Bytes, Error> {
        self.encoder.encode(block)
    }
    pub(crate) fn finished(&self) -> bool {
        self.encoder.between_records()
    }
    pub(crate) fn poll_ping(&mut self, cx: &mut Context<'_>) -> Poll<Bytes> {
        if !self.finished() || self.ping.as_mut().poll(cx).is_pending() {
            return Poll::Pending;
        }
        self.ping.as_mut().reset(Instant::now() + HEARTBEAT);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        Poll::Ready(format!("event: ping\ndata: {{\"at\":{now}}}\n\n").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_records_do_not_change_ids_unicode_or_payload() {
        let input = "0\tserver-info\t{}\n42\troom-delta\t{\"text\":\"안녕🧭\\n\"}\n";
        let expected = "event: server-info\ndata: {}\n\nid: 42\nevent: room-delta\ndata: {\"text\":\"안녕🧭\\n\"}\n\n";
        for step in 1..=input.len() {
            let mut encoder = Encoder::default();
            let mut output = Vec::new();
            for chunk in input.as_bytes().chunks(step) {
                output.extend_from_slice(&encoder.encode(chunk).unwrap());
            }
            assert_eq!(output, expected.as_bytes());
            assert!(encoder.between_records());
        }
    }

    #[test]
    fn partial_record_invalid_header_and_unescaped_returns() {
        for bad in [
            "1\na\troom\t",
            "-1\troom\t",
            "2\ta:b\t",
            "1\troom\t{}\r",
            &"z".repeat(100),
        ] {
            assert!(Encoder::default().encode(bad.as_bytes()).is_err());
        }
        let mut encoder = Encoder::default();
        encoder.encode(b"1\troom\t{").unwrap();
        assert!(!encoder.between_records());
    }

    #[tokio::test]
    async fn ping_only_between_complete_frames() {
        let mut stream = Events::new();
        stream.encode(b"1\troom\t{").unwrap();
        stream.ping.as_mut().reset(Instant::now());
        tokio::time::sleep(Duration::from_millis(2)).await;
        let mut cx = Context::from_waker(std::task::Waker::noop());
        assert!(stream.poll_ping(&mut cx).is_pending());
        stream.encode(b"}\n").unwrap();
        let Poll::Ready(ping) = stream.poll_ping(&mut cx) else {
            panic!("missing heartbeat")
        };
        assert!(ping.starts_with(b"event: ping\ndata: {\"at\":"));
        assert!(stream.poll_ping(&mut cx).is_pending());
    }
}
