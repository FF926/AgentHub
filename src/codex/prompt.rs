//! One concrete server request, scoped to one turn. Never grant a session-wide policy.
use super::{Action, Failure};
use serde_json::{json, Value};
use std::collections::HashMap;

pub(super) const UNSUPPORTED: &str =
    "请求需要额外权限、完整表单或无法安全展示，连接已停止，未授权。请在 Codex 里处理。";

#[derive(Debug)]
enum Kind {
    Approval,
    Question {
        key: String,
        options: Vec<String>,
        free: bool,
    },
}

#[derive(Debug)]
pub(super) struct Prompt {
    pub(super) rpc: Value,
    pub(super) card: Value,
    kind: Kind,
    pub(super) token: String,
}

fn text(v: &Value) -> Result<&str, Failure> {
    v.as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(UNSUPPORTED)
}
fn safe(s: &str) -> bool {
    !s.chars().any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}' | '\u{200e}' | '\u{200f}') || c.is_control() && c!='\n' && c!='\t')
}

impl Prompt {
    pub(super) fn parse(msg: &Value, changes: &HashMap<String, String>) -> Result<Self, Failure> {
        let rpc = &msg["id"];
        if !(rpc.is_string() || rpc.is_i64() || rpc.is_u64()) {
            return Err(UNSUPPORTED);
        }
        let p = &msg["params"];
        let reason = p["reason"].as_str().unwrap_or("");
        let (card, kind) = match msg["method"].as_str().unwrap_or_default() {
            "item/tool/requestUserInput" => {
                let [q] = p["questions"].as_array().ok_or(UNSUPPORTED)?.as_slice() else {
                    return Err(UNSUPPORTED);
                };
                if q["isSecret"].as_bool().unwrap_or(false) {
                    return Err(UNSUPPORTED);
                }
                let key = text(&q["id"])?.to_owned();
                let question = text(&q["question"])?;
                let mut detail = question.to_owned();
                let mut options = Vec::new();
                if !q["options"].is_null() {
                    let opts = q["options"].as_array().ok_or(UNSUPPORTED)?;
                    if opts.len() > 8 {
                        return Err(UNSUPPORTED);
                    }
                    for option in opts {
                        let label = text(&option["label"])?.to_owned();
                        if label.chars().count() > 96
                            || label.trim() != label
                            || label.contains(['\n', '\t'])
                            || options.contains(&label)
                        {
                            return Err(UNSUPPORTED);
                        }
                        detail.push_str(&format!(
                            "\n• {label}　{}",
                            option["description"].as_str().unwrap_or("")
                        ));
                        options.push(label);
                    }
                }
                let free = options.is_empty() || q["isOther"].as_bool().unwrap_or(false);
                (
                    json!({"status":"question","summary":question,"detail":detail,"options":options,"canText":free}),
                    Kind::Question { key, options, free },
                )
            }
            "item/commandExecution/requestApproval" => {
                if !matches!(p["kind"].as_str(), Some("command" | "humanCommand") | None)
                    || !p["additionalPermissions"].is_null()
                    || !p["networkApprovalContext"].is_null()
                    || !p["environmentId"].is_null()
                {
                    return Err(UNSUPPORTED);
                }
                let allowed = &p["availableDecisions"];
                if !allowed.is_null() {
                    let choices = allowed.as_array().ok_or(UNSUPPORTED)?;
                    if !choices.iter().any(|v| v == "accept")
                        || !choices.iter().any(|v| v == "decline")
                    {
                        return Err(UNSUPPORTED);
                    }
                }
                let command = text(&p["command"])?;
                let cwd = text(&p["cwd"])?;
                let detail=format!("范围　本次命令，可能在沙箱外执行\n目录　{cwd}\n说明　{reason}\n命令\n{command}");
                (
                    json!({"status":"approval","summary":"请求执行一次命令","detail":detail}),
                    Kind::Approval,
                )
            }
            "item/fileChange/requestApproval" => {
                if !p["grantRoot"].is_null() {
                    return Err(UNSUPPORTED);
                }
                let change = changes.get(text(&p["itemId"])?).ok_or(UNSUPPORTED)?;
                let detail = format!("范围　本次文件修改\n说明　{reason}\n变更\n{change}");
                (
                    json!({"status":"approval","summary":"请求修改文件","detail":detail}),
                    Kind::Approval,
                )
            }
            _ => return Err(UNSUPPORTED),
        };
        let details = text(&card["detail"])?;
        if details.chars().count() > 4096 || !safe(details) {
            return Err(UNSUPPORTED);
        }
        Ok(Self {
            rpc: rpc.clone(),
            card,
            kind,
            token: String::new(),
        })
    }

    pub(super) fn answer(&self, action: &Action) -> Option<Value> {
        let result = match (&self.kind, action) {
            (Kind::Approval, Action::Approve { request, allow }) if request == &self.token => {
                json!({"decision":if *allow {"accept"} else {"decline"}})
            }
            (Kind::Question { key, options, free }, Action::Send { request, text })
                if request == &self.token
                    && !text.trim().is_empty()
                    && (*free || options.contains(text)) =>
            {
                json!({"answers":{(key):{"answers":[text]}}})
            }
            _ => return None,
        };
        Some(json!({"id":self.rpc,"result":result}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn command() -> Value {
        json!({"id":22, "method":"item/commandExecution/requestApproval",
               "params":{"command":"echo hi","cwd":"/project","kind":"command","availableDecisions":["accept","decline"]}})
    }
    #[test]
    fn approval_is_scoped() {
        let mut p = Prompt::parse(&command(), &HashMap::new()).unwrap();
        p.token = "bound".into();
        for allow in [true, false] {
            let answer = p
                .answer(&Action::Approve {
                    allow,
                    request: "bound".into(),
                })
                .unwrap();
            assert_eq!(
                answer,
                json!({"id":22,"result":{"decision":if allow{"accept"}else{"decline"}}})
            );
            assert_eq!(
                p.answer(&Action::Approve {
                    allow,
                    request: "other".into()
                }),
                None
            );
        }
        assert_eq!(
            p.answer(&Action::Send {
                request: "bound".into(),
                text: "accept".into()
            }),
            None
        );
    }
    #[test]
    fn unrenderable_or_broad_requests_fail_closed() {
        for (field, value) in [
            ("kind", json!("writeStdin")),
            ("availableDecisions", json!(["acceptForSession", "decline"])),
            ("command", json!("x".repeat(4096))),
            ("command", json!("x\u{202e}foo")),
            ("additionalPermissions", json!({"network":true})),
        ] {
            let mut m = command();
            m["params"][field] = value;
            assert!(Prompt::parse(&m, &HashMap::new()).is_err());
        }
    }
    #[test]
    fn require_preview_of_same_file_change() {
        let mut m = json!({"id":"fc","method":"item/fileChange/requestApproval","params":{"itemId":"patch"}});
        let changes = HashMap::from([("patch".to_string(), "+ example".to_string())]);
        assert!(Prompt::parse(&m, &HashMap::new()).is_err());
        assert!(Prompt::parse(&m, &changes).is_ok());
        m["params"]["grantRoot"] = json!("/work");
        assert!(Prompt::parse(&m, &changes).is_err());
    }
    #[test]
    fn question_uses_exact_id_and_allowed_choices() {
        let mut m = json!({"id":"a","method":"item/tool/requestUserInput","params":{
            "questions":[{"id":"choice-1","question":"pick one","options":[{"label":"A"},{"label":"B"}],"isOther":false}]}});
        let mut p = Prompt::parse(&m, &HashMap::new()).unwrap();
        p.token = "bound".into();
        let send = |s: &str| Action::Send {
            request: "bound".into(),
            text: s.into(),
        };
        assert!(p.answer(&send("C")).is_none());
        assert_eq!(
            p.answer(&send("B")).unwrap(),
            json!({"id":"a","result":{"answers":{"choice-1":{"answers":["B"]}}}})
        );
        m["params"]["questions"][0]["isSecret"] = json!(true);
        assert!(Prompt::parse(&m, &HashMap::new()).is_err());
    }
}
