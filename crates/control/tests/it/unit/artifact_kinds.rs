use mycelium_proto::api::ArtifactKind;
use serde_json::Value;
use serde_json::json;
use mycelium_control::test_support::artifact_kinds::*;

#[test]
fn a_dashboard_import_drops_grafana_export_inputs_and_fills_the_gaps() {
    let imported = normalise(ArtifactKind::Dashboard, json!({"__inputs": [{"name": "DS"}], "title": "Backups", "panels": [{"type": "stat", "title": "Last"}, {"type": "table", "id": 7}]}).to_string().into_bytes()).unwrap();
    let value: Value = serde_json::from_slice(&imported).unwrap();

    assert!(value.get("__inputs").is_none());
    assert_eq!(value["schemaVersion"], 39);
    assert_eq!(value["panels"][0]["id"], 8);
    assert_eq!(value["panels"][1]["id"], 7);
    assert_eq!(value["panels"][1]["gridPos"]["x"], 8);
}

#[test]
fn normalising_a_dashboard_twice_changes_nothing() {
    let once = normalise(ArtifactKind::Dashboard, json!({"panels": [{"type": "timeseries"}]}).to_string().into_bytes()).unwrap();
    let twice = normalise(ArtifactKind::Dashboard, once.clone()).unwrap();

    assert_eq!(serde_json::from_slice::<Value>(&once).unwrap(), serde_json::from_slice::<Value>(&twice).unwrap());
}

#[test]
fn the_design_system_style_replaces_the_one_already_in_the_artboard() {
    let system = json!({"colors": [{"token": "brand", "value": "#11305A"}], "type": [{"token": "body", "size": "15px"}]});
    let first = with_design_system_style("<html><head></head><body>x</body></html>", &design_system_style(&system));
    let second = with_design_system_style(&first, &design_system_style(&system));

    assert!(first.contains("--brand:#11305A;--body:15px;"));
    assert_eq!(first, second);
}
