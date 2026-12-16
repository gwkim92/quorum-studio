//! Persisted Codex threads stay resumable without occupying the user's sidebar.
use super::{Link, Result, valid_id};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::timeout;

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
                    return Ok((id, reply["model"].clone()));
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
        Ok((id.to_owned(), reply["model"].clone()))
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
