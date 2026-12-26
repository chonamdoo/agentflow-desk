use super::FactoryIncidentsPane;
use desk_protocol::ops_studios::IncidentActionResponse;
use desk_protocol::{DeskClient, DeskError};
use gpui::Context;
use serde_json::{Map, Value, json};

pub(crate) const INPUT_HINT: &str =
    "단추에 맞는 값: 이슈나 풀 리퀘스트, 합칠 초안 ID, 담당자, 저장소";

const LINK_INPUT: &str =
    "연결할 이슈를 소유자/저장소#번호로 적거나 GitHub 풀 리퀘스트 주소를 적어 주세요.";
const MERGE_INPUT: &str = "이 초안에 합칠 다른 초안의 ID를 적어 주세요.";
const REASSIGN_INPUT: &str = "담당할 저장소를 desk, core, both 가운데 하나로 적어 주세요.";
const TRACKING_INPUT: &str = "이 초안을 맡을 담당자를 80자 안으로 적어 주세요.";
const ASSIGNEE_MAX_CHARS: usize = 80;
const REOPEN_INPUT: &str = "다시 일어난 커밋을 7~64자리 16진수로 적어 주세요.";
const APPROVE_INPUT: &str = "승인할 저장소를 소유자/저장소로 적거나 입력 칸을 비워 주세요.";
const NOT_APPROVED: &str = "승인한 기록이 없어 게시하지 않았어요. 먼저 승인해 주세요.";
const APPROVE_AGAIN: &str = "승인한 뒤 내용이 바뀌어 게시하지 않았어요. 다시 승인해 주세요.";
const NOT_SAVED: &str =
    "서버에 저장된 값이 보낸 값과 달라요. 새로고침해서 지금 상태를 확인해 주세요.";
const NOT_CHECKED: &str =
    "보냈지만 저장된 결과를 읽지 못했어요. 새로고침해서 지금 상태를 확인해 주세요.";

pub(crate) type TypedValue = Option<(&'static str, String)>;

pub(crate) fn typed_value(
    action: &str,
    typed: &str,
    selected: &str,
) -> Result<TypedValue, &'static str> {
    let typed = typed.trim();
    let field = match action {
        "link" if typed.starts_with("https://") => "prUrl",
        "link" if typed.contains('#') => "issueRef",
        "link" => return Err(LINK_INPUT),
        "merge" if typed.is_empty() || typed == selected => return Err(MERGE_INPUT),
        "merge" => "sourceId",
        "reassign" if matches!(typed, "desk" | "core" | "both") => "ownerRepo",
        "reassign" => return Err(REASSIGN_INPUT),
        "tracking" if typed.is_empty() || typed.chars().count() > ASSIGNEE_MAX_CHARS => {
            return Err(TRACKING_INPUT);
        }
        "tracking" => "assignedBy",
        "publish" => return Ok(None),
        _ if typed.is_empty() => return Ok(None),
        "approve" => "targetRepo",
        "evaluate-reopen" => "recurrenceSha",
        _ => "target",
    };
    Ok(Some((field, typed.to_string())))
}

fn reassigned_after_approval(draft: &Value) -> bool {
    let last = |action: &str| {
        draft["history"]
            .as_array()
            .and_then(|history| history.iter().rposition(|entry| entry["action"] == action))
    };
    last("reassign") > last("approve")
}

pub(crate) async fn send(
    client: &DeskClient,
    action: &str,
    mut body: Map<String, Value>,
    typed: TypedValue,
) -> Result<IncidentActionResponse, String> {
    if let Some((field, value)) = &typed {
        body.insert(field.to_string(), json!(value));
    }
    let Some(id) = body.get("id").and_then(Value::as_str).map(str::to_string) else {
        return client
            .post_incident_action(action, &Value::Object(body))
            .await
            .map_err(|err| err.to_string());
    };
    let before = client
        .get_incident_draft(&id)
        .await
        .map_err(|err| refusal("", &err))?;
    let approved = match action {
        "approve" | "publish" => client
            .get_incident_approval(&id)
            .await
            .map_err(|err| refusal(action, &err))?,
        _ => None,
    };
    if action == "tracking" {
        body.insert("assigned".to_string(), json!(true));
    }
    if action == "publish" {
        let approval = approved.as_ref().ok_or(NOT_APPROVED)?;
        if reassigned_after_approval(&before) {
            return Err(APPROVE_AGAIN.to_string());
        }
        body.insert("approvalId".to_string(), json!(approval.approval_id));
        body.insert("targetRepo".to_string(), json!(approval.target_repo));
        body.insert("action".to_string(), json!(approval.action));
        if let Some(number) = approval.existing_issue_number {
            body.insert("issueNumber".to_string(), json!(number));
        }
    }
    let ack = client
        .post_incident_action(action, &Value::Object(body))
        .await
        .map_err(|err| refusal(action, &err))?;
    let saved = match action {
        "approve" | "publish" => {
            let now = client
                .get_incident_approval(&id)
                .await
                .map_err(|_| NOT_CHECKED)?;
            let same =
                now.as_ref().map(|a| &a.approval_id) == approved.as_ref().map(|a| &a.approval_id);
            let asked = typed.as_ref().map(|(_, repo)| repo);
            now.is_some_and(|now| match action {
                "approve" => {
                    !same && !now.used && asked.is_none_or(|repo| *repo == now.target_repo)
                }
                _ => same && now.used,
            })
        }
        _ => {
            let draft = client
                .get_incident_draft(&id)
                .await
                .map_err(|_| NOT_CHECKED)?;
            is_saved(action, &draft, typed.as_ref())
        }
    };
    if saved {
        Ok(ack)
    } else {
        Err(NOT_SAVED.to_string())
    }
}

fn is_saved(action: &str, draft: &Value, typed: Option<&(&'static str, String)>) -> bool {
    let Some((field, value)) = typed else {
        return draft["action"] == action;
    };
    let value = value.as_str();
    match *field {
        "issueRef" => draft["linked_issue"] == value,
        "prUrl" => draft["tracking"]["pullRequest"]["url"] == value,
        "sourceId" => draft["aliases"]
            .as_array()
            .is_some_and(|merged| merged.iter().any(|id| id == value)),
        "ownerRepo" => draft["owner_repo"] == value,
        "assignedBy" => {
            draft["tracking"]["assigned"] == true && draft["tracking"]["assignedBy"] == value
        }
        field => draft["action"] == action && draft["data"][field] == value,
    }
}

fn refusal(action: &str, err: &DeskError) -> String {
    let code = err.api_error_code();
    let reason = match (code.as_deref(), action) {
        (Some("draft_not_found"), "merge") => {
            "합칠 초안을 찾지 못해 합치지 않았어요. ID를 다시 확인해 주세요."
        }
        (Some("draft_not_found"), _) => "이 초안은 이제 없어요. 새로고침해 주세요.",
        (Some("invalid_request"), "link") => LINK_INPUT,
        (Some("invalid_request"), "merge") => MERGE_INPUT,
        (Some("invalid_request"), "tracking") => TRACKING_INPUT,
        (Some("invalid_request"), "evaluate-reopen") => REOPEN_INPUT,
        (Some("invalid_request"), "approve") => APPROVE_INPUT,
        (Some("explicit_approval_required" | "approval_not_found"), _) => NOT_APPROVED,
        (Some("approval_stale_body_changed" | "approval_mismatch"), _) => APPROVE_AGAIN,
        (Some("approval_already_used"), _) => {
            "이미 게시에 쓴 승인이라 다시 게시하지 않았어요. 다시 승인해 주세요."
        }
        (Some("publish_disabled"), _) => "이 저장소로 게시하는 설정이 꺼져 있어 게시하지 않았어요.",
        (Some("publish_unsupported"), _) => {
            "이슈를 밖에 올리는 연결이 아직 없어 게시하지 않았어요. 승인은 쓰지 않고 남겨 뒀어요."
        }
        (Some("private_draft_publish_forbidden"), _) => {
            "비공개 초안은 승인하거나 게시할 수 없어요."
        }
        _ => return err.to_string(),
    };
    reason.to_string()
}

pub(crate) fn saved_captions(draft: &Value) -> Vec<String> {
    let text = |value: &Value| {
        value
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let tracking = &draft["tracking"];
    let pull_request = text(&tracking["pullRequest"]["url"]).map(|url| {
        url.trim_start_matches("https://github.com/")
            .replace("/pull/", "#")
    });
    let assignee = text(&tracking["assignedBy"]).filter(|_| tracking["assigned"] == true);
    let merged = draft["aliases"]
        .as_array()
        .map(Vec::len)
        .filter(|count| *count > 0)
        .map(|count| format!("{count}개"));
    let decision = text(&tracking["lastReopenDecision"]).map(|decision| {
        match decision.as_str() {
            "reopen_with_approval" => "승인받고 다시 열기",
            "aggregate_only" => "횟수만 더하기",
            "link_new_issue" => "새 이슈로 연결",
            _ => "사람이 확인",
        }
        .to_string()
    });
    [
        ("연결한 이슈", text(&draft["linked_issue"])),
        ("풀 리퀘스트", pull_request),
        ("담당자", assignee),
        ("합친 초안", merged),
        ("재확인 결과", decision),
    ]
    .into_iter()
    .filter_map(|(label, value)| Some(format!("{label}: {}", value?)))
    .collect()
}

impl FactoryIncidentsPane {
    pub(super) fn refresh_draft_detail(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_incident_id.clone() else {
            return;
        };
        if self.draft_detail_loading && self.draft_detail_id.as_ref() == Some(&id) {
            return;
        }
        let same = self.draft_detail_id.as_ref() == Some(&id);
        let shown = self.selected_draft_detail.take().filter(|_| same);
        self.load_incident_draft_detail(id, cx);
        self.selected_draft_detail = shown;
    }

    pub(super) fn shown_saved_values(&self) -> Vec<String> {
        self.selected_draft_detail
            .as_ref()
            .filter(|_| self.draft_detail_id == self.selected_incident_id)
            .map(saved_captions)
            .unwrap_or_default()
    }
}

#[cfg(feature = "test-support")]
impl FactoryIncidentsPane {
    pub(crate) fn type_incident(&mut self, summary: &str, value: &str) {
        super::set_composer(&mut self.incident_summary, summary);
        super::set_composer(&mut self.incident_target, value);
    }

    pub(crate) fn typed_incident_value(&self) -> &str {
        self.incident_target.text()
    }

    pub(crate) fn saved_values_on_the_card(&self) -> Vec<String> {
        self.shown_saved_values()
    }
}

#[cfg(test)]
#[path = "incident_action_tests.rs"]
mod tests;
