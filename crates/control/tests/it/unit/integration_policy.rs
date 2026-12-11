use mycelium_proto::api::ApprovalPreset;
use mycelium_proto::api::IntegrationPolicy;
use mycelium_proto::api::PolicyLevel;
use mycelium_proto::api::ToolKind;
use mycelium_control::test_support::integration_policy::*;

fn preset(preset: ApprovalPreset) -> IntegrationPolicy {
    IntegrationPolicy { preset, ..Default::default() }
}

#[test]
fn ask_before_writes_asks_for_writes_only() {
    let policy = preset(ApprovalPreset::AskWrites);

    assert!(effective(&policy, "send", ToolKind::Write).ask);
    assert!(!effective(&policy, "list", ToolKind::Read).ask);
    assert_eq!(effective(&policy, "list", ToolKind::Read).ask_source, Source::Preset);
}

#[test]
fn ask_before_everything_asks_for_reads_too_without_editing() {
    let result = effective(&preset(ApprovalPreset::AskAll), "list", ToolKind::Read);

    assert!(result.ask);
    assert!(!result.edit);
}

#[test]
fn the_edit_preset_asks_and_edits_every_call() {
    let result = effective(&preset(ApprovalPreset::AskAllEdit), "list", ToolKind::Read);

    assert!(result.ask && result.edit);
    assert_eq!(result.edit_source, Source::Preset);
}

#[test]
fn dont_ask_asks_for_nothing_not_even_writes() {
    assert!(!effective(&preset(ApprovalPreset::DontAsk), "send", ToolKind::Write).ask);
}

#[test]
fn a_type_rule_beats_the_preset() {
    let policy = IntegrationPolicy { ask: PolicyLevel { read: Some(true), ..Default::default() }, ..Default::default() };
    let result = effective(&policy, "list", ToolKind::Read);

    assert!(result.ask);
    assert_eq!(result.ask_source, Source::Type);
}

#[test]
fn a_tool_rule_beats_the_type_rule() {
    let mut level = PolicyLevel { read: Some(false), ..Default::default() };
    level.tools.insert("list".to_string(), true);
    let result = effective(&IntegrationPolicy { ask: level, ..Default::default() }, "list", ToolKind::Read);

    assert!(result.ask);
    assert_eq!(result.ask_source, Source::Tool);
}

#[test]
fn a_tool_can_stop_asking_and_still_be_held_for_editing() {
    let mut level = PolicyLevel::default();
    level.tools.insert("get_messages".to_string(), false);
    let policy = IntegrationPolicy { preset: ApprovalPreset::AskAllEdit, ask: level, ..Default::default() };
    let result = effective(&policy, "get_messages", ToolKind::Read);

    assert!(!result.ask);
    assert!(result.edit);
}

#[test]
fn editing_is_resolved_separately_from_asking() {
    let policy = IntegrationPolicy { edit: PolicyLevel { write: Some(true), ..Default::default() }, preset: ApprovalPreset::DontAsk, ..Default::default() };
    let result = effective(&policy, "send", ToolKind::Write);

    assert!(result.edit);
    assert_eq!(result.edit_source, Source::Type);
    assert!(!result.ask);
}
