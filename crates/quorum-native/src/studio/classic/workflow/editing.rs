//! May this run still edit? Every place that gives a step the right to write
//! asks here, at the moment it does so. Neither a note of the user nor an
//! answer of an agent is a permission.
use super::*;

/// The user wants this attempt to edit and not only to look. A run that was
/// asked to look again stays one that writes, because its copy, its checks
/// and its merge depend on that.
fn wanted(n: &Value) -> bool {
    n["write"] == true && n["verifyOnly"] != true
}

/// The room as it is now, under the conditions of a new request of this kind.
pub(super) fn permitted(s: &Studio, room: &Value, n: &Value) -> bool {
    in_place(s, room, n) && (chosen(n) || !s.remote_room(room))
}

/// The host may edit where this run works.
pub(super) fn in_place(s: &Studio, room: &Value, n: &Value) -> bool {
    // Without a classic room a run always works in the project itself.
    s.edits && (n["classic"].is_null() || room["workspace"].as_str() == s.project.to_str())
}

/// The user picked a mode that edits. Nobody else does while the room is
/// shared.
pub(super) fn chosen(n: &Value) -> bool {
    n["requestedMode"].is_null()
}

/// An edit that the plan already has may start.
pub(crate) fn may_start(s: &Studio, room: &Value) -> bool {
    let n = &room["nativeRun"];
    wanted(n) && permitted(s, room, n)
}

/// One more edit may join the run.
pub(crate) fn may_join(s: &Studio, room: &Value) -> bool {
    let n = &room["nativeRun"];
    may_start(s, room) && n["computerUse"] != true && n["mode"] != "consensus"
}

/// The agents that could make such an edit now.
pub(crate) fn editors(s: &Studio, room: &Value) -> Vec<String> {
    if may_join(s, room) {
        enabled(room)
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::super::lab::Lab;
    use super::*;

    #[test]
    fn a_room_edits_only_in_the_project_it_belongs_to() {
        let lab = Lab::new();
        assert!(lab.may_edit());
        for other in [json!("/another"), json!(""), Value::Null] {
            lab.edit(|room, _| room["workspace"] = other.clone());
            assert!(!lab.may_edit(), "{other}");
        }
        // The coordinator's own runs have no such room.
        lab.edit(|room, _| {
            room["nativeRun"]["classic"] = Value::Null;
            room["nativeRun"]["automatic"] = json!(true);
        });
        assert!(lab.may_edit());
        lab.permit_edits(false);
        assert!(!lab.may_edit());
    }

    #[test]
    fn only_a_mode_that_the_user_named_edits_in_a_shared_room() {
        let lab = Lab::new();
        lab.share();
        assert!(lab.may_edit());
        for chosen in ["auto", "something new"] {
            lab.edit(|room, _| room["nativeRun"]["requestedMode"] = json!(chosen));
            assert!(!lab.may_edit(), "{chosen}");
        }
    }
}
