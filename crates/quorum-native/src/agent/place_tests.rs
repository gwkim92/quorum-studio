//! A card names places, and the person decides about these. Codex hears only
//! yes or no and then opens the names of its own request. These checks look at
//! what Codex hears once such a name has begun to lead somewhere else.
use super::{Options, transport_tests::codex_turn, transport_tests::scripted_with_options};
use crate::studio::classic::integrations::Gate;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

const COMMAND: &str = "sh build.sh";

struct Desk {
    _dir: tempfile::TempDir,
    root: PathBuf,
    gate: Gate,
}

impl Desk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let gate = Gate::test_asking(&root);
        for name in ["plans/deep", "other/deep", "primary/dist", "primary/web"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::create_dir(gate.test_records().join("deep")).unwrap();
        Self {
            _dir: dir,
            root,
            gate,
        }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// Two places to which a name could lead later: a usual folder, and one
    /// that no command may open.
    fn elsewhere(&self) -> [PathBuf; 2] {
        [self.at("other"), self.gate.test_records()]
    }

    /// Put a link in the place of a folder, and later the folder back.
    fn exchange(&self, name: &str, target: &Path) {
        fs::rename(self.at(name), self.at("aside")).unwrap();
        symlink(target, self.at(name)).unwrap();
    }
    fn restore(&self, name: &str) {
        fs::remove_file(self.at(name)).unwrap();
        fs::rename(self.at("aside"), self.at(name)).unwrap();
    }

    /// One turn that asks to run the command in this folder and to write in
    /// this place. Returns what Codex hears.
    async fn turn(&self, gate: &Gate, folder: &Path, place: Option<&Path>) -> Option<Value> {
        let access = place.map(|place| json!({"fileSystem":{"write":[place]}}));
        let ask = json!({"method":"item/commandExecution/requestApproval","id":90,"params":{
            "threadId":"t1","command":COMMAND,"cwd":folder,"additionalPermissions":access}});
        let options = Options {
            gate: Some(gate.clone()),
            records: Some(gate.test_records()),
            ..Options::default()
        };
        let script = codex_turn(&[&ask], "reported");
        let (_, requests, _) = scripted_with_options("codex", true, &script, options).await;
        let reply = requests.iter().find(|row| row["id"] == 90)?;
        Some(reply["result"]["decision"].clone())
    }

    /// The same for a request that gets no card.
    async fn silent(&self, folder: &Path, place: Option<&Path>) -> Value {
        self.turn(&self.gate, folder, place).await.unwrap()
    }

    /// The same for a request with one card. The person says yes, and before
    /// that something can happen.
    async fn answered(
        &self,
        folder: &Path,
        place: Option<&Path>,
        remember: bool,
        meanwhile: impl FnOnce(),
    ) -> (Value, Value) {
        let (heard, card) = tokio::join!(self.turn(&self.gate, folder, place), async {
            let card = self.gate.test_card().await;
            meanwhile();
            self.gate.test_answer(&card, true, remember).unwrap();
            card
        });
        (heard.unwrap(), card)
    }

    /// Let the request of a turn wait until its time is over and go on.
    async fn unanswered(&mut self, place: &Path) {
        let gate = self.gate.test_unattended();
        let heard = self.turn(&gate, &self.at("primary"), Some(place)).await;
        assert_eq!(heard, None);
        self.gate = self.gate.test_retry();
    }

    fn last_refusal(&self) -> Value {
        let rows = self.gate.test_step()["refusals"].take();
        rows.as_array().unwrap().last().unwrap().clone()
    }
}

#[tokio::test]
async fn a_request_through_a_link_gets_no_card() {
    let mut desk = Desk::new();
    let project = desk.at("primary");
    let [other, hidden] = desk.elsewhere();
    for (target, reason) in [(&other, "linked"), (&hidden, "hidden")] {
        let link = project.join(reason);
        symlink(target, &link).unwrap();
        for name in [link.clone(), link.join("deep"), link.join("new")] {
            assert_eq!(desk.silent(&project, Some(&name)).await, "decline");
            let refused = desk.last_refusal();
            assert_eq!(refused["reason"], reason, "{name:?}");
            // The agent can ask for the real place, unless it is a hidden one.
            let real = target.to_str().unwrap();
            let told = refused["request"].as_str().unwrap().contains(real);
            assert_eq!(told, reason == "linked", "{refused}");
        }
    }
    assert_eq!(desk.gate.test_step()["refusals"][0]["kind"], "shell");
    desk.gate = desk.gate.test_retry();
    let notes = desk.gate.test_notes((false, false));
    assert!(notes.contains("실제 위치로 다시 요청하세요"), "{notes}");
}

#[tokio::test]
async fn a_place_that_leads_elsewhere_by_the_time_of_the_answer_is_refused() {
    let desk = Desk::new();
    let project = desk.at("primary");
    // The place itself, a folder above it, and one that the room could keep.
    for (place, moved) in [
        ("plans", "plans"),
        ("plans/deep", "plans"),
        ("plans/deep/new", "plans"),
        ("primary/dist", "primary/dist"),
    ] {
        let name = desk.at(place);
        let kept = moved == "primary/dist";
        for target in desk.elsewhere() {
            let swap = || desk.exchange(moved, &target);
            let (heard, card) = desk.answered(&project, Some(&name), kept, swap).await;
            assert_eq!(card["rememberable"], kept, "{card}");
            assert_eq!(heard, "decline", "{name:?} to {target:?}");
            let refused = desk.last_refusal();
            assert_eq!(refused["reason"], "moved");
            // The other end of the link was on no card.
            let real = target.to_str().unwrap();
            assert!(!refused["request"].as_str().unwrap().contains(real));
            desk.restore(moved);
            // The yes is not kept for later, neither for one time nor for all.
            assert_eq!(desk.gate.test_kept(), json!([]));
            let (heard, _) = desk.answered(&project, Some(&name), false, || {}).await;
            assert_eq!(heard, "accept");
        }
    }
}

#[tokio::test]
async fn a_command_whose_folder_leads_elsewhere_is_refused() {
    let desk = Desk::new();
    for (folder, target) in [
        ("primary/web", "primary/dist"),
        ("primary/web", "other"),
        ("primary", "other"),
    ] {
        let named = desk.at(folder);
        let swap = || desk.exchange(folder, &desk.at(target));
        let (heard, _) = desk.answered(&named, None, false, swap).await;
        assert_eq!(heard, "decline", "{folder} to {target}");
        assert_eq!(desk.last_refusal()["reason"], "moved");
        desk.restore(folder);
        let (heard, _) = desk.answered(&named, None, false, || {}).await;
        assert_eq!(heard, "accept", "{folder}");
    }
}

#[tokio::test]
async fn an_answer_on_the_second_card_holds_for_the_places_on_that_card() {
    for hidden in [false, true] {
        let mut desk = Desk::new();
        let project = desk.at("primary");
        let place = desk.at("plans/deep");
        let target = desk.elsewhere()[usize::from(hidden)].clone();
        let told = |desk: &Desk| desk.gate.test_notes((false, false));

        // Moved while the second card is open.
        desk.unanswered(&place).await;
        let swap = || desk.exchange("plans", &target);
        let card = desk.gate.test_offer(swap).await.unwrap();
        assert_eq!(card["access"], json!([{"kind":"write","text":place}]));
        assert!(told(&desk).contains("그사이 바뀌었거나"));
        assert_eq!(desk.silent(&project, Some(&place)).await, "decline");
        desk.restore("plans");
        let (heard, _) = desk.answered(&project, Some(&place), false, || {}).await;
        assert_eq!(heard, "accept");

        // Moved before it. Also a link to a missing place gets no second card.
        for target in [target.clone(), desk.at("missing")] {
            desk.unanswered(&place).await;
            desk.exchange("plans", &target);
            let card = desk.gate.test_offer(|| {}).await;
            assert_eq!(card, None, "{target:?}");
            assert!(told(&desk).contains("그사이 바뀌었거나"));
            desk.restore("plans");
            let (heard, _) = desk.answered(&project, Some(&place), false, || {}).await;
            assert_eq!(heard, "accept");
        }

        // Moved between the second card and the repeated command. The answer
        // stays with the place that it was given for.
        desk.unanswered(&place).await;
        assert!(desk.gate.test_offer(|| {}).await.is_some());
        desk.exchange("plans", &target);
        assert_eq!(desk.silent(&project, Some(&place)).await, "decline");
        desk.restore("plans");
        assert_eq!(desk.silent(&project, Some(&place)).await, "accept");
        assert!(told(&desk).contains("이번 실행에 적용했습니다"));
    }
}

#[tokio::test]
async fn a_permission_kept_for_the_room_holds_for_its_place() {
    let desk = Desk::new();
    let project = desk.at("primary");
    let place = desk.at("primary/dist");
    let (heard, _) = desk.answered(&project, Some(&place), true, || {}).await;
    assert_eq!(heard, "accept");
    assert_eq!(desk.silent(&project, Some(&place)).await, "accept");
    for target in desk.elsewhere() {
        desk.exchange("primary/dist", &target);
        assert_eq!(desk.silent(&project, Some(&place)).await, "decline");
        desk.restore("primary/dist");
    }
    assert_eq!(desk.silent(&project, Some(&place)).await, "accept");
}

#[tokio::test]
async fn an_unchanged_request_needs_one_card_in_every_attempt() {
    // macOS keeps the first two behind links of its own.
    let short = tempfile::tempdir_in("/tmp").unwrap();
    let long = tempfile::tempdir_in("/var/tmp").unwrap();
    let mut desk = Desk::new();
    let project = desk.at("primary");
    let places = [short.path(), long.path(), &desk.at("plans/deep/new")].map(Path::to_owned);
    for place in places {
        let (heard, card) = desk.answered(&project, Some(&place), false, || {}).await;
        assert_eq!(heard, "accept", "{place:?}");
        let named = json!([{"kind":"write","text":place}]);
        assert_eq!((&card["tool"], &card["access"]), (&json!(COMMAND), &named));

        desk.unanswered(&place).await;
        let again = desk.gate.test_offer(|| {}).await.unwrap();
        assert_eq!(
            (&again["tool"], &again["access"]),
            (&json!(COMMAND), &named)
        );
        assert_eq!(desk.silent(&project, Some(&place)).await, "accept");
    }
}
