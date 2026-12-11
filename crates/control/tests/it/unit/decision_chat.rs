use serde_json::Value;
use serde_json::json;
use mycelium_control::test_support::decision_chat::*;

fn answer(question: Value, response: Value) -> Value {
    let prompt = prompt_for("q", &question, &json!("A customer asks where their refund is.")).unwrap();

    answer_from(&prompt, &response).unwrap()
}

fn with_top(entries: &[(&str, f64)]) -> Value {
    let top: Vec<Value> = entries.iter().map(|(token, probability)| json!({"token": token, "logprob": probability.ln()})).collect();

    json!({"choices": [{"message": {"content": entries[0].0}, "logprobs": {"content": [{"token": entries[0].0, "top_logprobs": top}]}}]})
}

#[test]
fn a_yes_or_no_question_is_the_probability_of_yes_normalised_over_the_yes_and_no_tokens() {
    let reply = answer(json!({"type": "noul", "instructions": "Urgent?"}), with_top(&[("Yes", 0.6), (" yes", 0.1), ("No", 0.1), ("Maybe", 0.2)]));

    assert!((reply["noul"].as_f64().unwrap() - 0.875).abs() < 1e-9, "{reply}");
    assert!(reply.get("probabilities_reported").is_none());
}

#[test]
fn a_choice_reports_each_option_by_name_with_the_best_as_the_choice() {
    let reply = answer(json!({"type": "choice", "instructions": "Which team?", "criteria": {"billing": "money", "support": "how to"}}), with_top(&[("B", 0.7), ("A", 0.3)]));

    assert_eq!(reply["choice"], "support");
    assert!((reply["probabilities"]["billing"].as_f64().unwrap() - 0.3).abs() < 1e-9);
    assert!((reply["confidence"].as_f64().unwrap() - 0.7).abs() < 1e-9);
}

#[test]
fn a_score_counts_levels_from_one() {
    let reply = answer(json!({"type": "score", "instructions": "How angry?", "criteria": ["calm", "annoyed", "furious"]}), with_top(&[("3", 0.5), ("2", 0.5)]));

    assert!(reply["score"] == 3 || reply["score"] == 2);
    assert_eq!(reply["probabilities"]["1"], 0.0);
}

#[test]
fn without_token_probabilities_the_spoken_option_is_certain_and_the_answer_says_so() {
    let reply = answer(json!({"type": "noul", "instructions": "Urgent?"}), json!({"choices": [{"message": {"content": "No."}}]}));

    assert_eq!(reply["noul"], 0.0);
    assert_eq!(reply["probabilities_reported"], false);
}

#[test]
fn a_reply_that_names_no_option_decides_nothing() {
    let prompt = prompt_for("q", &json!({"type": "noul", "instructions": "Urgent?"}), &json!("x")).unwrap();

    assert!(answer_from(&prompt, &json!({"choices": [{"message": {"content": "It depends."}}]})).is_err());
}

#[test]
fn a_box_question_and_a_choice_without_criteria_are_refused_in_words() {
    let subject = json!("x");

    assert!(prompt_for("where", &json!({"type": "box", "instructions": "the button"}), &subject).err().unwrap().contains("Jev server"));
    assert!(prompt_for("team", &json!({"type": "choice", "instructions": "Which?"}), &subject).err().unwrap().contains("needs criteria"));
}
