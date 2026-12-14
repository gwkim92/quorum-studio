use crate::{
    Server, assets,
    events::{Events, MEDIA_TYPE},
    ingress, media,
};
use http_body_util::{BodyExt, Full, Limited, combinators::UnsyncBoxBody};
use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper::client::conn::http1;
use hyper::header::{CONNECTION, CONTENT_LENGTH, CONTENT_TYPE, HeaderValue};
use hyper::{HeaderMap, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use std::convert::Infallible;
use std::io::{Error, ErrorKind};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::net::UnixStream;
use tokio::task::JoinHandle;
use tokio::time::{Duration, timeout};

pub(super) type BoxError = Box<dyn std::error::Error + Send + Sync>;
pub(super) type Reply = Response<UnsyncBoxBody<Bytes, BoxError>>;
const RUST: HeaderValue = HeaderValue::from_static("rust");
const BAD_GATEWAY: StatusCode = StatusCode::BAD_GATEWAY;
const MAX_REQUEST: usize = 9 * 1024 * 1024;

fn full(response: Response<Full<Bytes>>) -> Reply {
    response.map(|body| body.map_err(|never| match never {}).boxed_unsync())
}

fn error(status: StatusCode) -> Reply {
    let message = match status {
        StatusCode::NOT_FOUND => "첨부 파일을 찾을 수 없습니다.",
        StatusCode::PAYLOAD_TOO_LARGE => "요청이 너무 큽니다.",
        StatusCode::REQUEST_TIMEOUT => "요청 시간이 초과되었습니다.",
        StatusCode::SERVICE_UNAVAILABLE => "잠시 후 다시 시도해 주세요.",
        StatusCode::BAD_GATEWAY => "앱에 연결할 수 없습니다.",
        _ => "요청을 처리할 수 없습니다.",
    };
    let mut response = Response::new(Full::new(Bytes::from(
        serde_json::json!({"error": message}).to_string(),
    )));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    assets::secure(headers);
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    headers.insert(CONNECTION, HeaderValue::from_static("close"));
    full(response)
}

fn remove_hop_headers(headers: &mut HeaderMap) {
    for name in [
        "connection",
        "keep-alive",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "proxy-connection",
        "proxy-authorization",
        "proxy-authenticate",
        "expect",
        "x-quorum-bridge",
    ] {
        headers.remove(name);
    }
}

// A single Unix connection per request. Cancelling the client (including
// while waiting for headers) must close the app stream immediately.
struct Driver(JoinHandle<()>);
impl Drop for Driver {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Relay {
    _driver: Driver,
    source: Incoming,
    events: Option<Events>,
}

impl Body for Relay {
    type Data = Bytes;
    type Error = BoxError;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        loop {
            match Pin::new(&mut self.source).poll_frame(cx) {
                Poll::Ready(Some(Ok(frame))) => {
                    let Ok(bytes) = frame.into_data() else {
                        continue;
                    };
                    let encoded = match &mut self.events {
                        Some(stream) => stream.encode(&bytes)?,
                        None => bytes,
                    };
                    if !encoded.is_empty() {
                        return Poll::Ready(Some(Ok(Frame::data(encoded))));
                    }
                }
                Poll::Ready(Some(Err(err))) => return Poll::Ready(Some(Err(err.into()))),
                Poll::Ready(None) => {
                    if self.events.as_ref().is_some_and(|s| !s.finished()) {
                        return Poll::Ready(Some(
                            Err(Error::from(ErrorKind::UnexpectedEof).into()),
                        ));
                    }
                    return Poll::Ready(None);
                }
                Poll::Pending => {
                    if let Some(stream) = &mut self.events {
                        if let Poll::Ready(ping) = stream.poll_ping(cx) {
                            return Poll::Ready(Some(Ok(Frame::data(ping))));
                        }
                    }
                    return Poll::Pending;
                }
            }
        }
    }
    fn size_hint(&self) -> SizeHint {
        if self.events.is_some() {
            SizeHint::default()
        } else {
            self.source.size_hint()
        }
    }
    fn is_end_stream(&self) -> bool {
        self.source.is_end_stream() && self.events.as_ref().is_none_or(Events::finished)
    }
}

async fn forward(req: Request<Full<Bytes>>, server: &Server) -> Result<Reply, StatusCode> {
    let socket = UnixStream::connect(&server.socket)
        .await
        .map_err(|_| BAD_GATEWAY)?;
    let (mut sender, connection) = http1::handshake(TokioIo::new(socket))
        .await
        .map_err(|_| BAD_GATEWAY)?;
    let driver = Driver(tokio::spawn(async move {
        let _ = connection.await;
    }));
    let uri = req.uri().clone();
    let range = req.headers().get(hyper::header::RANGE).cloned();
    let multi = req.headers().get_all(hyper::header::RANGE).iter().count() > 1;
    let response = sender.send_request(req).await.map_err(|_| BAD_GATEWAY)?;
    let (mut parts, source) = response.into_parts();
    remove_hop_headers(&mut parts.headers);
    if let Some(grant) = parts.headers.remove(media::GRANT) {
        let root = server.attachments.clone().ok_or(BAD_GATEWAY)?;
        let result = media::send(root, uri.path(), grant, parts, range, multi).await;
        drop(driver);
        return result;
    }
    let events = if parts
        .headers
        .get(CONTENT_TYPE)
        .is_some_and(|v| v == MEDIA_TYPE)
    {
        parts.headers.remove(CONTENT_LENGTH);
        parts.headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream; charset=utf-8"),
        );
        Some(Events::new())
    } else {
        None
    };
    Ok(Response::from_parts(
        parts,
        Relay {
            source,
            events,
            _driver: driver,
        }
        .boxed_unsync(),
    ))
}

async fn route(request: Request<Incoming>, server: &Server) -> Result<Reply, StatusCode> {
    let eligible = ingress::check(&request, server.port, &server.proxy_headers)?;
    let size = request.body().size_hint().exact();
    if size.is_some_and(|n| n > MAX_REQUEST as u64) {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if eligible && request.body().is_end_stream() {
        if let Some(mut response) = server.assets.get(request.uri().path()) {
            response.headers_mut().insert("x-quorum-asset", RUST);
            return Ok(full(response));
        }
    }

    // Bound chunked and fixed-size uploads before allocating. Node then
    // enforces each route's smaller limit and its own authentication rules.
    let _upload = if size.is_none_or(|n| n > 64 * 1024) {
        Some(
            server
                .uploads
                .try_acquire()
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?,
        )
    } else {
        None
    };
    let (mut parts, body) = request.into_parts();
    let data = timeout(
        Duration::from_secs(30),
        Limited::new(body, MAX_REQUEST).collect(),
    )
    .await
    .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
    .map_err(|err| {
        if err.is::<http_body_util::LengthLimitError>() {
            StatusCode::PAYLOAD_TOO_LARGE
        } else {
            StatusCode::BAD_REQUEST
        }
    })?;
    if data.trailers().is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let data = data.to_bytes();
    remove_hop_headers(&mut parts.headers);
    parts.headers.remove(media::GRANT);
    parts
        .headers
        .insert(CONTENT_LENGTH, HeaderValue::from(data.len()));
    parts
        .headers
        .insert(CONNECTION, HeaderValue::from_static("close"));
    parts
        .headers
        .insert("x-quorum-bridge", server.secret.clone());
    // Preserve the original Host, Origin, forwarded headers and HTTP/1.0
    // version. In particular, an upstream proxy must not become local.
    let request = Request::from_parts(parts, Full::new(data));
    forward(request, server).await
}

pub(crate) async fn respond(
    request: Request<Incoming>,
    server: Arc<Server>,
) -> Result<Reply, Infallible> {
    let mut reply = route(request, &server).await.unwrap_or_else(error);
    reply.headers_mut().insert("x-quorum-transport", RUST);
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_policy_headers_and_repeated_cookies_across_the_hop() {
        let mut headers = HeaderMap::new();
        for name in [
            "connection",
            "transfer-encoding",
            "x-quorum-bridge",
            "x-quorum-auth",
            "origin",
            "host",
            "via",
            "last-event-id",
            "range",
            "x-forwarded-host",
        ] {
            headers.insert(name, HeaderValue::from_static("test"));
        }
        for value in ["first", "second"] {
            headers.append("set-cookie", HeaderValue::from_static(value));
        }
        remove_hop_headers(&mut headers);
        for name in ["connection", "transfer-encoding", "x-quorum-bridge"] {
            assert!(!headers.contains_key(name));
        }
        for name in [
            "x-quorum-auth",
            "origin",
            "host",
            "via",
            "last-event-id",
            "range",
            "x-forwarded-host",
        ] {
            assert_eq!(headers[name], "test");
        }
        assert_eq!(headers.get_all("set-cookie").iter().count(), 2);
    }
}
