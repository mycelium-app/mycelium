use serde_json::Value;
use serde_json::json;
use mycelium_proto::api::{WorkflowPlan, WorkflowRunStep};
use mycelium_control::test_support::workflows::*;
fn plan(steps: Value) -> WorkflowPlan {
    serde_json::from_value(json!({"title":"Review","steps":steps})).unwrap()
}
#[test]
fn dependencies_allow_fanout_but_reject_cycles_and_unknown_steps() {
    assert!(validate(&plan(json!([{"key":"a","title":"A","gate":true},{"key":"b","title":"B","gate":true,"depends_on":["a"]},{"key":"c","title":"C","gate":true,"depends_on":["a"]}])),0).is_ok());
    assert!(validate(&plan(json!([{"key":"a","title":"A","gate":true,"depends_on":["b"]},{"key":"b","title":"B","gate":true,"depends_on":["a"]}])),0).is_err());
    assert!(
        validate(
            &plan(json!([{"key":"a","title":"A","gate":true,"depends_on":["missing"]}])),
            0
        )
        .is_err()
    );
}
#[test]
fn outputs_and_previous_round_are_passed_to_prompts() {
    let step = WorkflowRunStep {
        key: "build".into(),
        status: "done".into(),
        conversation_id: None,
        output: "result".into(),
        ..Default::default()
    };
    assert_eq!(
        render(
            "Review {{build.output}} after {{previous}}",
            &[step],
            "first draft",
            ""
        ),
        "Review result after first draft"
    );
}
#[test]
fn round_limits_and_duplicate_keys_are_rejected() {
    let mut p = plan(json!([{"key":"a","title":"A","gate":true}]));
    p.max_rounds = 0;
    assert!(validate(&p, 0).is_err());
    p.max_rounds = 21;
    assert!(validate(&p, 0).is_err());
    p.max_rounds = 1;
    p.steps.push(p.steps[0].clone());
    assert!(validate(&p, 0).is_err());
}
