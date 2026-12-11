use mycelium_control::test_support::mcp_terminals::*;

#[test]
fn colour_codes_and_title_sequences_are_removed() {
    let output = b"\x1b]0;user@host\x07\x1b[32mgreen\x1b[0m done\r\nnext";

    assert_eq!(plain_text(output), "green done\nnext");
}

#[test]
fn a_progress_line_rewritten_with_a_carriage_return_keeps_only_its_last_state() {
    assert_eq!(plain_text(b"10%\r50%\r100%\r\n"), "100%\n");
}

#[test]
fn only_the_last_lines_are_returned() {
    assert_eq!(last_lines("a\nb\nc", 2), "b\nc");
}
