//! A private host response grants access to exactly one already-authorized
//! attachment. Never interpret a client header or URL as a filesystem path.
use crate::bridge::{BoxError, Reply};
use http_body_util::BodyExt;
use hyper::body::{Body, Bytes, Frame, SizeHint};
use hyper::header::{ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, HeaderValue};
use hyper::{Response, StatusCode, http::response::Parts};
use rustix::fs::{Mode, OFlags, open, openat};
use serde::Deserialize;
use std::fs::File;
use std::io::{self, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};
use tokio::io::{AsyncRead, ReadBuf};

pub const GRANT: &str = "x-quorum-attachment";
const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

pub fn root(path: PathBuf) -> crate::Result<Arc<File>> {
    if !path.is_absolute() {
        return Err("invalid attachment root");
    }
    open(path, DIRECTORY, Mode::empty())
        .map(|fd| Arc::new(File::from(fd)))
        .map_err(|_| "cannot open attachment root")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    room: String,
    name: String,
    dev: String,
    ino: String,
    size: String,
}

impl Grant {
    fn validate(&self, path: &str, mime: &str) -> bool {
        let Some((id, ext)) = self.name.split_once('.') else {
            return false;
        };
        let expected = match ext.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            "mp4" | "m4v" => "video/mp4",
            "mov" => "video/quicktime",
            "webm" => "video/webm",
            _ => return false,
        };
        mime == expected
            && !self.room.is_empty()
            && self
                .room
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && id.len() == 36
            && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
            && path == format!("/api/rooms/{}/attachments/{}", self.room, self.name)
    }

    fn checked_file(self, root: &File) -> io::Result<(File, u64)> {
        let dir = openat(root, self.room.as_str(), DIRECTORY, Mode::empty())?;
        let file = File::from(openat(
            dir,
            self.name.as_str(),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.dev().to_string() != self.dev
            || meta.ino().to_string() != self.ino
            || meta.len().to_string() != self.size
        {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok((file, meta.len()))
    }
}

// Return a half-open interval. Saturation clips oversized ends/suffixes,
// but an oversized start is always unsatisfiable.
fn interval(value: &str, size: u64) -> Option<(u64, u64)> {
    fn number(s: &str) -> Option<u64> {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(s.parse().unwrap_or(u64::MAX))
    }
    let (unit, bytes) = value.split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (a, b) = bytes.split_once('-')?;
    let (start, limit) = if a.is_empty() {
        (size.saturating_sub(number(b)?), size)
    } else {
        (
            number(a)?,
            if b.is_empty() {
                size
            } else {
                number(b)?.saturating_add(1).min(size)
            },
        )
    };
    (start < limit).then_some((start, limit))
}

struct Stream {
    file: tokio::fs::File,
    left: u64,
    buffer: Vec<u8>,
}

impl Body for Stream {
    type Data = Bytes;
    type Error = BoxError;
    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        let this = self.get_mut();
        if this.left == 0 {
            return Poll::Ready(None);
        }
        let n = this.left.min(this.buffer.len() as u64) as usize;
        let mut buf = ReadBuf::new(&mut this.buffer[..n]);
        ready!(Pin::new(&mut this.file).poll_read(cx, &mut buf))?;
        if buf.filled().is_empty() {
            return Poll::Ready(Some(Err(
                io::Error::from(io::ErrorKind::UnexpectedEof).into()
            )));
        }
        this.left -= buf.filled().len() as u64;
        Poll::Ready(Some(Ok(Frame::data(Bytes::copy_from_slice(buf.filled())))))
    }
    fn is_end_stream(&self) -> bool {
        self.left == 0
    }
    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left)
    }
}

pub async fn send(
    root: Arc<File>,
    path: &str,
    header: HeaderValue,
    mut parts: Parts,
    range: Option<HeaderValue>,
    multi: bool,
) -> Result<Reply, StatusCode> {
    let bad = StatusCode::BAD_GATEWAY;
    let grant: Grant = serde_json::from_slice(header.as_bytes()).map_err(|_| bad)?;
    let mime = parts
        .headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .ok_or(bad)?;
    if parts.status != StatusCode::OK || !grant.validate(path, mime) {
        return Err(bad);
    }
    let video = mime.starts_with("video/");
    let (mut file, size) = tokio::task::spawn_blocking(move || grant.checked_file(&root))
        .await
        .map_err(|_| bad)?
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let mut length = size;
    if video {
        parts
            .headers
            .insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        if multi || range.as_ref().is_some_and(|v| !v.is_empty()) {
            let span = range
                .as_ref()
                .and_then(|v| v.to_str().ok())
                .and_then(|v| interval(v, size))
                .filter(|_| !multi);
            let content_range = if let Some((start, limit)) = span {
                parts.status = StatusCode::PARTIAL_CONTENT;
                length = limit - start;
                file.seek(SeekFrom::Start(start)).map_err(|_| bad)?;
                format!("bytes {start}-{}/{size}", limit - 1)
            } else {
                parts.status = StatusCode::RANGE_NOT_SATISFIABLE;
                parts.headers.remove(CONTENT_TYPE);
                length = 0;
                format!("bytes */{size}")
            };
            parts.headers.insert(
                CONTENT_RANGE,
                HeaderValue::from_str(&content_range).map_err(|_| bad)?,
            );
        }
    }
    parts
        .headers
        .insert(CONTENT_LENGTH, HeaderValue::from(length));
    parts
        .headers
        .insert("x-quorum-media", HeaderValue::from_static("rust"));
    let stream = Stream {
        file: tokio::fs::File::from_std(file),
        left: length,
        buffer: vec![0; 65536],
    };
    Ok(Response::from_parts(parts, stream.boxed_unsync()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn closed_open_and_suffix_ranges_stay_in_bounds() {
        for (header, expected) in [
            ("bytes=1-1", Some((1, 2))),
            ("Bytes=2-", Some((2, 10))),
            ("bytes=-3", Some((7, 10))),
            ("bytes=-18446744073709551616", Some((0, 10))),
            ("bytes=2-18446744073709551616", Some((2, 10))),
            ("bytes=18446744073709551616-", None),
            ("bytes=10-", None),
            ("bytes=0-1,2-3", None),
            ("bytes=-0", None),
            ("bytes=-", None),
            ("bytes=+1-2", None),
            ("bytes=1--2", None),
            ("bytes=6-5", None),
            ("items=0-4", None),
        ] {
            assert_eq!(interval(header, 10), expected, "{header}");
            assert_eq!(interval(header, 0), None);
        }
    }

    #[test]
    fn grant_is_bound_to_the_route_and_mime() {
        let mut grant = Grant {
            room: "r".into(),
            name: format!("{}.png", "a".repeat(36)),
            dev: "0".into(),
            ino: "0".into(),
            size: "1".into(),
        };
        let url = format!("/api/rooms/r/attachments/{}", grant.name);
        assert!(grant.validate(&url, "image/png"));
        assert!(!grant.validate(&url, "video/mp4"));
        assert!(!grant.validate(&url.replace("/r/", "/other/"), "image/png"));
        grant.room = "..".into();
        assert!(!grant.validate(&url.replace("/r/", "/../"), "image/png"));
        grant.room = "r".into();
        grant.name.replace_range(..3, "../");
        assert!(!grant.validate(
            &format!("/api/rooms/r/attachments/{}", grant.name),
            "image/png"
        ));
    }

    #[test]
    fn replacement_and_links_cannot_redirect_an_open_grant() {
        let tmp = tempfile::tempdir().unwrap();
        let root = root(tmp.path().to_owned()).unwrap();
        let room = tmp.path().join("r");
        fs::create_dir(&room).unwrap();
        let name = format!("{}.mp4", "b".repeat(36));
        let path = room.join(&name);
        fs::write(&path, b"original").unwrap();
        let meta = fs::metadata(&path).unwrap();
        let grant = || Grant {
            room: "r".into(),
            name: name.clone(),
            dev: meta.dev().to_string(),
            ino: meta.ino().to_string(),
            size: meta.len().to_string(),
        };
        assert!(grant().checked_file(&root).is_ok());
        let saved = room.join("saved");
        fs::rename(&path, &saved).unwrap();
        fs::write(&path, b"replaced").unwrap();
        assert!(grant().checked_file(&root).is_err());
        fs::remove_file(&path).unwrap();
        symlink(&saved, &path).unwrap();
        assert!(grant().checked_file(&root).is_err());
        fs::remove_file(&path).unwrap();
        fs::rename(&saved, &path).unwrap();
        let renamed = tmp.path().join("other");
        fs::rename(&room, &renamed).unwrap();
        symlink(&renamed, &room).unwrap();
        assert!(grant().checked_file(&root).is_err());
    }
}
