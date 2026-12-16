//! A task owns its history. Only the latest compatible single writer can
//! supply a CLI conversation for the next ordinary task in the same room.
use super::*;

fn account<'a>(slot: &'a Value, profile: &str) -> &'a Value {
    if slot["profile"] == profile {
        slot
    } else {
        &slot["byProfile"][profile]
    }
}

fn task_slot<'a>(room: &'a Value, id: &Value, provider: &str, profile: &str) -> &'a Value {
    rows(&room["tasks"])
        .iter()
        .find(|t| t["id"] == *id && t["agent"] == provider && rooms::visible(t))
        .map(|t| account(&t["nativeSession"], profile))
        .unwrap_or(&Value::Null)
}

fn work_head<'a>(room: &'a Value, provider: &str, profile: &str) -> &'a Value {
    let id = &room["nativeSessions"]["workHeads"][provider][profile];
    if id.is_string() {
        let record = task_slot(room, id, provider, profile);
        if record["roomWork"] == true
            && record["quorumOwned"] == true
            && record["profile"] == profile
        {
            return record;
        }
    }
    &Value::Null
}

pub(in crate::studio::classic) fn has_work_session(room: &Value, provider: &str) -> bool {
    room["nativeSessions"]["workHeads"][provider]
        .as_object()
        .is_some_and(|heads| {
            heads
                .keys()
                .any(|profile| work_head(room, provider, profile)["id"].is_string())
        })
}

fn shareable(room: &Value, st: &Value) -> bool {
    let n = &room["nativeRun"];
    n["mode"] == "work"
        && n["write"] == true
        && n["remote"] != true
        && n["withoutWorkspace"] != true
        && n["retry"] != true
        && n["transfer"] != true
        && [
            "planId",
            "target",
            "mailId",
            "mailCall",
            "followupId",
            "worktree",
            "ci",
        ]
        .iter()
        .all(|k| n[*k].is_null())
        && st["taskId"].is_string()
        && st["write"] == true
        && st["freshSession"] != true
        && st["handoffFrom"].is_null()
        && st["silentRecovery"] != true
        && st["parallelTree"].is_null()
        && st["reviewFeedback"].is_null()
        && st["scope"] != "external"
        && rows(&n["steps"])
            .iter()
            .filter(|s| s["role"] == "work")
            .count()
            == 1
        && n["batch"].is_string()
        && rows(&room["tasks"]).iter().any(|t| {
            t["id"] == st["taskId"]
                && t["workflowId"] == n["batch"]
                && t["agent"] == st["agent"]
                && rooms::visible(t)
        })
}

// Capture the launch scope once. A permission or project change while the
// provider is running must never relabel its conversation on completion.
pub(crate) struct Binding {
    record: Value,
    shared: bool,
    pub(crate) from_work_head: bool,
    resume: Option<String>,
    owned: bool,
    legacy: bool,
}

impl Binding {
    pub(super) fn prepare(
        room: &Value,
        st: &Value,
        project: &Path,
        write: bool,
        opts: &mut agent::Options,
    ) -> Option<Self> {
        if !opts.persist {
            return None;
        }
        let n = &room["nativeRun"];
        let provider = st["agent"].as_str()?;
        let profile = n["profiles"][provider]
            .as_str()
            .unwrap_or(crate::profiles::DEFAULT);
        let workspace = if n["withoutWorkspace"] == true {
            ""
        } else {
            project.to_str()?
        };
        let mut related = opts
            .related_workspaces
            .iter()
            .map(|p| p.to_str())
            .collect::<Option<Vec<_>>>()?;
        related.sort_unstable();
        let scope = hash(&json!([
            room["id"],
            provider,
            room["ghAccount"],
            opts.isolate_gh,
            n["requestedMode"],
            n["directWork"],
            n["directAuthority"]["github"],
            st["scope"],
            delivery::executor(n, st, opts.full_access)
        ]));
        let record = json!({"workspace":workspace,"profile":profile,"write":write,
            "workspaceOnly": opts.workspace_only, "fullAccess":opts.full_access,
            "allowTestShell":opts.test_shell,"relatedWorkspaces":related,"scope":scope});
        let shared = write && shareable(room, st);
        let head = &room["nativeSessions"]["workHeads"][provider][profile];
        let saved = if !st["taskId"].is_string() {
            account(&room["nativeSessions"][provider], profile)
        } else {
            let own = task_slot(room, &st["taskId"], provider, profile);
            // Never search older tasks on a missing, reset or incompatible head.
            if own.is_null() && shared && head.is_string() {
                work_head(room, provider, profile)
            } else if own["roomWork"] == true && *head != st["taskId"] {
                // A later task may have appended private context to this thread.
                &Value::Null
            } else {
                own
            }
        };
        if st["freshSession"] != true
            && st["handoffFrom"].is_null()
            && saved["workspace"] == workspace
            && saved["write"] == write
            && saved["profile"] == profile
            && (saved["workspaceOnly"] == true) == opts.workspace_only
            && (saved["fullAccess"] == true) == opts.full_access
            && (saved["allowTestShell"] == true) == opts.test_shell
            && rows(&saved["relatedWorkspaces"]) == rows(&record["relatedWorkspaces"])
            && (saved["scope"].is_null() || saved["scope"] == scope)
        {
            opts.resume = saved["id"].as_str().map(str::to_owned);
            opts.resume_owned = opts.resume.is_some() && saved["quorumOwned"] == true;
            opts.resume_legacy = opts.resume.is_some()
                && saved["quorumOwned"].is_null()
                && saved["fullAccess"].is_boolean()
                && saved["allowTestShell"].is_boolean();
        }
        Some(Self {
            record,
            shared,
            from_work_head: opts.resume.is_some() && saved["roomWork"] == true,
            resume: opts.resume.clone(),
            owned: opts.resume_owned,
            legacy: opts.resume_legacy,
        })
    }

    // Consume before the provider sees a prompt. If the turn fails, becomes
    // private, or continues on a one-time grant, no stale low-privilege
    // reference may survive. Only a successful, eligible save republishes it.
    pub(crate) fn claim(&self, room: &mut Value, st: &Value) -> Result<()> {
        let provider = input(st, "agent", 12)?;
        let profile = self.record["profile"].as_str().ok_or(INVALID)?;
        if self.resume.as_deref() != work_head(room, provider, profile)["id"].as_str() {
            return Err("STALE_RUN");
        }
        room["nativeSessions"]["workHeads"][provider]
            .as_object_mut()
            .ok_or("STALE_RUN")?
            .shift_remove(profile);
        Ok(())
    }

    pub(crate) fn save(mut self, room: &mut Value, st: &Value, id: String) -> Result<()> {
        let provider = input(st, "agent", 12)?;
        let owned = self.owned || self.resume.as_deref() != Some(&id);
        self.record["id"] = json!(id);
        if owned || !self.legacy {
            self.record["quorumOwned"] = json!(owned);
        }
        if st["taskId"].is_string() {
            if self.shared && owned {
                let profile = self.record["profile"].as_str().ok_or(INVALID)?;
                room["nativeSessions"]["workHeads"][provider][profile] = st["taskId"].clone();
                self.record["roomWork"] = json!(true);
            }
            store_session(
                &mut task(room, &st["taskId"])?["nativeSession"],
                self.record,
            );
        } else {
            store_session(&mut room["nativeSessions"][provider], self.record);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(room: &mut Value, id: &str) -> Value {
        let st =
            json!({"role":"work","agent":"codex","write":true,"taskId":id,"scope":"workspace"});
        room["nativeRun"] = json!({"classic":true,"mode":"work","batch":id,"write":true,
            "steps":[{"role":"plan","status":"done"},st,{"role":"review"}]});
        room["tasks"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":id,"agent":"codex","workflowId":id}));
        st
    }
    fn started() -> (Value, Value) {
        let mut room = json!({"id":"room","workspace":"/project","tasks":[]});
        let st = next(&mut room, "first");
        save_session(
            &mut room,
            &st,
            Path::new("/project"),
            true,
            Some("original".into()),
        )
        .unwrap();
        let st = next(&mut room, "second");
        (room, st)
    }

    #[test]
    fn internal_planning_is_temporary_and_only_the_latest_writer_can_pass_a_thread_on() {
        let (mut room, st) = started();
        let project = Path::new("/project");
        let (opts, binding) = prepare_session(&room, &st, project, true);
        assert!(opts.resume_owned);
        assert_eq!(opts.resume.as_deref(), Some("original"));
        let binding = binding.unwrap();
        assert!(binding.from_work_head);
        binding.claim(&mut room, &st).unwrap();
        assert!(!has_work_session(&room, "codex"));
        assert!(binding.claim(&mut room, &st).is_err());
        // Cancellations and one-time approval continuations skip save.
        let mut interrupted = room.clone();
        let third = next(&mut interrupted, "third");
        assert!(
            options(&interrupted, &third, project, true)
                .resume
                .is_none()
        );
        binding.save(&mut room, &st, "original".into()).unwrap();
        let third = next(&mut room, "third");
        assert_eq!(
            options(&room, &third, project, true).resume.as_deref(),
            Some("original")
        );
        room["nativeRun"]["target"] = json!("first");
        let mut target = st;
        target["taskId"] = json!("first");
        assert!(options(&room, &target, project, true).resume.is_none());
    }

    #[test]
    fn never_borrow_a_private_hidden_or_incompatible_task_session() {
        let (room, st) = started();
        let root = Path::new("/project");
        for (key, value) in [
            ("planId", json!("plan")),
            ("transfer", json!(true)),
            ("retry", json!(true)),
            ("target", json!("second")),
            ("directWork", json!(true)),
            ("directAuthority", json!({"github":"push"})),
            ("steps", json!([st, st])),
            ("selectedWorktree", json!("isolated")),
            ("mailId", json!("mail")),
            ("requestedMode", json!("auto")),
            ("remote", json!(true)),
        ] {
            let mut r = room.clone();
            r["nativeRun"][key] = value;
            assert!(options(&r, &st, root, true).resume.is_none(), "{key}");
        }
        for (key, value) in [
            ("freshSession", json!(true)),
            ("handoffFrom", json!("other")),
            ("parallelTree", json!("copy")),
            ("reviewFeedback", json!("feedback")),
        ] {
            let mut step = st.clone();
            step[key] = value;
            assert!(options(&room, &step, root, true).resume.is_none(), "{key}");
        }
        let mut other = room.clone();
        other["ghAccount"] = json!("other");
        assert!(options(&other, &st, root, true).resume.is_none());
        other = room.clone();
        other["tasks"][0]["private"] = json!(true);
        assert!(!has_work_session(&other, "codex"));
        assert!(options(&other, &st, root, true).resume.is_none());
        other = room.clone();
        other["tasks"][0]["nativeSession"]["quorumOwned"] = json!(false);
        assert!(options(&other, &st, root, true).resume.is_none());
    }

    #[test]
    fn adopted_conversations_never_gain_ownership_after_saving_a_reply() {
        let st = json!({"role":"work","agent":"codex","write":false});
        let mut room = json!({"id":"room","nativeRun":{"classic":true,"mode":"discuss"},
            "nativeSessions":{"codex":{"workspace":"/project","write":false,"profile":crate::profiles::DEFAULT,"id":"mine","quorumOwned":false}}});
        for _ in 0..2 {
            let (opts, binding) = prepare_session(&room, &st, Path::new("/project"), false);
            assert_eq!(opts.resume.as_deref(), Some("mine"));
            assert!(!opts.resume_owned && !opts.resume_legacy);
            binding
                .unwrap()
                .save(&mut room, &st, "mine".into())
                .unwrap();
        }
    }
}
