//! Snapshot the host's explicit list of public assets at startup. A request
//! never supplies a filesystem path, even for nested icons or versioned URLs.
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{HeaderMap, Response};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 256;
const MAX_FILE: usize = 4 * 1024 * 1024;
const MAX_TOTAL: usize = 16 * 1024 * 1024;
const INVALID: &str = "invalid public asset";
const TOO_LARGE: &str = "public asset limit exceeded";

// Keep in sync with security() in lib/http-assets.js, including HTTP errors.
pub(crate) fn secure(headers: &mut HeaderMap) {
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("cache-control", "no-store"),
        (
            "content-security-policy",
            concat!(
                "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; ",
                "connect-src 'self'; frame-src http://127.0.0.1:* http://localhost:*; ",
                "form-action 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'"
            ),
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Asset {
    pub(crate) route: String,
    pub(crate) mime: String,
    pub(crate) path: Option<PathBuf>,
    pub(crate) text: Option<String>,
}

pub(crate) struct Assets(HashMap<String, Option<(HeaderValue, Bytes)>>);

fn public_route(route: &str) -> bool {
    if route == "/" {
        return true;
    }
    let Some(path) = route.strip_prefix('/') else {
        return false;
    };
    !matches!(
        path.to_ascii_lowercase().split('/').next(),
        Some("api" | "pair")
    ) && path.split('/').all(|part| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    })
}

fn file_bytes(path: &Path, limit: usize) -> Result<Option<Bytes>, &'static str> {
    if !path.is_absolute() {
        return Err(INVALID);
    }
    let info = match path.symlink_metadata() {
        Ok(info) if info.is_file() => info,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        _ => return Err(INVALID),
    };
    if info.len() > limit as u64 {
        return Err(TOO_LARGE);
    }
    let mut data = Vec::with_capacity(info.len() as usize);
    File::open(path)
        .map_err(|_| INVALID)?
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| INVALID)?;
    if data.len() > limit {
        return Err(TOO_LARGE);
    }
    Ok(Some(data.into()))
}

impl Assets {
    pub(crate) fn load(entries: Vec<Asset>) -> Result<Self, &'static str> {
        if entries.len() > MAX_FILES {
            return Err(TOO_LARGE);
        }
        let mut files = HashMap::new();
        let mut remaining = MAX_TOTAL;
        for Asset {
            route,
            mime,
            path,
            text,
        } in entries
        {
            if !public_route(&route) || files.contains_key(&route) || !mime.contains('/') {
                return Err(INVALID);
            }
            let mime = HeaderValue::from_str(&mime).map_err(|_| INVALID)?;
            let limit = remaining.min(MAX_FILE);
            let content = match (path, text) {
                (Some(path), None) => file_bytes(&path, limit)?,
                (None, Some(text)) if text.len() <= limit => Some(Bytes::from(text)),
                (None, Some(_)) => return Err(TOO_LARGE),
                _ => return Err(INVALID),
            };
            files.insert(
                route,
                content.map(|data| {
                    remaining -= data.len();
                    (mime, data)
                }),
            );
        }
        Ok(Self(files))
    }

    pub(crate) fn get(&self, path: &str) -> Option<Response<Full<Bytes>>> {
        let (mime, data) = self.0.get(path)?.as_ref()?;
        let mut response = Response::new(Full::new(data.clone()));
        response.headers_mut().insert(CONTENT_TYPE, mime.clone());
        secure(response.headers_mut());
        Some(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt;

    fn page(route: &str) -> Asset {
        Asset {
            route: route.into(),
            mime: "text/html; charset=utf-8".into(),
            text: Some("한글 /app.js?v=42".into()),
            path: None,
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn versioned_page_is_served_verbatim_with_browser_protections() {
        let assets = Assets::load(vec![page("/")]).unwrap();
        let response = assets.get("/").unwrap();
        let headers = response.headers();
        assert_eq!(headers[CONTENT_TYPE], "text/html; charset=utf-8");
        assert_eq!(headers["cache-control"], "no-store");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(headers["x-frame-options"], "DENY");
        assert_eq!(headers["referrer-policy"], "no-referrer");
        assert!(
            headers["content-security-policy"]
                .to_str()
                .unwrap()
                .contains("frame-ancestors 'none'")
        );
        let data = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(data, "한글 /app.js?v=42");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn only_manifest_routes_can_serve_files_and_missing_files_fall_through() {
        let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../public/icons/icon-192.png");
        let image = |route: &str, path| Asset {
            route: route.into(),
            mime: "image/png".into(),
            path: Some(path),
            text: None,
        };
        let assets = Assets::load(vec![
            image("/icons/icon.png", icon.clone()),
            image("/missing.png", icon.with_extension("absent")),
        ])
        .unwrap();
        let response = assets.get("/icons/icon.png").unwrap();
        assert_eq!(response.headers()[CONTENT_TYPE], "image/png");
        let data = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&data[..8], b"\x89PNG\r\n\x1a\n");
        for path in [
            "/missing.png",
            "/icons/icon-192.png",
            "/icons/../icon.png",
            "/ICONS/icon.png",
            "/icons/icon.png?v=2",
        ] {
            assert!(assets.get(path).is_none());
        }
    }

    #[test]
    fn rejects_ambiguous_or_reserved_descriptors() {
        for route in [
            "/API/version",
            "/pair",
            "/../app.js",
            "/%2e",
            "//host",
            "/.env",
            "file",
        ] {
            assert!(Assets::load(vec![page(route)]).is_err());
        }
        assert!(Assets::load(vec![page("/"), page("/")]).is_err());
        let mut asset = page("/");
        asset.mime.push_str("\r\nother: header");
        assert!(Assets::load(vec![asset]).is_err());
        let mut asset = page("/");
        asset.path = Some("index.html".into());
        assert!(Assets::load(vec![asset]).is_err());
    }

    #[test]
    fn bounds_individual_and_aggregate_asset_bytes() {
        let large = |i, size| Asset {
            text: Some("x".repeat(size)),
            ..page(&format!("/{i}.js"))
        };
        assert!(matches!(
            Assets::load(vec![large(0, MAX_FILE + 1)]),
            Err(TOO_LARGE)
        ));
        let set = (0..=MAX_TOTAL / MAX_FILE)
            .map(|i| large(i, MAX_FILE))
            .collect();
        assert!(matches!(Assets::load(set), Err(TOO_LARGE)));
    }
}
