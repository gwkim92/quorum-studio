//! Messages of the host into a running Codex turn.
use super::{Link, Result};
use serde_json::{Value, json};

/// The id of a message into a running turn. Nothing waits for its reply: a
/// version without such messages goes on as before.
pub(super) const TOLD: u32 = 12;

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
                "threadId":"t1","turnId":"now","command":"sh build.sh","cwd":root.join("primary"),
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
