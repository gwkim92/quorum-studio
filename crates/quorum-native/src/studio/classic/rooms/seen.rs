//! The user has looked at a result. It only leaves the number of results to
//! look at. The run stays what it is, and nothing that starts or cancels work
//! may read this: that takes an acknowledgement, which is a decision.
use super::*;

pub(super) fn seen(s: &mut Studio, mut draft: Value, body: &Value) -> Result<Value> {
    let current = run(&draft);
    let id = body["runId"].as_str().ok_or(INVALID)?;
    if current["id"] != id || matches!(current["status"].as_str(), Some("running" | "stopping")) {
        return Err("STALE_RUN");
    }
    if draft["seenRunId"] != id {
        draft["seenRunId"] = json!(id);
        let room = text(&draft["id"], 512)?.to_owned();
        s.commit_room(&room, draft)?;
    }
    Ok(json!({"seen":true}))
}

/// Whether the user has seen how the latest run ended.
pub(super) fn is_seen(r: &Value, current: &Value) -> bool {
    current["id"].is_string() && r["seenRunId"] == current["id"]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn studio(run: Value) -> (tempfile::TempDir, crate::studio::Shared) {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        let app = Studio::open(&dir.path().join("data"), &project, true, None).unwrap();
        let mut s = app.lock().unwrap();
        let mut data = s.data.clone();
        data["rooms"] = json!([{"id":"r","name":"R","workspace":s.project,"nativeRun":run,
            "messages":[],"tasks":[],"history":[],"acknowledgedFailureRunId":"older"}]);
        s.commit(data).unwrap();
        drop(s);
        (dir, app)
    }

    #[test]
    fn looking_at_a_result_only_takes_it_out_of_the_count() {
        let failed = json!({"id":"run","batch":"b","classic":true,"mode":"discuss","status":"failed",
            "error":"QUOTA_LIMIT","pool":["codex"],"steps":[{"stepId":"answer","agent":"codex",
            "role":"work","write":false,"status":"failed","error":"QUOTA_LIMIT"}]});
        let (_dir, app) = studio(failed);
        let mut s = app.lock().unwrap();
        let before = s.data["rooms"][0].clone();
        let listed = summary(&s, &before);
        assert_eq!(
            (&listed["seen"], &listed["state"]),
            (&json!(false), &json!("failed"))
        );

        for wrong in [json!({"runId":"older"}), json!({"runId":" run"})] {
            assert_eq!(seen(&mut s, before.clone(), &wrong), Err("STALE_RUN"));
        }
        assert_eq!(
            seen(&mut s, before.clone(), &json!({"runId":7})),
            Err(INVALID)
        );
        assert_eq!(s.data["rooms"][0], before);

        seen(&mut s, before.clone(), &json!({"runId":"run"})).unwrap();
        let mut after = s.data["rooms"][0].clone();
        assert_eq!(after["seenRunId"], "run");
        let shown = summary(&s, &after);
        assert_eq!(shown["seen"], true);
        assert_eq!(
            (&shown["state"], &shown["attention"]),
            (&listed["state"], &listed["attention"])
        );
        after.as_object_mut().unwrap().shift_remove("seenRunId");
        assert_eq!(after, before, "Nothing else may change.");

        // The next result has not been seen yet.
        s.data["rooms"][0]["nativeRun"]["id"] = json!("next");
        assert_eq!(summary(&s, &s.data["rooms"][0])["seen"], false);
    }

    #[test]
    fn a_run_that_goes_on_has_no_result_to_see() {
        let (_dir, app) = studio(
            json!({"id":"run","classic":true,"mode":"discuss","status":"running",
            "pool":["codex"],"steps":[]}),
        );
        let mut s = app.lock().unwrap();
        let room = s.data["rooms"][0].clone();
        assert_eq!(
            seen(&mut s, room.clone(), &json!({"runId":"run"})),
            Err("STALE_RUN")
        );
        assert_eq!(s.data["rooms"][0], room);
    }
}
