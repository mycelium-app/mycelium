use mycelium_control::test_support::store::enum_text;
use mycelium_proto::api::ModelProviderKind;
use mycelium_proto::api::SpeechUse;
use serde_json::Value;
use serde_json::json;
use uuid::Uuid;
use mycelium_control::test_support::model_providers::*;

fn provider(kind: ModelProviderKind, base_url: &str) -> ProviderRow {
    ProviderRow { id: Uuid::nil(), kind: enum_text(&kind), name: "p".into(), base_url: Some(base_url.into()), api_key: None, admin_key: None, models: vec![], default_model: None, created_at: chrono::Utc::now(), model_class: "cloud".into(), hosted_in_eu: false }
}

fn user(text: &str) -> ChatMessage {
    ChatMessage { role: "user", content: text.into(), ..ChatMessage::default() }
}

fn tool() -> ToolDefinition {
    ToolDefinition { name: "look".into(), description: "Look".into(), schema: json!({"type": "object"}) }
}

const MARK: &str = r#"{"type":"ephemeral"}"#;

fn marked(value: &Value) -> bool {
    value["cache_control"].to_string() == MARK
}

#[test]
fn anthropic_marks_the_last_tool_and_the_last_message_block() {
    let row = provider(ModelProviderKind::Anthropic, "https://api.anthropic.com");
    let body = row.request_body(ModelProviderKind::Anthropic, "claude-sonnet-5-5", "sys", &[user("one"), user("two")], &[tool(), tool()]);

    assert!(!marked(&body["tools"][0]));
    assert!(marked(&body["tools"][1]));
    assert_eq!(body["system"], json!("sys"));
    assert!(!marked(&body["messages"][0]["content"][0]) && body["messages"][0]["content"] == json!("one"));
    assert_eq!(body["messages"][1]["content"], json!([{"type": "text", "text": "two", "cache_control": {"type": "ephemeral"}}]));
}

#[test]
fn anthropic_without_tools_marks_the_system_block() {
    let row = provider(ModelProviderKind::Anthropic, "https://api.anthropic.com");
    let body = row.request_body(ModelProviderKind::Anthropic, "claude-sonnet-5-5", "sys", &[user("one")], &[]);

    assert_eq!(body["system"], json!([{"type": "text", "text": "sys", "cache_control": {"type": "ephemeral"}}]));
    assert!(body.get("tools").is_none());
}

#[test]
fn anthropic_marks_the_last_block_of_a_tool_result_message() {
    let results = ChatMessage { role: "user", tool_results: vec![ToolResult { call_id: "a".into(), content: "x".into(), is_error: false }], ..ChatMessage::default() };
    let row = provider(ModelProviderKind::Anthropic, "https://api.anthropic.com");
    let body = row.request_body(ModelProviderKind::Anthropic, "claude-sonnet-5-5", "sys", &[user("one"), results], &[tool()]);

    assert!(marked(&body["messages"][1]["content"][0]));
}

#[test]
fn openrouter_anthropic_and_google_models_mark_the_system_and_last_user_message() {
    let row = provider(ModelProviderKind::OpenaiCompatible, "https://openrouter.ai/api/v1");

    for model in ["anthropic/claude-sonnet-5-5", "google/gemini-2.5-pro"] {
        let body = row.request_body(ModelProviderKind::OpenaiCompatible, model, "sys", &[user("one"), user("two")], &[tool()]);

        assert_eq!(body["messages"][0]["content"], json!([{"type": "text", "text": "sys", "cache_control": {"type": "ephemeral"}}]));
        assert_eq!(body["messages"][1]["content"], json!("one"));
        assert_eq!(body["messages"][2]["content"], json!([{"type": "text", "text": "two", "cache_control": {"type": "ephemeral"}}]));
        assert!(!marked(&body["tools"][0]));
    }
}

#[test]
fn openrouter_models_that_cache_automatically_are_left_unchanged() {
    let row = provider(ModelProviderKind::OpenaiCompatible, "https://openrouter.ai/api/v1");
    let body = row.request_body(ModelProviderKind::OpenaiCompatible, "openai/gpt-5", "sys", &[user("one")], &[]);

    assert_eq!(body, json!({"model": "openai/gpt-5", "messages": [{"role": "system", "content": "sys"}, {"role": "user", "content": "one"}], "stream": true, "stream_options": {"include_usage": true}}));
}

#[test]
fn openrouter_also_lists_its_transcription_models() {
    let listings = provider(ModelProviderKind::OpenaiCompatible, "https://openrouter.ai/api/v1").model_listings().unwrap();

    assert_eq!(listings, ["https://openrouter.ai/api/v1/models?limit=1000", "https://openrouter.ai/api/v1/models?output_modalities=transcription"]);
}

#[test]
fn other_providers_list_their_models_once() {
    let listings = provider(ModelProviderKind::OpenaiCompatible, "https://speech.example.com/v1").model_listings().unwrap();

    assert_eq!(listings, ["https://speech.example.com/v1/models?limit=1000"]);
}

#[test]
fn voxtral_transcription_models_are_recognised_for_speech_to_text() {
    let mut openrouter = provider(ModelProviderKind::OpenaiCompatible, "https://openrouter.ai/api/v1");
    openrouter.models = ["mistralai/voxtral-mini-transcribe-3-0", "mistralai/voxtral-small-24b-2507-stt", "mistralai/voxtral-small-24b-2507", "anthropic/claude-sonnet-5.5"].map(str::to_string).to_vec();

    assert_eq!(openrouter.recognised_models(SpeechUse::SpeechToText), ["mistralai/voxtral-mini-transcribe-3-0", "mistralai/voxtral-small-24b-2507-stt"]);
}

#[test]
fn other_openai_compatible_providers_are_left_unchanged_even_for_anthropic_model_ids() {
    let row = provider(ModelProviderKind::OpenaiCompatible, "http://localhost:11434/v1");
    let body = row.request_body(ModelProviderKind::OpenaiCompatible, "anthropic/claude-sonnet-5-5", "sys", &[user("one")], &[tool()]);

    assert_eq!(body["messages"], json!([{"role": "system", "content": "sys"}, {"role": "user", "content": "one"}]));
    assert!(!marked(&body["tools"][0]));
}
