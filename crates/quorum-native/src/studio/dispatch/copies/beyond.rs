//! Files that a run could not bring along. The user reads their names in the
//! conversation, and the card repeats them.
use super::*;

/// How many names the sentence on a card has room for.
const SHOWN: usize = 5;
/// In the record of a merge.
const LEFT_OUT: &str = "leftOut";

/// Files by name. A long list loses names, but never the right number.
#[derive(Default)]
pub(in crate::studio::dispatch) struct Names {
    rows: Vec<Value>,
    more: usize,
}

impl Names {
    /// A list that `keep` wrote. An older one has no number beside it.
    pub(super) fn of(owner: &Value, key: &str) -> Self {
        let rows = owner[key].as_array().cloned().unwrap_or_default();
        let all = owner[number(key)].as_u64().unwrap_or_default() as usize;
        Self {
            more: all.saturating_sub(rows.len()),
            rows,
        }
    }

    /// A file that is in both counts once.
    pub(super) fn add(&mut self, other: Self) {
        for row in other.rows {
            if !self.rows.iter().any(|known| known["path"] == row["path"]) {
                self.rows.push(row);
            }
        }
        self.more += other.more;
    }

    /// What a run or a copy remembers of them.
    pub(in crate::studio::dispatch) fn keep(self, owner: &mut Value, key: &str) {
        owner[number(key)] = json!(self.count());
        owner[key] = shortened(self.rows);
    }

    pub(super) fn count(&self) -> usize {
        self.rows.len() + self.more
    }

    fn listed(&self, shown: usize) -> String {
        refusal::names_of(&self.rows, shown, self.count())
    }
}

impl From<Vec<Value>> for Names {
    fn from(rows: Vec<Value>) -> Self {
        Self { rows, more: 0 }
    }
}

fn number(key: &str) -> String {
    format!("{key}Count")
}

/// Say which files are only in the copy, and keep their names for the card.
pub(super) fn left_behind(room: &mut Value, names: Names) -> Result<()> {
    if names.rows.is_empty() {
        return Ok(());
    }
    let ignored = |row: &Value| row["ignored"] == true;
    let (ignored, others): (Vec<_>, _) = names.rows.iter().cloned().partition(ignored);
    let mut more = names.more;
    for (rows, kind) in [
        (others, "비밀 파일이나 링크처럼 옮길 수 없는"),
        (ignored, "Git이 무시하는"),
    ] {
        if rows.is_empty() {
            continue;
        }
        let part = Names {
            rows,
            more: std::mem::take(&mut more),
        };
        let text = format!(
            "{kind} 파일은 프로젝트에 반영하지 않고 작업 사본에 남겨 두었습니다. 해당 파일: {}",
            part.listed(3)
        );
        note(room, &text)?;
    }
    names.keep(&mut room["nativeRun"]["merge"], LEFT_OUT);
    Ok(())
}

/// What the card of a run says about such files.
pub(in crate::studio) fn notes(run: &Value) -> Vec<String> {
    let mut notes = Vec::new();
    let stayed = Names::of(&run["merge"], LEFT_OUT);
    if stayed.count() > 0 {
        let names = stayed.listed(SHOWN);
        // The user can have removed the copy since.
        notes.push(if kept::trees(run).next().is_some() {
            format!("{names} 파일은 프로젝트에 반영하지 않고 작업 사본에 남겨 두었습니다.")
        } else {
            format!("{names} 파일은 프로젝트에 반영하지 않았습니다.")
        });
    }
    notes
}

/// How many files the card counts without listing them.
pub(in crate::studio) fn hidden(run: &Value) -> usize {
    let seen = run["facts"]["hidden"].as_u64().unwrap_or_default() as usize;
    seen + Names::of(&run["merge"], LEFT_OUT).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(count: usize) -> Vec<Value> {
        let row = |n| json!({"path":format!("f{n}"),"reason":"ignored","ignored":true});
        (0..count).map(row).collect()
    }

    fn merged(names: Names) -> Value {
        let mut room = json!({"messages":[],"nativeRun":{"id":"run","merge":{"head":"x"},
            "worktree":{"id":"copy"},"steps":[]}});
        left_behind(&mut room, names).unwrap();
        room
    }

    #[test]
    fn a_long_list_keeps_a_few_names_and_the_right_number() {
        let mut fork = json!({});
        Names::from(rows(60)).keep(&mut fork, "stayed");
        assert_eq!(fork["stayed"].as_array().unwrap().len(), MAX_NAMED);
        let mut names = Names::from(rows(2));
        names.add(Names::of(&fork, "stayed"));
        assert_eq!(names.count(), 60);
        let room = merged(names);
        let said = room["messages"][0]["text"].as_str().unwrap();
        assert!(said.ends_with("해당 파일: f0, f1, f2 외 57개"), "{said}");
        let run = &room["nativeRun"];
        let note = &notes(run)[0];
        assert!(
            note.starts_with("f0, f1, f2, f3, f4 외 55개 파일은"),
            "{note}"
        );
        assert_eq!(hidden(run), 60);
    }

    #[test]
    fn the_card_does_not_send_anybody_to_a_copy_that_is_gone() {
        let mut room = merged(Names::from(rows(1)));
        kept::release(&mut room, &[json!({"id":"copy"})]);
        assert_eq!(
            notes(&room["nativeRun"]),
            ["f0 파일은 프로젝트에 반영하지 않았습니다."]
        );
        // Nothing stayed behind.
        let room = merged(Names::default());
        assert!(room["messages"].as_array().unwrap().is_empty());
        assert!(notes(&room["nativeRun"]).is_empty());
        assert_eq!(hidden(&room["nativeRun"]), 0);
    }
}
