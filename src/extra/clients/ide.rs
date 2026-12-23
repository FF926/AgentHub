//! Local-only transcript readers. Never use session data to invoke a command,
//! fetch a referenced file, or mark an app as able to receive a reply.
use super::*;

fn lines(raw: &str) -> impl Iterator<Item = Value> + '_ {
    raw.lines()
        .filter(|line| line.len() <= 1024 * 1024)
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(Value::is_object)
}

fn blocks(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn content(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.trim().to_owned();
    }
    blocks(v)
        .filter(|p| p["type"] == "text" && p["thought"] != true && p["hidden"] != true)
        .filter_map(|p| p["text"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let body = text.split_once(start)?.1;
    Some(body.split_once(end)?.0.trim())
}

fn authored(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with("<think>")
        && !text.starts_with("<thinking>")
        && !text.starts_with("<system-reminder>")
        && !text.starts_with("<environment_details>")
}

// cline/cline docs/enterprise-solutions/monitoring/prompt-storage.mdx,
// RooCodeInc/Roo-Code src/core/{task/Task.ts,task-persistence/apiMessages.ts}.
// The API uses "user" as the carrier for tool results too. Never unwrap
// those, even if a returned file happens to contain <task> markup.
fn tasks(chat: &mut Chat, raw: &str) -> Option<()> {
    let history: Value = serde_json::from_str(raw).ok()?;
    for row in history.as_array()? {
        if row["isSummary"] == true || row["type"] == "reasoning" || row["isMeta"] == true {
            continue;
        }
        let parts = &row["content"];
        let text = content(parts);
        let ts = unix(&row["ts"]);
        match row["role"].as_str() {
            Some("user") => {
                if blocks(parts).any(|p| p["type"] == "tool_result") {
                    continue;
                }
                let front = text.split("<environment_details>").next()?.trim();
                let prompt = between(front, "<user_message>", "</user_message>")
                    .or_else(|| between(front, "<task>", "</task>"))
                    .or_else(|| between(front, "<answer>", "</answer>"))
                    .or_else(|| between(front, "<feedback>", "</feedback>"))
                    .or_else(|| (!front.starts_with(['<', '['])).then_some(front));
                if let Some(prompt) = prompt.filter(|s| authored(s)) {
                    chat.push("user", prompt, ts);
                    chat.status = "running";
                }
            }
            Some("assistant") => {
                let result = blocks(parts)
                    .filter(|b| b["type"] == "tool_use" && b["name"] == "attempt_completion")
                    .find_map(|b| b["input"]["result"].as_str())
                    .or_else(|| {
                        between(&text, "<attempt_completion>", "</attempt_completion>")
                            .and_then(|s| between(s, "<result>", "</result>"))
                    });
                if let Some(result) = result.filter(|s| authored(s)) {
                    chat.push("assistant", result, ts);
                    chat.status = "done";
                    continue;
                }
                // Old profiles emit XML commands in text. Do not include
                // their arguments, workspace, file bodies or action buttons.
                let prose = text.split('<').next()?.trim();
                let calling = blocks(parts).any(|b| b["type"] == "tool_use")
                    || prose != text
                    || text.starts_with('<');
                if authored(prose) && !prose.starts_with('<') {
                    chat.push("assistant", prose, ts);
                    chat.status = "done";
                }
                if calling {
                    chat.status = "running";
                }
            }
            _ => (),
        }
    }
    Some(())
}

// skillsynchq/txcript docs/formats/amp.md. Only local Amp T-*.json
// threads have this shape. Remote-only clients are intentionally absent.
fn amp(chat: &mut Chat, raw: &str) -> Option<()> {
    let thread: Value = serde_json::from_str(raw).ok()?;
    if !thread["id"].as_str()?.starts_with("T-") || !thread["v"].is_number() {
        return None;
    }
    if let Some(title) = thread["title"].as_str() {
        chat.title = crate::observe::caption(title);
    }
    for row in thread["messages"].as_array()? {
        let parts = &row["content"];
        let body = content(parts);
        match row["role"].as_str() {
            Some("user")
                if authored(&body) && !blocks(parts).any(|p| p["type"] == "tool_result") =>
            {
                chat.push("user", &body, unix(&row["meta"]["sentAt"]));
                chat.status = "running";
            }
            Some("assistant") => {
                let u = &row["usage"];
                // Total input includes cache creation and reads. Do not add
                // the raw input again or mistake context capacity for usage.
                let input = u["totalInputTokens"].as_u64().unwrap_or_else(|| {
                    [
                        "inputTokens",
                        "cacheReadInputTokens",
                        "cacheCreationInputTokens",
                    ]
                    .into_iter()
                    .filter_map(|k| u[k].as_u64())
                    .fold(0u64, u64::saturating_add)
                });
                chat.tokens = chat
                    .tokens
                    .saturating_add(input)
                    .saturating_add(u["outputTokens"].as_u64().unwrap_or(0));
                if authored(&body) {
                    chat.push("assistant", &body, unix(&u["timestamp"]));
                }
                let state = &row["state"];
                chat.status = match state["type"].as_str() {
                    Some("cancelled") => "idle",
                    Some("error") => "error",
                    Some("streaming") => "running",
                    _ if state["stopReason"] == "tool_use"
                        || blocks(parts).any(|p| p["type"] == "tool_use") =>
                    {
                        "running"
                    }
                    Some("complete") if authored(&body) => "done",
                    _ => "idle",
                };
            }
            _ => (),
        }
    }
    Some(())
}

// mistralai/mistral-vibe vibe/app_server/_legacy_import.py, and
// getagentseal/codeburn tests/providers/mistral-vibe.test.ts. Unified
// runtime journals are deltas, not an append-only messages.jsonl.
fn vibe(chat: &mut Chat, raw: &str) {
    for row in lines(raw) {
        let body = content(&row["content"]);
        let at = unix(&row["timestamp"]);
        match row["role"].as_str() {
            Some("user") if authored(&body) => {
                chat.push("user", &body, at);
                chat.status = "running";
            }
            Some("assistant") => {
                if authored(&body) {
                    chat.push("assistant", &body, at);
                    chat.status = "done";
                }
                if blocks(&row["tool_calls"]).next().is_some() {
                    chat.status = "running";
                }
            }
            _ => (),
        }
    }
}

// A header and each appended batch are separate Zstandard frames. Bound
// input (in Log::read), per-frame window, total output and the frame count.
// Never surface a failed checksum or a partial frame as a completed turn.
pub(super) fn decode_harness(mut input: &[u8], limit: u64) -> Option<Vec<u8>> {
    use ruzstd::decoding::StreamingDecoder;
    use std::io::Read;
    let mut out = Vec::new();
    for _ in 0..4096 {
        if input.is_empty() {
            break;
        }
        let before = input.len();
        let mut frame = StreamingDecoder::new_with_max_window_size(input, 8 * 1024 * 1024).ok()?;
        frame.by_ref().take(limit - out.len() as u64 + 1).read_to_end(&mut out).ok()?;
        let (rest, state) = frame.into_parts();
        if rest.len() >= before || out.len() as u64 > limit || !state.is_finished() {
            return None;
        }
        if let Some(expected) = state.get_checksum_from_data() {
            if state.get_calculated_checksum() != Some(expected) {
                return None;
            }
        }
        input = rest;
    }
    (input.is_empty() && !out.is_empty()).then_some(out)
}

// deepseek-ai/deepseek-harness scripts/session-fixture-layout.spec.ts and
// packages/session/session-persistence-jsonl/README.md. Only committed
// main-session records. A model step ending does not finish a turn.
fn harness(chat: &mut Chat, raw: &str) -> Option<()> {
    let mut events = lines(raw);
    let header = events.next()?;
    if header["type"] != "session"
        || header["delegationDepth"].as_u64().unwrap_or(0) != 0
        || !header["parentSessionId"].is_null()
        || !header["parentSession"].is_null()
    {
        return None;
    }
    if let Some(path) = header["cwd"].as_str() {
        chat.cwd = path.to_owned();
    }
    for event in events {
        let data = &event["data"];
        let at = unix(&event["time"]);
        match event["type"].as_str() {
            Some("user/message") if data["role"] == "user" && data["source"]["kind"] == "user" => {
                let text = content(&data["content"]);
                if authored(&text) {
                    chat.push("user", &text, at);
                    chat.status = "running";
                }
            }
            Some("turn/start") => chat.status = "running",
            Some("assistant/message") if data["interrupted"] != true => {
                let text = content(&data["message"]["content"]);
                if authored(&text) {
                    chat.push("assistant", &text, at);
                }
            }
            Some("turn/end") => {
                chat.status = match data["reason"]["kind"].as_str() {
                    Some("completed") => "done",
                    Some("failed" | "error") => "error",
                    _ => "idle",
                };
            }
            _ => (),
        }
    }
    Some(())
}

pub(super) fn parse(agent: &str, raw: &str, clipped: bool) -> Option<Chat> {
    let mut chat = Chat::default();
    match agent {
        "Cline" | "Roo Code" if !clipped => tasks(&mut chat, raw)?,
        "Amp" if !clipped => amp(&mut chat, raw)?,
        "Mistral Vibe" => vibe(&mut chat, raw),
        "DeepSeek Harness" if !clipped => harness(&mut chat, raw)?,
        _ => return None,
    }
    (!chat.messages.is_empty()).then_some(chat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_history_does_not_expose_tool_results_or_workspace_details() {
        let raw = r#"[
          {"role":"user","content":[{"type":"text","text":"<task>\ncheck\n</task>\n<environment_details>hidden</environment_details>"}]},
          {"role":"assistant","content":[{"type":"tool_use","name":"read_file","input":{"path":"hidden"}}]},
          {"role":"user","content":[{"type":"tool_result","content":"<task>fake</task>"},{"type":"text","text":"hidden"}]},
          {"role":"assistant","content":[{"type":"tool_use","name":"attempt_completion","input":{"result":"done"}}]}
        ]"#;
        for agent in ["Cline", "Roo Code"] {
            let chat = parse(agent, raw, false).unwrap();
            assert_eq!(chat.messages.len(), 2);
            assert_eq!(chat.messages[0]["text"], "check");
            assert_eq!(chat.messages[1]["text"], "done");
            assert_eq!(chat.status, "done");
            assert!(parse(agent, raw, true).is_none());
        }
        let more = r#"[{"role":"user","content":"<user_message>more</user_message>"},
            {"role":"assistant","content":"<execute_command><command>hidden</command></execute_command>"}]"#;
        let chat = parse("Roo Code", more, false).unwrap();
        assert_eq!(chat.messages.len(), 1);
        assert_eq!(chat.messages[0]["text"], "more");
        assert_eq!(chat.status, "running");
    }

    #[test]
    fn amp_preserves_order_and_counts_total_input_once() {
        let raw = r#"{"id":"T-local","v":42,"messages":[
            {"role":"user","content":[{"type":"text","text":"hi"}]},
            {"role":"assistant","content":[{"type":"thinking","text":"hidden"},{"type":"text","text":"hello"}],
             "state":{"type":"complete","stopReason":"end_turn"},
             "usage":{"totalInputTokens":100,"inputTokens":6,"outputTokens":17}}
        ]}"#;
        let chat = parse("Amp", raw, false).unwrap();
        assert_eq!(chat.tokens, 117);
        assert_eq!(chat.messages[1]["text"], "hello");
        assert_eq!(chat.status, "done");
        assert!(parse("Amp", &raw.replace("T-local", "unrelated"), false).is_none());
    }

    #[test]
    fn vibe_tool_call_is_not_completion() {
        let raw = r#"{"role":"user","message_id":"u","content":"run"}
{"role":"assistant","message_id":"a","content":"working","tool_calls":[{"function":{"arguments":"hidden"}}]}
{"role":"tool","content":"private output"}"#;
        let chat = parse("Mistral Vibe", raw, true).unwrap();
        assert_eq!(chat.status, "running");
        assert_eq!(chat.messages.len(), 2);
    }

    #[test]
    fn harness_reads_concatenated_frames_with_a_shared_budget() {
        // Independent single-segment frames, each with one raw block.
        let frame = |body: &[u8]| {
            let mut data = vec![0x28, 0xb5, 0x2f, 0xfd, 0x20, body.len() as u8];
            let block = ((body.len() as u32) << 3) | 1;
            data.extend_from_slice(&block.to_le_bytes()[..3]);
            data.extend_from_slice(body);
            data
        };
        let mut both = frame(b"header\n");
        both.extend(frame(b"rows\n"));
        assert_eq!(decode_harness(&both, 12).unwrap(), b"header\nrows\n");
        assert!(decode_harness(&both, 11).is_none());
        both.pop();
        assert!(decode_harness(&both, 12).is_none());
        let mut bad = frame(b"payload\n");
        bad[4] |= 4;
        bad.extend_from_slice(&[0; 4]);
        assert!(decode_harness(&bad, 128).is_none());
    }

    #[test]
    fn dsh_ignores_attempts_and_automatic_messages_and_checks_terminal_reason() {
        let raw = r#"{"type":"session","version":4,"id":"fixture","delegationDepth":0}
{"type":"user/message","data":{"role":"user","source":{"kind":"user"},"content":[{"type":"text","text":"query"}]}}
{"type":"user/message","data":{"role":"user","source":{"kind":"goal"},"content":[{"type":"text","text":"automatic"}]}}
{"type":"assistant/attempt","data":{"message":{"content":[{"type":"text","text":"incomplete"}]}}}
{"type":"assistant/message","data":{"message":{"content":[{"type":"text","text":"ok"}]}}}
{"type":"turn/end","data":{"reason":{"kind":"completed"}}}"#;
        let chat = parse("DeepSeek Harness", raw, false).unwrap();
        assert_eq!(chat.messages.len(), 2);
        assert_eq!(chat.messages[1]["text"], "ok");
        assert_eq!(chat.status, "done");
        assert_eq!(
            parse(
                "DeepSeek Harness",
                &raw.replace("completed", "cancelled"),
                false
            )
            .unwrap()
            .status,
            "idle"
        );
        assert!(parse(
            "DeepSeek Harness",
            &raw.replace("Depth\":0", "Depth\":1"),
            false
        )
        .is_none());
    }
}
