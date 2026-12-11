use mycelium_control::test_support::pricing::Tokens;
use mycelium_proto::conversation::AgentId;
use mycelium_proto::conversation::EventKind;
use serde_json::Value;
use serde_json::json;
use mycelium_control::test_support::imports::*;

#[test]
fn claude_transcripts_become_messages_tool_calls_and_turn_ends() {
    let text = [
        r#"{"type":"user","sessionId":"s1","cwd":"/work/app","timestamp":"2026-10-01T10:00:00Z","message":{"role":"user","content":"Fix the build\nplease"}}"#,
        r#"{"type":"assistant","sessionId":"s1","timestamp":"2026-10-01T10:00:05Z","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hm"}]}}"#,
        r#"{"type":"assistant","sessionId":"s1","timestamp":"2026-10-01T10:00:06Z","message":{"role":"assistant","content":[{"type":"text","text":"Looking."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo build","description":"Build the crate"}}]}}"#,
        r#"{"type":"user","sessionId":"s1","timestamp":"2026-10-01T10:00:07Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#,
        r#"{"type":"assistant","sessionId":"s1","timestamp":"2026-10-01T10:00:08Z","message":{"role":"assistant","content":[{"type":"text","text":"Fixed."}]}}"#,
        r#"{"type":"user","sessionId":"s1","isMeta":true,"timestamp":"2026-10-01T10:00:09Z","message":{"role":"user","content":"meta"}}"#,
        r#"{"type":"user","sessionId":"s1","timestamp":"2026-10-01T10:01:00Z","message":{"role":"user","content":[{"type":"text","text":"Thanks"}]}}"#,
        r#"{"type":"assistant","isSidechain":true,"sessionId":"s1","timestamp":"2026-10-01T10:01:01Z","message":{"role":"assistant","content":"side"}}"#,
    ]
    .join("\n");

    let parsed = parse_claude(text.lines(), false).unwrap();
    let events = events_of(&parsed.items);
    let kinds: Vec<EventKind> = events.iter().map(|(kind, _)| *kind).collect();

    assert_eq!((parsed.session_id.as_str(), parsed.cwd.as_str()), ("s1", "/work/app"));
    assert_eq!(kinds, [EventKind::UserMessage, EventKind::AcpUpdate, EventKind::AcpUpdate, EventKind::AcpUpdate, EventKind::AcpUpdate, EventKind::TurnEnd, EventKind::UserMessage]);
    assert_eq!(events[2].1["update"]["toolCallId"], "t1");
    assert_eq!(events[2].1["update"]["kind"], "execute");
    assert_eq!(events[2].1["update"]["rawInput"]["command"], "cargo build");
    assert_eq!(events[3].1["update"]["sessionUpdate"], "tool_call_update");
    assert_eq!(events[3].1["update"]["content"][0]["content"]["text"], "ok");
    assert_eq!(parsed.last_at.unwrap().to_rfc3339(), "2026-10-01T10:01:00+00:00");
}

#[test]
fn codex_rollouts_skip_injected_context_and_read_function_calls() {
    let text = [
        r#"{"timestamp":"2026-10-01T10:00:00Z","type":"session_meta","payload":{"id":"abc","cwd":"/work/app"}}"#,
        r#"{"timestamp":"2026-10-01T10:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>x</environment_context>"}]}}"#,
        r#"{"timestamp":"2026-10-01T10:00:02Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Add a test"}]}}"#,
        r#"{"timestamp":"2026-10-01T10:00:03Z","type":"response_item","payload":{"type":"function_call","name":"shell","call_id":"c1","arguments":"{\"command\":[\"bash\",\"-lc\",\"cargo test\"]}"}}"#,
        r#"{"timestamp":"2026-10-01T10:00:03Z","type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"{\"output\":\"1 passed\",\"metadata\":{}}"}}"#,
        r#"{"timestamp":"2026-10-01T10:00:04Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Added."}]}}"#,
    ]
    .join("\n");

    let parsed = parse_codex(text.lines()).unwrap();
    let events = events_of(&parsed.items);

    assert_eq!((parsed.session_id.as_str(), parsed.cwd.as_str()), ("abc", "/work/app"));
    assert_eq!(events.len(), 5);
    assert_eq!(events[0].1["text"], "Add a test");
    assert_eq!(events[1].1["update"]["kind"], "execute");
    assert_eq!(events[1].1["update"]["rawInput"]["command"], "cargo test");
    assert_eq!(events[2].1["update"]["content"][0]["content"]["text"], "1 passed");
    assert_eq!(events[4].0, EventKind::TurnEnd);
}

#[test]
fn session_ids_are_read_from_transcript_file_names() {
    assert_eq!(session_id_of_path(AgentId::Claude, ".claude/projects/p/abc-123.jsonl"), "abc-123");
    assert_eq!(session_id_of_path(AgentId::Codex, ".codex/sessions/2026/10/01/rollout-2026-10-01T10-00-00-0199aaaa-bbbb-cccc-dddd-eeeeffff0000.jsonl"), "0199aaaa-bbbb-cccc-dddd-eeeeffff0000");
}

fn usage_entry(id: &str, at: &str, model: &str, output: i64) -> String {
    json!({"type": "assistant", "sessionId": "s1", "timestamp": at, "message": {"id": id, "role": "assistant", "model": model, "content": [{"type": "text", "text": "Working."}], "usage": {"input_tokens": 10, "output_tokens": output, "cache_creation_input_tokens": 300, "cache_read_input_tokens": 2000, "cache_creation": {"ephemeral_5m_input_tokens": 100, "ephemeral_1h_input_tokens": 200}}}}).to_string()
}

fn user_entry(at: &str, text: &str) -> String {
    json!({"type": "user", "sessionId": "s1", "timestamp": at, "message": {"role": "user", "content": text}}).to_string()
}

#[test]
fn claude_usage_is_counted_once_per_message_and_priced_from_the_list() {
    let text = [
        user_entry("2026-10-01T10:00:00Z", "Go"),
        usage_entry("m1", "2026-10-01T10:00:05Z", "claude-opus-5", 4),
        usage_entry("m1", "2026-10-01T10:00:06Z", "claude-opus-5", 40),
        usage_entry("m2", "2026-10-01T10:00:09Z", "claude-opus-5", 60),
    ]
    .join("\n");

    let turns = turns_of(&parse_claude(text.lines(), false).unwrap().items);
    let expected = (20.0 * 5.0 + 100.0 * 25.0 + 4000.0 * 0.5 + 200.0 * 6.25 + 400.0 * 10.0) / 1_000_000.0;

    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].tokens, Tokens { input: 20, output: 100, cache_read: 4000, cache_write_5m: 200, cache_write_1h: 400 });
    assert_eq!(turns[0].model.as_deref(), Some("claude-opus-5"));
    assert!((turns[0].cost_usd.unwrap() - expected).abs() < 1e-12);
    assert!(turns[0].reported);
}

#[test]
fn a_turn_with_an_unpriced_model_keeps_its_tokens_and_has_no_cost() {
    let text = [user_entry("2026-10-01T10:00:00Z", "Go"), usage_entry("m1", "2026-10-01T10:00:05Z", "some-local-model", 5), usage_entry("m2", "2026-10-01T10:00:06Z", "<synthetic>", 0)].join("\n");

    let turns = turns_of(&parse_claude(text.lines(), false).unwrap().items);

    assert_eq!(turns[0].tokens.output, 5);
    assert_eq!(turns[0].cost_usd, None);
}

#[test]
fn each_turn_carries_its_own_usage_and_end_time() {
    let text = [
        user_entry("2026-10-01T10:00:00Z", "One"),
        usage_entry("m1", "2026-10-01T10:00:05Z", "claude-opus-5", 1),
        user_entry("2026-10-02T09:00:00Z", "Two"),
        usage_entry("m2", "2026-10-02T09:00:05Z", "claude-opus-5", 2),
    ]
    .join("\n");

    let turns = turns_of(&parse_claude(text.lines(), false).unwrap().items);

    assert_eq!(turns.iter().map(|turn| turn.tokens.output).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(turns.iter().map(|turn| turn.ended_at.unwrap().to_rfc3339()).collect::<Vec<_>>(), ["2026-10-01T10:00:05+00:00", "2026-10-02T09:00:05+00:00"]);
}

#[test]
fn time_working_runs_from_the_prompt_to_the_last_agent_or_tool_entry_and_is_capped() {
    let tool_result = json!({"type": "user", "sessionId": "s1", "timestamp": "2026-10-01T10:00:40Z", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "ok"}]}}).to_string();
    let text = [
        user_entry("2026-10-01T10:00:00Z", "Short"),
        usage_entry("m1", "2026-10-01T10:00:05Z", "claude-opus-5", 1),
        tool_result,
        user_entry("2026-10-01T12:00:00Z", "Long"),
        usage_entry("m2", "2026-10-01T18:00:00Z", "claude-opus-5", 1),
    ]
    .join("\n");

    let turns = turns_of(&parse_claude(text.lines(), false).unwrap().items);

    assert_eq!(turns[0].working_ms, Some(40_000));
    assert_eq!(turns[1].working_ms, Some(WORKING_CAP_MS));
}

#[test]
fn codex_usage_is_the_growth_of_the_running_total_with_cached_input_split_out() {
    let token_count = |total: Value| json!({"timestamp": "2026-10-01T10:00:04Z", "type": "event_msg", "payload": {"type": "token_count", "info": {"total_token_usage": total}}}).to_string();
    let text = [
        r#"{"timestamp":"2026-10-01T10:00:00Z","type":"session_meta","payload":{"id":"abc","cwd":"/work/app"}}"#.to_string(),
        r#"{"timestamp":"2026-10-01T10:00:00Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#.to_string(),
        r#"{"timestamp":"2026-10-01T10:00:02Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Add a test"}]}}"#.to_string(),
        r#"{"timestamp":"2026-10-01T10:00:03Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Added."}]}}"#.to_string(),
        token_count(json!({"input_tokens": 1000, "cached_input_tokens": 600, "output_tokens": 50, "total_tokens": 1050})),
        token_count(json!({"input_tokens": 1000, "cached_input_tokens": 600, "output_tokens": 50, "total_tokens": 1050})),
        token_count(json!({"input_tokens": 1500, "cached_input_tokens": 900, "output_tokens": 80, "total_tokens": 1580})),
        r#"{"timestamp":"2026-10-01T10:00:05Z","type":"event_msg","payload":{"type":"token_count","info":null}}"#.to_string(),
    ]
    .join("\n");

    let turns = turns_of(&parse_codex(text.lines()).unwrap().items);

    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].tokens, Tokens { input: 600, output: 80, cache_read: 900, ..Tokens::default() });
    assert_eq!(turns[0].model.as_deref(), Some("gpt-5.4"));
    assert!((turns[0].cost_usd.unwrap() - (600.0 * 2.5 + 80.0 * 15.0 + 900.0 * 0.25) / 1_000_000.0).abs() < 1e-12);
    assert_eq!(turns[0].working_ms, Some(1000));
}
