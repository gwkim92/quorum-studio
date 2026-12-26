//! Finder entry point. A project must be explicitly selected. Never reuse
//! the installed Node application's port, credentials or data directory.
use crate::{
    Result,
    projects::{Projects, Selection, folder_key},
    web,
};
use std::{path::PathBuf, process::Stdio};
use tokio::{io::AsyncWriteExt, process::Command};

async fn dialog(source: &str) -> Result<String> {
    dialog_with_args(source, &[]).await
}
pub(crate) async fn typed_permission(path: &std::path::Path) -> Result<bool> {
    let source = r#"on run argv
    activate
    set thePath to item 1 of argv
    set prompt to "이 Mac의 합류에 작업 폴더를 연결할까요?" & return & return & thePath & return & return & "편집을 허용하면 파일을 바꾸고 터미널 명령을 실행할 수 있습니다."
    return button returned of (display dialog prompt buttons {"취소","편집 허용","읽기 전용"} default button "읽기 전용" cancel button "취소" with title "Quorum Studio")
end run"#;
    let choice = dialog_with_args(source, &[path.to_str().ok_or("PROJECT_MISSING")?]).await?;
    Ok(choice == "편집 허용")
}
/// Enter says no, so that a second Enter on the button that sent the request
/// does not hand anything over.
const NEW_FOLDER: &str = r#"on run argv
    activate
    set thePath to item 1 of argv
    set prompt to "새 폴더를 만들고 이 Mac의 합류에 연결할까요?" & return & return & thePath & return & return & "에이전트가 이 폴더에서 파일을 바꾸고 터미널 명령을 실행할 수 있습니다."
    return button returned of (display dialog prompt buttons {"취소","만들기"} default button "취소" cancel button "취소" with title "Quorum Studio")
end run"#;
/// The folder does not exist yet. Only the button that makes it says yes.
pub(crate) async fn new_folder_permission(path: &std::path::Path) -> Result<()> {
    let choice = dialog_with_args(NEW_FOLDER, &[path.to_str().ok_or("INVALID_INPUT")?]).await?;
    (choice == "만들기").then_some(()).ok_or("CANCELLED")
}
/// Every window of this file starts here. A test build has none, whatever is
/// broken in it: the windows would ask the person at this Mac.
fn osascript() -> Result<Command> {
    if cfg!(test) {
        return Err("DIALOG");
    }
    Ok(Command::new("/usr/bin/osascript"))
}
async fn dialog_with_args(source: &str, args: &[&str]) -> Result<String> {
    let mut child = osascript()?
        .arg("-")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "DIALOG")?;
    child
        .stdin
        .take()
        .ok_or("DIALOG")?
        .write_all(source.as_bytes())
        .await
        .map_err(|_| "DIALOG")?;
    let result = child.wait_with_output().await.map_err(|_| "DIALOG")?;
    if !result.status.success() {
        return Err("CANCELLED");
    }
    let mut text = String::from_utf8(result.stdout).map_err(|_| "DIALOG")?;
    if text.ends_with('\n') {
        text.pop();
    }
    Ok(text)
}

pub async fn start() -> Result<()> {
    let projects = Projects::new(true);
    projects.add(select(choose_root().await?).await?)?;
    web::listen(Default::default(), Some(projects), true).await
}

pub async fn choose_root() -> Result<PathBuf> {
    let folder=dialog(r#"activate
return POSIX path of (choose folder with prompt "Quorum Native에서 작업할 프로젝트를 선택하세요.")"#).await?;
    PathBuf::from(folder).canonicalize().map_err(|_| "PROJECT")
}
pub(crate) async fn edit_permission() -> Result<bool> {
    let choice=dialog(r#"activate
return button returned of (display dialog "편집을 허용하면 이 폴더에서 터미널 명령을 직접 실행할 수 있습니다. 에이전트 편집은 채팅에서 요청마다 추가로 허용해야 합니다." buttons {"취소", "편집 허용", "읽기 전용"} default button "읽기 전용" cancel button "취소" with title "Quorum Native")"#).await?;
    Ok(choice == "편집 허용")
}

pub async fn select(project: PathBuf) -> Result<Selection> {
    let home = std::env::var_os("HOME").ok_or("HOME")?;
    let id = folder_key(&project);
    let dir = PathBuf::from(home)
        .join("Library/Application Support/Quorum Native/projects")
        .join(id);
    let edits = edit_permission().await?;
    let import = if dir.join("native-rooms.json").exists() {
        None
    } else {
        let path=dialog(r#"activate
set answer to button returned of (display dialog "이 프로젝트에 기존 세션을 복사할까요? 가져온 세션에서 요청할 때는 현재 선택한 프로젝트로 실행합니다." buttons {"취소", "기록 가져오기", "새로 시작"} default button "새로 시작" cancel button "취소" with title "Quorum Native")
if answer is "기록 가져오기" then return POSIX path of (choose file with prompt "rooms.json 사본이나 v1 백업을 선택하세요.")
return "" "#).await?;
        (!path.is_empty()).then(|| PathBuf::from(path))
    };
    Ok(Selection {
        root: project,
        data: dir,
        edits,
        import,
    })
}

pub async fn window(url: &str) {
    // The URL is generated from a numeric loopback port and hex UUID.
    let _=dialog(&format!(r#"open location "{url}"
with timeout of 2147483 seconds
    repeat
        set choice to button returned of (display dialog "브라우저에서 합류가 실행 중입니다. 종료하면 진행 중인 요청을 중단합니다." buttons {{"다시 열기", "종료"}} with title "Quorum Native")
        if choice is "종료" then exit repeat
        open location "{url}"
    end repeat
end timeout"#)).await;
}
pub async fn failure() {
    let _=dialog(r#"display alert "Quorum Native를 열지 못했습니다." message "다른 창에서 같은 프로젝트를 사용 중인지, 폴더와 저장 공간을 사용할 수 있는지 확인하세요.""#).await;
}

pub async fn choose_blender() -> Result<PathBuf> {
    let path=dialog(r#"activate
set picked to (choose file with prompt "신뢰하는 mcp-for-blender 실행 파일을 선택하세요. 숨김 폴더 표시는 ⇧⌘. 입니다." with invisibles)
return POSIX path of picked"#).await?;
    Ok(PathBuf::from(path))
}

pub async fn export(source: PathBuf) -> Result<serde_json::Value> {
    let target=dialog(r#"activate
return POSIX path of (choose folder with prompt "세션 내용과 원본 미디어가 포함된 비공개 백업을 저장할 상위 폴더를 선택하세요.")"#).await?;
    let dir = PathBuf::from(target).join(format!("Quorum-{}", uuid::Uuid::new_v4().simple()));
    tokio::task::spawn_blocking(move || crate::media::bundle(&source, &dir))
        .await
        .map_err(|_| "COPY_FAILED")?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This only prepares the program and never starts it. A test that called
    /// for a window would open one as soon as the guard is gone.
    #[test]
    fn a_test_build_has_no_way_to_a_window() {
        assert_eq!(osascript().map(drop), Err("DIALOG"));
        // Nothing in this file goes past it.
        let source = include_str!("desktop.rs");
        let program = ["Command::new(\"/usr/bin/", "osascript\")"].concat();
        assert_eq!(source.matches(&program).count(), 1);
    }

    #[test]
    fn enter_does_not_make_a_new_folder() {
        assert!(
            NEW_FOLDER.contains(
                r#"buttons {"취소","만들기"} default button "취소" cancel button "취소""#
            )
        );
    }
}
