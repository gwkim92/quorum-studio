//! A writer that forgot to say whether it is done is asked once. The turn
//! sees only its own answer, in an empty folder and without any tool.
use super::*;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(120);

impl Attempt<'_> {
    pub(super) async fn with_clear_result(&self, said: String) -> Result<String> {
        if !self.write || !workflow::unclear_result(self.run, self.step, &said) {
            return Ok(said);
        }
        // If the user stops now, the answer itself is still kept.
        update(self.shared, self.id, |room| {
            interrupted::checkpoint(room, self.index, &said);
            Ok(())
        })?;
        output::partial(
            self.shared,
            self.id,
            self.index,
            "작업 결과를 확인하고 있습니다.",
        );
        let given = self.ask_result(&said).await;
        output::partial(self.shared, self.id, self.index, "");
        match given {
            Err("STOPPED") => Err("STOPPED"),
            Ok(given) => Ok(workflow::with_result(&said, &given).unwrap_or(said)),
            // The files still show whether there was an edit.
            Err(_) => Ok(said),
        }
    }

    async fn ask_result(&self, said: &str) -> Result<String> {
        let empty = tempfile::tempdir().map_err(|_| "DATA_DIR")?;
        let setting = |key: &str| self.run[key][self.agent].as_str().map(str::to_owned);
        let options = agent::Options {
            classify_only: true,
            workspace_only: true,
            isolate_gh: true,
            model: setting("preferredModels"),
            effort: setting("preferredEfforts"),
            output_schema: workflow::result_schema(self.run, self.step),
            ..Default::default()
        };
        let inputs = media::Inputs {
            dir: None,
            paths: vec![],
        };
        let mut user = self.rx.clone();
        if *user.borrow() {
            return Err("STOPPED");
        }
        let prompt = workflow::result_question(said);
        let (cancel, stop) = watch::channel(false);
        let call = agent::execute(
            self.agent,
            empty.path(),
            false,
            &prompt,
            agent::Resources {
                registered: empty.path(),
                options,
                inputs: &inputs,
                mcp: None,
                profile: self.run["profiles"][self.agent].as_str(),
            },
            stop,
            |_| {},
        );
        tokio::pin!(call);
        let reason = tokio::select! {
            biased;
            _ = user.changed() => "STOPPED",
            answer = &mut call => return answer.map(|a| a.text),
            _ = tokio::time::sleep(WAIT) => "TIMEOUT",
        };
        // Signal first, then wait until the process guard has reaped the child.
        let _ = cancel.send(true);
        let _ = call.await;
        Err(reason)
    }
}
