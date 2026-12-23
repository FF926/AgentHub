//! Local JSONL readers. No paths, commands or permissions are taken from a record.
//! Pi: packages/coding-agent/docs/session.md (Pi session tree). The same SDK
//! is used for JSONL OpenClaw archives, Raft, Cindy, Step Code and Oh My Pi.
//! Gajae Code: https://github.com/Yeachan-Heo/gajae-code/blob/7d2d42605f16064419a8813f1b3997f064a9157d/docs/session.md
//! and packages/coding-agent/src/sdk/session-readonly/format.ts (v4/v5 patches).
//! Format references: https://github.com/yetone/magpie/tree/main/internal/sessions
//! (pi.go, qoder.go, droid.go, transcript_grok.go, transcript_kimi.go) and
//! https://github.com/MoonshotAI/kimi-cli/blob/main/src/kimi_cli/soul/context.py.
use super::*;

fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn sum(usage: &Value, keys: &[&str]) -> u64 {
    keys.iter().fold(0_u64, |n, key| {
        n.saturating_add(usage[*key].as_u64().unwrap_or(0))
    })
}

fn hidden(v: &Value) -> bool {
    [
        "hidden",
        "isMeta",
        "synthetic",
        "isSynthetic",
        "isCompactSummary",
        "hostTurn",
    ]
    .iter()
    .any(|key| v[*key] == true)
}

// Only take text at a visible message boundary. In particular never recurse
// into tool results, a thinking block, a skill, or an image attachment.
fn body(content: &Value) -> String {
    let text = |part: &Value| {
        if hidden(part) || part["thought"] == true {
            return None;
        }
        match field(part, "type") {
            "text" | "input_text" | "output_text" => part["text"].as_str().map(String::from),
            _ => None,
        }
    };
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(text).collect::<Vec<_>>().join("\n"),
        _ => text(content).unwrap_or_default(),
    }
}

fn visible(text: &str) -> &str {
    let mut s = text.trim();
    for marker in [
        "<system-reminder>",
        "<system_reminder>",
        "<system-notification>",
        "<system>",
        "<task-notification>",
        "<command-message>",
        "<local-command-",
        "<think>",
        "<thinking>",
        "<environment_context>",
        "<skill ",
        "<ide_opened_file>",
    ] {
        if let Some((before, _)) = s.split_once(marker) {
            s = before.trim_end();
        }
    }
    if s.starts_with("Conversation info (untrusted metadata)")
        || s.starts_with("[Inter-session message]")
        || s.starts_with("Sender (untrusted metadata)")
        || matches!(s, "HEARTBEAT_OK" | "NO_REPLY")
    {
        return "";
    }
    s
}

fn row(line: &str) -> Option<Value> {
    if line.len() > 1024 * 1024 {
        return None;
    }
    serde_json::from_str(line.trim_start_matches('\u{feff}')).ok()
}

fn message(chat: &mut Chat, m: &Value, at: u64) {
    let role = field(m, "role");
    if !matches!(role, "assistant" | "user")
        || hidden(m)
        || m.get("tool_call_id").is_some_and(|x| !x.is_null())
    {
        return;
    }
    let content = &m["content"];
    let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
    if role == "user"
        && blocks
            .iter()
            .any(|b| matches!(field(b, "type"), "tool_result" | "toolResult"))
    {
        return;
    }
    let raw = body(content);
    let text = visible(&raw);
    if !text.is_empty() {
        chat.push(role, text, at);
    }
    if role == "user" {
        if !text.is_empty() {
            chat.status = "running"
        }
        return;
    }
    let tools = blocks
        .iter()
        .any(|b| matches!(field(b, "type"), "toolCall" | "tool_use" | "tool_call"))
        || ["tool_calls", "toolCalls"]
            .iter()
            .any(|k| m[*k].as_array().is_some_and(|v| !v.is_empty()));
    let reason = m["stopReason"]
        .as_str()
        .unwrap_or_else(|| field(m, "stop_reason"));
    chat.status = match reason {
        "error" => "error",
        "aborted" | "cancelled" | "length" => "idle",
        "toolUse" | "tool_use" | "tool_calls" => "running",
        _ if tools => "running",
        "stop" | "end_turn" | "stop_sequence" if !text.is_empty() => "done",
        _ => "idle",
    };
}

// Select only the branch ending at the current leaf. Walking backwards
// avoids splicing a discarded response into an edited question. Keep line
// slices instead of allocating the entire decoded file.
fn pi(raw: &str, clipped: bool, gajae: bool, chat: &mut Chat) -> Option<()> {
    let head = row(raw.lines().next()?)?;
    if head["type"] == "session" {
        if head["origin"] == "subagent"
            || head["origin"]["type"] == "subagent"
            || !field(&head, "parentSessionId").is_empty()
            || field(&head, "id").starts_with("subagent-")
        {
            return None;
        }
        chat.cwd = field(&head, "cwd").to_owned();
        if gajae {
            chat.title = crate::observe::caption(field(&head, "title"));
        }
    } else if !clipped || gajae {
        return None;
    }
    let patchable = gajae && matches!(head["version"].as_u64(), Some(4 | 5));
    let mut patches = HashMap::new();
    let (mut title, mut cwd) = (None, None);
    let mut rooted = false;
    let mut want: Option<String> = None;
    let mut branch = Vec::new();
    for line in raw.lines().rev().take(32_768) {
        let Some(mut v) = row(line) else { continue };
        if v["type"] == "session" {
            break;
        }
        // Patches are not tree nodes. In reverse order the first value
        // encountered for each field or message is its current replacement.
        if patchable && v["type"] == "header_patch" {
            if title.is_none() {
                title = v["patch"]["title"].as_str().map(crate::observe::caption);
            }
            if cwd.is_none() {
                cwd = v["patch"]["cwd"].as_str().map(str::to_owned);
            }
            continue;
        }
        if rooted {
            continue;
        }
        if patchable && v["type"] == "entry_patch" {
            if let Some(id) = v["entryId"].as_str().map(str::to_owned) {
                if v["patch"]["message"].is_object() {
                    patches
                        .entry(id)
                        .or_insert_with(|| v["patch"]["message"].take());
                }
            }
            continue;
        }
        if let Some(parent) = &want {
            if v["id"].as_str() != Some(parent.as_str()) {
                continue;
            }
        }
        if v["type"] == "message" || v["type"] == "session_info" {
            branch.push(line);
        }
        if v["id"].is_string() && v.get("parentId").is_some() {
            want = v["parentId"].as_str().map(str::to_string);
            if want.is_none() {
                // Header edits made before resetLeaf still apply globally.
                if !patchable || (title.is_some() && cwd.is_some()) {
                    break;
                }
                rooted = true;
            }
        }
    }
    if let Some(title) = title {
        chat.title = title;
    }
    if let Some(cwd) = cwd {
        chat.cwd = cwd;
    }
    for line in branch.into_iter().rev() {
        let v = row(line)?;
        if v["type"] == "session_info" {
            chat.title = crate::observe::caption(field(&v, "name"));
            continue;
        }
        let m = patches.get(field(&v, "id")).unwrap_or(&v["message"]);
        if hidden(&v) || m["provenance"]["kind"] == "inter_session" {
            continue;
        }
        let usage = &m["usage"];
        if m["role"] == "assistant" {
            chat.tokens =
                chat.tokens
                    .saturating_add(usage["totalTokens"].as_u64().unwrap_or_else(|| {
                        sum(usage, &["input", "output", "cacheRead", "cacheWrite"])
                    }));
        }
        let at = unix(&v["timestamp"]);
        message(chat, m, if at == 0 { unix(&m["timestamp"]) } else { at });
    }
    Some(())
}

fn anthropic(raw: &str, droid: bool, chat: &mut Chat) -> Option<()> {
    let mut entries = raw.lines().filter_map(row);
    if droid {
        let h = entries.next()?;
        let caller = field(&h, "callingSessionId");
        if h["type"] != "session_start" || (!caller.is_empty() && caller != field(&h, "id")) {
            return None;
        }
        chat.cwd = h["lastCwd"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| field(&h, "cwd"))
            .to_owned();
        if h["title"] != "New Session" {
            chat.title = crate::observe::caption(field(&h, "title"));
        }
    }
    let mut last_usage_id = String::new();
    for v in entries {
        if v["isSidechain"] == true {
            return None;
        }
        if hidden(&v) {
            continue;
        }
        let kind = field(&v, "type");
        if !droid {
            if matches!(kind, "custom-title" | "ai-title") {
                let name = if kind == "custom-title" {
                    "customTitle"
                } else {
                    "aiTitle"
                };
                chat.title = crate::observe::caption(field(&v, name));
            }
            if !matches!(kind, "user" | "assistant") || v["message"]["role"] != kind {
                continue;
            }
            if !field(&v, "cwd").is_empty() {
                chat.cwd = field(&v, "cwd").to_owned();
            }
        } else if kind != "message" {
            continue;
        }
        let m = &v["message"];
        let id = field(m, "id");
        if m["role"] == "assistant" && (id.is_empty() || last_usage_id != id) {
            let n = sum(
                &m["usage"],
                &[
                    "input_tokens",
                    "output_tokens",
                    "cache_read_input_tokens",
                    "cache_creation_input_tokens",
                ],
            );
            if n > 0 {
                chat.tokens = chat.tokens.saturating_add(n);
                last_usage_id = id.to_owned();
            }
        }
        message(chat, m, unix(&v["timestamp"]));
    }
    Some(())
}

#[derive(Default)]
struct Chunks {
    role: &'static str,
    at: u64,
    text: String,
}
impl Chunks {
    fn add(&mut self, chat: &mut Chat, role: &'static str, text: &str, at: u64) {
        if self.role != role {
            self.flush(chat);
        }
        if self.text.is_empty() {
            self.at = at;
        }
        self.role = role;
        self.text.push_str(text);
        chat.status = "running";
    }
    fn flush(&mut self, chat: &mut Chat) {
        let text = visible(&self.text);
        if !text.is_empty() {
            chat.push(self.role, text, self.at);
        }
        self.text.clear();
    }
}

fn kimi(raw: &str, chat: &mut Chat) {
    let mut chunks = Chunks::default();
    for v in raw.lines().filter_map(row) {
        if hidden(&v) || !matches!(field(&v, "agentId"), "" | "main") {
            continue;
        }
        let at = unix(&v["time"]);
        let event = &v["event"];
        match field(&v, "type") {
            "turn.prompt" | "turn.steer" if v["origin"]["kind"] == "user" => {
                chunks.flush(chat);
                let input = body(&v["input"]);
                if !visible(&input).is_empty() {
                    chat.push("user", visible(&input), at);
                    chat.status = "running";
                }
            }
            "context.append_loop_event" if !hidden(event) => match field(event, "type") {
                "content.part" if event["part"]["type"] == "text" && !hidden(&event["part"]) => {
                    chunks.add(chat, "assistant", field(&event["part"], "text"), at)
                }
                "tool.call" => {
                    chunks.flush(chat);
                    chat.status = "running";
                }
                "step.end" => {
                    chunks.flush(chat);
                    chat.status = match field(event, "finishReason") {
                        "end_turn" => "done",
                        "tool_calls" | "tool_use" => "running",
                        "error" => "error",
                        _ => "idle",
                    };
                }
                _ => {}
            },
            "usage.record" => {
                chat.tokens = chat.tokens.saturating_add(sum(
                    &v["usage"],
                    &[
                        "inputOther",
                        "output",
                        "inputCacheRead",
                        "inputCacheCreation",
                    ],
                ))
            }
            // Untimed records were imported from kimi-cli. Timed records
            // duplicate the prompt and loop events above.
            "context.append_message" if v["time"].is_null() || v["time"] == 0 => {
                message(chat, &v["message"], 0)
            }
            "" if v["role"].is_string() => message(chat, &v, unix(&v["timestamp"])),
            "forked" => {
                chunks.flush(chat);
                chat.tokens = 0;
                chat.status = "idle";
            }
            _ => {}
        }
    }
    chunks.flush(chat);
}

fn grok(raw: &str, chat: &mut Chat) {
    let mut chunks = Chunks::default();
    for v in raw.lines().filter_map(row) {
        let u = &v["params"]["update"];
        if hidden(u) || hidden(&u["_meta"]) {
            continue;
        }
        let at = unix(&v["timestamp"]);
        match field(u, "sessionUpdate") {
            "user_message_chunk" => chunks.add(chat, "user", &body(&u["content"]), at),
            "agent_message_chunk" => chunks.add(chat, "assistant", &body(&u["content"]), at),
            "tool_call" => {
                chunks.flush(chat);
                chat.status = "running";
            }
            "turn_completed" => {
                chunks.flush(chat);
                let usage = &u["usage"];
                let keys = ["inputTokens", "outputTokens"];
                let n = match usage["modelUsage"].as_object().filter(|m| !m.is_empty()) {
                    Some(models) => models
                        .values()
                        .fold(0_u64, |a, m| a.saturating_add(sum(m, &keys))),
                    None => sum(usage, &keys),
                };
                chat.tokens = chat.tokens.saturating_add(n);
                chat.status = match field(u, "status") {
                    "failed" | "error" => "error",
                    "cancelled" | "canceled" => "idle",
                    _ => "done",
                };
            }
            _ => {}
        }
    }
    chunks.flush(chat);
}

pub(super) fn parse(agent: &str, raw: &str, clipped: bool) -> Option<Chat> {
    let mut chat = Chat::default();
    chat.status = "idle";
    match agent {
        "Pi" | "OpenClaw" | "Oh My Pi" | "Step Code" | "Raft" | "Cindy" | "Gajae Code" => {
            pi(raw, clipped, agent == "Gajae Code", &mut chat)?
        }
        "Qoder" | "Qoder CN" | "Droid" => anthropic(raw, agent == "Droid", &mut chat)?,
        "Kimi Code" => kimi(raw, &mut chat),
        "Grok Build" => grok(raw, &mut chat),
        _ => return None,
    }
    (!chat.messages.is_empty()).then_some(chat)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(events: &[Value]) -> String {
        events
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn gajae_applies_latest_patches_across_resets_without_replaying_old_branches() {
        let raw = rows(&[
            json!({"type":"session","version":5,"id":"s","cwd":"/old","title":"old"}),
            json!({"type":"message","id":"old","parentId":null,"message":{"role":"user","content":"discard"}}),
            json!({"type":"header_patch","patch":{"cwd":"/new","title":"before reset"}}),
            json!({"type":"message","id":"a","parentId":null,"message":{"role":"user","content":"question"}}),
            json!({"type":"message","id":"b","parentId":"a","message":{"role":"assistant","content":"discard"}}),
            json!({"type":"message","id":"c","parentId":"a","message":{"role":"assistant","content":"replaced"}}),
            json!({"type":"entry_patch","entryId":"c","patch":{"message":{"role":"assistant","content":"older"}}}),
            json!({"type":"header_patch","patch":{"title":"current"}}),
            json!({"type":"entry_patch","entryId":"c","patch":{"message":{"role":"assistant",
                "content":[{"type":"thinking","text":"private"},{"type":"text","text":"final"}],
                "timestamp":12345,"stopReason":"stop","usage":{"input":3,"output":4}}}}),
            json!({"type":"header_patch","patch":{"starred":true}}),
        ]);
        let chat = parse("Gajae Code", &raw, false).unwrap();
        assert_eq!(
            (&*chat.title, &*chat.cwd, chat.status),
            ("current", "/new", "done")
        );
        assert_eq!((chat.messages.len(), chat.tokens), (2, 7));
        assert_eq!(chat.messages[0]["text"], "question");
        assert_eq!(chat.messages[1]["text"], "final");
        assert_eq!(chat.messages[1]["at"], 12345);
    }

    #[test]
    fn gajae_keeps_header_title_and_tool_calls_nonterminal() {
        let raw = rows(&[
            json!({"type":"session","version":4,"id":"s","cwd":"/work","title":"example"}),
            json!({"type":"message","id":"a","parentId":null,"message":{"role":"user","content":"hello"}}),
            json!({"type":"message","id":"b","parentId":"a","message":{"role":"assistant","content":"stale","stopReason":"stop"}}),
            json!({"type":"entry_patch","entryId":"b","patch":{"message":{"role":"assistant",
                "content":[{"type":"toolCall","name":"exec","text":"private"}],"stopReason":"toolUse"}}}),
        ]);
        let chat = parse("Gajae Code", &raw, true).unwrap();
        assert_eq!(
            (chat.title.as_str(), chat.status, chat.messages.len()),
            ("example", "running", 1)
        );
        assert!(parse("Gajae Code", raw.split_once('\n').unwrap().1, true).is_none());
    }

    #[test]
    fn pi_active_branch_only_and_no_private_content() {
        let raw = rows(&[
            json!({"type":"session","id":"s","cwd":"/test"}),
            json!({"type":"message","id":"a","parentId":null,"message":{"role":"user","content":"你好"}}),
            json!({"type":"message","id":"b","parentId":"a","message":{"role":"assistant","content":"discarded"}}),
            json!({"type":"message","id":"c","parentId":"a","message":{"role":"assistant","content":[
                {"type":"thinking","text":"secret"},{"type":"toolCall","name":"exec","text":"secret"}],
                "stopReason":"toolUse","usage":{"input":2,"output":3,"cacheRead":4}}}),
            json!({"type":"message","id":"d","parentId":"c","message":{"role":"toolResult","content":"private"}}),
            json!({"type":"message","id":"e","parentId":"d","message":{"role":"assistant","content":[
                {"type":"text","text":"回答"}],"stopReason":"stop","usage":{"totalTokens":4,"input":2}}}),
            json!({"type":"session_info","id":"f","parentId":"e","name":"题目"}),
        ]);
        for name in ["Pi", "OpenClaw", "Oh My Pi", "Step Code", "Raft", "Cindy"] {
            let chat = parse(name, &raw, false).unwrap();
            assert_eq!(
                (chat.messages.len(), chat.status, chat.tokens),
                (2, "done", 13)
            );
            assert_eq!(chat.messages[0]["text"], "你好");
            assert_eq!(chat.messages[1]["text"], "回答");
            assert_eq!(chat.title, "题目");
        }
        assert!(parse(
            "Step Code",
            &raw.replace("\"id\":\"s\"", "\"id\":\"s\",\"origin\":\"subagent\""),
            false
        )
        .is_none());
    }

    #[test]
    fn droid_header_child_guard_and_nonterminal_tool_message() {
        let raw = rows(&[
            json!({"type":"session_start","id":"d","title":"Test","cwd":"/test","callingSessionId":""}),
            json!({"type":"message","message":{"role":"user","content":"show files<system-reminder>hidden"}}),
            json!({"type":"message","message":{"role":"assistant","content":[
                {"type":"text","text":"checking"},{"type":"tool_use","name":"List"}]}}),
            json!({"type":"message","message":{"role":"user","content":[
                {"type":"tool_result","text":"hidden"},{"type":"text","text":"attached context"}]}}),
        ]);
        let chat = parse("Droid", &raw, false).unwrap();
        assert_eq!((chat.status, chat.messages.len()), ("running", 2));
        assert_eq!(chat.messages[0]["text"], "show files");
        assert!(parse(
            "Droid",
            &raw.replace(
                "\"callingSessionId\":\"\"",
                "\"callingSessionId\":\"other\""
            ),
            false
        )
        .is_none());
        assert!(parse("Droid", raw.split_once('\n').unwrap().1, true).is_none());
    }

    #[test]
    fn qoder_omits_internal_events_and_deduplicates_repeated_usage() {
        let raw = rows(&[
            json!({"type":"user","message":{"role":"user","content":"help"}}),
            json!({"type":"user","isMeta":true,"message":{"role":"user","content":"internal"}}),
            json!({"type":"assistant","message":{"id":"a","role":"assistant","content":[{"type":"thinking","text":"private"}],
                "usage":{"input_tokens":4,"output_tokens":3}}}),
            json!({"type":"assistant","message":{"id":"a","role":"assistant","stop_reason":"end_turn",
                "content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":4,"output_tokens":3}}}),
        ]);
        for agent in ["Qoder", "Qoder CN"] {
            let chat = parse(agent, &raw, false).unwrap();
            assert_eq!(
                (chat.messages.len(), chat.tokens, chat.status),
                (2, 7, "done")
            );
        }
    }

    #[test]
    fn kimi_wire_omits_replays_thoughts_and_triggered_messages() {
        let raw = rows(&[
            json!({"type":"turn.prompt","origin":{"kind":"system_trigger"},"input":[{"type":"text","text":"internal"}]}),
            json!({"type":"turn.prompt","origin":{"kind":"user"},"input":[{"type":"text","text":"问候"}]}),
            json!({"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"think","text":"internal"}}}),
            json!({"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"Hello "}}}),
            json!({"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"world"}}}),
            json!({"type":"context.append_loop_event","event":{"type":"step.end","finishReason":"end_turn"}}),
            json!({"type":"context.append_message","time":1780000000123_u64,"message":{"role":"assistant","content":"duplicate"}}),
            json!({"type":"usage.record","usage":{"inputOther":2,"inputCacheRead":4,"inputCacheCreation":2,"output":1}}),
        ]);
        let chat = parse("Kimi Code", &raw, false).unwrap();
        assert_eq!(
            (chat.messages.len(), chat.status, chat.tokens),
            (2, "done", 9)
        );
        assert_eq!(chat.messages[1]["text"], "Hello world");
        let legacy = "{\"role\":\"user\",\"content\":\"hello\"}\n{\"role\":\"_checkpoint\"}\n{\"role\":\"tool\",\"content\":\"hidden\"}\n{\"broken";
        assert_eq!(parse("Kimi Code", legacy, false).unwrap().messages.len(), 1);
    }

    #[test]
    fn grok_reassembles_speech_only_and_counts_per_model() {
        let raw = rows(&[
            json!({"params":{"update":{"sessionUpdate":"user_message_chunk","_meta":{"hostTurn":true},"content":{"type":"text","text":"/compact"}}}}),
            json!({"params":{"update":{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"hello"}}}}),
            json!({"params":{"update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"private"}}}}),
            json!({"params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hi"}}}}),
            json!({"params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"!"}}}}),
            json!({"params":{"update":{"sessionUpdate":"turn_completed","usage":{"inputTokens":5,"modelUsage":{"model":{"inputTokens":5,"outputTokens":3,"cachedReadTokens":2}}}}}}),
        ]);
        let chat = parse("Grok Build", &raw, false).unwrap();
        assert_eq!(
            (chat.messages.len(), chat.status, chat.tokens),
            (2, "done", 8)
        );
        assert_eq!(chat.messages[0]["text"], "hello");
        assert_eq!(chat.messages[1]["text"], "Hi!");
    }
}
