use crate::common;
use crate::common::{Client, Server};
use mycelium_proto::link::ControlToNode;
use serde_json::{Value, json};
use uuid::Uuid;

pub(crate) const PNG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

pub(crate) async fn upload(client: &Client, conversation: Uuid, name: &str, media_type: &str, bytes: Vec<u8>) -> (u16, Value) {
    client.json(client.post(&format!("/api/v1/conversations/{conversation}/attachments")).query(&[("name", name)]).header("content-type", media_type).body(bytes)).await
}

async fn started(server: &Server) -> (common::NodeLink, Uuid) {
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("hello")).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    link.expect_prompt().await;
    link.send(mycelium_proto::link::NodeToControl::TurnEnd { conversation_id: conversation.id, seq: 1, stop_reason: "end_turn".into(), usage: None }).await;

    (link, conversation.id)
}

#[tokio::test]
async fn an_uploaded_file_is_served_back_to_its_owner_with_its_type_and_caching_headers() {
    let server = Server::start().await;
    let (_link, id) = started(&server).await;

    let (status, attachment) = upload(&server.user, id, "shot.png", "image/png", PNG.to_vec()).await;
    let sha256 = attachment["sha256"].as_str().unwrap();
    let served = server.user.get(&format!("/api/v1/attachments/{sha256}")).send().await.unwrap();

    assert_eq!((status, attachment["name"].as_str(), attachment["media_type"].as_str(), attachment["size"].as_i64()), (201, Some("shot.png"), Some("image/png"), Some(8)));
    assert_eq!(served.headers()["content-type"], "image/png");
    assert!(served.headers()["cache-control"].to_str().unwrap().contains("immutable"));
    assert_eq!(served.bytes().await.unwrap().as_ref(), PNG);
}


#[tokio::test]
async fn a_video_is_served_inline_and_answers_a_range_request_with_that_part() {
    let server = Server::start().await;
    let (_link, id) = started(&server).await;
    let (_, attachment) = upload(&server.user, id, "flicker.mp4", "video/mp4", b"0123456789".to_vec()).await;
    let sha256 = attachment["sha256"].as_str().unwrap();

    let part = server.user.get(&format!("/api/v1/attachments/{sha256}")).header("range", "bytes=2-5").send().await.unwrap();

    assert_eq!(part.status(), 206);
    assert_eq!((part.headers()["content-type"].to_str().unwrap(), part.headers()["content-disposition"].to_str().unwrap(), part.headers()["content-range"].to_str().unwrap()), ("video/mp4", "inline", "bytes 2-5/10"));
    assert_eq!(part.bytes().await.unwrap().as_ref(), b"2345");
}


#[tokio::test]
async fn asking_for_a_download_names_the_file_even_for_a_video_that_plays_inline() {
    let server = Server::start().await;
    let (_link, id) = started(&server).await;
    let (_, video) = upload(&server.user, id, "flicker.mp4", "video/mp4", b"0123456789".to_vec()).await;

    let served = server.user.get(&format!("/api/v1/attachments/{}?download=composer%20flicker.mp4", video["sha256"].as_str().unwrap())).send().await.unwrap();

    assert_eq!(served.headers()["content-disposition"], "attachment; filename*=UTF-8''composer%20flicker.mp4");
}
#[tokio::test]
async fn the_player_page_plays_a_video_and_refuses_any_other_file() {
    let server = Server::start().await;
    let (_link, id) = started(&server).await;
    let (_, video) = upload(&server.user, id, "flicker.mp4", "video/mp4", b"0123456789".to_vec()).await;
    let (_, log) = upload(&server.user, id, "console.log", "text/plain", b"log line".to_vec()).await;

    let page = server.user.get(&format!("/api/v1/attachments/{}/player", video["sha256"].as_str().unwrap())).send().await.unwrap();
    let refused = server.user.get(&format!("/api/v1/attachments/{}/player", log["sha256"].as_str().unwrap())).send().await.unwrap().status();

    assert_eq!(page.headers()["content-type"], "text/html; charset=utf-8");
    assert!(page.text().await.unwrap().contains(&format!("src=\"/api/v1/attachments/{}\"", video["sha256"].as_str().unwrap())));
    assert_eq!(refused, 400);
}
#[tokio::test]
async fn the_same_bytes_are_stored_once_however_often_they_are_uploaded() {
    let server = Server::start().await;
    let (_link, id) = started(&server).await;

    let (_, first) = upload(&server.user, id, "a.png", "image/png", PNG.to_vec()).await;
    let (_, second) = upload(&server.user, id, "copy of a.png", "image/png", PNG.to_vec()).await;
    let stored = std::fs::read_dir(server.data_dir.join("attachments")).unwrap().count();
    let rows: i64 = sqlx::query_scalar("select count(*) from attachments").fetch_one(&server.pool).await.unwrap();

    assert_eq!(first["sha256"], second["sha256"]);
    assert_eq!((stored, rows), (1, 1));
}

#[tokio::test]
async fn another_person_cannot_read_an_attachment_or_attach_it_to_their_own_message() {
    let server = Server::start().await;
    let (_link, id) = started(&server).await;
    let (_, attachment) = upload(&server.user, id, "secret.png", "image/png", PNG.to_vec()).await;
    let sha256 = attachment["sha256"].as_str().unwrap();
    let other = server.second_user("other@example.com").await;

    let read = other.get(&format!("/api/v1/attachments/{sha256}")).send().await.unwrap().status();
    let (upload_status, _) = upload(&other, id, "x.png", "image/png", PNG.to_vec()).await;
    let anonymous = server.anonymous().get(&format!("/api/v1/attachments/{sha256}")).send().await.unwrap().status();

    assert_eq!((read.as_u16(), upload_status, anonymous.as_u16()), (404, 404, 401));
}

#[tokio::test]
async fn a_file_over_the_limit_is_refused_with_what_to_do() {
    let server = Server::start().await;
    let (_link, id) = started(&server).await;

    let (status, error) = upload(&server.user, id, "big.bin", "application/octet-stream", vec![1; 20 * 1024 * 1024 + 1]).await;
    let (empty_status, _) = upload(&server.user, id, "empty.txt", "text/plain", Vec::new()).await;

    assert_eq!((status, error["error"].as_str(), error["message"].as_str()), (413, Some("attachment_too_large"), Some("The file is larger than 20 MB. Choose a smaller file.")));
    assert_eq!(empty_status, 400);
}

#[tokio::test]
async fn an_image_sent_with_a_message_is_recorded_on_the_event_and_carried_to_the_node() {
    let server = Server::start().await;
    let (mut link, id) = started(&server).await;
    let (_, attachment) = upload(&server.user, id, "shot.png", "image/png", PNG.to_vec()).await;

    let (status, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "what is this", "attachments": [attachment]}))).await;
    let sent = match link.next().await {
        ControlToNode::Prompt { attachments, text, .. } => (text, attachments),
        other => panic!("expected a prompt, got {other:?}"),
    };
    let events = server.events(id).await;
    let message = events.iter().rev().find(|event| event["kind"] == "user_message").unwrap();

    assert_eq!(status, 204);
    assert_eq!(sent.0, "what is this");
    assert_eq!((sent.1[0].name.as_str(), sent.1[0].media_type.as_str(), sent.1[0].data.as_str()), ("shot.png", "image/png", "iVBORw0KGgo="));
    assert_eq!(message["payload"]["attachments"], json!([attachment]));
}

#[tokio::test]
async fn a_message_may_be_only_attachments_and_one_that_was_never_uploaded_is_refused() {
    let server = Server::start().await;
    let (mut link, id) = started(&server).await;
    let (_, attachment) = upload(&server.user, id, "shot.png", "image/png", PNG.to_vec()).await;
    let missing = json!({"sha256": "0".repeat(64), "name": "ghost.png", "media_type": "image/png", "size": 1});

    let (sent, _) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"attachments": [attachment]}))).await;
    let (refused, error) = server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": "x", "attachments": [missing]}))).await;
    let delivered = matches!(link.next().await, ControlToNode::Prompt { attachments, .. } if attachments.len() == 1);

    assert_eq!((sent, refused, error["error"].as_str()), (204, 400, Some("attachment_missing")));
    assert!(delivered);
}

#[tokio::test]
async fn an_attachment_on_a_queued_message_waits_in_the_queue_and_arrives_with_it() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("hello")).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    link.expect_prompt().await;
    let (_, attachment) = upload(&server.user, conversation.id, "shot.png", "image/png", PNG.to_vec()).await;

    server.user.json(server.user.post(&format!("/api/v1/conversations/{}/prompt", conversation.id)).json(&json!({"text": "later", "attachments": [attachment]}))).await;
    let (_, queue) = server.user.json(server.user.get(&format!("/api/v1/conversations/{}/queue", conversation.id))).await;

    assert_eq!(queue[0]["attachments"], json!([attachment]));
}

#[tokio::test]
async fn a_queued_message_whose_attachment_is_lost_stays_queued_and_the_conversation_is_not_left_working() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("hello")).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    link.expect_prompt().await;
    let (_, attachment) = upload(&server.user, conversation.id, "shot.png", "image/png", PNG.to_vec()).await;
    server.user.json(server.user.post(&format!("/api/v1/conversations/{}/prompt", conversation.id)).json(&json!({"text": "later", "attachments": [attachment]}))).await;
    std::fs::remove_file(server.data_dir.join("attachments").join(attachment["sha256"].as_str().unwrap())).unwrap();

    link.send(mycelium_proto::link::NodeToControl::TurnEnd { conversation_id: conversation.id, seq: 3, stop_reason: "end_turn".into(), usage: None }).await;

    let user = server.user.clone();
    let id = conversation.id;
    common::eventually("the turn to end", || async {
        let (_, row) = user.json(user.get(&format!("/api/v1/conversations/{id}"))).await;

        (row["status"] == "review").then_some(())
    })
    .await;
    let (_, queue) = server.user.json(server.user.get(&format!("/api/v1/conversations/{id}/queue"))).await;

    assert_eq!(queue.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn editing_a_queued_message_keeps_its_image_and_can_swap_it() {
    let server = Server::start().await;
    let mut link = server.online_node("laptop").await;
    let conversation = server.create_conversation(link.id, Some("hello")).await;
    link.expect_start_session().await;
    link.start_session(conversation.id, "acp-1").await;
    link.expect_prompt().await;
    let (_, shot) = upload(&server.user, conversation.id, "shot.png", "image/png", PNG.to_vec()).await;
    let (_, other) = upload(&server.user, conversation.id, "other.png", "image/png", [PNG.to_vec(), vec![1]].concat()).await;
    server.user.json(server.user.post(&format!("/api/v1/conversations/{}/prompt", conversation.id)).json(&json!({"text": "later", "attachments": [shot]}))).await;
    let queue_url = format!("/api/v1/conversations/{}/queue", conversation.id);
    let (_, queue) = server.user.json(server.user.get(&queue_url)).await;
    let url = format!("{queue_url}/{}", queue[0]["id"].as_str().unwrap());

    server.user.json(server.user.patch(&url).json(&json!({"text": "later, reworded"}))).await;
    let (_, reworded) = server.user.json(server.user.get(&queue_url)).await;
    server.user.json(server.user.patch(&url).json(&json!({"attachments": [other]}))).await;
    let (_, swapped) = server.user.json(server.user.get(&queue_url)).await;

    assert_eq!((reworded[0]["text"].as_str(), &reworded[0]["attachments"]), (Some("later, reworded"), &json!([shot])));
    assert_eq!((swapped[0]["text"].as_str(), &swapped[0]["attachments"]), (Some("later, reworded"), &json!([other])));
}

#[tokio::test]
async fn images_placed_between_sentences_keep_that_order_in_the_message_and_on_the_way_to_the_node() {
    let server = Server::start().await;
    let (mut link, id) = started(&server).await;
    let (_, sheet) = upload(&server.user, id, "sheet.png", "image/png", PNG.to_vec()).await;
    let (_, phone) = upload(&server.user, id, "phone.png", "image/png", [PNG.to_vec(), vec![1]].concat()).await;
    let text = format!(
        "The sheet has no edge:\n![sheet.png](/api/v1/attachments/{})\nand on the phone the chips clip:\n![phone.png](/api/v1/attachments/{})",
        sheet["sha256"].as_str().unwrap(),
        phone["sha256"].as_str().unwrap()
    );

    server.user.json(server.user.post(&format!("/api/v1/conversations/{id}/prompt")).json(&json!({"text": text, "attachments": [phone, sheet]}))).await;
    let (sent, attachments) = match link.next().await {
        ControlToNode::Prompt { attachments, text, .. } => (text, attachments),
        other => panic!("expected a prompt, got {other:?}"),
    };
    let events = server.events(id).await;
    let message = events.iter().rev().find(|event| event["kind"] == "user_message").unwrap();
    let shas: Vec<Option<String>> = attachments.iter().map(|attachment| attachment.sha256.clone()).collect();

    assert_eq!((sent.as_str(), message["payload"]["text"].as_str().unwrap()), (text.as_str(), text.as_str()));
    assert_eq!(shas, [phone["sha256"].as_str().map(String::from), sheet["sha256"].as_str().map(String::from)]);
}

fn synthetic_h264_mp4() -> Vec<u8> {
    let path = std::env::temp_dir().join(format!("synthetic-{}.mp4", Uuid::new_v4()));
    let made = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=160x120:rate=10", "-f", "lavfi", "-i", "sine=frequency=440", "-t", "2", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(made.success());
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();

    bytes
}

fn codecs_of(webm: &[u8]) -> String {
    use std::io::Write;

    let mut probe = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "stream=codec_name", "-of", "csv=p=0", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    probe.stdin.take().unwrap().write_all(webm).unwrap();

    String::from_utf8(probe.wait_with_output().unwrap().stdout).unwrap().split_whitespace().collect::<Vec<_>>().join(",")
}

#[tokio::test]
async fn an_h264_video_is_also_served_as_a_vp9_webm_copy_that_answers_range_requests() {
    let server = Server::start().await;
    let (_link, id) = started(&server).await;
    let (_, video) = upload(&server.user, id, "clip.mp4", "video/mp4", synthetic_h264_mp4()).await;
    let sha256 = video["sha256"].as_str().unwrap();

    let copy = server.user.get(&format!("/api/v1/attachments/{sha256}/webm")).send().await.unwrap();
    let (status, media_type) = (copy.status(), copy.headers()["content-type"].to_str().unwrap().to_string());
    let bytes = copy.bytes().await.unwrap();
    let part = server.user.get(&format!("/api/v1/attachments/{sha256}/webm")).header("range", "bytes=0-3").send().await.unwrap();

    assert_eq!((status.as_u16(), media_type.as_str()), (200, "video/webm"));
    assert_eq!(codecs_of(&bytes), "vp9,opus");
    assert_eq!(part.status(), 206);
    assert_eq!(part.bytes().await.unwrap().as_ref(), &bytes[..4]);
}

#[tokio::test]
async fn a_webm_copy_without_ffmpeg_says_to_download_the_video() {
    let server = Server::start_with(|config| config.ffmpeg_binary = "/nonexistent/ffmpeg".into()).await;
    let (_link, id) = started(&server).await;
    let (_, video) = upload(&server.user, id, "clip.mp4", "video/mp4", synthetic_h264_mp4()).await;

    let (status, body) = server.user.json(server.user.get(&format!("/api/v1/attachments/{}/webm", video["sha256"].as_str().unwrap()))).await;

    assert_eq!((status, body["error"].as_str()), (503, Some("ffmpeg_unavailable")));
}

#[tokio::test]
async fn a_webm_copy_of_bytes_that_are_not_a_video_is_refused_and_leaves_nothing_behind() {
    let server = Server::start().await;
    let (_link, id) = started(&server).await;
    let (_, broken) = upload(&server.user, id, "broken.mp4", "video/mp4", b"0123456789".to_vec()).await;
    let (_, log) = upload(&server.user, id, "console.log", "text/plain", b"log line".to_vec()).await;

    let (status, body) = server.user.json(server.user.get(&format!("/api/v1/attachments/{}/webm", broken["sha256"].as_str().unwrap()))).await;
    let refused = server.user.get(&format!("/api/v1/attachments/{}/webm", log["sha256"].as_str().unwrap())).send().await.unwrap().status();
    let left = std::fs::read_dir(server.data_dir.join("attachment-webm")).map(|entries| entries.count()).unwrap_or(0);

    assert_eq!((status, body["error"].as_str()), (422, Some("video_not_converted")));
    assert_eq!((refused.as_u16(), left), (400, 0));
}
