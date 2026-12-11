use mycelium_control::test_support::local_speech::*;

#[test]
fn model_ids_are_owner_and_name_only() {
    assert!(valid_model_id("example/speech-small"));
    assert!(valid_model_id("Example.Org/model_v2.1"));
    assert!(!valid_model_id("speech-small"));
    assert!(!valid_model_id("example/../secrets"));
    assert!(!valid_model_id("example/.hidden"));
    assert!(!valid_model_id("a/b/c"));
    assert!(!valid_model_id("example/name with space"));
    assert!(!valid_model_id(""));
}

#[test]
fn only_top_level_files_are_wanted_and_safetensors_wins_over_pickled_weights() {
    let siblings: Vec<(String, u64)> = ["config.json", "model.safetensors", "pytorch_model.bin", "tf_model.h5", ".gitattributes", "onnx/model.onnx", "tokenizer.json", "modeling_custom.py"].iter().map(|name| (name.to_string(), 1)).collect();
    let wanted: Vec<String> = wanted_files(&siblings).into_iter().map(|(name, _)| name).collect();

    assert_eq!(wanted, ["config.json", "model.safetensors", "tokenizer.json", "modeling_custom.py"]);
}

#[test]
fn pickled_weights_are_kept_when_there_is_no_safetensors() {
    let siblings: Vec<(String, u64)> = ["config.json", "pytorch_model.bin"].iter().map(|name| (name.to_string(), 1)).collect();

    assert_eq!(wanted_files(&siblings).len(), 2);
}
