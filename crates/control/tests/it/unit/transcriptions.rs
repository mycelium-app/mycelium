use serde_json::json;
use mycelium_control::test_support::transcriptions::*;

#[test]
fn openrouter_takes_the_recording_as_base64_wav_in_json() {
    let body = openrouter_body("mistralai/voxtral-mini-transcribe-3-0", b"RIFF");

    assert_eq!(body, json!({"model": "mistralai/voxtral-mini-transcribe-3-0", "input_audio": {"data": "UklGRg==", "format": "wav"}}));
}
