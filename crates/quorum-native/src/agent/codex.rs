//! Persisted Codex threads stay resumable without occupying the user's sidebar.
use super::{Link, Result, valid_id};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::timeout;

/// The id of a message into a running turn. Nothing waits for its reply: a
/// version without such messages goes on as before.
pub(super) const TOLD: u32 = 12;

fn persisted(thread: &Value) -> bool {
    thread["ephemeral"] != true
        && (thread["createdAt"].as_u64().is_some_and(|n| n > 0)
            || thread["path"]
                .as_str()
                .is_some_and(|p| !p.trim().is_empty()))
}

fn quorum_origin(thread: &Value, id: &str) -> bool {
    thread["id"] == id && thread["originator"] == "quorum" && thread["ephemeral"] != true
}

impl Link {
    /// Codex tells the agent only that the user has rejected a request. Put the
    /// reason of the host behind that, while the turn still waits for the
    /// answer. The agent can then act on it at once.
    pub(super) async fn explain(&mut self, params: &Value, reason: String) -> Result<()> {
        let [Some(thread), Some(turn)] =
            ["threadId", "turnId"].map(|key| params[key].as_str().map(str::to_owned))
        else {
            return Ok(());
        };
        // An agent often repeats a refused request.
        let told = (thread, reason);
        if self.told.contains(&told) {
            return Ok(());
        }
        let input = json!([{"type":"text","text":told.1}]);
        let params = json!({"threadId":told.0,"expectedTurnId":turn,"input":input});
        self.told.push(told);
        self.send(json!({"id":TOLD,"method":"turn/steer","params":params}))
            .await
    }

    // Before host ownership was recorded, Codex itself recorded which
    // client created each thread. Never inspect or restore a manual import.
    async fn verify_archive_owner(&mut self, id: &str) -> Result<()> {
        if self.options.resume_owned {
            return Ok(());
        }
        if self.options.resume_legacy {
            let metadata = self
                .rpc(
                    9,
                    "thread/read",
                    json!({"threadId":id,"includeTurns":false}),
                )
                .await?;
            if quorum_origin(&metadata["thread"], id) {
                return Ok(());
            }
        }
        Err("THREAD_ARCHIVED")
    }

    async fn resume_codex(&mut self, id: &str, mut params: Value) -> Result<Value> {
        params["threadId"] = json!(id);
        params["excludeTurns"] = json!(true);
        match self.rpc(2, "thread/resume", params.clone()).await {
            Err("THREAD_ARCHIVED") => {
                self.verify_archive_owner(id).await?;
                // The known host thread may already have moved by the time
                // cancellation interrupts the unarchive response.
                self.codex_archive = Some(id.to_owned());
                let restored = self
                    .rpc(4, "thread/unarchive", json!({"threadId":id}))
                    .await;
                match restored {
                    Ok(reply)
                        if reply.is_object()
                            && reply["thread"].get("id").is_none_or(|v| v == id) => {}
                    other => {
                        self.codex_archive = None;
                        return Err(other.err().unwrap_or("INVALID_RESPONSE"));
                    }
                }
                self.rpc(5, "thread/resume", params).await
            }
            result => result,
        }
    }

    pub(super) async fn codex_thread(&mut self, mut params: Value) -> Result<(String, Value)> {
        let mut start_id = 2;
        if let Some(id) = self.options.resume.clone() {
            match self.resume_codex(&id, params.clone()).await {
                Ok(reply) => {
                    let thread = &reply["thread"];
                    if thread["id"] != id {
                        return Err("INVALID_RESPONSE");
                    }
                    if (self.options.resume_owned && persisted(thread))
                        || (self.options.resume_legacy && quorum_origin(thread, &id))
                    {
                        self.codex_archive = Some(id.clone());
                    }
                    return Ok((id, reply));
                }
                Err("SESSION_UNAVAILABLE") => {
                    // Distinct from the final archive of a replacement thread.
                    self.archive_codex_thread(8).await;
                    start_id = 6;
                }
                Err("THREAD_ARCHIVED") => return Err("SESSION_UNAVAILABLE"),
                Err(reason) => return Err(reason),
            }
        }

        params["ephemeral"] = json!(!self.options.persist);
        let reply = self.rpc(start_id, "thread/start", params).await?;
        let thread = &reply["thread"];
        let id = thread["id"]
            .as_str()
            .filter(|id| valid_id(id))
            .ok_or("INVALID_RESPONSE")?;
        // A fallback may create a host thread, but must never reclassify
        // the imported session that could not be resumed.
        if self.options.resume.as_deref() == Some(id) {
            return Err("INVALID_RESPONSE");
        }
        if self.options.persist && persisted(thread) {
            self.codex_archive = Some(id.to_owned());
        }
        Ok((id.to_owned(), reply))
    }

    // Also runs after cancellation and timeout. Consume raw replies only:
    // the turn is over, so a late request cannot grant tools or prompt the user.
    pub(super) async fn archive_codex_thread(&mut self, request_id: u32) {
        let Some(id) = self.codex_archive.take() else {
            return;
        };
        let _ = timeout(Duration::from_secs(1), async {
            let request =
                json!({"id":request_id,"method":"thread/archive","params":{"threadId":id}});
            self.send(request).await?;
            loop {
                let row = self.read_message().await?;
                if row["id"] == request_id && row.get("method").is_none() {
                    return Ok::<(), &'static str>(());
                }
            }
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Options,
        transport_tests::{codex_turn, scripted_with_options},
    };
    use super::*;
    use crate::studio::classic::integrations::Gate;
    use std::path::Path;

    #[tokio::test]
    async fn the_agent_hears_why_the_host_refused_and_can_correct_its_request() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let gate = Gate::test_asking(&root);
        let (real, link) = (root.join("other"), root.join("link"));
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let ask = |id: u32, place: &Path| {
            json!({"method":"item/commandExecution/requestApproval","id":id,"params":{
                "threadId":"t1","turnId":"now","command":"sh build.sh",
                "additionalPermissions":{"fileSystem":{"write":[place]}}}})
        };
        let rows = [ask(90, &link), ask(91, &link), ask(92, &real)];
        // Later stages wait only for what nobody has decided in the end.
        for (count, decision, expected) in [
            (2, None, Err("PERMISSION_REQUIRED")),
            (3, Some("accept"), Ok("reported")),
            (3, Some("decline"), Ok("reported")),
        ] {
            let options = Options {
                gate: Some(gate.clone()),
                stop_after_refusal: true,
                ..Options::default()
            };
            let rows: Vec<&Value> = rows[..count].iter().collect();
            let script = codex_turn(&rows, "reported");
            let turn = scripted_with_options("codex", true, &script, options);
            let ((answer, requests, _), ()) = tokio::join!(turn, async {
                if let Some(decision) = decision {
                    let card = gate.test_card().await;
                    let allow = decision == "accept";
                    gate.test_answer(&card, allow, false).unwrap();
                }
            });
            assert_eq!(answer.as_deref().map_err(|code| *code), expected);
            // One message for both refusals, and it comes before the first one.
            assert_eq!(requests[1]["method"], "turn/steer");
            let told = &requests[1]["params"];
            assert_eq!(
                (&told["threadId"], &told["expectedTurnId"]),
                (&json!("t1"), &json!("now"))
            );
            let text = told["input"][0]["text"].as_str().unwrap();
            assert!(text.contains(real.to_str().unwrap()), "{text}");
            assert!(text.contains("실제 위치로 다시 요청하세요"), "{text}");
            let heard = requests[2..]
                .iter()
                .map(|row| row["result"]["decision"].as_str());
            let refused = [Some("decline"), Some("decline")];
            let wanted: Vec<_> = refused.into_iter().chain(decision.map(Some)).collect();
            assert_eq!(heard.collect::<Vec<_>>(), wanted);
        }
    }
}
