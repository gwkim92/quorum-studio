//! Read-only, bounded project inspection. Discovery is advisory. Only an
//! explicit project contract may prevent work on an unrelated task.
use super::*;
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, fs, path::Component};

const DECLARATION: &str = ".quorum/preflight.json";

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Requirements {
    require_git_head: bool,
    required_files: Vec<String>,
    build_paths: Vec<String>,
    unity_projects: Vec<String>,
    required_tools: Vec<String>,
}

#[derive(Default)]
pub(super) struct Report {
    pub checks: Vec<Value>,
    pub contract: String,
    needs_git: bool,
}
impl Report {
    fn add(&mut self, kind: &str, label: &str, detail: &str, status: &str, required: bool) {
        self.checks.push(
            json!({"kind":kind,"label":label,"detail":detail,"status":status,"required":required}),
        );
    }

    pub fn blocked(&self) -> bool {
        self.checks
            .iter()
            .any(|c| c["required"] == true && c["status"] != "pass")
    }

    pub fn missing(&self) -> Vec<String> {
        self.checks
            .iter()
            .filter(|c| c["status"] == "missing")
            .filter_map(|c| c["label"].as_str().map(str::to_owned))
            .collect()
    }
}

// Never follow an imported project path outside the checkout or through a link.
fn relative(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 320
        && !s.chars().any(char::is_control)
        && s.split('/')
            .all(|v| !v.is_empty() && !matches!(v, "." | ".." | ".git"))
        && Path::new(s)
            .components()
            .all(|v| matches!(v, Component::Normal(_)))
}

fn inside(root: &Path, name: &str) -> bool {
    if !relative(name) {
        return false;
    }
    let mut path = root.to_owned();
    for part in name.split('/') {
        path.push(part);
        if !path.symlink_metadata().is_ok_and(|m| !m.is_symlink()) {
            return false;
        }
    }
    true
}

fn valid_file(root: &Path, name: &str) -> bool {
    inside(root, name) && root.join(name).is_file()
}

fn requirements(root: &Path) -> Option<Requirements> {
    if let Err(e) = root.join(DECLARATION).symlink_metadata() {
        return (e.kind() == std::io::ErrorKind::NotFound).then(Requirements::default);
    }
    let input = rooms::read_entry(root, DECLARATION)?;
    let req: Requirements = serde_json::from_str(&input).ok()?;
    let mut paths = req.required_files.iter().chain(&req.build_paths);
    (req.required_files.len() + req.build_paths.len() <= 32
        && req.unity_projects.len() <= 8
        && req.required_tools.len() <= 12
        && paths.all(|p| relative(p))
        && req.unity_projects.iter().all(|p| p == "." || relative(p))
        && req.required_tools.iter().all(|s| {
            !s.is_empty()
                && s.len() <= 60
                && !s.starts_with('.')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_+.".contains(&b))
        }))
    .then_some(req)
}

// Avoid vendor, cache and generated directories. Stop at the first Unity root
// on each branch. Projects outside these bounds can be declared explicitly.
fn discover(root: &Path) -> Vec<String> {
    let mut todo = VecDeque::from([(String::new(), 0)]);
    let mut found = Vec::new();
    let mut budget = 1024;
    while let Some((base, depth)) = todo.pop_front() {
        let dir = root.join(&base);
        if valid_file(&dir, "ProjectSettings/EditorBuildSettings.asset") {
            found.push(if base.is_empty() {
                ".".to_string()
            } else {
                base
            });
            if found.len() == 8 {
                break;
            }
            continue;
        }
        if depth >= 5 || budget == 0 {
            continue;
        }
        let Ok(list) = fs::read_dir(&dir) else {
            continue;
        };
        let mut dirs = Vec::new();
        for entry in list.take(128.min(budget)).flatten() {
            budget -= 1;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.')
                || matches!(
                    name.as_str(),
                    "target"
                        | "Builds"
                        | "Library"
                        | "node_modules"
                        | "vendor"
                        | "dist"
                        | "Temp"
                        | "build"
                        | "__pycache__"
                )
                || !entry.file_type().is_ok_and(|t| t.is_dir())
            {
                continue;
            }
            let sub = if base.is_empty() {
                name
            } else {
                format!("{base}/{name}")
            };
            if relative(&sub) {
                dirs.push(sub);
            }
        }
        dirs.sort();
        todo.extend(dirs.into_iter().map(|name| (name, depth + 1)));
    }
    found.sort();
    found
}

// Read only the m_Scenes list. Unsupported YAML is never reported as a pass.
fn scenes(raw: &str) -> Option<Vec<(String, String)>> {
    let mut lines = raw
        .lines()
        .skip_while(|l| !l.trim().starts_with("m_Scenes:"));
    let head = lines.next()?.trim();
    if head == "m_Scenes: []" {
        return Some(Vec::new());
    }
    if head != "m_Scenes:" {
        return None;
    }
    let mut active = false;
    let mut paths = Vec::new();
    let mut scene = None;
    for l in lines {
        let l = l.trim();
        if let Some(flag) = l.strip_prefix("- enabled:") {
            if active {
                return None;
            }
            active = match flag.trim() {
                "1" | "true" => true,
                "0" | "false" => false,
                _ => return None,
            };
        } else if active {
            if let Some(p) = l.strip_prefix("path:") {
                let name = p.trim().trim_matches(['\'', '"']);
                if !relative(name) || !name.ends_with(".unity") || !name.starts_with("Assets/") {
                    return None;
                }
                scene = Some(name.to_owned());
            } else if let Some(g) = l.strip_prefix("guid:") {
                let guid = g.trim();
                if guid.len() != 32 || !guid.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                paths.push((scene.take()?, guid.to_owned()));
                active = false;
                if paths.len() > 128 {
                    return None;
                }
            }
        } else if l.starts_with("m_") {
            break;
        }
    }
    (!active && !paths.is_empty()).then_some(paths)
}

fn inspect_unity(root: &Path, base: &str, required: bool, out: &mut Report) {
    let dir = if base == "." {
        root.to_path_buf()
    } else {
        root.join(base)
    };
    let label = format!("Unity 빌드 씬 · {base}");
    let settings = "ProjectSettings/EditorBuildSettings.asset";
    if (base != "." && !inside(root, base)) || !valid_file(&dir, settings) {
        out.add(
            "unity",
            &label,
            "EditorBuildSettings.asset 경로를 확인하세요.",
            "missing",
            required,
        );
        return;
    }
    let Some(input) = rooms::read_entry(&dir, settings).and_then(|text| scenes(&text)) else {
        out.add(
            "unity",
            &label,
            "활성 씬 목록을 해석할 수 없습니다.",
            "unknown",
            required,
        );
        return;
    };
    if input.is_empty() {
        out.add(
            "unity",
            &label,
            "활성 씬이 없습니다. 빌드 스크립트에서 지정하는 씬도 확인하세요.",
            if required { "missing" } else { "warning" },
            required,
        );
        return;
    }
    let mut missing = Vec::new();
    for (path, guid) in &input {
        if !valid_file(&dir, path) {
            missing.push(path.clone());
        }
        let meta = format!("{path}.meta");
        if !rooms::read_entry(&dir, &meta).is_some_and(|s| {
            s.lines().any(|s| {
                s.trim()
                    .strip_prefix("guid:")
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case(guid))
            })
        }) {
            missing.push(format!("{meta} (GUID)"));
        }
    }
    if missing.is_empty() {
        out.add(
            "unity",
            &label,
            &format!("활성 씬 {}개와 메타 GUID 일치", input.len()),
            "pass",
            required,
        );
    } else {
        out.add(
            "unity",
            &label,
            &format!(
                "누락 또는 불일치 {}개 · {}",
                missing.len(),
                missing
                    .iter()
                    .take(8)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            "missing",
            required,
        );
    }
}

fn inspect_files(root: &Path) -> Result<Report> {
    if !root.is_dir()
        || root.canonicalize().as_deref().ok() != Some(root)
        || fs::read_dir(root).is_err()
    {
        return Err("PROJECT_ACCESS");
    }
    let mut out = Report::default();
    let Some(req) = requirements(root) else {
        out.add(
            "manifest",
            DECLARATION,
            "형식, 경로 또는 접근 권한을 확인하세요.",
            "unknown",
            true,
        );
        return Ok(out);
    };
    out.needs_git = req.require_git_head;
    out.contract = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&req).map_err(|_| "INVALID_INPUT")?)
    );
    for name in &req.required_files {
        let ok = valid_file(root, name);
        out.add(
            "file",
            name,
            if ok {
                "필수 파일 확인"
            } else {
                "필수 파일을 복원하세요."
            },
            if ok { "pass" } else { "missing" },
            true,
        );
    }
    for name in &req.build_paths {
        let ok = inside(root, name) && root.join(name).is_dir();
        out.add(
            "build",
            name,
            if ok {
                "빌드 기준 폴더 확인"
            } else {
                "빌드 기준 폴더가 없거나 접근할 수 없습니다."
            },
            if ok { "pass" } else { "missing" },
            true,
        );
    }
    for name in &req.required_tools {
        let ok = crate::tools::locate(name).is_ok();
        out.add(
            "tool",
            name,
            if ok {
                "이 Mac에서 실행 파일을 찾았습니다."
            } else {
                "이 Mac에서 실행 파일을 찾지 못했습니다. 설치한 뒤 다시 확인하세요."
            },
            if ok { "pass" } else { "missing" },
            true,
        );
    }
    let projects = if req.unity_projects.is_empty() {
        discover(root)
    } else {
        req.unity_projects.clone()
    };
    for p in projects {
        inspect_unity(root, &p, !req.unity_projects.is_empty(), &mut out);
    }
    Ok(out)
}

pub(super) async fn inspect(root: &Path) -> Result<Report> {
    let project = root.to_owned();
    let mut out = super::super::project_read(move || inspect_files(&project)).await?;
    let head = crate::tools::git_bytes(root, &["rev-parse", "--verify", "HEAD^{commit}"], 128)
        .await
        .ok()
        .filter(|(_, cut)| !cut)
        .and_then(|(data, _)| String::from_utf8(data).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()));
    if let Some(sha) = head {
        out.add("git", "Git HEAD", &sha[..12], "pass", out.needs_git);
    } else {
        out.add(
            "git",
            "Git HEAD",
            "커밋을 확인할 수 없습니다. 커밋 이력이 있는 사본과 프로젝트 경로를 확인하세요.",
            "missing",
            out.needs_git,
        );
    }
    Ok(out)
}
