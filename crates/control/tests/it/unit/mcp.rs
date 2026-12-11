use mycelium_control::test_support::mcp::*;

#[test]
fn every_defined_tool_has_an_area() {
    let definitions = tool_definitions();
    let unrouted: Vec<&str> = definitions.as_array().into_iter().flatten().filter_map(|tool| tool["name"].as_str()).filter(|name| *name != "call_integration_tool" && area_of(name).is_none()).collect();

    assert!(unrouted.is_empty(), "no area for {unrouted:?}");
}
