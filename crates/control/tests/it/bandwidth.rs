use crate::common::{NodeLink, Server};
use crate::watches::begun;
use mycelium_proto::link::NodeToControl;
use serde_json::{Value, json};
use futures_util::StreamExt;
use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;
use uuid::Uuid;

const SIDEBAR_CONVERSATIONS: i32 = 400;
const TURNS_IN_A_LONG_CONVERSATION: i64 = 40;
const QUEUED_PROMPTS: i32 = 20;

struct Measured {
    wire: usize,
    raw: usize,
}

async fn measure(server: &Server, path: &str) -> Measured {
    let http = reqwest::Client::new();
    let url = format!("{}{path}", server.base);
    let compressed = http.get(&url).header("cookie", &server.user.cookie).header("accept-encoding", "gzip").send().await.unwrap();

    assert!(compressed.status().is_success() || compressed.status().as_u16() == 404, "{path}: {}", compressed.status());

    let wire = compressed.bytes().await.unwrap().len();
    let plain = http.get(&url).header("cookie", &server.user.cookie).send().await.unwrap();
    let raw = plain.bytes().await.unwrap().len();

    Measured { wire, raw }
}

fn prose(words: usize, seed: usize) -> String {
    const COMMON: [&str; 24] = ["the", "a", "to", "of", "and", "in", "is", "it", "that", "for", "on", "with", "this", "as", "be", "now", "so", "not", "are", "we", "file", "test", "route", "build"];
    const SYLLABLES: [&str; 32] = ["con", "ver", "sa", "tion", "re", "port", "ing", "mod", "ule", "pro", "ces", "sed", "in", "dex", "pa", "ge", "load", "er", "ser", "vice", "han", "dle", "ma", "nag", "ed", "cli", "ent", "sync", "que", "ry", "lim", "it"];
    let mut state = (seed as u64).wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    let mut next = move || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 33) as usize
    };

    (0..words)
        .map(|_| match next() % 3 {
            0 => COMMON[next() % COMMON.len()].to_string(),
            _ => (0..2 + next() % 3).map(|_| SYLLABLES[next() % SYLLABLES.len()]).collect::<String>(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn tool_output(lines: usize, seed: usize) -> String {
    (0..lines).map(|line| format!("crates/control/src/module_{}.rs:{}: {}", (line + seed) % 37, line * 3 + 1, prose(9, seed * 1000 + line))).collect::<Vec<_>>().join("\n")
}

async fn play_turn(link: &mut NodeLink, conversation: Uuid, mut seq: i64) -> i64 {
    let mut send = async |link: &mut NodeLink, seq: &mut i64, update: Value| {
        link.send(NodeToControl::AcpUpdate { conversation_id: conversation, seq: *seq, update }).await;
        *seq += 1;
    };

    for chunk in 0..3 {
        send(link, &mut seq, json!({"update": {"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": prose(30, conversation.as_u128() as usize % 997 * 31 + chunk)}}})).await;
    }

    for tool in 0..8 {
        let id = format!("toolu_{conversation}_{seq}_{tool}");
        send(link, &mut seq, json!({"update": {"sessionUpdate": "tool_call", "toolCallId": id, "title": format!("Read crates/control/src/module_{tool}.rs"), "kind": "read", "status": "pending", "rawInput": {"file_path": format!("/work/app/crates/control/src/module_{tool}.rs"), "offset": 1, "limit": 200}}})).await;
        send(link, &mut seq, json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": id, "status": "in_progress"}})).await;
        send(link, &mut seq, json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": tool_output(40, conversation.as_u128() as usize % 997 * 17 + tool)}}], "rawOutput": {"output": tool_output(40, conversation.as_u128() as usize % 997 * 17 + tool)}}})).await;
    }

    for chunk in 0..60 {
        send(link, &mut seq, json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": format!("{} ", prose(6, conversation.as_u128() as usize % 997 * 13 + chunk))}}})).await;
    }

    link.send(NodeToControl::TurnEnd { conversation_id: conversation, seq, stop_reason: "end_turn".into(), usage: None }).await;
    link.barrier(conversation, seq + 1).await;

    seq + 1
}

async fn seed_sidebar(server: &Server, node: Uuid) {
    sqlx::query(
        "insert into conversations (owner, node_id, agent, cwd, title, status, updated_at, created_at)
         select users.id, $1, 'claude', '/work/app/project-' || (n % 12), 'Investigate why the nightly import drops rows for batch ' || n, case when n % 5 = 0 then 'review' else 'done' end, now() - make_interval(mins => n), now() - make_interval(mins => n)
         from users, generate_series(1, $2) as n where users.email = 'dev@example.com'",
    )
    .bind(node)
    .bind(SIDEBAR_CONVERSATIONS)
    .execute(&server.pool)
    .await
    .unwrap();
}

async fn long_conversation(server: &Server, link: &mut NodeLink) -> Uuid {
    let conversation = begun(server, link, &prose(60, 1)).await;
    play_turn(link, conversation, 1).await;
    let turn_length = sqlx::query_scalar::<_, i64>("select max(seq) from events where conversation_id = $1").bind(conversation).fetch_one(&server.pool).await.unwrap();

    sqlx::query(
        "insert into events (conversation_id, seq, kind, payload, created_at)
         select conversation_id, seq + copy * $2, kind, payload, created_at from events, generate_series(1, $3) as copy where conversation_id = $1",
    )
    .bind(conversation)
    .bind(turn_length)
    .bind(TURNS_IN_A_LONG_CONVERSATION - 1)
    .execute(&server.pool)
    .await
    .unwrap();

    sqlx::query("insert into queued_prompts (conversation_id, position, text) select $1, n, 'Then ' || repeat('check the import batches and report what changed. ', 6) from generate_series(1, $2) as n")
        .bind(conversation)
        .bind(QUEUED_PROMPTS)
        .execute(&server.pool)
        .await
        .unwrap();

    conversation
}

fn open_paths(id: Uuid, page_size: usize) -> Vec<(&'static str, String)> {
    vec![
        ("events (latest page)", format!("/api/v1/conversations/{id}/events?before={}&limit={page_size}", i64::MAX)),
        ("session", format!("/api/v1/conversations/{id}/session")),
        ("queue", format!("/api/v1/conversations/{id}/queue")),
        ("goal", format!("/api/v1/conversations/{id}/goal")),
        ("walkthrough", format!("/api/v1/conversations/{id}/walkthrough")),
        ("environment", format!("/api/v1/conversations/{id}/environment")),
        ("children", format!("/api/v1/conversations?parent={id}&archived=false")),
        ("usage", format!("/api/v1/conversations/{id}/usage")),
    ]
}

fn switch_paths(id: Uuid, last_seq: i64, page_size: usize) -> Vec<(&'static str, String)> {
    let mut paths = open_paths(id, page_size);
    paths[0] = ("events (since last seen)", format!("/api/v1/conversations/{id}/events?after={last_seq}&limit={page_size}"));

    paths
}

async fn report(server: &Server, scenario: &str, paths: &[(&str, String)]) -> (usize, usize) {
    let mut totals = (0, 0);

    for (label, path) in paths {
        let measured = measure(server, path).await;
        println!("| {scenario} | {label} | {} | {} |", measured.wire, measured.raw);
        totals.0 += measured.wire;
        totals.1 += measured.raw;
    }

    println!("| {scenario} | **total** | **{}** | **{}** |", totals.0, totals.1);

    totals
}

#[tokio::test]
#[ignore = "prints the session bandwidth table for #131"]
async fn session_bandwidth_baseline() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    seed_sidebar(&server, link.id).await;
    let long = long_conversation(&server, &mut link).await;
    let last_seq = sqlx::query_scalar::<_, i64>("select max(seq) from events where conversation_id = $1").bind(long).fetch_one(&server.pool).await.unwrap();

    println!("| Scenario | Route | Wire bytes (gzip) | Uncompressed bytes |");
    println!("|---|---|---:|---:|");

    let start = vec![
        ("conversations?view=sidebar", "/api/v1/conversations?view=sidebar".to_string()),
        ("nodes", "/api/v1/nodes".to_string()),
        ("experiments", "/api/v1/experiments".to_string()),
        ("wellness settings", "/api/v1/wellness/settings".to_string()),
        ("wellness overview", "/api/v1/wellness/overview?days=7".to_string()),
        ("privacy", "/api/v1/privacy".to_string()),
        ("error reporting", "/api/v1/error-reporting".to_string()),
    ];
    report(&server, "Start", &start).await;
    report(&server, "Open (every app: 100 events)", &open_paths(long, 100)).await;
    report(&server, "Switch back, nothing new", &switch_paths(long, last_seq, 100)).await;

    let streamed = begun(&server, &mut link, &prose(40, 3)).await;
    let mut stream = server.user.stream().await;
    let mut compressed = CompressedStream::open(&server).await;
    play_turn(&mut link, streamed, 1).await;
    let mut by_type = BTreeMap::<String, (usize, usize)>::new();

    while let Some(text) = stream.text_within(Duration::from_millis(1500)).await {
        let kind = serde_json::from_str::<Value>(&text).ok().and_then(|value| value["type"].as_str().map(str::to_string)).unwrap_or_default();
        let entry = by_type.entry(kind).or_default();
        entry.0 += 1;
        entry.1 += text.len();
    }

    let total: usize = by_type.values().map(|(_, bytes)| bytes).sum();
    let messages: usize = by_type.values().map(|(count, _)| count).sum();
    let wire = compressed.read_messages(messages).await;

    for (kind, (count, bytes)) in &by_type {
        println!("| Stream one turn (87 updates) | {kind} ({count} messages) | | {bytes} |");
    }

    println!("| Stream one turn (87 updates) | **total** | **{wire}** | **{total}** |");

    let activity = measure(&server, "/api/v1/activity?range=today").await;
    let unchanged = revalidated(&server, "/api/v1/activity?range=today").await;
    println!("| Idle 5 min, Inbox open | activity?range=today, 1 poll + 19 unchanged | {} | {} |", activity.wire + unchanged * 19, activity.raw * 20);
}

struct Counting {
    inner: tokio::net::TcpStream,
    read: Arc<AtomicUsize>,
}

impl tokio::io::AsyncRead for Counting {
    fn poll_read(mut self: Pin<&mut Self>, context: &mut Context<'_>, buffer: &mut tokio::io::ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        let before = buffer.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(context, buffer);
        self.read.fetch_add(buffer.filled().len() - before, Ordering::Relaxed);

        polled
    }
}

impl tokio::io::AsyncWrite for Counting {
    fn poll_write(mut self: Pin<&mut Self>, context: &mut Context<'_>, bytes: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(context, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(context)
    }
}

struct CompressedStream {
    socket: yawc::WebSocket<Counting>,
    read: Arc<AtomicUsize>,
}

impl CompressedStream {
    async fn open(server: &Server) -> CompressedStream {
        let read = Arc::new(AtomicUsize::new(0));
        let inner = tokio::net::TcpStream::connect(server.address).await.unwrap();
        let url = url::Url::parse(&format!("{}/api/v1/stream", server.base.replacen("http", "ws", 1))).unwrap();
        let request = yawc::HttpRequest::builder().header("cookie", &server.user.cookie);
        let socket = yawc::WebSocket::handshake_with_request(url, Counting { inner, read: read.clone() }, yawc::Options::default().with_balanced_compression(), request).await.unwrap();
        read.store(0, Ordering::Relaxed);

        CompressedStream { socket, read }
    }

    async fn read_messages(&mut self, count: usize) -> usize {
        let mut texts = 0;

        while texts < count {
            let frame = tokio::time::timeout(Duration::from_secs(10), self.socket.next()).await.unwrap().unwrap();

            if frame.opcode() == yawc::OpCode::Text {
                texts += 1;
            }
        }

        self.read.load(Ordering::Relaxed)
    }
}

async fn revalidated(server: &Server, path: &str) -> usize {
    let http = reqwest::Client::new();
    let url = format!("{}{path}", server.base);
    let first = http.get(&url).header("cookie", &server.user.cookie).send().await.unwrap();
    let tag = first.headers().get("etag").expect("the response carries an etag").clone();
    let again = http.get(&url).header("cookie", &server.user.cookie).header("if-none-match", tag).header("accept-encoding", "gzip").send().await.unwrap();

    assert_eq!(again.status().as_u16(), 304);

    again.bytes().await.unwrap().len()
}

#[tokio::test]
async fn an_unchanged_activity_poll_is_answered_with_not_modified_and_no_body() {
    let server = Server::start().await;

    assert_eq!(revalidated(&server, "/api/v1/activity?range=today").await, 0);
}

#[tokio::test]
async fn the_stream_is_compressed_for_a_client_that_offers_compression_and_still_delivers_every_message() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let conversation = begun(&server, &mut link, "Read the module").await;
    let mut plain = server.user.stream().await;
    let mut compressed = CompressedStream::open(&server).await;

    play_turn(&mut link, conversation, 1).await;

    let mut texts = Vec::new();

    while let Some(text) = plain.text_within(Duration::from_millis(1500)).await {
        texts.push(text);
    }

    let mut received = Vec::new();

    while received.len() < texts.len() {
        let frame = tokio::time::timeout(Duration::from_secs(10), compressed.socket.next()).await.unwrap().unwrap();

        if frame.opcode() == yawc::OpCode::Text {
            received.push(frame.as_str().to_string());
        }
    }

    let uncompressed: usize = texts.iter().map(String::len).sum();
    let wire = compressed.read.load(Ordering::Relaxed);

    assert_eq!(received, texts);
    assert!(wire * 3 < uncompressed, "{wire} bytes on the wire for {uncompressed} bytes of messages");
}

#[tokio::test]
async fn a_tool_output_reaches_the_client_once_and_raw_output_only_when_it_is_the_only_output() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let conversation = begun(&server, &mut link, "Read the module").await;
    let mut stream = server.user.stream().await;
    let shown = json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": "read", "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "fn main() {}"}}], "rawOutput": {"output": "fn main() {}"}}});
    let raw_only = json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": "mcp", "status": "completed", "rawOutput": {"result": {"content": [{"type": "text", "text": "3 issues"}]}}}});

    link.send(NodeToControl::AcpUpdate { conversation_id: conversation, seq: 1, update: shown }).await;
    link.send(NodeToControl::AcpUpdate { conversation_id: conversation, seq: 2, update: raw_only }).await;
    link.barrier(conversation, 3).await;

    let mut streamed = Vec::new();

    while let Some(text) = stream.text_within(Duration::from_millis(500)).await {
        let message = serde_json::from_str::<Value>(&text).unwrap();

        if message["type"] == "event" && message["payload"]["update"]["sessionUpdate"] == "tool_call_update" {
            streamed.push(message["payload"]["update"].clone());
        }
    }

    let listed = server.events(conversation).await.into_iter().map(|event| event["payload"]["update"].clone()).filter(|update| update["sessionUpdate"] == "tool_call_update").collect::<Vec<_>>();

    for updates in [listed, streamed] {
        assert_eq!(updates.len(), 2, "{updates:?}");
        assert_eq!(updates[0]["content"][0]["content"]["text"], "fn main() {}");
        assert!(updates[0].get("rawOutput").is_none(), "{:?}", updates[0]);
        assert_eq!(updates[1]["rawOutput"]["result"]["content"][0]["text"], "3 issues");
    }
}

#[tokio::test]
async fn a_read_tool_s_output_reaches_the_client_as_the_one_line_its_row_shows_and_a_command_s_in_full() {
    let server = Server::start().await;
    let mut link = server.online_node("atlas").await;
    let conversation = begun(&server, &mut link, "Read the module and build it").await;
    let mut stream = server.user.stream().await;
    let read = "12 lines\nfn main() {}\nfn helper() {}";
    let built = "Compiling app\nFinished in 3s";
    let updates = [
        json!({"update": {"sessionUpdate": "tool_call", "toolCallId": "read", "title": "Read src/main.rs", "kind": "read", "status": "pending"}}),
        json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": "read", "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": read}}]}}),
        json!({"update": {"sessionUpdate": "tool_call", "toolCallId": "build", "title": "cargo build", "kind": "execute", "status": "pending"}}),
        json!({"update": {"sessionUpdate": "tool_call_update", "toolCallId": "build", "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": built}}]}}),
    ];

    for (seq, update) in updates.into_iter().enumerate() {
        link.send(NodeToControl::AcpUpdate { conversation_id: conversation, seq: seq as i64 + 1, update }).await;
    }

    link.barrier(conversation, 5).await;

    let mut streamed = Vec::new();

    while let Some(text) = stream.text_within(Duration::from_millis(500)).await {
        let message = serde_json::from_str::<Value>(&text).unwrap();

        if message["type"] == "event" && message["payload"]["update"]["sessionUpdate"] == "tool_call_update" {
            streamed.push(message["payload"]["update"]["content"][0]["content"]["text"].clone());
        }
    }

    let listed = server.events(conversation).await.into_iter().map(|event| event["payload"]["update"].clone()).filter(|update| update["sessionUpdate"] == "tool_call_update").map(|update| update["content"][0]["content"]["text"].clone()).collect::<Vec<_>>();

    assert_eq!(listed, vec![json!("12 lines"), json!(built)]);
    assert_eq!(streamed, listed);
}
