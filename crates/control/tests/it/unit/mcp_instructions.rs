use mycelium_control::test_support::mcp_instructions::apply_edits;

#[test]
fn edits_apply_in_order_and_a_missing_or_repeated_old_text_is_refused() {
    assert_eq!(apply_edits("# Rules\nBe brief.\n", &[("Be brief.", "Be brief.\nNever commit unasked.")]).unwrap(), "# Rules\nBe brief.\nNever commit unasked.\n");
    assert!(apply_edits("# Rules\nBe brief.", &[("Be kind.", "x")]).unwrap_err().contains("is not in the text"));
    assert!(apply_edits("- a\n- a", &[("- a", "- b")]).unwrap_err().contains("appears 2 times"));
}
