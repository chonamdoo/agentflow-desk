use super::FactoryIncidentsPane;
use crate::ui_components::nara::NaraDisplayLang;
use desk_protocol::ops_studios::IncidentActionResponse;
use desk_protocol::{DeskClient, DeskError};
use desk_ui_kit::lang_format;
use gpui::Context;
use serde_json::{Map, Value, json};

pub(crate) const INPUT_HINT: &str =
    "단추에 맞는 값: 이슈나 풀 리퀘스트, 합칠 초안 ID, 담당자, 저장소";
pub(crate) const INPUT_HINT_EN: &str =
    "Value for the button: issue or pull request, draft ID to merge, owner, or repository";

const LINK_INPUT: &str =
    "연결할 이슈를 소유자/저장소#번호로 적거나 GitHub 풀 리퀘스트 주소를 적어 주세요.";
const LINK_INPUT_EN: &str =
    "Enter the issue to link as owner/repository#number or a GitHub pull request URL.";
const MERGE_INPUT: &str = "이 초안에 합칠 다른 초안의 ID를 적어 주세요.";
const MERGE_INPUT_EN: &str = "Enter the ID of another draft to merge into this one.";
const REASSIGN_INPUT: &str = "담당할 저장소를 desk, core, both 가운데 하나로 적어 주세요.";
const REASSIGN_INPUT_EN: &str = "Enter the repository in charge: desk, core, or both.";
const TRACKING_INPUT: &str = "이 초안을 맡을 담당자를 80자 안으로 적어 주세요.";
const TRACKING_INPUT_EN: &str =
    "Enter the person in charge of this draft in 80 characters or fewer.";
const ASSIGNEE_MAX_CHARS: usize = 80;
const REOPEN_INPUT: &str = "다시 일어난 커밋을 7~64자리 16진수로 적어 주세요.";
const REOPEN_INPUT_EN: &str =
    "Enter the commit where it happened again as 7–64 hexadecimal characters.";
const APPROVE_INPUT: &str = "승인할 저장소를 소유자/저장소로 적거나 입력 칸을 비워 주세요.";
const APPROVE_INPUT_EN: &str =
    "Enter the repository to approve as owner/repository, or leave the box empty.";
const NOT_APPROVED: &str = "승인한 기록이 없어 게시하지 않았어요. 먼저 승인해 주세요.";
const NOT_APPROVED_EN: &str =
    "It was not published because there is no approval on record. Approve it first.";
const APPROVE_AGAIN: &str = "승인한 뒤 내용이 바뀌어 게시하지 않았어요. 다시 승인해 주세요.";
const APPROVE_AGAIN_EN: &str =
    "It was not published because the text changed after approval. Approve it again.";
const NOT_SAVED: &str =
    "서버에 저장된 값이 보낸 값과 달라요. 새로고침해서 지금 상태를 확인해 주세요.";
const NOT_SAVED_EN: &str =
    "The value saved on the server differs from what was sent. Refresh to check the current state.";
const NOT_CHECKED: &str =
    "보냈지만 저장된 결과를 읽지 못했어요. 새로고침해서 지금 상태를 확인해 주세요.";
const NOT_CHECKED_EN: &str =
    "It was sent, but the saved result could not be read. Refresh to check the current state.";

pub(crate) type TypedValue = Option<(&'static str, String)>;

pub(crate) fn typed_value(
    action: &str,
    typed: &str,
    selected: &str,
    lang: NaraDisplayLang,
) -> Result<TypedValue, &'static str> {
    let typed = typed.trim();
    let field = match action {
        "link" if typed.starts_with("https://") => "prUrl",
        "link" if typed.contains('#') => "issueRef",
        "link" => return Err(lang.text(LINK_INPUT, LINK_INPUT_EN)),
        "merge" if typed.is_empty() || typed == selected => {
            return Err(lang.text(MERGE_INPUT, MERGE_INPUT_EN));
        }
        "merge" => "sourceId",
        "reassign" if matches!(typed, "desk" | "core" | "both") => "ownerRepo",
        "reassign" => return Err(lang.text(REASSIGN_INPUT, REASSIGN_INPUT_EN)),
        "tracking" if typed.is_empty() || typed.chars().count() > ASSIGNEE_MAX_CHARS => {
            return Err(lang.text(TRACKING_INPUT, TRACKING_INPUT_EN));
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
    lang: NaraDisplayLang,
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
        .map_err(|err| refusal("", &err, lang))?;
    let approved = match action {
        "approve" | "publish" => client
            .get_incident_approval(&id)
            .await
            .map_err(|err| refusal(action, &err, lang))?,
        _ => None,
    };
    if action == "tracking" {
        body.insert("assigned".to_string(), json!(true));
    }
    if action == "publish" {
        let approval = approved
            .as_ref()
            .ok_or(lang.text(NOT_APPROVED, NOT_APPROVED_EN))?;
        if reassigned_after_approval(&before) {
            return Err(lang.text(APPROVE_AGAIN, APPROVE_AGAIN_EN).to_string());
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
        .map_err(|err| refusal(action, &err, lang))?;
    let saved = match action {
        "approve" | "publish" => {
            let now = client
                .get_incident_approval(&id)
                .await
                .map_err(|_| lang.text(NOT_CHECKED, NOT_CHECKED_EN))?;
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
                .map_err(|_| lang.text(NOT_CHECKED, NOT_CHECKED_EN))?;
            is_saved(action, &draft, typed.as_ref())
        }
    };
    if saved {
        Ok(ack)
    } else {
        Err(lang.text(NOT_SAVED, NOT_SAVED_EN).to_string())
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

fn refusal(action: &str, err: &DeskError, lang: NaraDisplayLang) -> String {
    let code = err.api_error_code();
    let reason = match (code.as_deref(), action) {
        (Some("draft_not_found"), "merge") => {
            lang.text("합칠 초안을 찾지 못해 합치지 않았어요. ID를 다시 확인해 주세요.", "The draft to merge was not found, so nothing was merged. Check the ID.")
        }
        (Some("draft_not_found"), _) => lang.text("이 초안은 이제 없어요. 새로고침해 주세요.", "This draft no longer exists. Refresh the list."),
        (Some("invalid_request"), "link") => lang.text(LINK_INPUT, LINK_INPUT_EN),
        (Some("invalid_request"), "merge") => lang.text(MERGE_INPUT, MERGE_INPUT_EN),
        (Some("invalid_request"), "tracking") => lang.text(TRACKING_INPUT, TRACKING_INPUT_EN),
        (Some("invalid_request"), "evaluate-reopen") => lang.text(REOPEN_INPUT, REOPEN_INPUT_EN),
        (Some("invalid_request"), "approve") => lang.text(APPROVE_INPUT, APPROVE_INPUT_EN),
        (Some("explicit_approval_required" | "approval_not_found"), _) => lang.text(NOT_APPROVED, NOT_APPROVED_EN),
        (Some("approval_stale_body_changed" | "approval_mismatch"), _) => lang.text(APPROVE_AGAIN, APPROVE_AGAIN_EN),
        (Some("approval_already_used"), _) => {
            lang.text("이미 게시에 쓴 승인이라 다시 게시하지 않았어요. 다시 승인해 주세요.", "That approval was already used, so it was not published again. Approve it again.")
        }
        (Some("publish_disabled"), _) => lang.text("이 저장소로 게시하는 설정이 꺼져 있어 게시하지 않았어요.", "It was not published because publishing to this repository is off."),
        (Some("publish_unsupported"), _) => {
            lang.text("이슈를 밖에 올리는 연결이 아직 없어 게시하지 않았어요. 승인은 쓰지 않고 남겨 뒀어요.", "It was not published because there is no connection for posting issues yet. The approval was kept and not used.")
        }
        (Some("private_draft_publish_forbidden"), _) => {
            lang.text("비공개 초안은 승인하거나 게시할 수 없어요.", "A private draft can't be approved or published.")
        }
        _ => return err.to_string(),
    };
    reason.to_string()
}

pub(crate) fn saved_captions(draft: &Value, lang: NaraDisplayLang) -> Vec<String> {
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
        .map(|count| lang_format!(lang, "{count}개", "{count}"));
    let decision = text(&tracking["lastReopenDecision"]).map(|decision| {
        match decision.as_str() {
            "reopen_with_approval" => lang.text("승인받고 다시 열기", "Reopen after approval"),
            "aggregate_only" => lang.text("횟수만 더하기", "Only add to the count"),
            "link_new_issue" => lang.text("새 이슈로 연결", "Link to a new issue"),
            _ => lang.text("사람이 확인", "A person checks"),
        }
        .to_string()
    });
    [
        (
            lang.text("연결한 이슈", "Linked issue"),
            text(&draft["linked_issue"]),
        ),
        (lang.text("풀 리퀘스트", "Pull request"), pull_request),
        (lang.text("담당자", "Owner"), assignee),
        (lang.text("합친 초안", "Merged drafts"), merged),
        (lang.text("재확인 결과", "Recheck result"), decision),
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
            .map(|draft| saved_captions(draft, self.display_lang))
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
