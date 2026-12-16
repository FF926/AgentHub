//! ACP v1 elicitation/create. Only the caller in received() owns the RPC ID.
//! Keep one form in memory, bind each page to a fresh Hub nonce, and deliver
//! one typed result back on that same session's wire.
use super::{bridge, text, Action, Connection, Duration, Instant, Value};
use serde_json::json;

struct Field<'a> {
    name: &'a str,
    other: Option<&'a str>,
    required: bool,
    card: Value,
    choices: Vec<(&'a str, Value)>,
}

impl Field<'_> {
    fn value(&self, text: &str) -> Option<(&str, Value)> {
        if self.choices.is_empty() {
            return Some((self.name, json!(text)));
        }
        if let Some((_, value)) = self.choices.iter().find(|(label, _)| *label == text) {
            return Some((self.name, value.clone()));
        }
        self.other.map(|key| (key, json!(text)))
    }
}

fn plain(s: &str) -> bool {
    s.trim() == s && !s.is_empty() && !s.chars().any(|c| c.is_control() ||
        matches!(c,'\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
}

fn field<'a>(name: &'a str, schema: &'a Value, message: &str, required: bool) -> Option<Field<'a>> {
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
        "questionHeader":header});
    Some(Field {
        name,
        other: None,
        required,
        card,
        choices,
    })
}

// AGY may add a sibling "key_other" property for a single-choice question.
// Match only ordinary, optional strings on both sides. A required choice
// cannot be inferred from free text. Never skip validation of the sibling.
fn pair_other(fields: &mut Vec<Field<'_>>, schema: &Value) {
    if !schema.as_object().is_some_and(|obj| {
        obj.keys().all(|key| {
            matches!(
                key.as_str(),
                "$schema"
                    | "type"
                    | "title"
                    | "description"
                    | "properties"
                    | "required"
                    | "additionalProperties"
            )
        })
    }) {
        return;
    }
    let props = &schema["properties"];
    for i in (0..fields.len()).rev() {
        let other = &fields[i];
        let Some(base) = other.name.strip_suffix("_other") else {
            continue;
        };
        if base.ends_with("_other")
            || other.required
            || !other.choices.is_empty()
            || props.get(format!("{}_other", other.name)).is_some()
            || !props[other.name].as_object().is_some_and(|obj| {
                obj.iter().all(|(k, v)| match k.as_str() {
                    "type" => v == "string",
                    "title" | "description" => v.as_str().is_some_and(|s| {
                        s.eq_ignore_ascii_case("other") || matches!(s, "其他" | "其它" | "自定义")
                    }),
                    _ => false,
                })
            })
        {
            continue;
        }
        let Some(main) = fields.iter().position(|q| {
            q.name == base
                && !q.required
                && !q.choices.is_empty()
                && props[q.name]["type"] == "string"
                && props[q.name].as_object().is_some_and(|obj| {
                    obj.keys().all(|k| {
                        matches!(
                            k.as_str(),
                            "type" | "enum" | "oneOf" | "title" | "description"
                        )
                    })
                })
        }) else {
            continue;
        };
        let name = other.name;
        fields[main].other = Some(name);
        fields[main].card["canText"] = json!(true);
        fields.remove(i);
    }
}

fn parse<'a>(p: &'a Value, agent: &str) -> Option<Vec<Field<'a>>> {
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
    let mut fields = props
        .iter()
        .map(|(key, value)| field(key, value, message, required.contains(key.as_str())))
        .collect::<Option<Vec<_>>>()?;
    if agent == "Antigravity" && p["mode"] == "form" {
        pair_other(&mut fields, schema);
    }
    let count = fields.len();
    let optional = fields.iter().all(|field| !field.required);
    for (index, field) in fields.iter_mut().enumerate() {
        field.card["questionIndex"] = json!(index + 1);
        field.card["questionCount"] = json!(count);
        field.card["canSkip"] = json!(!field.required || count == 1);
        if count == 1 {
            field.card["skipHint"] = json!("跳过将取消本次问卷");
        } else if optional {
            field.card["skipHint"] = json!("全部跳过将取消本次问卷");
        }
    }
    Some(fields)
}

pub(super) fn answer(c: &Connection, p: &Value, agent: &str) -> Value {
    let Some(fields) = parse(p, agent) else {
        return json!({"action":"decline"});
    };
    let cancel = json!({"action":"cancel"});
    let mut content = serde_json::Map::new();
    let limit = Duration::from_secs(180);
    let deadline = Instant::now() + limit;
    let deadline_ms = bridge::deadline_ms(limit);
    for mut item in fields {
        if let Some(title) = item.card["summary"].as_str() {
            bridge::chat_ephemeral(&c.id, "assistant", title);
        }
        item.card["deadlineMs"] = json!(deadline_ms);
        let req = bridge::update(&c.id, item.card.take());
        if req.is_empty() || Instant::now() >= deadline {
            return cancel;
        }
        match c
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            _ if Instant::now() >= deadline => return cancel,
            Ok(Action::Send { request, text }) if request == req && !text.trim().is_empty() => {
                let Some((key, value)) = item.value(&text) else {
                    return cancel;
                };
                bridge::chat_ephemeral(&c.id, "user", &text);
                content.insert(key.to_owned(), value);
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

    fn agy_pair() -> Value {
        json!({"mode":"form", "message":"选择底图", "requestedSchema":{"type":"object","properties":{
            "kind":{"type":"string","oneOf":[{"title":"影像","const":"satellite"}]},
            "kind_other":{"type":"string","title":"其他"},
            "show":{"type":"boolean"}
        }}})
    }

    #[test]
    fn optional_own_choice_binds_to_just_one_original_key() {
        let p = agy_pair();
        let fields = parse(&p, "Antigravity").unwrap();
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].card["questionCount"], 2);
        assert_eq!(fields[1].card["questionIndex"], 2);
        assert_eq!(fields[0].card["canText"], true);
        assert_eq!(fields[0].value("影像"), Some(("kind", json!("satellite"))));
        assert_eq!(
            fields[0].value("用户图层"),
            Some(("kind_other", json!("用户图层")))
        );
        let other_agent = parse(&p, "ZCode").unwrap();
        assert_eq!(other_agent.len(), 3);
        assert_eq!(other_agent[0].value("用户图层"), None);
    }

    #[test]
    fn no_guessing_for_required_unrelated_or_nested_fields() {
        for name in ["kind", "kind_other"] {
            let mut p = agy_pair();
            p["requestedSchema"]["required"] = json!([name]);
            assert_eq!(parse(&p, "Antigravity").unwrap().len(), 3);
        }
        for field in [
            json!({"type":"boolean"}),
            json!({"type":"string","enum":["a","b"]}),
            json!({"type":"string","title":"另一个独立问题"}),
            json!({"type":"string","default":"文字"}),
        ] {
            let mut p = agy_pair();
            p["requestedSchema"]["properties"]["kind_other"] = field;
            assert_eq!(parse(&p, "Antigravity").unwrap().len(), 3);
        }
        let mut p = agy_pair();
        p["requestedSchema"]["properties"]["kind_other_other"] = json!({"type":"string"});
        assert_eq!(parse(&p, "Antigravity").unwrap().len(), 4);
        let mut p = agy_pair();
        p["requestedSchema"]["properties"]["kind_other"]["sensitive"] = json!(true);
        assert!(parse(&p, "Antigravity").is_none());
    }

    #[test]
    fn form_refuses_sensitive_incomplete_or_ambiguous_prompts() {
        let mut p = json!({"message":"选择","requestedSchema":{"type":"object","properties":{
            "layer":{"type":"string","enum":["A","B"]},"enabled":{"type":"boolean"}},"required":["layer"]}});
        let form = parse(&p, "Antigravity").unwrap();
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
            assert!(parse(&p, "Antigravity").is_none());
        }
        p["requestedSchema"]["properties"]["layer"] = json!({"type":"string"});
        p["requestedSchema"]["required"] = json!(["missing"]);
        assert!(parse(&p, "Antigravity").is_none());
    }
}
