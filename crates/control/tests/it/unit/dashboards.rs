use mycelium_control::test_support::dashboards::*;
use serde_json::json;

#[test]
fn a_prometheus_matrix_becomes_named_series_with_millisecond_times() {
    let response = json!({"status": "success", "data": {"result": [{"metric": {"__name__": "up", "job": "restic"}, "values": [[1700000000, "1.5"], [1700000060, "2"]]}]}});

    assert_eq!(series_from_prometheus(&response, None), vec![Series { name: "job=restic".into(), points: vec![(1_700_000_000_000, 1.5), (1_700_000_060_000, 2.0)] }]);
}

#[test]
fn a_panel_nested_in_a_row_is_found_by_id() {
    let panels = vec![json!({"id": 1, "type": "row", "panels": [{"id": 5, "type": "stat"}]})];

    assert_eq!(find_panel(&panels, 5).map(|panel| panel["type"].clone()), Some(json!("stat")));
}
