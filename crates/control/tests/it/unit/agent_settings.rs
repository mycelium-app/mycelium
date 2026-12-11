use mycelium_proto::api::HarnessModel;
use mycelium_proto::api::ModelChoice;
use mycelium_proto::conversation::AgentId;
use uuid::Uuid;
use mycelium_control::test_support::agent_settings::*;

#[test]
fn a_mode_must_be_one_the_agent_offers() {
    let offered = [HarnessModel { id: "read-only".into(), name: "Read-only".into() }, HarnessModel { id: "agent".into(), name: "Auto review".into() }];

    assert!(valid_mode(AgentId::Codex, &offered, "agent").is_ok());
    assert_eq!(valid_mode(AgentId::Codex, &offered, "plan").unwrap_err().message(), "Choose Read-only or Auto review as the default mode for Codex.");
}

#[test]
fn an_any_model_entry_names_one_kind_of_choice() {
    let both = ModelChoice { agent: Some(AgentId::Claude), provider_id: Some(Uuid::nil()), model: None, account: None, any_model: false };
    let neither = ModelChoice { agent: None, provider_id: None, model: None, account: None, any_model: false };

    assert!(valid_entry(&both).is_err());
    assert!(valid_entry(&neither).is_err());
}
