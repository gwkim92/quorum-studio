//! One session of a backup comes back. The session of today is never
//! replaced: what the backup has of it stands beside it.
use super::Call;
use crate::{
    Result,
    projects::{Project, Projects},
    studio::{
        Studio, automation,
        classic::{
            projects::offset,
            rooms::{view, visible},
        },
        cut_off, disarm, message, uuid,
    },
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

/// The most characters that a session name can have.
const NAME: usize = 48;
/// In the message that begins a restored session: where it comes from.
const SOURCE: &str = "nativeRestored";

struct Backup {
    created: OffsetDateTime,
    data: Value,
}

/// The sessions that a backup has of one project, and that project of today.
struct Section<'a> {
    folder: PathBuf,
    project: Option<Arc<Project>>,
    rooms: Vec<&'a Value>,
}

impl Backup {
    fn open(root: &Path, name: &str) -> Result<Self> {
        if !quorum_files::is_backup_name(name) {
            return Err("INVALID_INPUT");
        }
        let text = crate::storage::download(root, name).map_err(|_| "INVALID_BACKUP")?;
        let mut record = quorum_store::validate_backup(&text).map_err(|_| "INVALID_BACKUP")?;
        let created = record["createdAt"].as_str().unwrap_or_default();
        Ok(Self {
            created: OffsetDateTime::parse(created, &Rfc3339).map_err(|_| "INVALID_BACKUP")?,
            data: record["data"].take(),
        })
    }

    fn sections(&self, c: &Call<'_>) -> Result<Vec<Section<'_>>> {
        let general = c.root.parent().ok_or("PROJECT_MISSING")?.join("general");
        let found = crate::storage::sessions(&self.data, &general);
        let mut owners = owners(c.projects, &found)?;
        let sections = found.into_iter().map(|(folder, rooms)| Section {
            project: owners.remove(&folder),
            folder,
            rooms,
        });
        Ok(sections.collect())
    }
}

/// The projects of today by the folder that they had in the backup.
fn owners(
    projects: &Projects,
    found: &[(PathBuf, Vec<&Value>)],
) -> Result<HashMap<PathBuf, Arc<Project>>> {
    let mut owners = HashMap::new();
    for project in projects.entries()? {
        let folders = project.app.lock().map_err(|_| "STATE")?.folders_so_far();
        let known = |folder: &&PathBuf| found.iter().any(|(path, _)| path == *folder);
        let Some(folder) = folders.iter().find(known) else {
            continue;
        };
        // Another project can have taken the folder since. The backup is from
        // the time of the one that was there before.
        if *folder != folders[0] || !owners.contains_key(folder) {
            owners.insert(folder.clone(), project);
        }
    }
    Ok(owners)
}

/// How each session of the backup differs from the one of today.
pub(super) fn list(c: &Call<'_>) -> Result<Value> {
    let name = c.param("backup");
    let backup = Backup::open(c.root, &name)?;
    let sections = backup.sections(c)?;
    let ids = |room: &Value| room["id"].as_str().unwrap_or_default().to_owned();
    let mut saved = HashMap::new();
    for room in sections.iter().flat_map(|section| &section.rooms) {
        saved.insert(ids(room), *room);
    }
    // Is it the same today? Sessions that are not in here are gone.
    let mut today = HashMap::new();
    for project in c.projects.entries()? {
        let s = project.app.lock().map_err(|_| "STATE")?;
        for room in s.data["rooms"].as_array().into_iter().flatten() {
            if let Some(known) = saved.get(&ids(room)) {
                today.insert(ids(room), *known == room);
            }
        }
    }
    let mut rows = Vec::new();
    for section in &sections {
        for room in section.rooms.iter().filter(|room| room["demo"] != true) {
            rows.push(row(room, section, today.get(&ids(room)).copied()));
        }
    }
    rows.sort_by_key(|(place, row)| {
        (
            *place,
            std::cmp::Reverse(row["at"].as_str().unwrap_or_default().to_owned()),
        )
    });
    let rows: Vec<_> = rows.into_iter().map(|(_, row)| row).collect();
    Ok(
        json!({"name":name,"createdAt":backup.created.format(&Rfc3339).unwrap_or_default(),
        "sessions":rows}),
    )
}

/// The row and its place in the list: what is gone comes first.
fn row(room: &Value, section: &Section<'_>, same: Option<bool>) -> (u8, Value) {
    let (place, state, text) = match same {
        None => (0, "deleted", "지금은 없는 세션입니다."),
        Some(false) => (1, "changed", "백업 이후에 내용이 바뀌었습니다."),
        Some(true) => (2, "same", "지금 내용과 같습니다."),
    };
    let text = if section.project.is_none() {
        "이 세션의 프로젝트가 목록에 없습니다. 프로젝트를 추가하면 복원할 수 있습니다."
    } else {
        text
    };
    let actions: &[_] = if section.project.is_some() && state != "same" {
        &["restore"]
    } else {
        &[]
    };
    let messages = room["messages"].as_array().into_iter().flatten();
    let messages: Vec<_> = messages.filter(|message| visible(message)).collect();
    let last = messages
        .last()
        .map_or(&room["createdAt"], |last| &last["at"]);
    let row = json!({"id":room["id"],"name":room["name"],"project":section.folder,
        "messages":messages.len(),"at":last,"state":state,"text":text,"actions":actions});
    (place, row)
}

pub(super) fn restore(c: &Call<'_>) -> Result<Value> {
    if c.body["confirmed"] != true {
        return Err("CONFIRM_REQUIRED");
    }
    let id = c.body["id"].as_str().ok_or("INVALID_INPUT")?;
    let name = c.body["backup"].as_str().ok_or("INVALID_INPUT")?;
    let backup = Backup::open(c.root, name)?;
    let sections = backup.sections(c)?;
    let of_id = |section: &Section<'_>| {
        let mut rooms = section.rooms.iter();
        let room = rooms.find(|room| room["id"] == id && room["demo"] != true)?;
        Some(((*room).clone(), section.project.clone()))
    };
    let (room, project) = sections.iter().find_map(of_id).ok_or("ROOM_NOT_FOUND")?;
    let project = project.ok_or("PROJECT_MISSING")?;
    let mut taken = false;
    for entry in c.projects.entries()? {
        let s = entry.app.lock().map_err(|_| "STATE")?;
        taken |= s.draft_room(id).is_ok();
    }
    let source = json!({"backup":name,"id":id});
    let mut s = project.app.lock().map_err(|_| "STATE")?;
    let id = match untouched(&s, &source) {
        Some(id) => id,
        None => bring_back(&mut s, room, taken, backup.created, source)?,
    };
    Ok(json!({"ok":true,"room":view(&s, &id)?}))
}

/// The session that the same request brought back before, as long as nothing
/// has happened in it. A second click must not make a second one.
fn untouched(s: &Studio, source: &Value) -> Option<String> {
    let rooms = s.data["rooms"].as_array()?;
    let room = rooms.iter().find(|room| {
        let last = room["messages"].as_array().and_then(|all| all.last());
        last.is_some_and(|last| last[SOURCE] == *source)
    })?;
    room["id"].as_str().map(str::to_owned)
}

/// Its conversation comes back without permissions, running work, private
/// copies or armed schedules.
fn bring_back(
    s: &mut Studio,
    mut room: Value,
    taken: bool,
    at: OffsetDateTime,
    source: Value,
) -> Result<String> {
    if room["nativeRun"]["status"] == "running" {
        cut_off(&mut room, "INTERRUPTED")?;
    }
    crate::storage::import_room(&mut room)?;
    automation::detach_classic(&mut room)?;
    disarm(&mut room)?;
    automation::reopen(&mut room, &s.file, &s.project)?;
    for task in room["tasks"].as_array_mut().into_iter().flatten() {
        for key in ["worktree", "pendingIntegration"] {
            task.as_object_mut().map(|task| task.shift_remove(key));
        }
    }
    if room["workspace"] != "" {
        room["workspace"] = json!(s.project);
    }
    let at = at.to_offset(offset());
    let day = format!("{}월 {}일", u8::from(at.month()), at.day());
    if taken
        || s.draft_room(room["id"].as_str().unwrap_or_default())
            .is_ok()
    {
        room["id"] = json!(uuid());
        room["name"] = json!(beside(room["name"].as_str().unwrap_or_default(), &day));
    }
    let mut text = format!(
        "{day} {:02}:{:02} 백업에서 복원한 세션입니다. 실행 권한은 꺼져 있습니다. 필요하면 세션 설정에서 다시 켜세요.",
        at.hour(),
        at.minute()
    );
    // Nobody has approved these for the session of today.
    let schedules = room["automations"].as_array().map_or(0, Vec::len);
    if schedules > 0 {
        text.push_str(&format!(
            " 예약 {schedules}개도 꺼져 있습니다. 예약 목록에서 시간과 내용을 확인한 뒤 다시 등록하세요."
        ));
    }
    let id = room["id"].as_str().ok_or("INVALID_BACKUP")?.to_owned();
    let messages = room["messages"].as_array_mut().ok_or("INVALID_BACKUP")?;
    let mut said = message("system", &text);
    said[SOURCE] = source;
    messages.push(said);
    let mut next = s.data.clone();
    let rooms = next["rooms"].as_array_mut().ok_or("INVALID_STORE")?;
    rooms.insert(0, room);
    s.commit(next)?;
    Ok(id)
}

/// Tells the restored session from the one of today.
fn beside(name: &str, day: &str) -> String {
    let mark = format!(" ({day} 백업)");
    let size = |text: &str| text.encode_utf16().count();
    let mut short = name.to_owned();
    while size(&short) + size(&mark) > NAME {
        short.pop();
    }
    short.trim_end().to_owned() + &mark
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restored_session_is_told_apart_within_the_limit_of_names() {
        assert_eq!(beside("문서 정리", "12월 3일"), "문서 정리 (12월 3일 백업)");
        let long = beside(&"긴 이름🧭 ".repeat(12), "12월 13일");
        assert!(long.ends_with(" (12월 13일 백업)") && long.starts_with("긴 이름🧭"));
        assert!((NAME - 2..=NAME).contains(&long.encode_utf16().count()));
    }
}
