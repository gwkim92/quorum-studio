use super::*;
use serde_json::json;

const EMPTY_SHA: &str = "d95efd41054c1abdd22672f79991119d196d74ff1bf45bbf1e2838753e2df8e5";

fn backup() -> Value {
    json!({
        "backupVersion": 1, "createdAt": "2026-12-14T01:02:03.456Z",
        "data": {"version": 1, "rooms": []}, "sha256": EMPTY_SHA
    })
}

#[test]
fn valid_backup_preserves_envelope_and_rechecks_checksum() {
    let mut value = backup();
    assert_eq!(validate_backup(&value.to_string()).unwrap(), value);
    value["data"]["extra"] = json!("new field");
    assert_eq!(
        validate_backup(&value.to_string()).unwrap_err(),
        "backup checksum mismatch"
    );
}

#[test]
fn rooms_checksum_ignores_only_top_level_checksum() {
    let text = r#"{
        "version": 1.0,
        "checksum": "6e9862cb30a7946dde96694b87f936375d3ea9346bc779d42c89bef67f26145d",
        "rooms": [],
        "metadata": {"name":"쿠우룸🚀","9":"nine","count":-0.0,"ratio":1e-6,"0":"zero","max":1e21,"checksum":"nested"}
    }"#;
    let validated = validate_store(text).unwrap();
    assert_eq!(validated["metadata"]["name"], "쿠우룸🚀");
    assert!(validate_store(&stringify(&validated)).is_ok());
    assert!(validate_store(&text.replace("nested", "changed")).is_err());
    assert!(validate_store(&text.replace("쿠우룸", "Quorum")).is_err());
}

#[test]
fn js_key_order_numbers_and_escapes() {
    let value = parse(r#"{"n":[-0,0.000001,1e-7,1e20,1e21,9007199254740993],"12":0,"10":0,"01":0,"+1":0,"4294967295":0,"4294967294":0,"0":0,"q":"\t\n\u000b\\\"/한글"}"#).unwrap();
    assert_eq!(
        stringify(&value),
        r#"{"0":0,"10":0,"12":0,"4294967294":0,"n":[0,0.000001,1e-7,100000000000000000000,1e+21,9007199254740992],"01":0,"+1":0,"4294967295":0,"q":"\t\n\u000b\\\"/한글"}"#
    );
}

#[test]
fn rejects_wrong_versions_dates_and_missing_checksums() {
    for (field, invalid) in [
        ("backupVersion", json!(2)),
        ("backupVersion", json!("1")),
        ("createdAt", json!("2025-02-29T05:01:00Z")),
        ("createdAt", json!("not-a-date")),
        ("createdAt", json!(null)),
        ("sha256", json!(null)),
    ] {
        let mut value = backup();
        value[field] = invalid;
        assert!(validate_backup(&value.to_string()).is_err());
    }
    for bad in [
        json!({"version": 1, "rooms": []}),
        json!({"version": 2, "rooms": [], "checksum": EMPTY_SHA}),
        json!({"rooms": []}),
        json!({"version": 1, "rooms": null}),
        json!([{}]),
    ] {
        assert!(validate_store(&bad.to_string()).is_err());
    }
    let mut old = backup();
    old["data"].as_object_mut().unwrap().shift_remove("version");
    old["sha256"] = json!(js_json::checksum(&old["data"], false));
    assert!(validate_backup(&old.to_string()).is_err());
}

#[test]
fn validates_room_and_task_shapes_even_with_a_matching_checksum() {
    let task = json!({"id": "task1", "messages": [{"text":"답"}]});
    let room = json!({
        "id": "room1", "name": "방", "messages": [{"text": ""}], "sessions": {},
        "tasks": [task], "history": [{"id":"step1"}], "extra": {"unknown": true}
    });
    let check = |rooms: Value| {
        let mut store = json!({"version": 1, "rooms": rooms});
        store["checksum"] = json!(js_json::checksum(&store, true));
        validate_store(&store.to_string())
    };
    assert!(check(json!([room])).is_ok());
    assert!(check(json!([room, room])).is_err());
    for (field, bad) in [
        ("id", json!("")),
        ("name", json!(null)),
        ("messages", json!([{"text":1}])),
        ("sessions", json!([])),
        ("history", json!([{"id":"run"},{"id":"run"}])),
        ("tasks", json!([task, task])),
        ("tasks", json!([{"id":"t","messages":[null]}])),
        ("tasks", json!([{"id":"t"}])),
    ] {
        let mut invalid = room.clone();
        invalid[field] = bad;
        assert!(
            check(json!([invalid])).is_err(),
            "invalid {field} was accepted"
        );
    }
}

#[test]
fn parse_errors_do_not_repeat_input() {
    let broken = r#"{"name":"PRIVATE_TEXT",unexpected}"#;
    assert_eq!(validate_backup(broken).unwrap_err(), "invalid storage JSON");
    assert_eq!(validate_store(broken).unwrap_err(), "invalid storage JSON");
}
