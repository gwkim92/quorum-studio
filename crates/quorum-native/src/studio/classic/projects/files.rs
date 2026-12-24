use super::*;
use nix::{
    dir::Dir,
    fcntl::{OFlag, openat},
    sys::stat::Mode,
};
use std::{fs::File, io::Read, os::unix::fs::MetadataExt};

// This budget is shared across the whole request, including admission checks.
pub(super) const LIMIT: u64 = 64 * 1024 * 1024;
pub(super) fn valid(path: &str) -> bool {
    !path.is_empty()
        && path.encode_utf16().count() <= 320
        && !path.contains([':', '\\'])
        && crate::isolation::safe(path)
}
fn read(root: &Path, path: &str, budget: &mut u64) -> Result<Value> {
    if !valid(path) {
        return Err("결과물 경로 확인 필요");
    }
    let flags = OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC | OFlag::O_RDONLY;
    let dir_flags = flags | OFlag::O_DIRECTORY;
    let mut dir = Dir::open(root, dir_flags, Mode::empty()).map_err(|_| "읽기 실패")?;
    let mut parts = path.split('/');
    let name = parts.next_back().ok_or("결과물 경로 확인 필요")?;
    for segment in parts {
        dir = Dir::from_fd(
            openat(&dir, segment, dir_flags, Mode::empty()).map_err(|_| "일반 파일 필요")?,
        )
        .map_err(|_| "읽기 실패")?;
    }
    let mut file = File::from(
        openat(&dir, name, flags, Mode::empty()).map_err(|_| "파일 누락 또는 읽기 실패")?,
    );
    let before = file.metadata().map_err(|_| "읽기 실패")?;
    if !before.is_file() || before.nlink() != 1 || before.len() == 0 {
        return Err("빈 파일 또는 일반 파일 아님");
    }
    let json = path.to_ascii_lowercase().ends_with(".json");
    if json && before.len() > 16 * 1024 * 1024 {
        return Err("JSON 검사 크기 초과 (16 MB)");
    }
    *budget = budget.checked_sub(before.len()).ok_or("검사 크기 초과")?;
    let mut bytes = Vec::new();
    (&mut file)
        .take(before.len() + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "읽기 실패")?;
    let after = file.metadata().map_err(|_| "읽기 실패")?;
    let named = nix::sys::stat::fstatat(&dir, name, nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW)
        .map_err(|_| "검사 중 파일 변경")?;
    if bytes.len() as u64 != before.len()
        || after.len() != before.len()
        || after.modified().ok() != before.modified().ok()
        || named.st_ino != before.ino()
    {
        return Err("검사 중 파일 변경");
    }
    if json
        && serde_json::from_slice::<Value>(
            bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes),
        )
        .is_err()
    {
        return Err("JSON 문법 오류");
    }
    Ok(json!({"path":path,"bytes":before.len(),"sha256":format!("{:x}",Sha256::digest(bytes))}))
}
pub(super) fn check(root: &Path, path: &str, budget: &mut u64) -> Value {
    read(root, path, budget).unwrap_or_else(|error| json!({"path":path,"error":error}))
}
pub(super) fn compare(old: &Value, new: &Value) -> Value {
    let status = if new["error"].is_string() {
        "unavailable"
    } else if text(&old["sha256"]).is_empty() {
        "unchecked"
    } else if old["sha256"] == new["sha256"] {
        "same"
    } else {
        "changed"
    };
    json!({"path":old["path"],"status":status,"error":new["error"]})
}
pub(super) async fn inspect(shared: &Shared, id: &str, body: &Value) -> Result<Value> {
    let (root, dir, snapshot, trees) = {
        let s = shared.lock().map_err(|_| "STATE")?;
        if get(&s.data, id)?["workspace"] == "" {
            return Err("WRONG_PROJECT");
        }
        let b = board(&s.data);
        if body["comparisonKey"] != b["comparisonKey"] {
            return Err("STALE_RUN");
        }
        let trees: Vec<_> = members(&s.data)
            .filter_map(|r| {
                let run = current(r);
                (!run["worktree"].is_null()
                    && (run["status"] != "done"
                        || run["merge"]["retained"] == true
                        || run["worktree"].is_string()))
                .then(|| run["worktree"].clone())
            })
            .collect();
        (
            s.project.clone(),
            s.file.parent().ok_or("DATA_DIR")?.to_owned(),
            b,
            trees,
        )
    };
    if trees.len() > 15 {
        return Err("INVALID_INPUT");
    }
    let mut roots = BTreeSet::from([root.clone()]);
    let mut incomplete = false;
    for tree in &trees {
        if let Ok(path) = crate::isolation::resume(&root, &dir, tree).await {
            roots.insert(path);
        } else {
            incomplete = true;
        }
    }
    let mut counts = BTreeMap::<String, u32>::new();
    for path in roots {
        let Ok((out, truncated)) = crate::tools::git_bytes(
            &path,
            &[
                "status",
                "--porcelain=v1",
                "--no-renames",
                "-z",
                "--untracked-files=all",
                "--",
                ".",
            ],
            512 * 1024,
        )
        .await
        else {
            incomplete = true;
            continue;
        };
        incomplete |= truncated;
        for line in out.split(|b| *b == 0).filter(|line| line.len() > 3) {
            let Ok(name) = std::str::from_utf8(&line[3..]) else {
                incomplete = true;
                continue;
            };
            *counts.entry(name.to_owned()).or_default() += 1;
        }
    }
    let overlaps: Vec<_> = counts
        .into_iter()
        .filter_map(|(name, count)| (count > 1).then_some(name))
        .collect();
    let mut checked = BTreeMap::new();
    let mut outputs = Vec::new();
    let mut budget = LIMIT;
    for room in arr(&snapshot["rooms"]) {
        for old in arr(&room["outputs"]) {
            let path = text(&old["path"]);
            let new = checked
                .entry(path)
                .or_insert_with(|| check(&root, path, &mut budget));
            let mut row = compare(old, new);
            row["roomId"] = room["id"].clone();
            outputs.push(row);
            if checked.len() > 128 {
                return Err("INVALID_INPUT");
            }
        }
    }
    let s = shared.lock().map_err(|_| "STATE")?;
    if board(&s.data)["comparisonKey"] != body["comparisonKey"] {
        return Err("STALE_RUN");
    }
    Ok(
        json!({"at":now(),"copies":trees.len(),"incomplete":incomplete,"overlaps":overlaps,"outputs":outputs}),
    )
}
