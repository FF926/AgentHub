//! Passive file formats. We never infer approval permissions from text,
//! expose a tool payload, or reconstruct a path from a project slug.
use super::*;
use std::collections::HashSet;

fn records(raw: &str) -> impl Iterator<Item = Value> + '_ {
    raw.lines()
        .filter(|s| s.len() <= 1024 * 1024)
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(Value::is_object)
}

fn strings(v: &Value) -> impl Iterator<Item = &str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str)
}

// Cursor and WorkBuddy wrap the real prompt in <user_query>. Other
// blocks may include the entire editor context, images or a tool response.
fn visible(s: &str, user: bool) -> Option<&str> {
    let s = s.trim();
    if user {
        if let Some((_, body)) = s.split_once("<user_query>") {
            return Some(body.split_once("</user_query>")?.0.trim());
        }
        if s.starts_with('<') || s.starts_with("@scene:") {
            return None;
        }
    }
    (!s.is_empty() && !s.starts_with("<think>") && !s.starts_with("<thinking>")).then_some(s)
}

fn body(content: &Value, user: bool) -> String {
    if let Some(s) = content.as_str() {
        return visible(s, user).unwrap_or_default().to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| {
            if part["thought"] == true
                || part["hidden"] == true
                || !matches!(
                    part["type"].as_str(),
                    None | Some("text" | "input_text" | "output_text")
                )
            {
                return None;
            }
            let text = part.as_str().or_else(|| part["text"].as_str())?;
            visible(text, user)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn emit(chat: &mut Chat, user: bool, content: &Value, event: &Value, has_tools: bool) {
    let text = body(content, user);
    if !text.is_empty() {
        chat.push(
            if user { "user" } else { "assistant" },
            &text,
            unix(&event["timestamp"]),
        );
        chat.status = if user || has_tools { "running" } else { "done" };
    } else if has_tools {
        chat.status = "running";
    }
}

fn metadata(chat: &mut Chat, row: &Value) {
    if let Some(path) = row["cwd"].as_str().filter(|s| !s.is_empty()) {
        chat.cwd = path.to_owned();
    }
}

fn usage(chat: &mut Chat, total: &Value) {
    chat.tokens = chat.tokens.saturating_add(total.as_u64().unwrap_or(0));
}

// google-gemini/gemini-cli packages/core/src/services/chatRecording{Types,Service}.ts.
// A Gemini JSONL log is an edit stream. Resolve replacements and rewind
// BEFORE extracting titles, usage and messages, so removed text stays gone.
fn gemini(chat: &mut Chat, raw: &str, clipped: bool) -> Option<()> {
    let mut order: Vec<String> = Vec::new();
    let mut messages = std::collections::HashMap::<String, Value>::new();
    let whole = (!clipped)
        .then(|| serde_json::from_str::<Value>(raw).ok())
        .flatten();
    let lines = whole.is_none().then(|| records(raw)).into_iter().flatten();
    for mut row in whole.into_iter().chain(lines) {
        if row["kind"] == "subagent" || row["$set"]["kind"] == "subagent" {
            return None;
        }
        if let Some(id) = row["$rewindTo"].as_str() {
            let at = order.iter().position(|s| s == id).unwrap_or(0);
            for removed in order.drain(at..) {
                messages.remove(&removed);
            }
        } else if let Some(patch) = row.get("$patch") {
            for upd in
                std::iter::once(patch).chain(patch["updates"].as_array().into_iter().flatten())
            {
                if let (Some(id), Some(content)) = (upd["id"].as_str(), upd.get("content")) {
                    if let Some(saved) = messages.get_mut(id) {
                        saved["content"] = content.clone();
                        saved["displayContent"] = Value::Null;
                    }
                }
            }
            for id in strings(&patch["removeIds"]) {
                messages.remove(id);
            }
            let mut seen = HashSet::new();
            let moved: Vec<_> = strings(&patch["orderIds"])
                .filter(|id| messages.contains_key(*id) && seen.insert(*id))
                .map(str::to_owned)
                .collect();
            if !moved.is_empty() || patch["removeIds"].is_array() {
                order.retain(|s| messages.contains_key(s) && !seen.contains(s.as_str()));
                order.extend(moved);
            }
        } else {
            let list = if row.get("$set").is_some() {
                row.get_mut("$set").and_then(|set| set.get_mut("messages"))
            } else {
                row.get_mut("messages")
            };
            let batch = if let Some(items) = list.and_then(Value::as_array_mut) {
                messages.clear();
                order.clear();
                std::mem::take(items)
            } else {
                vec![row]
            };
            for item in batch {
                if let Some(id) = item["id"].as_str() {
                    let id = id.to_owned();
                    if messages.insert(id.clone(), item).is_none() {
                        order.push(id);
                    }
                }
            }
        }
    }
    for id in order {
        let e = messages.get(&id)?;
        let has_tools = e["toolCalls"].as_array().is_some_and(|t| !t.is_empty());
        match e["type"].as_str() {
            Some("user") => {
                let shown = e
                    .get("displayContent")
                    .filter(|d| !d.is_null())
                    .unwrap_or(&e["content"]);
                emit(chat, true, shown, e, false);
            }
            Some("gemini") => {
                emit(chat, false, &e["content"], e, has_tools);
                usage(chat, &e["tokens"]["total"]);
            }
            Some("error") => chat.status = "error",
            _ => (),
        }
    }
    Some(())
}

// QwenLM/qwen-code packages/core/src/services/chatRecordingService.ts.
// Parent pointers mark the surviving branch on rewind. An unknown parent
// may precede our bounded window, so discard the orphaned prefix.
fn qwen(chat: &mut Chat, raw: &str) {
    let mut branch = Vec::<Value>::new();
    for event in records(raw).filter(|e| e["isSidechain"] != true && e["agentId"].is_null()) {
        if event["subtype"] == "session_clear" {
            branch.clear();
        } else if event["subtype"] == "rewind" {
            let keep = event["parentUuid"]
                .as_str()
                .and_then(|id| branch.iter().rposition(|e| e["uuid"] == id))
                .map_or(0, |i| i + 1);
            branch.truncate(keep);
        }
        branch.push(event);
    }
    for e in branch {
        let parts = &e["message"]["parts"];
        let payload = &e["systemPayload"];
        let source = e["provenance"].as_str();
        let subtype = e["subtype"].as_str();
        match e["type"].as_str() {
            Some("user")
                if matches!(source, None | Some("real_user"))
                    && matches!(subtype, None | Some("mid_turn_user_message")) =>
            {
                metadata(chat, &e);
                emit(chat, true, parts, &e, false);
            }
            Some("assistant") if matches!(source, None | Some("assistant_output")) => {
                let tools = parts
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|p| !p["functionCall"].is_null());
                emit(chat, false, parts, &e, tools);
                usage(chat, &e["usageMetadata"]["totalTokenCount"]);
            }
            Some("system") if subtype == Some("turn_result") => {
                chat.status = match payload["state"].as_str() {
                    Some("completed") => "done",
                    Some("error") => "error",
                    Some("cancelled") => "idle",
                    _ => chat.status,
                };
            }
            Some("system") if subtype == Some("custom_title") => {
                if let Some(title) = payload["customTitle"].as_str() {
                    chat.title = crate::observe::caption(title);
                }
            }
            _ => (),
        }
    }
}

// openlinkos/origin docs/sources.md (Cursor transcripts; not state.vscdb).
// A tool-use message and an intermediate text fragment do not end a turn.
fn cursor(chat: &mut Chat, raw: &str) {
    for event in records(raw).filter(|e| e["isSidechain"] != true) {
        if event["type"] == "turn_ended" {
            if chat
                .messages
                .last()
                .is_some_and(|e| e["role"] == "assistant")
            {
                chat.status = "done";
            }
            continue;
        }
        let role = event["role"].as_str().or_else(|| event["type"].as_str());
        let msg = &event["message"];
        match role {
            Some("user") if event["isMeta"] != true => {
                metadata(chat, &event);
                emit(chat, true, &msg["content"], &event, false);
            }
            Some("assistant") => {
                let parts = &msg["content"];
                let tools = parts
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|p| p["type"] == "tool_use");
                emit(chat, false, parts, &event, tools);
                if !tools && msg["stop_reason"] != "end_turn" {
                    chat.status = "idle";
                }
            }
            _ => (),
        }
    }
}

// github.com/github/copilot-cli/issues/3551 and docs.github.com/en/copilot/
// how-tos/copilot-sdk/features/streaming-events. Complete messages only,
// never incremental deltas, tool arguments or transformedContent.
fn copilot(chat: &mut Chat, raw: &str) {
    for e in records(raw) {
        let data = &e["data"];
        if e["ephemeral"] == true || !e["agentId"].is_null() || !data["parentToolCallId"].is_null()
        {
            continue;
        }
        match e["type"].as_str() {
            Some("session.start") => metadata(chat, &data["context"]),
            Some("user.message")
                if data["isAutopilotContinuation"] != true
                    && !matches!(
                        data["source"].as_str(),
                        Some("autopilot" | "system" | "agent")
                    ) =>
            {
                emit(chat, true, &data["content"], &e, false);
            }
            Some("assistant.message") => {
                let tools = data["toolRequests"]
                    .as_array()
                    .is_some_and(|t| !t.is_empty());
                emit(chat, false, &data["content"], &e, tools);
            }
            Some("session.error") => chat.status = "error",
            Some("abort") | Some("session.idle") if chat.status == "running" => {
                chat.status = "idle"
            }
            Some("assistant.usage") => {
                usage(chat, &data["inputTokens"]);
                usage(chat, &data["outputTokens"]);
            }
            _ => (),
        }
    }
}

// yetone/magpie internal/sessions/{workbuddy,transcript_workbuddy}.go:
// CodeBuddy Code, WorkBuddy CN and WorkBuddy AI share this file format.
fn buddy(chat: &mut Chat, raw: &str) {
    let mut totals = std::collections::HashMap::new();
    let mut custom = false;
    for e in records(raw) {
        let provider = &e["providerData"];
        let counts = &provider["usage"];
        if counts.is_object() {
            let count = |name: &str, legacy: &str| {
                counts[name]
                    .as_u64()
                    .or_else(|| counts[legacy].as_u64())
                    .unwrap_or(0)
            };
            let tokens = count("inputTokens", "input_tokens")
                .saturating_add(count("outputTokens", "output_tokens"));
            if let Some(id) = provider["messageId"].as_str().filter(|s| !s.is_empty()) {
                totals.insert(id.to_owned(), tokens);
            } else {
                chat.tokens = chat.tokens.saturating_add(tokens);
            }
        }
        match e["type"].as_str() {
            Some("message") if matches!(e["role"].as_str(), Some("user" | "assistant")) => {
                metadata(chat, &e);
                emit(chat, e["role"] == "user", &e["content"], &e, false);
            }
            Some("function_call") => chat.status = "running",
            Some("custom-title") => {
                if let Some(title) = e["customTitle"].as_str() {
                    chat.title = crate::observe::caption(title);
                    custom = true;
                }
            }
            Some("ai-title") if !custom => {
                if let Some(title) = e["aiTitle"].as_str() {
                    chat.title = crate::observe::caption(title);
                }
            }
            _ => (),
        }
    }
    chat.tokens = totals.into_values().fold(chat.tokens, u64::saturating_add);
}

pub(super) fn parse(agent: &str, raw: &str, clipped: bool) -> Option<Chat> {
    let mut chat = Chat::default();
    match agent {
        "Gemini CLI" => gemini(&mut chat, raw, clipped)?,
        "Qwen Code" => qwen(&mut chat, raw),
        "Cursor" => cursor(&mut chat, raw),
        "Copilot CLI" => copilot(&mut chat, raw),
        "CodeBuddy" | "WorkBuddy" | "WorkBuddy AI" => buddy(&mut chat, raw),
        _ => return None,
    }
    (!chat.messages.is_empty()).then_some(chat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini_edits_rewind_and_usage_are_replayed_before_render() {
        let raw = r#"{"kind":"main","sessionId":"main"}
{"type":"user","id":"q","content":[{"text":"internal"}],"displayContent":"hello"}
{"type":"gemini","id":"a","content":"partial","tokens":{"total":13}}
{"type":"gemini","id":"a","content":"second","tokens":{"total":15}}
{"type":"user","id":"z","content":"rewound"}
{"$rewindTo":"z"}
{"$patch":{"updates":[{"id":"a","content":[{"text":"hidden","thought":true},{"text":"visible"}]}]}}
{"$set":{"summary":"do not add to transcript"}}"#;
        let chat = parse("Gemini CLI", raw, false).unwrap();
        assert_eq!(chat.messages.len(), 2);
        assert_eq!(chat.messages[0]["text"], "hello");
        assert_eq!(chat.messages[1]["text"], "visible");
        assert_eq!(chat.tokens, 15);
        assert_eq!(chat.status, "done");
        let old = r#"{"messages":[{"id":"a","type":"gemini","content":"working","toolCalls":[{"id":"call"}]}]}"#;
        assert_eq!(parse("Gemini CLI", old, false).unwrap().status, "running");
        assert!(parse(
            "Gemini CLI",
            &raw.replace("\"main\"", "\"subagent\""),
            false
        )
        .is_none());
    }

    #[test]
    fn qwen_branch_and_real_author_filters() {
        let raw = r#"{"type":"user","uuid":"a","message":{"parts":[{"text":"task"}]}}
{"type":"user","uuid":"b","message":{"parts":[{"text":"deleted"}]}}
{"type":"system","subtype":"rewind","parentUuid":"a"}
{"type":"user","provenance":"mod_prompt","message":{"parts":[{"text":"internal"}]}}
{"type":"user","subtype":"notification","message":{"parts":[{"text":"system"}]}}
{"type":"assistant","message":{"parts":[{"text":"working"},{"functionCall":{"args":"secret"}}]}}
{"type":"tool_result","message":{"parts":[{"text":"log"}]}}
{"type":"assistant","message":{"parts":[{"thought":true,"text":"reasoning"},{"text":"final"}]},"usageMetadata":{"totalTokenCount":10}}
{"type":"system","subtype":"turn_result","systemPayload":{"state":"completed"}}"#;
        let chat = parse("Qwen Code", raw, true).unwrap();
        assert_eq!(chat.messages.len(), 3);
        assert_eq!(chat.messages[2]["text"], "final");
        assert_eq!(chat.status, "done");
        assert_eq!(chat.tokens, 10);
    }

    #[test]
    fn cursor_turn_marker_and_copilot_messages() {
        let raw = r#"{"role":"user","message":{"content":[{"type":"text","text":"<timestamp>hidden</timestamp><user_query>what</user_query>"}]}}
{"role":"assistant","message":{"content":[{"type":"text","text":"answer"}]}}
{"type":"turn_ended"}"#;
        let chat = parse("Cursor", raw, false).unwrap();
        assert_eq!(chat.messages[0]["text"], "what");
        assert_eq!(chat.status, "done");
        let raw = r#"{"type":"user.message","data":{"content":"question","transformedContent":"prompt"}}
{"type":"assistant.message_delta","data":{"content":"part"}}
{"type":"assistant.message","agentId":"child","data":{"content":"child"}}
{"type":"assistant.message","data":{"content":"answer","toolRequests":[]}}"#;
        let chat = parse("Copilot CLI", raw, false).unwrap();
        assert_eq!(chat.messages.len(), 2);
        assert_eq!(chat.messages[0]["text"], "question");
        assert_eq!(chat.status, "done");
    }

    #[test]
    fn buddy_formats_keep_user_text_and_deduplicate_reply_usage() {
        let raw = r#"{"type":"message","role":"user","content":[{"type":"input_text","text":"@scene:edit"},{"type":"input_text","text":"<system-reminder>private</system-reminder><user_query>go</user_query>"}]}
{"type":"function_call","arguments":"command","providerData":{"messageId":"x","usage":{"inputTokens":2}}}
{"type":"message","role":"assistant","content":[{"type":"output_text","text":"done"}],"providerData":{"messageId":"x","usage":{"inputTokens":4,"outputTokens":3}}}"#;
        for agent in ["WorkBuddy", "WorkBuddy AI", "CodeBuddy"] {
            let chat = parse(agent, raw, false).unwrap();
            assert_eq!(chat.tokens, 7);
            assert_eq!(chat.messages.len(), 2);
            assert_eq!(chat.messages[0]["text"], "go");
        }
        assert!(parse("Cursor", raw, false).is_none());
    }
}
