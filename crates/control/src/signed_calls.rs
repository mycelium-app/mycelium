use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(crate) const LIFETIME_SECONDS: i64 = 60;

pub(crate) struct Call<'a> {
    pub network: &'a str,
    pub audience: &'a str,
    pub group: Option<&'a str>,
    pub chat: &'a str,
    pub agent: &'a str,
    pub tool: &'a str,
    pub arguments: &'a Value,
}

#[derive(Serialize)]
struct Header<'a> {
    alg: &'a str,
    kid: &'a str,
}

#[derive(Serialize)]
struct Claims<'a> {
    iss: &'a str,
    aud: &'a str,
    iat: i64,
    exp: i64,
    jti: &'a str,
    group: Option<&'a str>,
    chat: &'a str,
    agent: &'a str,
    tool: &'a str,
    args: String,
}

pub(crate) fn sign(pair: &Ed25519KeyPair, call: &Call<'_>, issued_at: i64, id: &str) -> String {
    let kid = thumbprint(&URL_SAFE_NO_PAD.encode(pair.public_key().as_ref()));
    let header = json!(Header { alg: "EdDSA", kid: &kid });
    let claims = Claims {
        iss: call.network,
        aud: call.audience,
        iat: issued_at,
        exp: issued_at + LIFETIME_SECONDS,
        jti: id,
        group: call.group,
        chat: call.chat,
        agent: call.agent,
        tool: call.tool,
        args: arguments_hash(call.arguments),
    };
    let encoded_header = URL_SAFE_NO_PAD.encode(header.to_string());
    let encoded_claims = URL_SAFE_NO_PAD.encode(serde_json::to_string(&claims).unwrap_or_default());
    let signing_input = format!("{encoded_header}.{encoded_claims}");
    let signature = URL_SAFE_NO_PAD.encode(pair.sign(signing_input.as_bytes()).as_ref());

    format!("{signing_input}.{signature}")
}

pub(crate) fn thumbprint(public_key: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(canonical_json(&json!({"crv": "Ed25519", "kty": "OKP", "x": public_key})).as_bytes()))
}

pub(crate) fn arguments_hash(arguments: &Value) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(canonical_json(arguments).as_bytes()))
}

fn canonical_json(value: &Value) -> String {
    match value {
        Value::Null | Value::Bool(_) | Value::String(_) => value.to_string(),
        Value::Number(number) => canonical_number(number.as_f64().unwrap_or_default()),
        Value::Array(items) => format!("[{}]", items.iter().map(canonical_json).collect::<Vec<_>>().join(",")),
        Value::Object(object) => {
            let mut fields: Vec<(&String, &Value)> = object.iter().collect();
            fields.sort_by(|(left, _), (right, _)| left.encode_utf16().cmp(right.encode_utf16()));
            let written: Vec<String> = fields.into_iter().map(|(name, field)| format!("{}:{}", Value::String(name.clone()), canonical_json(field))).collect();

            format!("{{{}}}", written.join(","))
        }
    }
}

fn canonical_number(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }

    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((scientific.as_str(), "0"));
    let digits = mantissa.replace('.', "");
    let point = exponent.parse::<i32>().unwrap_or_default() + 1;
    let count = digits.len() as i32;
    let sign = if value < 0.0 { "-" } else { "" };
    let written = if count <= point && point <= 21 {
        format!("{digits}{}", "0".repeat((point - count) as usize))
    } else if 0 < point && point <= 21 {
        format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
    } else if -6 < point && point <= 0 {
        format!("0.{}{digits}", "0".repeat((-point) as usize))
    } else {
        let fraction = if count > 1 { format!(".{}", &digits[1..]) } else { String::new() };
        let direction = if point > 0 { "+" } else { "-" };

        format!("{}{fraction}e{direction}{}", &digits[..1], (point - 1).abs())
    };

    format!("{sign}{written}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const VECTORS: &str = include_str!("../tests/fixtures/signed-call-vectors.json");

    fn vectors() -> Value {
        serde_json::from_str(VECTORS).unwrap()
    }

    fn example_pair() -> Ed25519KeyPair {
        let key = &vectors()["privateKeyForTestsOnly"];
        let seed = URL_SAFE_NO_PAD.decode(key["d"].as_str().unwrap()).unwrap();
        let public = URL_SAFE_NO_PAD.decode(key["x"].as_str().unwrap()).unwrap();

        Ed25519KeyPair::from_seed_and_public_key(&seed, &public).unwrap()
    }

    fn claims_of(token: &str) -> Value {
        let payload = token.split('.').nth(1).unwrap();

        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap()
    }

    fn signed_like_the_first_vector(group: Option<&str>) -> String {
        let simple = vectors()["arguments"][0]["arguments"].clone();
        let call = Call { network: "harbour", audience: "https://harbour.example.com/mcp", group, chat: "chat-1", agent: "Release captain", tool: "read_page", arguments: &simple };

        sign(&example_pair(), &call, 1_799_064_000, "0b9f6c1e-5a0f-4b0c-8f52-9d5f0f6f3c11")
    }

    #[test]
    fn every_argument_hash_in_the_vectors_is_reproduced() {
        for vector in vectors()["arguments"].as_array().unwrap() {
            assert_eq!(canonical_json(&vector["arguments"]), vector["canonical"].as_str().unwrap(), "{}", vector["name"]);
            assert_eq!(arguments_hash(&vector["arguments"]), vector["hash"].as_str().unwrap(), "{}", vector["name"]);
        }
    }

    #[test]
    fn numbers_are_written_as_rfc_8785_says() {
        let written = canonical_json(&json!([1.0, -0.0, 1.5, 100, 1e21, 1e20, 0.000001, 0.0000001, -2.5e-9, 1.2345e25]));

        assert_eq!(written, "[1,0,1.5,100,1e+21,100000000000000000000,0.000001,1e-7,-2.5e-9,1.2345e+25]");
    }

    #[test]
    fn the_key_id_is_the_thumbprint_of_the_public_key() {
        let vectors = vectors();

        assert_eq!(thumbprint(vectors["publicKey"]["x"].as_str().unwrap()), vectors["keyId"].as_str().unwrap());
    }

    #[test]
    fn every_accepted_call_in_the_vectors_is_reproduced_byte_for_byte() {
        let calls = vectors()["calls"].as_array().unwrap().clone();

        assert_eq!(signed_like_the_first_vector(Some("g-work")), calls[0]["token"].as_str().unwrap());
        assert_eq!(signed_like_the_first_vector(None), calls[1]["token"].as_str().unwrap());
        assert_eq!(calls.iter().filter(|call| call["accepted"] == true).count(), 2);
    }

    #[test]
    fn each_refused_call_differs_from_what_is_signed_here_in_its_own_claim() {
        let ours = claims_of(&signed_like_the_first_vector(Some("g-work")));
        let refused: Vec<Value> = vectors()["calls"].as_array().unwrap().iter().filter(|call| call["accepted"] == false).cloned().collect();
        let reasons = [
            ("a call for another tool", "tool"),
            ("a call with other arguments", "args"),
            ("a call for another server", "aud"),
            ("a call from another network", "iss"),
            ("an expired call", "iat"),
            ("a call that lives too long", "exp"),
            ("a call without a chat", "chat"),
        ];

        for (name, claim) in reasons {
            let vector = refused.iter().find(|call| call["name"] == name).unwrap();
            let theirs = claims_of(vector["token"].as_str().unwrap());

            assert_ne!(theirs[claim], ours[claim], "{name}");
        }

        let other_key = refused.iter().find(|call| call["name"] == "a call that names another key").unwrap();
        let header = URL_SAFE_NO_PAD.decode(other_key["token"].as_str().unwrap().split('.').next().unwrap()).unwrap();
        let named: Value = serde_json::from_slice(&header).unwrap();

        assert_ne!(named["kid"], vectors()["keyId"]);
        assert_eq!(refused.len(), reasons.len() + 1);
    }

    #[test]
    fn a_call_lives_at_most_60_seconds_and_names_its_group_chat_agent_and_tool() {
        let claims = claims_of(&signed_like_the_first_vector(Some("g-work")));

        assert_eq!(claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap(), 60);
        assert_eq!((&claims["iss"], &claims["aud"]), (&json!("harbour"), &json!("https://harbour.example.com/mcp")));
        assert_eq!((&claims["group"], &claims["chat"], &claims["agent"], &claims["tool"]), (&json!("g-work"), &json!("chat-1"), &json!("Release captain"), &json!("read_page")));
    }
}
