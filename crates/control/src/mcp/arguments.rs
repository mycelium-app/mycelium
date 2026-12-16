use super::tool_definitions;
use serde_json::{Map, Number, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

const LARGEST_EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;

static SCHEMAS: LazyLock<HashMap<String, Value>> = LazyLock::new(|| {
    let definitions = tool_definitions();

    definitions.as_array().into_iter().flatten().filter_map(|tool| Some((tool["name"].as_str()?.to_string(), tool["inputSchema"].clone()))).collect()
});

pub fn typed_arguments(tool: &str, arguments: Value) -> Result<Value, String> {
    let Some(schema) = SCHEMAS.get(tool) else {
        return Ok(arguments);
    };

    typed(arguments, schema, "").map_err(|(path, needed)| match path.is_empty() {
        true => format!("{tool} did nothing. Its arguments must be {needed}."),
        false => format!("{tool} did nothing. {path} must be {needed}."),
    })
}

type Mismatch = (String, String);

fn typed(value: Value, schema: &Value, path: &str) -> Result<Value, Mismatch> {
    if value.is_null() {
        return Ok(value);
    }

    if let Some(options) = schema["oneOf"].as_array() {
        let mut text_first = options.iter().filter(|option| takes(option, "string")).chain(options.iter().filter(|option| !takes(option, "string")));
        let found = text_first.find_map(|option| typed(value.clone(), option, path).ok());

        return found.ok_or_else(|| (path.to_string(), options.iter().map(needed).collect::<Vec<_>>().join(", or ")));
    }

    let mismatch = || (path.to_string(), needed(schema));

    if schema.get("type").is_none() {
        return Ok(value);
    }

    let value = match value {
        Value::String(text) if !takes(schema, "string") => from_text(&text, schema).ok_or_else(mismatch)?,
        value => value,
    };

    match value {
        Value::String(text) => match schema["enum"].as_array() {
            None => Ok(Value::String(text)),
            Some(_) if text.trim().is_empty() => Ok(Value::Null),
            Some(choices) => choices.iter().find(|choice| choice.as_str() == Some(text.trim())).cloned().ok_or_else(mismatch),
        },
        Value::Bool(_) if takes(schema, "boolean") => Ok(value),
        Value::Number(_) if takes(schema, "number") => Ok(value),
        Value::Number(number) if takes(schema, "integer") => whole(&number).map(Value::Number).ok_or_else(mismatch),
        Value::Array(items) if takes(schema, "array") => items.into_iter().enumerate().map(|(index, item)| typed(item, &schema["items"], &format!("{path}[{index}]"))).collect::<Result<Vec<_>, _>>().map(Value::Array),
        Value::Object(fields) if takes(schema, "object") => {
            let fields = fields.into_iter().map(|(name, field)| {
                let described = schema["properties"].get(&name).unwrap_or(&schema["additionalProperties"]);
                let path = if path.is_empty() { name.clone() } else { format!("{path}.{name}") };

                Ok((name, typed(field, described, &path)?))
            });

            fields.collect::<Result<Map<_, _>, _>>().map(Value::Object)
        }
        Value::Null if takes(schema, "null") => Ok(value),
        _ => Err(mismatch()),
    }
}

fn types(schema: &Value) -> Vec<&str> {
    match &schema["type"] {
        Value::String(name) => vec![name.as_str()],
        names => names.as_array().into_iter().flatten().filter_map(Value::as_str).collect(),
    }
}

fn takes(schema: &Value, name: &str) -> bool {
    types(schema).contains(&name)
}

fn from_text(text: &str, schema: &Value) -> Option<Value> {
    let parsed: Value = serde_json::from_str(text).ok()?;

    match &parsed {
        Value::Bool(_) => (text == "true" || text == "false").then_some(parsed),
        Value::Number(_) => text.chars().all(|character| character.is_ascii_digit() || character == '-' || character == '.').then_some(parsed),
        Value::Null => (text == "null" && takes(schema, "null")).then_some(parsed),
        Value::Array(_) | Value::Object(_) => Some(parsed),
        Value::String(_) => None,
    }
}

fn whole(number: &Number) -> Option<Number> {
    if number.is_i64() || number.is_u64() {
        return Some(number.clone());
    }

    number.as_f64().filter(|number| number.fract() == 0.0 && number.abs() < LARGEST_EXACT_INTEGER).map(|number| Number::from(number as i64))
}

fn needed(schema: &Value) -> String {
    if let Some(allowed) = schema["enum"].as_array() {
        return format!("one of {}", allowed.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "));
    }

    let names = types(schema).into_iter().map(|name| match name {
        "boolean" => "a boolean, true or false",
        "integer" => "an integer",
        "number" => "a number",
        "array" => "a list",
        "object" => "an object",
        "null" => "null",
        _ => "text",
    });

    names.collect::<Vec<_>>().join(" or ")
}
