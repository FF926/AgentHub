//! Shared AskUserQuestion adapter for Claude Code's permission hook and
//! stream-json. The complete answer map belongs to the single original tool
//! request. No partial answers or missing/duplicate keys ever leave this process.
use super::{displayable, plain, DETAIL_LIMIT};
use crate::bridge::{self, Action, Connection};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub(crate) struct Form<'a> {
    input: &'a Value,
    fields: Vec<Field<'a>>,
    hook: bool,
}

struct Field<'a> {
    title: &'a str,
    header: &'a str,
    detail: String,
    labels: Vec<&'a str>,
    descriptions: Vec<&'a str>,
}

impl<'a> Form<'a> {
    pub(crate) fn parse(input: &'a Value, context: Option<&str>) -> Option<Self> {
        if input
            .as_object()?
            .keys()
            .any(|k| !matches!(k.as_str(), "questions" | "metadata"))
        {
            return None;
        }
        let questions = input["questions"]
            .as_array()
            .filter(|v| (1..=4).contains(&v.len()))?;
        let mut fields = vec![];
        for item in questions {
            if ["isSecret", "sensitive", "multiSelect"]
                .iter()
                .any(|key| !matches!(item.get(*key), None | Some(Value::Bool(false))))
            {
                return None;
            }
            let title = item["question"].as_str()?;
            let header = item["header"].as_str().unwrap_or("");
            let choices = item["options"].as_array()?;
            if !plain(title, 512)
                || matches!(title, "__proto__" | "constructor" | "prototype")
                || !(2..=4).contains(&choices.len())
                || (!header.is_empty() && (!plain(header, 96) || !displayable(header)))
                || fields.iter().any(|v: &Field| v.title == title)
            {
                return None;
            }
            let mut labels = vec![];
            let mut descriptions = vec![];
            let mut detail = context.map_or_else(|| title.into(), |s| format!("{s}\n\n{title}"));
            for ch in choices {
                let label = ch["label"].as_str()?;
                let desc = ch["description"].as_str().unwrap_or_default();
                if !plain(label, 96)
                    || labels.contains(&label)
                    || label.trim() != label
                    || ch.get("preview").is_some()
                    || ch.get("markdown").is_some()
                    || (!desc.is_empty() && !plain(desc, 512))
                {
                    return None;
                }
                labels.push(label);
                descriptions.push(desc);
                detail.push_str(&format!("\n{}. {label}  {desc}", labels.len()));
            }
            if detail.encode_utf16().count() > DETAIL_LIMIT || !displayable(&detail) {
                return None;
            }
            fields.push(Field {
                title,
                header,
                detail,
                labels,
                descriptions,
            });
        }
        Some(Self {
            input,
            fields,
            hook: context.is_some(),
        })
    }
    pub(super) fn page(&self, i: usize) -> Value {
        let q = &self.fields[i];
        json!({"status":"question","summary":q.title,"detail":q.detail,"options":q.labels,
            "optionDescriptions":q.descriptions,"questionHeader":q.header,
            "questionIndex":i+1,"questionCount":self.fields.len(),
            "canSkip":false,"canReturn":self.hook,"canText":true,"canReply":false})
    }
    // A synchronous hook has already published the first question. The CLI
    // publishes all questions here. The deadline covers the whole RPC.
    pub(crate) fn ask(
        &self,
        conn: &Connection,
        first: Option<&str>,
        timeout: Duration,
    ) -> Option<Value> {
        self.ask_until(
            conn,
            first,
            Instant::now() + timeout,
            bridge::deadline_ms(timeout),
        )
    }
    pub(super) fn ask_until(
        &self,
        conn: &Connection,
        first: Option<&str>,
        until: Instant,
        deadline_ms: u64,
    ) -> Option<Value> {
        self.collect(|i| {
            if Instant::now() >= until {
                return None;
            }
            let q = &self.fields[i];
            if !self.hook {
                bridge::chat_ephemeral(&conn.id, "assistant", q.title);
            }
            let expected = first.filter(|_| i == 0).map_or_else(
                || {
                    let mut page = self.page(i);
                    page["deadlineMs"] = json!(deadline_ms);
                    bridge::update(&conn.id, page)
                },
                str::to_owned,
            );
            if expected.is_empty() {
                return None;
            }
            let action = conn
                .rx
                .recv_timeout(until.checked_duration_since(Instant::now())?)
                .ok()
                .filter(|_| Instant::now() < until)?;
            if !self.hook {
                if let Action::Send { text, request } = &action {
                    if request == &expected {
                        bridge::chat_ephemeral(&conn.id, "user", text);
                    }
                }
            }
            Some((expected, action))
        })
    }
    pub(super) fn collect(
        &self,
        mut next: impl FnMut(usize) -> Option<(String, Action)>,
    ) -> Option<Value> {
        let mut answers = serde_json::Map::new();
        for (i, q) in self.fields.iter().enumerate() {
            let (expected, action) = next(i)?;
            match action {
                Action::Send { request, text }
                    if !expected.is_empty()
                        && request == expected
                        && !text.trim().is_empty()
                        && text.len() <= 32768
                        && !text.contains('\0') =>
                {
                    answers.insert(q.title.to_owned(), Value::String(text));
                }
                // Only hooks can relinquish a question to the original
                // client. This is not a deny, allow, or fabricated answer.
                Action::ReturnNative { request }
                    if self.hook && !expected.is_empty() && request == expected =>
                {
                    return Some(Value::Null)
                }
                _ => return None,
            }
        }
        let mut updated = self.input.clone();
        updated["answers"] = Value::Object(answers);
        Some(updated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn form() -> Value {
        json!({"metadata":{"source":"map"},"questions":[
        {"header":"图层","question":"选择图层","options":[{"label":"地形","description":"坡度"},{"label":"影像","description":"卫星"}]},
        {"question":"选择颜色","options":[{"label":"红色"},{"label":"蓝色"}]}]})
    }
    #[test]
    fn every_field_is_validated_before_any_answer_is_requested() {
        for (k, v) in [
            ("question", json!("选择图层")),
            ("multiSelect", json!(true)),
            ("header", json!("a\u{202e}")),
            ("isSecret", json!(true)),
            ("sensitive", json!(true)),
            ("question", json!("__proto__")),
        ] {
            let mut input = form();
            input["questions"][1][k] = v;
            assert!(Form::parse(&input, None).is_none());
        }
    }
    #[test]
    fn hooked_multi_question_uses_a_single_answer_map_and_no_partial_approval() {
        let raw = form();
        let q = Form::parse(&raw, Some("context")).unwrap();
        assert_eq!(q.page(0)["questionHeader"], "图层");
        assert_eq!(q.page(1)["questionCount"], 2);
        assert_eq!(q.page(0)["optionDescriptions"], json!(["坡度", "卫星"]));
        assert_eq!(q.page(1)["questionIndex"], 2);
        let answer = |i: usize| Action::Send {
            request: i.to_string(),
            text: ["地形", "自定义"][i].into(),
        };
        let res = q.collect(|i| Some((i.to_string(), answer(i)))).unwrap();
        assert_eq!(
            res["answers"],
            json!({"选择图层":"地形","选择颜色":"自定义"})
        );
        assert_eq!(res["metadata"], raw["metadata"]);
        assert!(q.collect(|i| Some((i.to_string(), answer(0)))).is_none());
        let hand_back = |i: usize| {
            Some((
                i.to_string(),
                if i == 0 {
                    answer(i)
                } else {
                    Action::ReturnNative {
                        request: "1".into(),
                    }
                },
            ))
        };
        assert_eq!(q.collect(hand_back), Some(Value::Null));
        let cli = Form::parse(&raw, None).unwrap();
        assert_eq!(cli.page(1)["canSkip"], false);
        assert_eq!(cli.page(1)["canReturn"], false);
        assert_eq!(q.page(1)["canReturn"], true);
        assert_eq!(q.page(1)["canSkip"], false);
        assert!(cli.collect(hand_back).is_none());
    }
}
