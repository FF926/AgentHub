//! Exclude delegated conversations using protocol metadata only. A project
//! name, a title, a prompt, and the presence of a spawn tool are not evidence.
use serde_json::Value;

fn populated(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn has_other_id(event: &Value, id: &str, keys: &[&str]) -> bool {
    keys.iter().any(|k| {
        event[*k]
            .as_str()
            .is_some_and(|other| !other.trim().is_empty() && !other.eq_ignore_ascii_case(id))
    })
}

fn flagged(v: &Value) -> bool {
    v["isSubagent"] == true || v["isSubAgent"] == true || v["is_subagent"] == true
}

pub(super) fn codex(meta: &Value) -> bool {
    // ThreadSource::Subagent and SessionSource::SubAgent are distinct.
    // The latter also serializes as {"subagent":"review"} in older clients.
    // A user's own fork only carries forked_from_id. Keep that fork visible.
    let source = &meta["source"];
    flagged(meta)
        || [
            "parent_thread_id",
            "parentThreadId",
            "agent_nickname",
            "agentNickname",
        ]
        .iter()
        .any(|k| populated(&meta[*k]))
        || ["thread_source", "threadSource", "source"].iter().any(|k| {
            meta[*k]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("subagent"))
        })
        || ["subagent", "subAgent"]
            .iter()
            .any(|key| source[*key].is_object() || populated(&source[*key]))
        || ["agent_path", "agentPath"].iter().any(|k| {
            meta[*k]
                .as_str()
                .is_some_and(|path| path.starts_with("/root/") && path.len() > 6)
        })
}

pub(crate) fn claude(event: &Value) -> bool {
    // --agent can set agent_type on a root. The per-agent ID is only
    // attached to subagent and teammate hooks. They may reuse the root ID.
    flagged(event)
        || event["isSidechain"] == true
        || populated(&event["agent_id"])
        || populated(&event["agentId"])
}

pub(crate) fn zcode(event: &Value, id: &str) -> bool {
    let task = event["task_type"]
        .as_str()
        .or_else(|| event["taskType"].as_str());
    if flagged(event)
        || matches!(
            task,
            Some(
                "subagent_child"
                    | "workflow_child"
                    | "nested_workflow_child"
                    | "selection_side_chat"
            )
        )
    {
        return true;
    }
    // A user fork also references its parent in ZCode.
    !matches!(task, Some("fork" | "interactive" | "workflow_parent"))
        && has_other_id(
            event,
            id,
            &[
                "parent_id",
                "parentId",
                "parentID",
                "parent_session_id",
                "parentSessionId",
                "parentSessionID",
                "root_session_id",
                "rootSessionId",
                "rootSessionID",
            ],
        )
}

pub(crate) fn antigravity(event: &Value, id: &str) -> bool {
    flagged(event)
        || has_other_id(
            event,
            id,
            &[
                "parent_conversation_id",
                "parentConversationId",
                "root_conversation_id",
                "rootConversationId",
            ],
        )
}
