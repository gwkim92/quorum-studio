//! Offline development tool. Input is always stdin. No config, project or
//! provider discovery, no data directory access, and no server connection.
#![forbid(unsafe_code)]

use std::io::{self, Read, Write};
use std::process::ExitCode;

const USAGE: &str = "Read one sample from stdin:
  quorum-compat replay codex THREAD_ID
  quorum-compat replay claude
  quorum-compat replay anti
  quorum-compat backup [--emit-json]
  quorum-compat store [--emit-json]

Replay returns the assistant text, model and context as JSON.
Storage checks return a room count. --emit-json outputs the full validated sample.";
const REPLAY_LIMIT: u64 = 8 * 1024 * 1024;
const SNAPSHOT_LIMIT: u64 = 128 * 1024 * 1024;

fn read_input(input: impl Read, limit: u64) -> Result<String, String> {
    let mut bytes = Vec::new();
    input
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read stdin")?;
    if bytes.len() as u64 > limit {
        return Err("sample exceeds the input size limit".into());
    }
    String::from_utf8(bytes).map_err(|_| "sample must be UTF-8".into())
}

fn run(args: &[&str], input: impl Read) -> Result<String, String> {
    match args {
        ["--help" | "-h"] => Ok(USAGE.to_owned()),
        ["replay", "anti" | "claude"] | ["replay", "codex", _] => {
            let thread = args.get(2).copied();
            if thread.is_some_and(|id| id.trim().is_empty()) {
                return Err("a Codex thread ID is required".into());
            }
            let sample = read_input(input, REPLAY_LIMIT)?;
            let report = quorum_wire::replay(args[1], &sample, thread)?;
            serde_json::to_string(&report).map_err(|_| "cannot serialize replay".into())
        }
        ["backup" | "store"] | ["backup" | "store", "--emit-json"] => {
            let sample = read_input(input, SNAPSHOT_LIMIT)?;
            let backup = args[0] == "backup";
            let envelope = if backup {
                quorum_store::validate_backup(&sample)?
            } else {
                quorum_store::validate_store(&sample)?
            };
            if args.len() == 2 {
                return Ok(quorum_store::stringify(&envelope));
            }
            let data = if backup { &envelope["data"] } else { &envelope };
            let rooms = data["rooms"].as_array().ok_or("missing rooms")?.len();
            Ok(serde_json::json!({"rooms": rooms}).to_string())
        }
        _ => Err(USAGE.to_owned()),
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let argv: Vec<_> = args.iter().map(String::as_str).collect();
    match run(&argv, io::stdin().lock()) {
        Ok(result) => match writeln!(io::stdout().lock(), "{result}") {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        },
        Err(reason) => {
            eprintln!("quorum-compat: {reason}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_apply_to_bytes_before_parsing() {
        assert_eq!(read_input("안".as_bytes(), 3).unwrap(), "안");
        assert!(read_input("안".as_bytes(), 2).is_err());
        assert!(read_input(&[0xff][..], 1).is_err());
    }

    #[test]
    fn invalid_invocations_do_not_read_or_echo_the_sample() {
        for args in [
            &["replay", "codex"][..],
            &["replay", "codex", " "],
            &["replay", "unknown"],
            &["backup", "path"],
            &["store", "--emit-json", "extra"],
        ] {
            let error = run(args, "sensitive".as_bytes()).unwrap_err();
            assert!(!error.contains("sensitive"));
        }
    }
}
