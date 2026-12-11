use mycelium_control::test_support::transcripts::*;

#[test]
fn plain_relative_paths_are_accepted() {
    assert!(safe_relative("projects/-home-me-app/abc.jsonl").is_some());
}

#[test]
fn traversal_absolute_and_odd_paths_are_rejected() {
    for path in ["", "../escape", "a/../../escape", "/etc/passwd", "./a", "a\\b", "a\0b", ".."] {
        assert!(safe_relative(path).is_none(), "{path:?} should be rejected");
    }
}
