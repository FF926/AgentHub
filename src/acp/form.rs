//! ACP v1 elicitation/create. Only the caller in received() owns the RPC ID.
//! Keep one form in memory, bind each page to a fresh Hub nonce, and deliver
//! one typed result back on that same session's wire.
use super::{bridge, text, Action, Connection, Duration, Instant, Value};
use serde_json::json;

struct Field<'a> {
    name: &'a str,
    required: bool,
    card: Value,
    choices: Vec<(&'a str, Value)>,
}

fn plain(s: &str) -> bool {
    s.trim() == s && !s.is_empty() && !s.chars().any(|c| c.is_control() ||
        matches!(c,'\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
}

fn field<'a>(
    name: &'a str,
    schema: &'a Value,
    message: &str,
    required: bool,
    index: usize,
    count: usize,
) -> Option<Field<'a>> {
    if name.len() > 128
        || !plain(name)
        || !schema["format"].is_null()
        || matches!(name, "__proto__" | "constructor" | "prototype")
        || ["isSecret", "sensitive", "writeOnly"]
            .iter()
            .any(|field| !matches!(schema.get(*field), None | Some(Value::Bool(false))))
        || !schema["pattern"].is_null()
        || !schema["minLength"].is_null()
        || !schema["maxLength"].is_null()
    {
        return None;
    }
    let header = schema["title"].as_str().unwrap_or(name);
    let description = schema["description"].as_str().unwrap_or_default();
    if !plain(header)
        || header.chars().count() > 96
        || description.chars().count() > 512
        || (!description.is_empty() && !plain(description))
    {
        return None;
    }
    let mut choices: Vec<(&str, Value)> = Vec::new();
    let mut descriptions = Vec::new();
    let mut add = |label: &'a str, value: Value, desc: &'a str| -> Option<()> {
        if label.chars().count() > 96
            || !plain(label)
            || choices.iter().any(|(l, v)| *l == label || *v == value)
            || (!desc.is_empty() && (!plain(desc) || desc.chars().count() > 512))
        {
            return None;
        }
        choices.push((label, value));
        descriptions.push(desc);
        Some(())
    };
    match (&schema["type"], &schema["enum"], &schema["oneOf"]) {
        (ty, Value::Null, Value::Null) if ty == "boolean" => {
            add("是", Value::Bool(true), "")?;
            add("否", Value::Bool(false), "")?;
        }
        (ty, Value::Array(values), Value::Null)
            if ty == "string" && (1..=12).contains(&values.len()) =>
        {
            for value in values {
                add(value.as_str()?, value.clone(), "")?;
            }
        }
        (ty, Value::Null, Value::Array(values))
            if ty == "string" && (1..=12).contains(&values.len()) =>
        {
            for item in values {
                let raw = text(&item["const"], 512)?;
                if !plain(raw) {
                    return None;
                }
                add(
                    item["title"].as_str()?,
                    json!(raw),
                    item["description"].as_str().unwrap_or(""),
                )?;
            }
        }
        (ty, Value::Null, Value::Null) if ty == "string" => {}
        _ => return None,
    }
    let mut summary = message.to_owned();
    if !description.is_empty() && description != message {
        summary.push_str(" · ");
        summary.push_str(description);
    }
    if summary.chars().count() > 512 {
        return None;
    }
    let mut detail = summary.clone();
    for ((label, _), desc) in choices.iter().zip(&descriptions) {
        detail.push_str(&format!("\n• {label}　{desc}"));
    }
    if detail.encode_utf16().count() > 4096 {
        return None;
    }
    let card = json!({"status":"question","summary":summary,"detail":detail,"canText":choices.is_empty(),
        "options":choices.iter().map(|x|x.0).collect::<Vec<_>>(),"optionDescriptions":descriptions,
        "questionHeader":header, "questionIndex":index+1,"questionCount":count,
        "canSkip":!required || count==1});
    Some(Field {
        name,
        required,
        card,
        choices,
    })
}

fn parse(p: &Value) -> Option<Vec<Field<'_>>> {
    let message = text(&p["message"], 1024)?;
    let schema = &p["requestedSchema"];
    if !(p["mode"].is_null() || p["mode"] == "form")
        || !p["url"].is_null()
        || schema["type"] != "object"
        || p["isSecret"] == true
        || p["sensitive"] == true
    {
        return None;
    }
    let props = schema["properties"]
        .as_object()
        .filter(|v| (1..=8).contains(&v.len()))?;
    let mut required = std::collections::HashSet::new();
    if !schema["required"].is_null() {
        for name in schema["required"].as_array()? {
            let s = name.as_str()?;
            if !props.contains_key(s) || !required.insert(s) {
                return None;
            }
        }
    }
    props
        .iter()
        .enumerate()
        .map(|(i, (key, value))| {
            field(
                key,
                value,
                message,
                required.contains(key.as_str()),
                i,
                props.len(),
            )
        })
        .collect()
}

pub(super) fn answer(c: &Connection, p: &Value) -> Value {
    let Some(fields) = parse(p) else {
        return json!({"action":"decline"});
    };
    let cancel = json!({"action":"cancel"});
    let mut content = serde_json::Map::new();
    let deadline = Instant::now() + Duration::from_secs(180);
    for item in fields {
        if let Some(title) = item.card["summary"].as_str() {
            bridge::chat_ephemeral(&c.id, "assistant", title);
        }
        let req = bridge::update(&c.id, item.card);
        if req.is_empty() || Instant::now() >= deadline {
            return cancel;
        }
        match c
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(Action::Send { request, text }) if request == req && !text.trim().is_empty() => {
                let value = if item.choices.is_empty() {
                    json!(text)
                } else if let Some((_, v)) = item.choices.into_iter().find(|v| v.0 == text) {
                    v
                } else {
                    return cancel;
                };
                bridge::chat_ephemeral(&c.id, "user", &text);
                content.insert(item.name.to_owned(), value);
            }
            Ok(Action::Skip { request }) if request == req && !item.required => {}
            _ => return cancel,
        }
    }
    if content.is_empty() {
        cancel
    } else {
        json!({"action":"accept","content":content})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn form_refuses_sensitive_incomplete_or_ambiguous_prompts() {
        let mut p = json!({"message":"选择","requestedSchema":{"type":"object","properties":{
            "layer":{"type":"string","enum":["A","B"]},"enabled":{"type":"boolean"}},"required":["layer"]}});
        let form = parse(&p).unwrap();
        assert_eq!(form[0].choices[1].1, false);
        assert_eq!(form[1].card["canSkip"], false);
        assert_eq!(form[0].card["canSkip"], true);
        for bad in [
            json!({"type":"string","isSecret":true}),
            json!({"type":"string","sensitive":true}),
            json!({"type":"string","writeOnly":true}),
            json!({"type":"string","format":"password"}),
            json!({"type":"string","enum":["A","A"]}),
            json!({"type":"string","oneOf":[{"title":"选项","const":"A"},{"title":"选项","const":"B"}]}),
            json!({"type":"string","oneOf":[{"title":"选项","const":"A"},{"title":"选项二","const":"A"}]}),
        ] {
            p["requestedSchema"]["properties"]["layer"] = bad;
            assert!(parse(&p).is_none());
        }
        p["requestedSchema"]["properties"]["layer"] = json!({"type":"string"});
        p["requestedSchema"]["required"] = json!(["missing"]);
        assert!(parse(&p).is_none());
    }
}
