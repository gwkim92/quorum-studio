//! Only an unambiguous direct GET can use the public asset map. All other
//! valid requests retain the original policy headers for the Node handler.
use hyper::{HeaderMap, Method, Request, StatusCode, Version, http::uri::Authority};

const BAD: StatusCode = StatusCode::BAD_REQUEST;

fn check_headers(headers: &HeaderMap) -> Result<(), StatusCode> {
    // Do not let the two HTTP implementations choose different values for
    // credentials, request framing or the browser's security context.
    for name in [
        "host",
        "origin",
        "referer",
        "sec-fetch-site",
        "sec-fetch-mode",
        "sec-fetch-dest",
        "authorization",
        "cookie",
        "x-quorum-auth",
        "content-type",
        "content-length",
        "transfer-encoding",
        "expect",
        "range",
    ] {
        if headers.get_all(name).iter().nth(1).is_some() {
            return Err(BAD);
        }
    }
    if ["x-quorum-bridge", "upgrade", "http2-settings", "trailer"]
        .iter()
        .any(|name| headers.contains_key(*name))
    {
        return Err(BAD);
    }

    // Never let a caller nominate arbitrary policy headers for removal on
    // the internal hop. No upgrades or protocol switches are supported.
    let mut close = false;
    let mut persistent = false;
    for name in ["connection", "proxy-connection"] {
        for value in headers.get_all(name) {
            for token in value.to_str().map_err(|_| BAD)?.split(',').map(str::trim) {
                if token.eq_ignore_ascii_case("close") {
                    close = true;
                } else if token.eq_ignore_ascii_case("keep-alive") {
                    persistent = true;
                } else if !token.eq_ignore_ascii_case("te") {
                    return Err(BAD);
                }
            }
        }
    }
    if close && persistent {
        return Err(BAD);
    }
    if let Some(encoding) = headers.get("transfer-encoding") {
        if headers.contains_key("content-length")
            || !encoding.as_bytes().eq_ignore_ascii_case(b"chunked")
        {
            return Err(BAD);
        }
    }
    if let Some(length) = headers.get("content-length") {
        let length = length.to_str().map_err(|_| BAD)?;
        if !length.bytes().all(|b| b.is_ascii_digit()) || length.parse::<u64>().is_err() {
            return Err(BAD);
        }
    }
    if headers
        .get("expect")
        .is_some_and(|value| !value.as_bytes().eq_ignore_ascii_case(b"100-continue"))
    {
        return Err(StatusCode::EXPECTATION_FAILED);
    }
    Ok(())
}

/// `Ok(true)` permits an exact asset lookup, never a filesystem lookup.
/// `Ok(false)` delegates to the application, including its remote policy.
pub(crate) fn check<B>(
    req: &Request<B>,
    port: u16,
    proxy_headers: &[String],
) -> Result<bool, StatusCode> {
    let uri = req.uri();
    let path = uri.path();
    if uri.scheme().is_some() || uri.authority().is_some() || !path.starts_with('/') {
        return Err(BAD);
    }
    // The application resolves paths against an origin using the URL API.
    if path.starts_with("//") || path.contains('\\') {
        return Err(StatusCode::FORBIDDEN);
    }
    if req.method() == Method::CONNECT {
        return Err(StatusCode::METHOD_NOT_ALLOWED);
    }
    if !matches!(req.version(), Version::HTTP_10 | Version::HTTP_11) {
        return Err(StatusCode::HTTP_VERSION_NOT_SUPPORTED);
    }
    let headers = req.headers();
    check_headers(headers)?;
    let Some(host) = headers.get("host") else {
        return if req.version() == Version::HTTP_10 {
            Ok(false)
        } else {
            Err(BAD)
        };
    };
    let host = host.to_str().map_err(|_| BAD)?;
    if host.contains([',', '@'])
        || host
            .parse::<Authority>()
            .map_err(|_| BAD)?
            .host()
            .is_empty()
    {
        return Err(BAD);
    }
    if req.method() != Method::GET
        || req.version() != Version::HTTP_11
        || (host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}"))
        || proxy_headers.iter().any(|name| headers.contains_key(name))
        || path.split('/').nth(1).is_some_and(|part| {
            part.eq_ignore_ascii_case("api") || part == "pair" || part == ".well-known"
        })
    {
        return Ok(false);
    }

    // Only Node knows the paired hosts and the exceptions for external
    // top-level navigation. Pass those decisions through without rewriting.
    let origin = format!("http://{host}");
    if headers.get("origin").is_some_and(|s| s != origin.as_str())
        || headers.get("referer").is_some_and(|s| {
            !s.as_bytes()
                .strip_prefix(origin.as_bytes())
                .is_some_and(|tail| tail.is_empty() || tail.starts_with(b"/"))
        })
        || headers
            .get("sec-fetch-site")
            .is_some_and(|s| !matches!(s.as_bytes(), b"same-origin" | b"same-site" | b"none"))
    {
        return Ok(false);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(path: &str, headers: &[(&str, &str)]) -> Request<()> {
        let mut request = Request::get(path).header("host", "localhost:4387");
        for &(key, value) in headers {
            request = request.header(key, value);
        }
        request.body(()).unwrap()
    }

    fn eligible(req: Request<()>) -> Result<bool, StatusCode> {
        check(&req, 4387, &["via".into(), "x-forwarded-host".into()])
    }

    #[test]
    fn only_local_gets_can_match_assets() {
        let mut req = request(
            "/app.js?v=1",
            &[
                ("origin", "http://localhost:4387"),
                ("referer", "http://localhost:4387/?room=sample"),
                ("connection", "Keep-Alive, TE"),
            ],
        );
        assert_eq!(eligible(req.clone()), Ok(true));
        *req.method_mut() = Method::POST;
        assert_eq!(eligible(req.clone()), Ok(false));
        *req.method_mut() = Method::GET;
        *req.version_mut() = Version::HTTP_10;
        assert_eq!(eligible(req), Ok(false));
        for path in [
            "/api/version",
            "/API/rooms",
            "/pair",
            "/.well-known/quorum-proxy-check/n",
        ] {
            assert_eq!(eligible(request(path, &[])), Ok(false));
        }
    }

    #[test]
    fn remote_policy_always_runs_in_the_application() {
        for header in [
            ("via", "1.1 proxy"),
            ("x-forwarded-host", "other.example"),
            ("x-forwarded-host", ""),
            ("origin", "https://other.example"),
            ("referer", "http://localhost:4387@other.example/"),
            ("referer", "http://localhost:43870/"),
            ("sec-fetch-site", "cross-site"),
        ] {
            assert_eq!(eligible(request("/", &[header])), Ok(false));
        }
        for host in ["localhost:4388", "public.example", "127.0.0.1:4387"] {
            let req = Request::get("/").header("host", host).body(()).unwrap();
            assert_eq!(eligible(req), Ok(host == "127.0.0.1:4387"));
        }
    }

    #[test]
    fn rejects_ambiguous_targets_headers_and_framing() {
        assert_eq!(eligible(Request::get("/").body(()).unwrap()), Err(BAD));
        assert_eq!(eligible(request("http://localhost:4387/", &[])), Err(BAD));
        assert_eq!(
            eligible(request("//other.example/", &[])),
            Err(StatusCode::FORBIDDEN)
        );
        for headers in [
            &[("host", "other.example")][..],
            &[("origin", "a"), ("origin", "b")],
            &[("x-quorum-auth", "a"), ("x-quorum-auth", "b")],
            &[("X-Quorum-Bridge", "x")],
            &[("upgrade", "websocket")],
            &[("connection", "close, keep-alive")],
            &[("connection", "close,")],
            &[("connection", "x-forwarded-host")],
            &[("proxy-connection", "Origin")],
            &[("content-length", "1, 1")],
            &[("content-length", "1"), ("transfer-encoding", "chunked")],
            &[("transfer-encoding", "gzip, chunked")],
        ] {
            assert_eq!(eligible(request("/api/shell", headers)), Err(BAD));
        }
    }
}
