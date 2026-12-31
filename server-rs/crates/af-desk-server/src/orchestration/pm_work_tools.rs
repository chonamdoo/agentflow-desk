use std::sync::Arc;

use af_desk_db::{
    DbError, DeskDb, NewWorkRequest, WorkCompletion, WorkOption, WorkRequestType, WorkSendChannel,
};
use af_redact::SecretVerdict;
use serde_json::{Map, Value, json};

use crate::http_primitives::run_db;
use crate::mcp_contract::{ToolAnnotations, WorkSendShape, work_send_shape};

pub use crate::harness_issue_tool::SUBMIT_RESULT;
pub const ASK_OWNER: &str = "desk.session.work.ask_owner";
pub const REQUEST_SEND: &str = "desk.session.work.request_send";
pub const WORK_TASK_TOOLS: [&str; 3] = [SUBMIT_RESULT, ASK_OWNER, REQUEST_SEND];

const MAX_TITLE_CHARS: usize = 200;
const MAX_SUMMARY_CHARS: usize = 2_000;
const MAX_CONTENT_CHARS: usize = 200_000;
const MAX_SEND_CHARS: usize = 40_000;
const MAX_OPTIONS: usize = 8;
const MAX_RECIPIENTS: usize = 20;
const FORMATS: [&str; 3] = ["markdown", "html", "svg"];
const NEXT_STEP: &str = "The owner has the request. End this turn now; the answer comes as the next message. The task is not complete yet.";

pub fn work_task_tool_descriptors() -> Vec<Value> {
    let annotations = ToolAnnotations::local_write(false).to_json();
    let text = |description: &str, max: usize| json!({ "type": "string", "description": description, "minLength": 1, "maxLength": max });
    let format = json!({ "type": "string", "enum": FORMATS, "description": "How `content` is shown. Default markdown." });
    vec![
        json!({
            "name": SUBMIT_RESULT,
            "description": "Hand in the result of this task so the owner can pick or approve it. This never completes the task by itself. When the owner must choose, send 2 to 8 `options`. When the owner must approve, send one `content`. A new result replaces the one still waiting.",
            "annotations": annotations,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": text("What the owner is asked to look at.", MAX_TITLE_CHARS),
                    "summary": text("Short note for the owner.", MAX_SUMMARY_CHARS),
                    "content": text("The whole result as text.", MAX_CONTENT_CHARS),
                    "format": format,
                    "options": {
                        "type": "array",
                        "minItems": 2,
                        "maxItems": MAX_OPTIONS,
                        "items": {
                            "type": "object",
                            "properties": {
                                "title": text("Name of this option.", MAX_TITLE_CHARS),
                                "content": text("The whole option as text.", MAX_CONTENT_CHARS),
                                "format": format
                            },
                            "required": ["title", "content"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["title"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": ASK_OWNER,
            "description": "Ask the owner one question that blocks this task. Give short options when there are clear choices.",
            "annotations": annotations,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "question": text("The question in the owner's language.", MAX_TITLE_CHARS),
                    "context": text("What the owner needs to know to answer.", MAX_SUMMARY_CHARS),
                    "options": {
                        "type": "array",
                        "minItems": 2,
                        "maxItems": MAX_OPTIONS,
                        "items": text("One possible answer.", MAX_TITLE_CHARS)
                    }
                },
                "required": ["question"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": REQUEST_SEND,
            "description": "Ask the owner to approve one post or email. The host sends exactly the approved text once. Nothing is sent before approval. Call it without `connectorId` to see which channels can send.",
            "annotations": annotations,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "connectorId": text("Channel to send through.", MAX_TITLE_CHARS),
                    "recipients": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_RECIPIENTS,
                        "items": text("Address or channel. Only email takes more than one.", MAX_TITLE_CHARS)
                    },
                    "subject": text("Subject line. Email only, and email requires it.", MAX_TITLE_CHARS),
                    "body": text("The exact text to send.", MAX_SEND_CHARS),
                    "threadId": text("Thread to reply in, when the channel has threads.", MAX_TITLE_CHARS)
                },
                "additionalProperties": false
            }
        }),
    ]
}

fn invalid(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: "invalid_params",
        message: message.into(),
    }
}

fn text(args: &Map<String, Value>, key: &str, max: usize) -> Result<Option<String>, DbError> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let text = value
        .as_str()
        .filter(|text| !text.trim().is_empty() && text.chars().count() <= max)
        .ok_or_else(|| invalid(format!("`{key}` must be 1..={max} characters")))?;
    let holds_secret = af_redact::contains_known_plaintext_secret_prefix(text)
        || matches!(
            af_redact::inspect_chat_markdown_for_persistence(text),
            SecretVerdict::Sensitive { .. }
        );
    if holds_secret {
        return Err(DbError::InvalidInput {
            code: "secret_in_content",
            message: format!("`{key}` looks like it holds a secret; remove it and try again"),
        });
    }
    Ok(Some(text.to_string()))
}

fn required(args: &Map<String, Value>, key: &str, max: usize) -> Result<String, DbError> {
    text(args, key, max)?.ok_or_else(|| invalid(format!("`{key}` is required")))
}

fn format_of(args: &Map<String, Value>) -> Result<&'static str, DbError> {
    let Some(value) = args.get("format") else {
        return Ok(FORMATS[0]);
    };
    FORMATS
        .into_iter()
        .find(|format| value.as_str() == Some(format))
        .ok_or_else(|| invalid("`format` must be markdown, html, or svg"))
}

fn items<'a>(
    args: &'a Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
) -> Result<Option<&'a Vec<Value>>, DbError> {
    args.get(key)
        .map(|value| {
            value
                .as_array()
                .filter(|items| (min..=max).contains(&items.len()))
                .ok_or_else(|| invalid(format!("`{key}` must have {min} to {max} items")))
        })
        .transpose()
}

fn only_known(args: &Map<String, Value>, known: &[&str]) -> Result<(), DbError> {
    match args.keys().find(|key| !known.contains(&key.as_str())) {
        Some(key) => Err(invalid(format!("Unknown argument `{key}`"))),
        None => Ok(()),
    }
}

fn option_id(index: usize) -> String {
    format!("option-{}", index + 1)
}

fn result_request(
    completion: WorkCompletion,
    args: &Map<String, Value>,
) -> Result<NewWorkRequest, DbError> {
    only_known(args, &["title", "summary", "content", "format", "options"])?;
    let title = required(args, "title", MAX_TITLE_CHARS)?;
    let summary = text(args, "summary", MAX_SUMMARY_CHARS)?;
    let offered = items(args, "options", 2, MAX_OPTIONS)?;
    let single = text(args, "content", MAX_CONTENT_CHARS)?;
    let (content, options) = match (completion, offered, single) {
        (WorkCompletion::HumanChoice, Some(offered), None) => {
            let mut contents = Vec::with_capacity(offered.len());
            let mut options = Vec::with_capacity(offered.len());
            for (index, option) in offered.iter().enumerate() {
                let option = option
                    .as_object()
                    .ok_or_else(|| invalid("each option must be an object"))?;
                only_known(option, &["title", "content", "format"])?;
                let title = required(option, "title", MAX_TITLE_CHARS)?;
                contents.push(json!({
                    "id": option_id(index),
                    "title": title,
                    "format": format_of(option)?,
                    "content": required(option, "content", MAX_CONTENT_CHARS)?,
                }));
                options.push(WorkOption {
                    id: option_id(index),
                    title,
                });
            }
            (json!({ "summary": summary, "options": contents }), options)
        }
        (WorkCompletion::HumanApproval, None, Some(content)) => (
            json!({ "summary": summary, "format": format_of(args)?, "content": content }),
            Vec::new(),
        ),
        (WorkCompletion::HumanChoice, ..) => {
            return Err(invalid(
                "The owner chooses the result of this task: send `options`, not `content`",
            ));
        }
        (WorkCompletion::HumanApproval | WorkCompletion::Checks, ..) => {
            return Err(invalid(
                "The owner approves the result of this task: send `content`, not `options`",
            ));
        }
    };
    Ok(NewWorkRequest {
        request_type: WorkRequestType::Result,
        body: summary.unwrap_or_else(|| "작업 결과를 확인해 주세요.".to_string()),
        title,
        content,
        options,
    })
}

fn question_request(args: &Map<String, Value>) -> Result<NewWorkRequest, DbError> {
    only_known(args, &["question", "context", "options"])?;
    let title = required(args, "question", MAX_TITLE_CHARS)?;
    let context = text(args, "context", MAX_SUMMARY_CHARS)?;
    let mut options = Vec::new();
    for (index, option) in items(args, "options", 2, MAX_OPTIONS)?
        .into_iter()
        .flatten()
        .enumerate()
    {
        let holder = Map::from_iter([("option".to_string(), option.clone())]);
        options.push(WorkOption {
            id: option_id(index),
            title: required(&holder, "option", MAX_TITLE_CHARS)?,
        });
    }
    Ok(NewWorkRequest {
        request_type: WorkRequestType::Question,
        body: context.clone().unwrap_or_default(),
        title,
        content: json!({ "context": context }),
        options,
    })
}

fn channel_list(channels: &[(&WorkSendChannel, WorkSendShape)]) -> String {
    if channels.is_empty() {
        return "No channel can send. The owner must connect one and allow sending with approval."
            .to_string();
    }
    let names: Vec<String> = channels
        .iter()
        .map(|(channel, shape)| {
            let recipients = match shape.recipients {
                0 => "no `recipients`",
                1 => "one recipient",
                _ => "several recipients",
            };
            let subject = if shape.subject { ", `subject`" } else { "" };
            let thread = if shape.thread { ", `threadId`" } else { "" };
            format!(
                "{} ({}, {}; takes {recipients}{subject}{thread})",
                channel.connector_id, channel.kind, channel.label
            )
        })
        .collect();
    format!("Set `connectorId` to one of: {}", names.join("; "))
}

fn send_request(
    args: &Map<String, Value>,
    channels: &[WorkSendChannel],
) -> Result<NewWorkRequest, DbError> {
    only_known(
        args,
        &["connectorId", "recipients", "subject", "body", "threadId"],
    )?;
    let connector_id = text(args, "connectorId", MAX_TITLE_CHARS)?;
    let channels: Vec<(&WorkSendChannel, WorkSendShape)> = channels
        .iter()
        .filter_map(|channel| Some((channel, work_send_shape(&channel.kind)?)))
        .collect();
    let (channel, shape) = channels
        .iter()
        .find(|(channel, _)| Some(&channel.connector_id) == connector_id.as_ref())
        .ok_or_else(|| DbError::InvalidInput {
            code: "send_channel_unavailable",
            message: channel_list(&channels),
        })?;
    for (key, taken) in [
        ("recipients", shape.recipients > 0),
        ("subject", shape.subject),
        ("threadId", shape.thread),
    ] {
        if !taken && args.contains_key(key) {
            return Err(invalid(format!(
                "`{key}` is not delivered by {}. Leave it out",
                channel.kind
            )));
        }
    }
    let most = shape.recipients.clamp(1, MAX_RECIPIENTS);
    let given = items(args, "recipients", 1, most)?;
    let mut recipients = Vec::new();
    if shape.recipients == 0 {
        recipients.push(channel.label.clone());
    } else if given.is_none() {
        return Err(invalid("`recipients` is required"));
    }
    for recipient in given.into_iter().flatten() {
        let holder = Map::from_iter([("recipients".to_string(), recipient.clone())]);
        let recipient = required(&holder, "recipients", MAX_TITLE_CHARS)?;
        if recipient.chars().any(char::is_control) {
            return Err(invalid("`recipients` must not contain control characters"));
        }
        recipients.push(recipient.trim().to_string());
    }
    let subject = text(args, "subject", MAX_TITLE_CHARS)?;
    if shape.subject && subject.is_none() {
        return Err(invalid(format!(
            "`subject` is required by {}",
            channel.kind
        )));
    }
    if subject
        .as_deref()
        .is_some_and(|subject| subject.chars().any(char::is_control))
    {
        return Err(invalid("`subject` must be one line"));
    }
    let body = required(args, "body", MAX_SEND_CHARS)?;
    let label = &channel.label;
    let shown_subject = subject
        .as_deref()
        .map(|subject| format!("\n제목: {subject}"))
        .unwrap_or_default();
    Ok(NewWorkRequest {
        request_type: WorkRequestType::Send,
        title: format!("{label}(으)로 보낼까요?"),
        body: format!(
            "받는 곳: {}{shown_subject}\n\n{body}",
            recipients.join(", ")
        ),
        content: json!({
            "connectorId": channel.connector_id,
            "kind": channel.kind,
            "accountLabel": label,
            "botId": channel.bot_id,
            "recipients": recipients,
            "subject": subject,
            "body": body,
            "threadId": text(args, "threadId", MAX_TITLE_CHARS)?,
        }),
        options: Vec::new(),
    })
}

pub async fn execute_work_task_tool(
    tool: &str,
    args: &Value,
    session_id: &str,
    db: &Arc<DeskDb>,
) -> Result<Value, DbError> {
    execute_work_task_tool_inner(tool, args, session_id, None, db).await
}

pub async fn execute_work_task_tool_with_token_hash(
    tool: &str,
    args: &Value,
    session_id: &str,
    token_hash: &str,
    db: &Arc<DeskDb>,
) -> Result<Value, DbError> {
    execute_work_task_tool_inner(tool, args, session_id, Some(token_hash), db).await
}

async fn execute_work_task_tool_inner(
    tool: &str,
    args: &Value,
    session_id: &str,
    token_hash: Option<&str>,
    db: &Arc<DeskDb>,
) -> Result<Value, DbError> {
    if !crate::capability::pm_work_tasks_enabled_for_data_dir(db.data_dir()) {
        return Err(DbError::Conflict {
            code: af_protocol::capabilities::CAPABILITY_UNAVAILABLE_CODE,
            message: "PM work tasks are turned off".to_string(),
        });
    }
    let args = args
        .as_object()
        .cloned()
        .ok_or_else(|| invalid("arguments must be an object"))?;
    let tool = tool.to_string();
    let session_id = session_id.to_string();
    let token_hash = token_hash.map(ToOwned::to_owned);
    let request = run_db(db, move |db| {
        let task = db
            .pm_work_task_for_session(&session_id)?
            .ok_or_else(|| DbError::NotFound {
                code: "work_task_not_found",
                message: "This session does not run a work task".to_string(),
            })?;
        let input = match tool.as_str() {
            SUBMIT_RESULT => result_request(task.completion, &args)?,
            ASK_OWNER => question_request(&args)?,
            REQUEST_SEND => send_request(&args, &db.list_pm_work_send_channels()?)?,
            _ => return Err(invalid("Unknown work task tool")),
        };
        match token_hash.as_deref() {
            Some(token_hash) => {
                db.open_pm_work_request_with_token_hash(&session_id, token_hash, &input)
            }
            None => db.open_pm_work_request(&session_id, &input),
        }
    })
    .await?;
    Ok(json!({
        "status": "waiting_for_owner",
        "requestId": request.id,
        "message": NEXT_STEP,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().cloned().expect("object")
    }

    fn code_of<T: std::fmt::Debug>(result: Result<T, DbError>) -> &'static str {
        match result.expect_err("refused") {
            DbError::InvalidInput { code, .. } => code,
            other => panic!("unexpected error: {other:?}"),
        }
    }

    fn channel() -> WorkSendChannel {
        WorkSendChannel {
            connector_id: "team".to_string(),
            kind: "slack".to_string(),
            label: "홍보 채널".to_string(),
            bot_id: "publisher".to_string(),
        }
    }

    #[test]
    fn results_must_match_how_the_task_ends() {
        let options = json!([
            { "title": "가", "content": "1" },
            { "title": "나", "content": "<b>2</b>", "format": "html" }
        ]);
        let choice = map(json!({ "title": "보세요", "options": options }));
        let request = result_request(WorkCompletion::HumanChoice, &choice).expect("choice");
        assert_eq!(request.options[1].id, "option-2");
        assert_eq!(request.content["options"][1]["format"], "html");
        let single = map(json!({ "title": "보세요", "content": "본문" }));
        let request = result_request(WorkCompletion::HumanApproval, &single).expect("approval");
        assert_eq!(request.content["format"], "markdown");
        for (completion, args) in [
            (WorkCompletion::HumanChoice, single.clone()),
            (WorkCompletion::HumanApproval, choice.clone()),
            (WorkCompletion::Checks, single),
            (
                WorkCompletion::HumanChoice,
                map(json!({ "title": "하나", "options": [{ "title": "가", "content": "1" }] })),
            ),
            (
                WorkCompletion::HumanApproval,
                map(json!({ "title": "형식", "content": "1", "format": "pdf" })),
            ),
            (
                WorkCompletion::HumanApproval,
                map(json!({ "title": "모르는 값", "content": "1", "taskId": "x" })),
            ),
            (
                WorkCompletion::HumanApproval,
                map(json!({ "content": "제목 없음" })),
            ),
        ] {
            assert_eq!(code_of(result_request(completion, &args)), "invalid_params");
        }
    }

    #[test]
    fn content_with_a_secret_is_refused_as_a_whole() {
        let token = ["ghp", "_", &"a1B2".repeat(9)].concat();
        let args = map(json!({ "title": "보세요", "content": format!("값 {token}") }));
        assert_eq!(
            code_of(result_request(WorkCompletion::HumanApproval, &args)),
            "secret_in_content"
        );
        let picture = format!(
            "<img src=\"data:image/png;base64,{}\">",
            "iVBORw0KGgoAAAANSUhEUgAAAAUA".repeat(200)
        );
        let args = map(json!({ "title": "보세요", "content": picture, "format": "html" }));
        result_request(WorkCompletion::HumanApproval, &args).expect("a picture is not a secret");
    }

    #[test]
    fn a_send_needs_a_connected_channel_and_shows_the_exact_text() {
        let args = map(json!({ "connectorId": "other", "recipients": ["C1"], "body": "x" }));
        let err = send_request(&args, &[channel()]).expect_err("unknown channel");
        assert!(err.to_string().contains("team"), "{err}");
        assert_eq!(
            code_of(send_request(&args, &[])),
            "send_channel_unavailable"
        );
        let args = map(
            json!({ "connectorId": "team", "recipients": ["C1"], "subject": "공지", "body": "봄맞이\n할인" }),
        );
        let mail = WorkSendChannel {
            kind: "gmail".to_string(),
            ..channel()
        };
        let request = send_request(&args, &[mail]).expect("send");
        assert!(request.body.contains("C1") && request.body.contains("공지"));
        assert!(request.body.ends_with("봄맞이\n할인"));
        assert_eq!(request.content["body"], "봄맞이\n할인");
        assert_eq!(request.content["kind"], "gmail");
        for broken in [
            json!({ "connectorId": "team", "body": "x" }),
            json!({ "connectorId": "team", "recipients": [], "body": "x" }),
            json!({ "connectorId": "team", "recipients": ["a\nb"], "body": "x" }),
            json!({ "connectorId": "team", "recipients": ["C1"], "subject": "a\r\nBcc: b", "body": "x" }),
            json!({ "connectorId": "team", "recipients": ["C1"] }),
        ] {
            assert_eq!(
                code_of(send_request(&map(broken), &[channel()])),
                "invalid_params"
            );
        }
    }

    #[test]
    fn a_send_refuses_what_its_channel_would_drop() {
        let ask = |kind: &str, extra: Value| {
            let mut args = map(json!({ "connectorId": "team", "body": "본문" }));
            args.extend(map(extra));
            let channel = WorkSendChannel {
                kind: kind.to_string(),
                ..channel()
            };
            send_request(&args, &[channel])
        };
        let two = json!({ "recipients": ["a", "b"] });
        let subject = json!({ "recipients": ["a"], "subject": "제목" });
        let thread = json!({ "recipients": ["a"], "threadId": "t" });
        let letter = json!({ "recipients": ["a", "b"], "subject": "제목", "threadId": "t" });
        for (kind, dropped) in [
            ("gmail", vec![&two, &thread]),
            ("slack", vec![&two, &subject]),
            ("telegram", vec![&two, &subject, &thread]),
            ("discord", vec![&two, &subject, &thread]),
            ("whatsapp", vec![&two, &subject, &thread]),
            ("linkedin", vec![&two, &subject, &thread]),
            ("x", vec![&two, &subject, &thread]),
        ] {
            for extra in dropped {
                assert_eq!(
                    code_of(ask(kind, extra.clone())),
                    "invalid_params",
                    "{kind} {extra}"
                );
            }
        }
        for (kind, delivered) in [("gmail", vec![&letter]), ("slack", vec![&thread])] {
            for extra in delivered {
                ask(kind, extra.clone()).unwrap_or_else(|err| panic!("{kind} {extra}: {err}"));
            }
        }
        let feed = ask("x", json!({})).expect("a feed has no recipient to pick");
        assert_eq!(feed.content["recipients"], json!(["홍보 채널"]));
        for kind in ["threads", "matrix"] {
            assert_eq!(
                code_of(ask(kind, json!({ "recipients": ["a"] }))),
                "send_channel_unavailable",
                "{kind}"
            );
        }
    }

    #[test]
    fn descriptors_match_the_scope_and_never_offer_completion() {
        let descriptors = work_task_tool_descriptors();
        let names: Vec<&str> = descriptors
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert_eq!(names, WORK_TASK_TOOLS);
        for tool in &descriptors {
            assert_eq!(tool["inputSchema"]["additionalProperties"], false);
            assert!(tool["inputSchema"]["properties"].get("sessionId").is_none());
        }
    }
}
