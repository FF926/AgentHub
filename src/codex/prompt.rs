//! One concrete server request, scoped to one turn. Never grant a session-wide policy.
use super::{Action, Failure};
use crate::claude::{approval_detail, approval_target};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) const UNSUPPORTED: &str =
    "请求需要额外权限、完整表单或无法安全展示，连接已停止，未授权。请在 Codex 里处理。";

#[derive(Debug)]
struct Field {
    key: String,
    options: Vec<String>,
    free: bool,
    card: Value,
}

#[derive(Debug)]
enum Kind {
    Approval {
        refusal: &'static str,
    },
    Questions {
        remaining: VecDeque<Field>,
        answers: serde_json::Map<String, Value>,
    },
}

#[derive(Debug, PartialEq)]
pub(super) enum Step {
    Next,
    Reply(Value),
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

// Validate the complete form before displaying its first question. In
// particular an unsupported later field must never elicit a partial answer.
fn questions(raw: &Value) -> Result<(Value, Kind), Failure> {
    let fields = raw
        .as_array()
        .filter(|v| (1..=8).contains(&v.len()))
        .ok_or(UNSUPPORTED)?;
    let mut remaining = VecDeque::new();
    let mut keys = HashSet::new();
    for (index, q) in fields.iter().enumerate() {
        let key = text(&q["id"])?;
        let question = text(&q["question"])?;
        let header = q["header"].as_str().unwrap_or("");
        if ["isSecret", "is_secret", "sensitive", "multiSelect"]
            .iter()
            .any(|field| !matches!(q.get(*field), None | Some(Value::Bool(false))))
            || matches!(key, "__proto__" | "constructor" | "prototype")
            || !matches!(q.get("isOther"), None | Some(Value::Bool(_)))
            || key.len() > 256
            || !safe(key)
            || !keys.insert(key)
            || question.chars().count() > 512
            || header.chars().count() > 96
            || header.contains(['\n', '\t'])
            || !safe(header)
        {
            return Err(UNSUPPORTED);
        }
        let mut detail = question.to_owned();
        let mut options = Vec::new();
        let mut descriptions = Vec::new();
        if !q["options"].is_null() {
            let opts = q["options"]
                .as_array()
                .filter(|v| v.len() <= 8)
                .ok_or(UNSUPPORTED)?;
            for option in opts {
                let label = text(&option["label"])?.to_owned();
                let description = option["description"].as_str().unwrap_or("");
                if label.chars().count() > 96
                    || label.trim() != label
                    || label.contains(['\n', '\t'])
                    || options.contains(&label)
                    || description.chars().count() > 512
                {
                    return Err(UNSUPPORTED);
                }
                detail.push_str(&format!("\n• {label}　{description}"));
                options.push(label);
                descriptions.push(description);
            }
        }
        if !safe(&detail) || detail.encode_utf16().count() > 4096 {
            return Err(UNSUPPORTED);
        }
        let free = options.is_empty() || q["isOther"] == true;
        let card = json!({"status":"question","summary":question,"detail":detail,
            "options":options, "optionDescriptions":descriptions,"questionHeader":header,
            "canText":free,"canSkip":true,"questionIndex":index+1,"questionCount":fields.len()});
        remaining.push_back(Field {
            key: key.into(),
            options,
            free,
            card,
        });
    }
    let first = remaining.front_mut().ok_or(UNSUPPORTED)?.card.take();
    Ok((
        first,
        Kind::Questions {
            remaining,
            answers: serde_json::Map::new(),
        },
    ))
}

impl Prompt {
    pub(super) fn parse(msg: &Value, changes: &HashMap<String, String>) -> Result<Self, Failure> {
        let rpc = &msg["id"];
        if !(rpc.is_string() || rpc.is_i64() || rpc.is_u64()) {
            return Err(UNSUPPORTED);
        }
        let p = &msg["params"];
        if !p["reason"].is_null() && !p["reason"].is_string() {
            return Err(UNSUPPORTED);
        }
        let (card, kind) = match msg["method"].as_str().unwrap_or_default() {
            "item/tool/requestUserInput" => {
                if p.get("isBlocking").is_some_and(|v| !v.is_boolean()) {
                    return Err(UNSUPPORTED);
                }
                questions(&p["questions"])?
            }
            "item/commandExecution/requestApproval" => {
                if (!p["kind"].is_null()
                    && !matches!(p["kind"].as_str(), Some("command" | "humanCommand")))
                    || !p["additionalPermissions"].is_null()
                    || !p["networkApprovalContext"].is_null()
                    || (!p["environmentId"].is_null() && p["environmentId"] != "local")
                {
                    return Err(UNSUPPORTED);
                }
                let allowed = &p["availableDecisions"];
                let refusal = if allowed.is_null() {
                    "decline"
                } else {
                    let choices = allowed.as_array().ok_or(UNSUPPORTED)?;
                    if !choices.iter().any(|v| v == "accept") {
                        return Err(UNSUPPORTED);
                    }
                    if choices.iter().any(|v| v == "decline") {
                        "decline"
                    } else if choices.iter().any(|v| v == "cancel") {
                        "cancel"
                    } else {
                        return Err(UNSUPPORTED);
                    }
                };
                let summary = if refusal == "cancel" {
                    "请求执行一次命令 · 拒绝将取消本轮"
                } else {
                    "请求执行一次命令"
                };
                let command = text(&p["command"])?;
                let cwd = text(&p["cwd"])?;
                if !approval_detail(command) || !approval_detail(cwd) || cwd.contains('\n') {
                    return Err(UNSUPPORTED);
                }
                // startedAtMs is an opening timestamp, not a client deadline.
                let params = serde_json::to_string_pretty(p).map_err(|_| UNSUPPORTED)?;
                let detail = format!(
                    "范围　仅执行本次命令，可能在沙箱外执行，不修改权限规则\n参数\n{params}"
                );
                (
                    json!({"status":"approval","summary":summary,"detail":detail,
                        "approvalTarget":approval_target("执行命令",command)}),
                    Kind::Approval { refusal },
                )
            }
            "item/fileChange/requestApproval" => {
                if !p["grantRoot"].is_null() {
                    return Err(UNSUPPORTED);
                }
                let change = changes.get(text(&p["itemId"])?).ok_or(UNSUPPORTED)?;
                let files: Value = serde_json::from_str(change).map_err(|_| UNSUPPORTED)?;
                let files = files
                    .as_array()
                    .filter(|f| !f.is_empty())
                    .ok_or(UNSUPPORTED)?;
                for file in files {
                    let path = text(&file["path"])?;
                    if !approval_detail(path)
                        || path.contains('\n')
                        || !file["diff"].is_string()
                        || !matches!(
                            file["kind"]["type"].as_str(),
                            Some("add" | "update" | "delete")
                        )
                    {
                        return Err(UNSUPPORTED);
                    }
                }
                let first = text(&files[0]["path"])?;
                let target = approval_target(&format!("修改 {} 个文件", files.len()), first);
                let params = serde_json::to_string_pretty(p).map_err(|_| UNSUPPORTED)?;
                let detail = format!("范围　本次文件修改\n参数\n{params}\n变更\n{change}");
                (
                    json!({"status":"approval","summary":"请求修改文件","detail":detail,"approvalTarget":target}),
                    Kind::Approval { refusal: "decline" },
                )
            }
            _ => return Err(UNSUPPORTED),
        };
        let details = text(&card["detail"])?;
        if details.encode_utf16().count() > 4096
            || !safe(details)
            || (matches!(kind, Kind::Approval { .. }) && !approval_detail(details))
        {
            return Err(UNSUPPORTED);
        }
        Ok(Self {
            rpc: rpc.clone(),
            card,
            kind,
            token: String::new(),
        })
    }

    pub(super) fn answer(&mut self, action: &Action) -> Option<Step> {
        if self.token.is_empty() {
            return None;
        }
        let result = match &mut self.kind {
            Kind::Approval { refusal } => {
                let Action::Approve { request, allow } = action else {
                    return None;
                };
                if request != &self.token {
                    return None;
                }
                json!({"decision":if *allow {"accept"} else {*refusal}})
            }
            Kind::Questions { remaining, answers } => {
                let field = remaining.front()?;
                let value = match action {
                    Action::Send { request, text }
                        if request == &self.token
                            && !text.trim().is_empty()
                            && !text.contains('\0')
                            && text.len() <= 32768
                            && (field.free || field.options.contains(text)) =>
                    {
                        json!([text])
                    }
                    // Codex's TUI represents an unanswered question as an
                    // empty answer list, not a made-up user message.
                    Action::Skip { request } if request == &self.token => json!([]),
                    _ => return None,
                };
                answers.insert(remaining.pop_front()?.key, json!({"answers":value}));
                if let Some(next) = remaining.front_mut() {
                    self.card = next.card.take();
                    self.token.clear();
                    return Some(Step::Next);
                }
                json!({"answers":std::mem::take(answers)})
            }
        };
        Some(Step::Reply(json!({"id":self.rpc,"result":result})))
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
        let mut cmd = command();
        cmd["params"]["startedAtMs"] = json!(123);
        cmd["params"]["reason"] = json!("仅运行一次");
        let mut p = Prompt::parse(&cmd, &HashMap::new()).unwrap();
        assert_eq!(p.card["approvalTarget"], "执行命令 · echo hi");
        assert!(p.card["detail"]
            .as_str()
            .unwrap()
            .ends_with(&serde_json::to_string_pretty(&cmd["params"]).unwrap()));
        assert!(p.card["deadlineMs"].is_null());
        assert_ne!(p.card["canReturn"], true);
        p.token = "bound".into();
        assert!(p
            .answer(&Action::ReturnNative {
                request: "bound".into()
            })
            .is_none());
        assert!(p
            .answer(&Action::Skip {
                request: "bound".into()
            })
            .is_none());
        for allow in [true, false] {
            let answer = p
                .answer(&Action::Approve {
                    allow,
                    request: "bound".into(),
                })
                .unwrap();
            assert_eq!(
                answer,
                Step::Reply(
                    json!({"id":22,"result":{"decision":if allow{"accept"}else{"decline"}}})
                )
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
    fn explicit_local_cancel_only_prompt_warns_and_preserves_native_decisions() {
        let mut m = command();
        m["params"]["environmentId"] = json!("local");
        m["params"]["availableDecisions"] =
            json!(["accept",{"acceptWithExecpolicyAmendment":{}},"cancel"]);
        let mut p = Prompt::parse(&m, &HashMap::new()).unwrap();
        p.token = "bound".into();
        assert!(p.card["summary"].as_str().unwrap().contains("取消本轮"));
        for (allow, decision) in [(true, "accept"), (false, "cancel")] {
            assert_eq!(
                p.answer(&Action::Approve {
                    allow,
                    request: "bound".into()
                }),
                Some(Step::Reply(json!({"id":22,"result":{"decision":decision}})))
            );
        }
        m["params"]["environmentId"] = json!("remote");
        assert!(Prompt::parse(&m, &HashMap::new()).is_err());
    }
    #[test]
    fn unrenderable_or_broad_requests_fail_closed() {
        for (field, value) in [
            ("kind", json!("writeStdin")),
            ("kind", json!(false)),
            ("reason", json!(123)),
            ("command", json!("cat .env")),
            ("command", json!("printenv API_KEY")),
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
        let raw = json!([{"path":"地图.ts","kind":{"type":"update"},"diff":"+ example"},
                         {"path":"a.txt","kind":{"type":"add"},"diff":"+ 内容"}]);
        let changes = HashMap::from([("patch".to_string(), raw.to_string())]);
        assert!(Prompt::parse(&m, &HashMap::new()).is_err());
        let card = Prompt::parse(&m, &changes).unwrap().card;
        assert_eq!(card["approvalTarget"], "修改 2 个文件 · 地图.ts");
        assert!(card["detail"].as_str().unwrap().ends_with(&raw.to_string()));
        for malformed in [
            json!([]),
            json!([{"path":"地图.ts"}]),
            json!([{"path":".env","kind":{"type":"delete"},"diff":"- x"}]),
            json!("+ example"),
        ] {
            assert!(Prompt::parse(
                &m,
                &HashMap::from([("patch".into(), malformed.to_string())])
            )
            .is_err());
        }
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
            Step::Reply(json!({"id":"a","result":{"answers":{"choice-1":{"answers":["B"]}}}}))
        );
        m["params"]["questions"][0]["isSecret"] = json!(true);
        assert!(Prompt::parse(&m, &HashMap::new()).is_err());
    }

    #[test]
    fn async_question_requires_a_typed_mode_and_keeps_the_original_rpc() {
        let mut msg = json!({"id":77,"method":"item/tool/requestUserInput","params":{
            "isBlocking":false,"questions":[{"id":"topic","question":"主题"}]}});
        for mode in [json!(true), json!(false)] {
            msg["params"]["isBlocking"] = mode;
            let mut p = Prompt::parse(&msg, &HashMap::new()).unwrap();
            p.token = "one".into();
            assert_eq!(
                p.answer(&Action::Send {
                    request: "one".into(),
                    text: "地图".into()
                }),
                Some(Step::Reply(
                    json!({"id":77,"result":{"answers":{"topic":{"answers":["地图"]}}}})
                ))
            );
        }
        for mode in [json!(null), json!("false"), json!(0)] {
            msg["params"]["isBlocking"] = mode;
            assert!(Prompt::parse(&msg, &HashMap::new()).is_err());
        }
    }

    #[test]
    fn one_rpc_per_questionnaire_and_no_replay_on_the_next_page() {
        let mut m = json!({"id":"req-8","method":"item/tool/requestUserInput","params":{"questions":[
            {"id":"action","question":"选择操作","header":"组件","options":[{"label":"保留","description":"保留应用"},{"label":"退出","description":"退出应用"}]},
            {"id":"why","question":"理由","isOther":true},
            {"id":"comments","question":"备注"}
        ]}});
        let mut p = Prompt::parse(&m, &HashMap::new()).unwrap();
        assert_eq!(
            p.card["optionDescriptions"],
            json!(["保留应用", "退出应用"])
        );
        assert_eq!(p.card["questionHeader"], "组件");
        assert_eq!(p.card["questionCount"], 3);
        assert_eq!(p.card["canSkip"], true);
        let first = Action::Send {
            request: "first".into(),
            text: "保留".into(),
        };
        p.token = "first".into();
        assert_eq!(p.answer(&first), Some(Step::Next));
        assert_eq!(p.card["questionIndex"], 2);
        assert_eq!(p.card["canText"], true);
        assert!(p.token.is_empty());
        p.token = "second".into();
        assert_eq!(p.answer(&first), None);
        assert_eq!(
            p.answer(&Action::Send {
                request: "second".into(),
                text: "我有其他用途".into()
            }),
            Some(Step::Next)
        );
        p.token = "third".into();
        let skip = Action::Skip {
            request: "third".into(),
        };
        assert_eq!(
            p.answer(&skip),
            Some(Step::Reply(json!({"id":"req-8","result":{"answers":{
                "action":{"answers":["保留"]},"why":{"answers":["我有其他用途"]},"comments":{"answers":[]}
            }}})))
        );
        assert!(p.answer(&skip).is_none());
        for (k, v) in [
            ("id", json!("why")),
            ("isSecret", json!(true)),
            ("header", json!("x\u{202e}")),
            ("isSecret", json!("yes")),
            ("is_secret", json!(true)),
            ("sensitive", json!(true)),
            ("multiSelect", json!(true)),
        ] {
            let last = &mut m["params"]["questions"][2];
            let original = last.clone();
            last[k] = v;
            assert!(Prompt::parse(&m, &HashMap::new()).is_err());
            m["params"]["questions"][2] = original;
        }
    }
}
