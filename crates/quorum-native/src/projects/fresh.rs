//! A new folder for work that has none yet. The page gives it a name and
//! never a place: it always goes into one folder of the home folder, where
//! no system permission is in the way.
use super::{Projects, destination, folder_key, overlaps};
use crate::{Result, installed, refusal, studio, tools};
use serde_json::{Value, json};
use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::Arc,
};

const HOME: &str = "Quorum";
const UNNAMED: &str = "새 프로젝트";
const CHARS: usize = 60;
const BYTES: usize = 200;
/// More folders of one name than anybody has.
const NUMBERS: std::ops::Range<usize> = 1..1000;
const PLACE: &str = "NEW_FOLDER_PLACE";
const TAKEN: &str = "NEW_FOLDER_TAKEN";

/// `name` tells the page what the folder would be called, `create` makes it.
pub(super) async fn route(
    projects: &Arc<Projects>,
    dir: &Path,
    body: &Value,
) -> Option<Result<Value>> {
    let (making, wanted) = match asked(body)? {
        Ok(asked) => asked,
        Err(code) => return Some(Err(code)),
    };
    Some(match tools::home() {
        Err(code) => Err(code),
        Ok(home) if making => create(projects, dir, &home, wanted, consent).await,
        Ok(home) => vacancy(dir, &home, wanted)
            .map(|root| json!({"name":root.file_name().map(|name| name.to_string_lossy())})),
    })
}

/// Whether to make the folder, and the name for it. Anything besides a name
/// is refused. Other requests about projects are not for this file.
fn asked(body: &Value) -> Option<Result<(bool, &str)>> {
    let action = body["action"].as_str()?;
    if !matches!(action, "name" | "create") {
        return None;
    }
    let name = body["name"].as_str().filter(|name| name.len() <= 4096);
    let name = name.filter(|name| *body == json!({"action":action,"name":name}));
    Some(
        name.map(|name| (action == "create", name))
            .ok_or("INVALID_INPUT"),
    )
}

/// As for a folder that exists already, only the owner at this Mac can hand
/// it to the agents. Only a running app with a port of its own may ask.
async fn consent(root: PathBuf) -> Result<()> {
    if installed::active_port().is_none_or(|port| port == 0) {
        return Err("PROJECT_CONSENT");
    }
    crate::desktop::new_folder_permission(&root).await
}

/// Nothing is made before the answer, and then exactly the folder that the
/// question showed.
async fn create(
    projects: &Arc<Projects>,
    dir: &Path,
    home: &Path,
    wanted: &str,
    consent: impl AsyncFnOnce(PathBuf) -> Result<()>,
) -> Result<Value> {
    let _permit = projects.changing.try_lock().map_err(|_| "BUSY")?;
    let root = vacancy(dir, home, wanted)?;
    consent(root.clone()).await?;
    let (projects, dir) = (projects.clone(), dir.to_owned());
    refusal::detached(async move {
        studio::blocking(|| make(&projects, &dir, &root))?;
        // The folder is of use without a repository as well.
        if let Err(code) = studio::classic::devtools::begin(&root).await {
            eprintln!("quorum-native projects: no repository in a new folder: {code}");
        }
        Ok(json!({"workspace":root}))
    })
    .await
}

/// All of it or nothing.
fn make(projects: &Projects, dir: &Path, root: &Path) -> Result<()> {
    let place = root.parent().ok_or(PLACE)?;
    let ours = match fs::DirBuilder::new().mode(0o700).create(place) {
        Ok(()) => true,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => false,
        Err(_) => return Err("IO"),
    };
    let done = ordinary(place)
        .and_then(|()| {
            fs::create_dir(root).map_err(|e| match e.kind() {
                ErrorKind::AlreadyExists => TAKEN,
                _ => "IO",
            })
        })
        .and_then(|()| {
            // Only an empty folder goes again.
            let undo = |_: &_| drop(fs::remove_dir(root));
            projects.connect(dir, root, true).inspect_err(undo)
        });
    if done.is_err() && ours {
        let _ = fs::remove_dir(place);
    }
    done
}

/// A link, a file or a folder of another case is something else.
fn ordinary(place: &Path) -> Result<()> {
    match place.symlink_metadata() {
        Ok(meta) if meta.is_dir() && place.canonicalize().is_ok_and(|real| real == place) => Ok(()),
        _ => Err(PLACE),
    }
}

/// The first free place for a folder with this name.
fn vacancy(dir: &Path, home: &Path, wanted: &str) -> Result<PathBuf> {
    let free =
        |path: &Path| matches!(path.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound);
    let place = home.canonicalize().map_err(|_| "HOME")?.join(HOME);
    if !free(&place) {
        ordinary(&place)?;
    }
    // Those that cannot be opened now keep their places too.
    let (dir, config) = installed::private_config(dir)?;
    let known: Vec<_> = config.projects.iter().map(|grant| &grant.root).collect();
    let root = NUMBERS
        .map(|number| place.join(numbered(wanted, number)))
        .find(|root| free(root) && !known.contains(&root))
        .ok_or(TAKEN)?;
    let data = dir.join("projects").join(folder_key(&root));
    if overlaps(&dir, &root)
        || known.iter().any(|other| overlaps(other, &root))
        || destination(&data)? != data
    {
        return Err("PROJECT_OVERLAP");
    }
    Ok(root)
}

fn numbered(wanted: &str, number: usize) -> String {
    if number == 1 {
        return safe(wanted, CHARS, BYTES);
    }
    let number = format!(" {number}");
    safe(wanted, CHARS - number.len(), BYTES - number.len()) + &number
}

/// What is left of a name once nothing in it can lead elsewhere, hide the
/// folder or change how the question about it reads.
fn safe(wanted: &str, chars: usize, bytes: usize) -> String {
    let plain = |c: char| if elsewhere(c) { ' ' } else { c };
    let words: String = composed(wanted).chars().map(plain).collect();
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut name = String::new();
    for c in words.trim_start_matches(['.', ' ']).chars().take(chars) {
        if name.len() + c.len_utf8() > bytes {
            break;
        }
        name.push(c);
    }
    let name = name.trim_end();
    if name.is_empty() { UNNAMED } else { name }.into()
}

/// Separators, the one that Finder shows as a slash among them, control
/// characters and signs without a look of their own that turn a line around.
fn elsewhere(c: char) -> bool {
    c.is_control()
        || matches!(c, '/' | '\\' | ':' | '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// Hangul that arrives in parts, as in names from Finder, in whole syllables.
/// The page composes the other scripts.
fn composed(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        let whole = match (out.chars().last().map_or(0, u32::from), u32::from(c)) {
            (lead @ 0x1100..=0x1112, vowel @ 0x1161..=0x1175) => {
                Some(0xac00 + ((lead - 0x1100) * 21 + vowel - 0x1161) * 28)
            }
            (open @ 0xac00..=0xd7a3, tail @ 0x11a8..=0x11c2) if (open - 0xac00) % 28 == 0 => {
                Some(open + tail - 0x11a7)
            }
            _ => None,
        };
        match whole.and_then(char::from_u32) {
            Some(whole) => {
                out.pop();
                out.push(whole);
            }
            None => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests;
