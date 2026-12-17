//! The server never loads a PDF parser. A fixed helper receives just the
//! staged descriptor, with no path arguments or inherited environment.
use crate::Result;
use nix::fcntl::{FcntlArg, OFlag, fcntl};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::unix::{fs::OpenOptionsExt, process::CommandExt},
    path::Path,
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

const TEXT_BYTES: usize = 128 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(6);
type Output = (String, Vec<Vec<u8>>);

pub(super) fn extract(path: &Path, max_pages: usize) -> Result<Output> {
    let input = File::options()
        .read(true)
        .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
        .open(path)
        .map_err(|_| "MEDIA_IO")?;
    let meta = input.metadata().map_err(|_| "MEDIA_IO")?;
    if !meta.is_file() || meta.len() > super::LIMIT as u64 {
        return Err("MEDIA_SIZE");
    }
    parse(input, max_pages.min(super::PREVIEW_LIMIT))
}

// Poll both pipes without a reader thread that could outlive the deadline.
fn run(
    cmd: &mut Command,
    input: File,
    limit: usize,
    timeout: Duration,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    let mut child = cmd
        .env_clear()
        .current_dir("/")
        .process_group(0)
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "MEDIA_IO")?;
    let result = (|| {
        let mut out = child.stdout.take().ok_or("MEDIA_IO")?;
        let mut err = child.stderr.take().ok_or("MEDIA_IO")?;
        for fd in [&out as &dyn std::os::fd::AsFd, &err] {
            fcntl(fd, FcntlArg::F_SETFL(OFlag::O_NONBLOCK)).map_err(|_| "MEDIA_IO")?;
        }
        let mut data = vec![];
        let mut errors = vec![];
        let deadline = Instant::now() + timeout;
        loop {
            if Instant::now() >= deadline {
                return Err("DOCUMENT_LIMIT");
            }
            let status = child.try_wait().map_err(|_| "MEDIA_IO")?;
            let before = data.len() + errors.len();
            drain(&mut out, &mut data, limit)?;
            drain(&mut err, &mut errors, 16 * 1024)?;
            if before == data.len() + errors.len() {
                if let Some(status) = status {
                    return Ok((status, data, errors));
                }
                std::thread::sleep(Duration::from_millis(3));
            }
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn drain(pipe: &mut impl Read, buffer: &mut Vec<u8>, limit: usize) -> Result<()> {
    let mut chunk = [0; 32 * 1024];
    match pipe.read(&mut chunk) {
        Ok(n) if buffer.len() + n <= limit => buffer.extend_from_slice(&chunk[..n]),
        Ok(_) => return Err("DOCUMENT_LIMIT"),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) => {}
        Err(_) => return Err("MEDIA_IO"),
    }
    Ok(())
}

#[cfg(quorum_pdf_helper)]
fn parse(input: File, max_pages: usize) -> Result<Output> {
    use std::os::unix::fs::PermissionsExt;

    const HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/quorum-pdf"));
    const SANDBOX: &str = "/usr/bin/sandbox-exec";
    // Only system libraries and fonts, the ephemeral executable, and the
    // already open input descriptor. No home, network, writes or subprocesses.
    const PROFILE: &str = r#"(version 1)
        (deny default)
        (import "system.sb")
        (allow process-exec file-map-executable (literal (param "HELPER")))
        (allow file-read* (subpath (param "DIR")))
        (allow file-read-metadata (literal "/private/tmp"))
        (allow mach-lookup (global-name "com.apple.fonts") (global-name "com.apple.FontObjectsServer")
            (global-name "com.apple.windowserver.active") (global-name "com.apple.coreservices.launchservicesd"))"#;
    if !Path::new(SANDBOX).is_file() {
        return Ok(Output::default());
    }
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in("/private/tmp")
        .map_err(|_| "MEDIA_IO")?;
    let path = dir.path().join("quorum-pdf");
    fs::write(&path, HELPER)
        .and_then(|()| fs::set_permissions(&path, fs::Permissions::from_mode(0o500)))
        .map_err(|_| "MEDIA_IO")?;
    let mut cmd = Command::new(SANDBOX);
    cmd.arg("-D")
        .arg(format!("DIR={}", dir.path().display()))
        .arg("-D")
        .arg(format!("HELPER={}", path.display()))
        .args(["-p", PROFILE])
        .arg(path)
        .arg(max_pages.to_string());
    let limit = 4 + TEXT_BYTES + max_pages * (super::LIMIT + 4);
    let (status, bytes, _) = run(&mut cmd, input, limit, TIME_LIMIT)?;
    match status.code() {
        Some(0) => decode(&bytes, max_pages),
        Some(65) => Err("DOCUMENT_LOCKED"),
        Some(66) => Err("DOCUMENT_LIMIT"),
        _ => Err("MEDIA_FORMAT"),
    }
}

#[cfg(any(quorum_pdf_helper, test))]
fn decode(mut bytes: &[u8], max_pages: usize) -> Result<Output> {
    fn block<'a>(input: &mut &'a [u8], cap: usize) -> Result<&'a [u8]> {
        let (len, data) = input.split_first_chunk::<4>().ok_or("MEDIA_FORMAT")?;
        let len = u32::from_be_bytes(*len) as usize;
        if len > cap {
            return Err("DOCUMENT_LIMIT");
        }
        let (block, rest) = data.split_at_checked(len).ok_or("MEDIA_FORMAT")?;
        *input = rest;
        Ok(block)
    }
    let text = String::from_utf8_lossy(block(&mut bytes, TEXT_BYTES)?).into_owned();
    let mut pages = vec![];
    while !bytes.is_empty() {
        if pages.len() == max_pages {
            return Err("DOCUMENT_LIMIT");
        }
        let png = block(&mut bytes, super::LIMIT)?;
        if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err("MEDIA_FORMAT");
        }
        pages.push(png.to_vec());
    }
    Ok((text, pages))
}

#[cfg(not(quorum_pdf_helper))]
fn parse(input: File, _: usize) -> Result<Output> {
    let program = Path::new("/usr/bin/pdftotext");
    if !fs::symlink_metadata(program).is_ok_and(|m| m.is_file()) {
        return Ok(Output::default());
    }
    let mut cmd = Command::new(program);
    let (status, data, errors) = run(
        cmd.args(["-enc", "UTF-8", "-l", "100", "-", "-"]),
        input,
        TEXT_BYTES,
        TIME_LIMIT,
    )?;
    if !status.success() {
        if status.code() == Some(3)
            || String::from_utf8_lossy(&errors).contains("Incorrect password")
        {
            return Err("DOCUMENT_LOCKED");
        }
        return Err("MEDIA_FORMAT");
    }
    Ok((String::from_utf8_lossy(&data).into_owned(), vec![]))
}

#[cfg(test)]
mod tests;
