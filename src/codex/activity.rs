//! A short, transient status for the open conversation. Only a typed web
//! search may supply text. Never parse tool arguments, URLs or reasoning.
use serde_json::Value;

pub(crate) fn web(item: &Value, done: bool) -> String {
    let action = &item["action"];
    let label = match (action["type"].as_str(), done) {
        (Some("openPage" | "open_page"), false) => return "正在打开网页".into(),
        (Some("openPage" | "open_page"), true) => return "已打开网页".into(),
        (Some("findInPage" | "find_in_page"), false) => return "正在网页中查找".into(),
        (Some("findInPage" | "find_in_page"), true) => return "已在网页中查找".into(),
        (_, true) => "已搜索网页",
        (_, false) => "正在搜索网页",
    };
    let Some(query) = [&action["query"], &action["queries"][0], &item["query"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|s| !s.trim().is_empty())
        .filter(|s| s.len() <= 2048 && !crate::observe::sensitive(s))
    else {
        return label.into();
    };
    let clean = query.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = crate::observe::snippet(&clean, 108);
    if text.is_empty() || text.contains("://") || crate::observe::sensitive(&text) {
        label.into()
    } else {
        format!("{label} · {text}")
    }
}

pub(crate) fn search_item(item: &Value) -> bool {
    matches!(
        item["type"].as_str(),
        Some("webSearch" | "WebSearch" | "web_search")
    ) || (matches!(item["type"].as_str(), Some("extension" | "Extension"))
        && item["kind"] == "web.search")
}

pub(crate) fn phase(name: &str) -> &'static str {
    match name {
        "reading" => "正在查阅文件",
        "writing" => "正在撰写回复",
        "executing" => "正在调用工具",
        _ => "正在思考",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn web_activity_only_reads_sanitized_search_fields() {
        let search = json!({"type":"Extension","kind":"web.search","action":{"type":"search","queries":["湖区\n  遥感\u{202e}","private"]},"results":["private"]});
        assert!(search_item(&search));
        assert_eq!(web(&search, false), "正在搜索网页 · 湖区 遥感");
        assert_eq!(
            web(&json!({"query":"access_token=secret"}), true),
            "已搜索网页"
        );
        assert_eq!(
            web(&json!({"query":"https://private/page"}), false),
            "正在搜索网页"
        );
        assert!(!search_item(
            &json!({"type":"extension","kind":"other","query":"private"})
        ));
        assert_eq!(
            web(
                &json!({"query":"private","action":{"type":"openPage"}}),
                false
            ),
            "正在打开网页"
        );
    }
}
