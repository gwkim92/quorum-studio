//! The project list for the owner's terminal, for a time when the app itself
//! does not start.
use super::{
    Projects, folder_key,
    registry::{point_to, typed},
};
use crate::{
    Result,
    installed::{grants::Grant, private_config},
    refusal,
};
use nix::fcntl::{Flock, FlockArg};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, BufRead, IsTerminal},
    path::Path,
};

pub(crate) const USAGE: &str =
    "quorum-native projects PRIVATE_DIR [relocate DIRECTORY NEW_DIRECTORY | remove DIRECTORY]";

pub(crate) async fn run(dir: &Path, words: Vec<String>) -> Result<()> {
    let list = change(dir, words)
        .await
        .map_err(|code| refusal::text(code).map_or(code, |(_, text)| text))?;
    for row in list["projects"].as_array().into_iter().flatten() {
        print!("{}", describe(row));
    }
    Ok(())
}

async fn change(dir: &Path, words: Vec<String>) -> Result<Value> {
    let (dir, config) = private_config(dir)?;
    if running(&dir, &config.projects) {
        return Err("HOST_RUNNING");
    }
    let projects = Projects::open_all(&dir, config.projects).await?;
    let id = |path: &str| folder_key(Path::new(path.trim_end_matches('/')));
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    match words[..] {
        [] => (),
        ["relocate", from, to] => {
            let to = typed(&json!(to)).await?;
            point_to(&projects, &dir, &id(from), &to, consent(&to)).await?;
        }
        ["remove", path] => projects.remove(&dir, &id(path))?,
        _ => return Err(USAGE),
    }
    projects.list(&dir).await
}

/// The app keeps the records of every open project locked, and their common
/// folder if it could open none of them.
fn running(dir: &Path, grants: &[Grant]) -> bool {
    let common = dir.join("projects");
    let stores = grants
        .iter()
        .map(|grant| common.join(folder_key(&grant.root)));
    stores.chain([common.clone()]).any(|store| {
        File::open(store)
            .is_ok_and(|file| Flock::lock(file, FlockArg::LockExclusiveNonblock).is_err())
    })
}

async fn consent(root: &Path) -> Result<bool> {
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err("TERMINAL_REQUIRED");
    }
    eprintln!("새로 연결할 폴더: {}", root.display());
    eprintln!("에이전트가 이 폴더의 파일을 수정하도록 허용할까요? 허용하려면 yes를 입력하세요.");
    let mut answer = String::new();
    io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|_| "TERMINAL_REQUIRED")?;
    Ok(answer.trim() == "yes")
}

fn describe(row: &Value) -> String {
    let text = |key: &str| row[key].as_str().unwrap_or_default().to_owned();
    let state = match row["status"].as_str() {
        Some("ready") => "정상",
        _ => "확인 필요",
    };
    let mut out = format!(
        "{state}\t{}\t대화 {}개\t{}\n",
        text("name"),
        row["rooms"],
        text("path")
    );
    if row["text"].is_string() {
        out += &format!("\t{}\n", text("text"));
    }
    if row["movedTo"].is_string() {
        out += &format!("\t이동한 위치: {}\n", text("movedTo"));
    }
    out
}
