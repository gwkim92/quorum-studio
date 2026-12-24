use super::*;
use std::fs;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
const MP4: &[u8] = b"\0\0\0\x20ftypisom\0\0\0\0";
const IMAGE_HASH: &str = "5e328938a6935828d16004cffd4fbda91f5f.png";
const VIDEO_HASH: &str = "630f3183e547401ed97c96414c1343e7510c.mp4";

fn fixture() -> (tempfile::TempDir, Shared) {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    fs::create_dir(&project).unwrap();
    let app = Studio::open(&tmp.path().join("data"), &project, false, None).unwrap();
    let mut data = json!({"version":1,"rooms":[],"nativeProject":project});
    for id in ["room", "peer", "other"] {
        data["rooms"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":id,"name":id,"messages":[],"tasks":[]}));
    }
    app.lock().unwrap().commit(data).unwrap();
    (tmp, app)
}

#[test]
fn uploads_are_room_scoped_and_declared_mime_is_checked() {
    let (_tmp, app) = fixture();
    let data = format!("data:image/png;base64,{}", STANDARD.encode(PNG));
    let meta = upload(
        &app,
        "room",
        &json!({"dataBase64":data,"mimeType":"image/png","name":"a/b.png"}),
    )
    .unwrap();
    assert_eq!(meta["name"], "ab.png");
    assert_eq!(
        upload(
            &app,
            "room",
            &json!({"dataBase64":STANDARD.encode(PNG),"mimeType":"image/gif"})
        ),
        Err("MEDIA_FORMAT")
    );
    let body = json!({"attachments":[meta]});
    let s = app.lock().unwrap();
    let files = resolve(room(&s.data, "room").unwrap(), &body).unwrap();
    assert_eq!(
        resolve(room(&s.data, "peer").unwrap(), &body),
        Err("MEDIA_ID")
    );
    let native = native::resolve(&s.media_root(), &json!({"attachments":files})).unwrap();
    let mut msg = json!({"nativeMedia":native,"mediaMissing":true,"attachments":[{"url":"https://invalid.example/secret.png"}]});
    project_message("room", &mut msg);
    assert_eq!(msg["attachments"][0], meta);
    assert_eq!(msg["mediaMissing"], true);
    assert!(msg.get("nativeMedia").is_none());
}

#[test]
fn markdown_links_use_the_browser_digest_and_survive_project_deletion() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    let root = tmp.path().join("media");
    fs::create_dir_all(project.join("out")).unwrap();
    fs::write(project.join("out/example.png"), PNG).unwrap();
    fs::write(project.join("out/영상 1.mp4"), MP4).unwrap();
    fs::write(project.join("skip.png"), PNG).unwrap();
    let mut m = json!({"author":"codex","text":"![x](./out/example.png) [clip](<out/영상 1.mp4>) `[code](skip.png)` [hidden](../bad.png) [bad](https://invalid.example/a.png)"});
    archive(&root, &project, "room", "run", &mut m);
    assert_eq!(items(&m["nativeMedia"]).len(), 2);
    fs::remove_dir_all(project).unwrap();
    let r = json!({"id":"room","messages":[m]});
    for (name, bytes) in [(IMAGE_HASH, PNG), (VIDEO_HASH, MP4)] {
        let file = archive::lookup(&r, "run", name).unwrap();
        assert_eq!(
            native::read(&root, file["id"].as_str().unwrap()).unwrap().1,
            bytes
        );
        assert!(archive::lookup(&r, "wrong", name).is_none());
    }
}

#[test]
fn previously_migrated_files_recover_only_unambiguous_aliases() {
    let tmp = tempfile::tempdir().unwrap();
    let f = native::save(tmp.path(), PNG).unwrap();
    let url = "/api/captures/old/browser-01.png";
    let mut data = json!({"rooms":[{"id":"room","messages":[
        {"author":"claude","text":"[file](out/example.png)","runId":"run","nativeMedia":[f],
         "attachments":[{"file":IMAGE_HASH}]},
        {"text":"","nativeMedia":[f],"attachments":[{"mimeType":"image/png","url":url}]},
        {"text":"","nativeMedia":[f],"mediaMissing":true,
         "attachments":[{"name":"attachment.png","file":"one.png"},{"name":"attachment.png","file":"two.png"}]}
    ]}]});
    initialize(&mut data);
    let r = &data["rooms"][0];
    assert_eq!(
        archive::lookup(r, "run", IMAGE_HASH).unwrap()["id"],
        f["id"]
    );
    assert_eq!(r["messages"][1]["nativeMedia"][0]["capture"], url);
    assert!(by_name(r, "two.png").is_none());
}

#[test]
fn invalid_and_suffix_video_ranges() {
    let tmp = tempfile::tempdir().unwrap();
    let f = native::save(tmp.path(), MP4).unwrap();
    let id = f["id"].as_str().unwrap();
    let partial = native_reply(tmp.path(), id, "bytes=4-7").unwrap();
    assert_eq!(partial.status(), 206);
    assert_eq!(partial.headers()["content-range"], "bytes 4-7/16");
    assert_eq!(range("bytes=-4", 16), Some(12..16));
    assert_eq!(range("bytes=9-", 16), Some(9..16));
    assert_eq!(range("bytes=6-100", 16), Some(6..16));
    for bad in [
        "bytes=16-",
        "bytes=4-3",
        "bytes=-0",
        "bytes=2-3,5-6",
        "bytes=+2-3",
    ] {
        let response = native_reply(tmp.path(), id, bad).unwrap();
        assert_eq!(response.status(), 416);
        assert_eq!(response.headers()["content-range"], "bytes */16");
    }
}

#[test]
fn session_files_are_immutable_verified_and_private_to_the_two_parties() {
    let (tmp, app) = fixture();
    let source = tmp.path().join("project/report.txt");
    fs::write(&source, b"report").unwrap();
    let body =
        json!({"action":"send","to":"peer","kind":"result","text":"result","paths":"report.txt"});
    let sent = mail::action(&app, "room", &body).unwrap();
    fs::write(&source, b"edited").unwrap();
    let inbox = mail::view(&app, "peer", false).unwrap();
    let thread = &inbox["threads"][0];
    assert_eq!(thread["unread"], "peer");
    let p = &thread["posts"][0];
    let id = p["files"][0]["id"].as_str().unwrap();
    let route = format!("mail/{id}");
    assert_eq!(
        files::download(&app, "peer", &route, "", "")
            .unwrap()
            .1
            .prefix,
        b"report"
    );
    assert!(files::download(&app, "other", &route, "", "").is_err());
    assert!(
        mail::view(&app, "other", false).unwrap()["threads"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    mail::action(
        &app,
        "peer",
        &json!({"action":"read","id":sent["id"],"postId":p["id"]}),
    )
    .unwrap();
    let reply = mail::action(
        &app,
        "peer",
        &json!({"action":"send","id":sent["id"],"rev":sent["rev"],"kind":"reply","text":"ok"}),
    )
    .unwrap();
    assert_eq!(
        mail::action(
            &app,
            "room",
            &json!({"action":"close","id":sent["id"],"rev":sent["rev"]})
        ),
        Err("STALE_RUN")
    );
    let closed = mail::action(
        &app,
        "room",
        &json!({"action":"close","id":sent["id"],"rev":reply["rev"]}),
    )
    .unwrap();
    assert_eq!(closed["state"], "closed");
    fs::write(
        tmp.path().join("data/native-session-files").join(id),
        b"change",
    )
    .unwrap();
    assert!(files::download(&app, "peer", &route, "", "").is_err());
}

#[test]
fn mail_rejects_secret_hidden_and_linked_paths() {
    let (tmp, app) = fixture();
    fs::write(tmp.path().join("project/credentials.json"), b"private").unwrap();
    fs::write(tmp.path().join("outside"), b"outside").unwrap();
    std::os::unix::fs::symlink(tmp.path().join("outside"), tmp.path().join("project/link"))
        .unwrap();
    for path in [
        "credentials.json",
        "../outside",
        "link",
        "/abs",
        ".git/config",
    ] {
        assert!(
            mail::action(
                &app,
                "room",
                &json!({"action":"send","kind":"result","to":"peer","text":"test","paths":[path]})
            )
            .is_err()
        );
    }
    assert!(
        mail::action(
            &app,
            "room",
            &json!({"action":"send","kind":"question","to":"peer","text":"token = invalid-test"})
        )
        .is_err()
    );
    assert_eq!(
        mail::view(&app, "peer", false).unwrap()["threads"],
        json!([])
    );
}

#[test]
fn room_local_save_detects_cross_room_mail_and_recovers_legacy_posts() {
    let (_tmp, app) = fixture();
    let mut s = app.lock().unwrap();
    let draft = s.draft_room("room").unwrap();
    assert!(!needs_settlement(&s.data, &draft));
    s.data["sessionThreads"] = json!([{"id":"t","state":"running"}]);
    assert!(needs_settlement(&s.data, &draft));
    s.data["sessionThreads"] = json!([]);
    s.data["rooms"][1]["messages"] = json!([{"author":"mail", "id":"m", "text":"new post",
        "mail":{"id":"p","from":"peer","to":"room","kind":"request"}}]);
    assert!(needs_settlement(&s.data, &draft));
    s.commit_room("room", draft).unwrap();
    assert_eq!(s.data["rooms"][1]["messages"][0]["nativeThreaded"], true);
    assert_eq!(s.data["sessionThreads"][0]["posts"][0]["id"], "p");
    let mut next = s.draft_room("room").unwrap();
    next["messages"] = s.data["rooms"][1]["messages"].clone();
    next["messages"][0]["nativeThreaded"] = json!(false);
    assert!(needs_settlement(&s.data, &next));
}

#[tokio::test]
async fn an_answer_to_another_session_leaves_the_open_run_in_sight() {
    let (_tmp, app) = fixture();
    {
        let mut s = app.lock().unwrap();
        let mut data = s.data.clone();
        find(&mut data, "room").unwrap()["nativeRun"] = json!({"id":"work","batch":"work",
            "classic":true,"mode":"work","write":true,"status":"failed","error":"REVIEW_BLOCKED",
            "steps":[{"stepId":"edit","role":"work","agent":"codex","write":true,"status":"done"},
                {"stepId":"review","role":"review","agent":"claude","status":"failed",
                 "error":"REVIEW_BLOCKED","dependsOn":["edit"]}]});
        s.commit(data).unwrap();
    }
    let before = super::super::rooms::view(&app.lock().unwrap(), "room").unwrap();
    let ask = json!({"action":"send","to":"room","kind":"question","text":"할인은 어디에 적용합니까?",
        "requestReply":true});
    mail::action(&app, "peer", &ask).unwrap();

    // No CLI answers here. The driver had no turn on this thread yet.
    let mut s = app.lock().unwrap();
    let driver = s.active.remove("room").unwrap();
    driver.stop.send_replace(true);
    let mut data = s.data.clone();
    let room = find(&mut data, "room").unwrap();
    assert_eq!(room["nativeRun"]["mode"], "discuss");
    room["nativeRun"]["status"] = json!("done");
    s.commit(data).unwrap();
    let after = super::super::rooms::view(&s, "room").unwrap();
    assert_eq!(after["openRun"]["id"], "work");
    assert_eq!(after["state"], before["state"]);
    assert_eq!(after["openRun"]["outcome"], before["run"]["outcome"]);
}

#[test]
fn mail_settles_only_the_approved_batch_once() {
    let mut data = json!({"rooms":[{"id":"room","messages":[]},{"id":"peer","messages":[
        {"author":"codex","text":"expected","nativeBatch":"selected"},
        {"author":"codex","text":"unrelated","nativeBatch":"other"}
    ],"nativeRun":{"id":"run","batch":"selected","stage":"queued","status":"running"}}],
        "sessionThreads":[{"id":"t","rev":"v","parties":["room","peer"],"turn":"peer","state":"running","nativeClaim":true,
        "posts":[{"from":"room","kind":"question","id":"q","text":"q"}],"calls":[{"mode":"discuss"}]}]});
    settle(&mut data);
    assert_eq!(data["rooms"][1]["nativeRun"]["mailId"], "t");
    assert_eq!(remove(&mut data, "room"), Err("BUSY"));
    data["rooms"][1]["nativeRun"]["status"] = json!("done");
    settle(&mut data);
    settle(&mut data);
    let t = &data["sessionThreads"][0];
    assert_eq!(items(&t["posts"]).len(), 2);
    assert_eq!(t["posts"][1]["text"], "expected");
    assert_eq!(t["unread"], "room");
}

#[test]
fn archived_mail_import_uses_sibling_snapshots_and_verifies_digest() {
    use sha2::{Digest, Sha256};
    let tmp = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4().to_string();
    let bad = Uuid::new_v4().to_string();
    let thread = Uuid::new_v4().to_string();
    let folder = tmp.path().join("session-files").join(&thread);
    for key in [&id, &bad] {
        fs::create_dir_all(folder.join(key)).unwrap();
        fs::write(folder.join(key).join("proof.png"), PNG).unwrap();
    }
    let hash = format!("{:x}", Sha256::digest(PNG));
    let mut data = json!({"rooms":[],"sessionThreads":[{"id":thread,"state":"running","posts":[{"files":[
        {"id":id,"thread":thread,"path":"out/proof.png","bytes":PNG.len(),"sha256":hash},
        {"id":bad,"thread":thread,"path":"out/proof.png","bytes":PNG.len(),"sha256":"wrong"}
    ]}]}]});
    let file = tmp.path().join("local/native-rooms.json");
    import(&mut data, &tmp.path().join("rooms.json"), &file).unwrap();
    let t = &data["sessionThreads"][0];
    assert_eq!(t["state"], "blocked");
    let files = &t["posts"][0]["files"];
    assert_eq!(files[0]["mediaMissing"], false);
    assert_eq!(files[0]["mime"], "image/png");
    assert_eq!(files[1]["mediaMissing"], true);
    assert_eq!(
        fs::read(file.with_file_name("native-session-files").join(&id)).unwrap(),
        PNG
    );
    assert!(
        !file
            .with_file_name("native-session-files")
            .join(&bad)
            .exists()
    );
}

#[test]
fn one_shot_permission_expires_on_session_change_without_invoking_a_provider() {
    let (_tmp, app) = fixture();
    let grant = json!({"action":"arm","from":"room"});
    mail::action(&app, "peer", &grant).unwrap();
    assert_eq!(
        mail::view(&app, "peer", false).unwrap()["auto"]["from"],
        "room"
    );
    assert!(mail::view(&app, "other", false).unwrap()["auto"].is_null());
    {
        let mut s = app.lock().unwrap();
        let mut data = s.data.clone();
        find(&mut data, "peer").unwrap()["nativeRun"] = json!({"id":"rerouted"});
        s.commit(data).unwrap();
    }
    assert!(mail::view(&app, "peer", false).unwrap()["auto"].is_null());
    mail::action(&app, "peer", &grant).unwrap();
    mail::action(&app, "peer", &json!({"action":"arm","from":null})).unwrap();
    assert!(mail::view(&app, "peer", false).unwrap()["auto"].is_null());
}

#[tokio::test]
async fn response_reads_only_the_requested_file_blocks() {
    let tmp = tempfile::tempdir().unwrap();
    let mut bytes = MP4.to_vec();
    bytes.resize(BLOCK + 36, 7);
    let f = native::save(tmp.path(), &bytes).unwrap();
    let id = f["id"].as_str().unwrap();
    let response = native_reply(tmp.path(), id, "bytes=8-").unwrap();
    let mut body = response.into_body();
    let first = body.frame().await.unwrap().unwrap().into_data().unwrap();
    assert_eq!(first.len(), BLOCK);
    assert_eq!(&first[..], &bytes[8..8 + BLOCK]);
    let second = body.frame().await.unwrap().unwrap().into_data().unwrap();
    assert_eq!(&second[..], &bytes[8 + BLOCK..]);
    assert!(body.frame().await.is_none());
}
