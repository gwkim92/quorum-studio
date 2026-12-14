//! Only open an existing Quorum snapshot with the embedded viewer. The
//! browser supplies a room ID, never the app, script or a project file.
use super::*;
use crate::tools;
use std::{io::Write, os::unix::fs::MetadataExt, path::Path, process::Stdio};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const APP: &str = "/Applications/Blender.app/Contents/MacOS/Blender";
const VIEWER: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../scripts/blender-preview.py"
));
const UNAVAILABLE: &str = "PREVIEW_UNAVAILABLE";

pub(super) fn installed() -> bool {
    cfg!(target_os = "macos") && tools::executable(Path::new(APP))
}

fn cache(home: &Path, room: &str) -> Result<Option<String>> {
    if !uuid::Uuid::parse_str(room).is_ok_and(|id| id.to_string() == room) {
        return Err("INVALID_INPUT");
    }
    let home = home.canonicalize().map_err(|_| UNAVAILABLE)?;
    let owner = home.metadata().map_err(|_| UNAVAILABLE)?.uid();
    let mut folder = home;
    for component in ["Library", "Caches", "Quorum Studio", "Blender", room] {
        folder.push(component);
        let dir = match folder.symlink_metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(UNAVAILABLE),
        };
        if !dir.is_dir() || dir.uid() != owner || dir.mode() & 0o022 != 0 {
            return Err(UNAVAILABLE);
        }
    }
    for name in ["viewer.lock", "viewer.json", "preview.blend"] {
        let meta = match folder.join(name).symlink_metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            Err(_) => return Err(UNAVAILABLE),
        };
        if !meta.is_file() || meta.nlink() != 1 || meta.uid() != owner || meta.mode() & 0o022 != 0 {
            return Err(UNAVAILABLE);
        }
        if name == "preview.blend" {
            return OffsetDateTime::from(meta.modified().map_err(|_| UNAVAILABLE)?)
                .format(&Rfc3339)
                .map(Some)
                .map_err(|_| "TIME");
        }
    }
    Ok(None)
}

fn snapshot(home: &Path, room: &str) -> Result<String> {
    cache(home, room)?.ok_or(UNAVAILABLE)
}

fn script() -> Result<tempfile::NamedTempFile> {
    let mut viewer = tempfile::Builder::new()
        .suffix(".py")
        .tempfile()
        .map_err(|_| UNAVAILABLE)?;
    viewer.write_all(VIEWER).map_err(|_| UNAVAILABLE)?;
    Ok(viewer)
}

pub(super) fn instruction(
    home: &Path,
    prompt: &mut String,
    room: &str,
) -> Result<Option<tempfile::NamedTempFile>> {
    if cache(home, room).is_err() {
        return Ok(None);
    }
    let mut hook = script()?;
    // The installed UI separately confirms launching the viewer. Keep the
    // publish callbacks, but only refresh snapshots for that viewer to read.
    hook.write_all(b"\nif bpy.app.background:\n    open_viewer = lambda: None\n")
        .map_err(|_| UNAVAILABLE)?;
    let path = hook
        .path()
        .to_str()
        .ok_or(UNAVAILABLE)?
        .replace(char::from(39), "'\\''");
    prompt.push_str(&format!(
        "\nBlender 모델을 만들거나 수정할 때만 기존 장면을 보존하고 다음 명령으로 이 방의 미리보기를 갱신하세요.\n\
        QUORUM_BLENDER_ROOM={room} '{APP}' -b --factory-startup --disable-autoexec -P '{path}' -P <작업 스크립트>\n\
        렌더 시작과 저장 후에 미리보기가 갱신됩니다. 긴 작업은 주요 단계마다 bpy.context.view_layer.update() 후 \
        getattr(bpy, \"quorum_preview\", lambda: None)()를 호출하세요. 미리보기 창은 사용자가 직접 엽니다. \
        사용자 지시를 우선하고 프로젝트 파일에 방 ID나 로컬 경로를 저장하지 마세요."
    ));
    Ok(Some(hook))
}

pub(super) fn open(c: &Call<'_>) -> Result<Value> {
    if c.body["confirmed"] != true {
        return Err("CUSTOM_CONFIRM");
    }
    let room = c.body["roomId"].as_str().ok_or("INVALID_INPUT")?;
    let owner = room_owner(c, room)?;
    {
        let s = owner.app.lock().map_err(|_| "STATE")?;
        if !project::chosen_blender(&s, room)? {
            return Err("FORBIDDEN");
        }
    }
    if !installed() || tools::preset("blender").is_err() {
        return Err(UNAVAILABLE);
    }
    let home = tools::home()?;
    let updated = snapshot(&home, room)?;
    let viewer = script()?;
    let mut child = tokio::process::Command::new(APP)
        .env_clear()
        .current_dir("/")
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env("QUORUM_BLENDER_ROOM", room)
        .args(["--factory-startup", "--disable-autoexec", "--python"])
        .arg(viewer.path())
        .args(["--", "quorum-viewer"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| UNAVAILABLE)?;
    tokio::spawn(async move {
        let _ = child.wait().await;
        drop(viewer);
    });
    Ok(json!({"updatedAt":updated}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn publish_hook_is_temporary_and_does_not_launch_a_viewer() {
        let home = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let mut prompt = String::new();
        assert!(
            instruction(home.path(), &mut prompt, "../escape")
                .unwrap()
                .is_none()
        );
        assert!(prompt.is_empty());
        let script = instruction(home.path(), &mut prompt, &id).unwrap().unwrap();
        let path = script.path().to_owned();
        let source = fs::read_to_string(&path).unwrap();
        assert!(source.contains("bpy.app.handlers.save_post.append(publish)"));
        assert!(source.ends_with("open_viewer = lambda: None\n"));
        assert!(prompt.contains(&format!("QUORUM_BLENDER_ROOM={id} ")));
        assert!(prompt.contains("--disable-autoexec"));
        drop(script);
        assert!(!path.exists());
        symlink(home.path(), home.path().join("Library")).unwrap();
        assert!(
            instruction(home.path(), &mut prompt, &id)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn only_room_specific_regular_snapshots_can_open() {
        let home = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let root = home
            .path()
            .join("Library/Caches/Quorum Studio/Blender")
            .join(&id);
        fs::create_dir_all(&root).unwrap();
        assert_eq!(snapshot(home.path(), "../escape"), Err("INVALID_INPUT"));
        assert_eq!(snapshot(home.path(), &id), Err(UNAVAILABLE));
        let file = root.join("preview.blend");
        fs::write(&file, "fixture").unwrap();
        assert!(snapshot(home.path(), &id).is_ok());
        symlink(&file, root.join("viewer.json")).unwrap();
        assert_eq!(snapshot(home.path(), &id), Err(UNAVAILABLE));
    }
}
