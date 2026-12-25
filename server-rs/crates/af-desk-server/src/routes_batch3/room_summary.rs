use af_desk_db::rooms::attach_room_workspace_fields;
use af_redact::redact_sensitive_text_untruncated;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::auth::try_decode_uri_component;
use crate::event_hub::sync_db_events_and_notify;
use crate::room_runner::{
    RoomReplyTarget, RoomRunRequest, cancel_active_room_run, has_blocking_active_room_run,
    spawn_room_run,
};
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::bots_platform::room_runner_runtime;
use crate::routes_wave0::json_response_opts;

const SUMMARY_MAX_MESSAGES: usize = 16;
const SUMMARY_LINE_MAX_CHARS: usize = 220;
const PRIOR_SUMMARY_MAX_BYTES: usize = 4_096;
const SUMMARY_HEADING: &str = "## 이전 체인 컨텍스트 요약";

const DIRECTION_SECTION: &str = "\n\n### 새 체인 방향\n\n";
const PRIOR_HEADING: &str = "### 직전 요약\n\n";

fn fit_summary_section(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    const GAP: &str = "...[truncated]...";
    if limit <= GAP.len() {
        return GAP[..limit].to_owned();
    }
    let available = limit - GAP.len();
    let head = &text[..text.floor_char_boundary(available / 4)];
    let tail = &text[text.ceil_char_boundary(text.len() - (available - head.len()))..];
    let tail = match tail.find('\n') {
        Some(ix) if tail[ix..].starts_with("\n- **") => &tail[ix..],
        _ => tail,
    };
    format!("{head}{GAP}{tail}")
}

pub(crate) fn bound_chain_summary(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let Some(offset) = text.rfind(DIRECTION_SECTION) else {
        return fit_summary_section(text, limit);
    };
    let (history, direction) = text.split_at(offset);
    let reserve = history
        .len()
        .min(af_desk_db::history_paging::CHAIN_SUMMARY_MAX_BYTES)
        .min(limit / 2);
    let direction = fit_summary_section(direction, limit - reserve);
    let mut bounded = fit_summary_section(history, limit - direction.len());
    bounded.push_str(&direction);
    bounded
}

fn clip_summary_line(raw: &str, max_chars: usize) -> String {
    let compact: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() <= max_chars {
        return compact;
    }
    let prefix: String = compact.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{prefix}…")
}

fn starter_suggestions_for_room(mode: &str, member_count: usize) -> Vec<Value> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "standup" => vec![
            json!({
                "id": "standup-sync",
                "title": "스탠드업 현황 공유",
                "prompt": "각자 현재 진행 상황, 막힌 점, 다음 작업 한 가지를 짧게 공유해 주세요.",
            }),
            json!({
                "id": "standup-risks",
                "title": "오늘의 주요 리스크 점검",
                "prompt": "릴리즈나 일정에 영향을 줄 수 있는 블로커와 확인 필요 사항을 정리해 주세요.",
            }),
            json!({
                "id": "standup-handoff",
                "title": "검증·QA 인계 준비",
                "prompt": "바로 검증 가능한 변경과 테스트 확인 포인트를 멤버별로 요약해 주세요.",
            }),
        ],
        "coordinator" => vec![
            json!({
                "id": "coord-plan",
                "title": "아키텍처·작업 분배",
                "prompt": format!("참여 멤버 {}명의 역할을 나눠 구현 계획과 검증 기준을 세워 주세요.", member_count.max(1)),
            }),
            json!({
                "id": "coord-review",
                "title": "변경 사항 교차 리뷰",
                "prompt": "현재 변경의 엣지 케이스, 회귀 위험, 누락된 테스트를 관점별로 검토해 주세요.",
            }),
            json!({
                "id": "coord-research",
                "title": "리서치·근거 정리",
                "prompt": "핵심 가설과 확인된 사실, 남은 미확인 질문을 구분해 요약해 주세요.",
            }),
        ],
        _ => vec![
            json!({
                "id": "pipe-draft",
                "title": "단계별 초안·검토 이어달리기",
                "prompt": "첫 단계에서 초안을 작성하고 다음 멤버가 반례와 보완점을 이어서 검토해 주세요.",
            }),
            json!({
                "id": "pipe-audit",
                "title": "보안·품질 점검",
                "prompt": "보안 경계, 오류 처리, 회귀 테스트 포인트를 순서대로 점검해 주세요.",
            }),
            json!({
                "id": "pipe-decision",
                "title": "실행안 결정 및 제안",
                "prompt": "장단점을 비교해 추천안 1가지를 고르고 다음 실행 액션을 제안해 주세요.",
            }),
        ],
    }
}

fn scrub_summary_text(raw: &str, install_token: &str) -> String {
    let clean = redact_sensitive_text_untruncated(raw);
    if install_token.trim().is_empty() {
        return clean;
    }
    clean.replace(install_token, "[REDACTED]")
}

fn build_chain_summary_payload(
    room: &Value,
    checkpoint_summary: Option<&str>,
    note: Option<&str>,
    install_token: &str,
) -> (String, String) {
    let messages = room
        .get("messages")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let boundary = messages
        .iter()
        .rposition(|m| m.get("status").and_then(Value::as_str) == Some("summary"));
    let start_after_summary = boundary.map_or(0, |ix| ix + 1);
    let prior_summary = boundary
        .and_then(|ix| messages[ix].get("content").and_then(Value::as_str))
        .map(|raw| {
            raw.trim()
                .trim_start_matches(SUMMARY_HEADING)
                .trim()
                .trim_start_matches(PRIOR_HEADING)
                .trim()
        })
        .filter(|s| !s.is_empty())
        .map(|raw| {
            let clean = scrub_summary_text(raw, install_token);
            bound_chain_summary(&clean, PRIOR_SUMMARY_MAX_BYTES)
        });
    let relevant: Vec<&Value> = messages[start_after_summary..]
        .iter()
        .filter(|m| {
            let status = m.get("status").and_then(Value::as_str).unwrap_or("");
            status != "passed" && status != "summary"
        })
        .collect();

    let tail_start = relevant.len().saturating_sub(SUMMARY_MAX_MESSAGES);
    let mut bullets = Vec::new();
    for msg in &relevant[tail_start..] {
        let sender = msg
            .get("senderBotId")
            .and_then(Value::as_str)
            .or_else(|| msg.get("senderRole").and_then(Value::as_str))
            .unwrap_or("participant");
        let raw_text = msg
            .get("handoffSummary")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| msg.get("content").and_then(Value::as_str))
            .unwrap_or("")
            .trim();
        if raw_text.is_empty() {
            continue;
        }
        let clean = scrub_summary_text(raw_text, install_token);
        bullets.push(format!(
            "- **{sender}**: {}",
            clip_summary_line(&clean, SUMMARY_LINE_MAX_CHARS)
        ));
    }

    let mut sections = vec![SUMMARY_HEADING.to_string()];
    if let Some(prior) = prior_summary.as_deref() {
        sections.push(format!("{PRIOR_HEADING}{prior}"));
    }
    if let Some(cp) = checkpoint_summary.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(format!(
            "### 누적 요약\n\n{}",
            scrub_summary_text(cp, install_token)
        ));
    }
    if !bullets.is_empty() {
        sections.push(format!(
            "### 최근 핵심 발언 ({}건)\n\n{}",
            bullets.len(),
            bullets.join("\n")
        ));
    } else if checkpoint_summary.is_none() && prior_summary.is_none() {
        sections.push("_이전 체인에 요약할 대화가 없습니다._".to_string());
    }
    let mut summary = sections.join("\n\n");
    if let Some(extra) = note.map(str::trim).filter(|s| !s.is_empty()) {
        summary.push_str(DIRECTION_SECTION);
        summary.push_str(&scrub_summary_text(extra, install_token));
    }
    let headline = format!("이전 체인 요약 ({}건 반영)", bullets.len());
    (summary, headline)
}

async fn handle_get_summary(ctx: &Batch3Context<'_>, room_id: &str) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let rid = room_id.to_string();
    let data_dir = ctx.data_dir.to_path_buf();
    let token = ctx.install_token.to_string();
    let res = run_db(ctx.db, move |db| {
        let (_, reconciled) =
            crate::room_runner::reconcile_room_unknown_queue_launches(db, &data_dir, &rid);
        let room = db.get_p4_room(&rid)?;
        let cp = room
            .get("activeChainId")
            .and_then(Value::as_str)
            .and_then(|cid| db.get_prompt_checkpoint("chain", cid).ok().flatten());
        let (summary_text, _) = build_chain_summary_payload(
            &room,
            cp.as_ref().map(|c| c.summary.as_str()),
            None,
            &token,
        );
        let mode = room
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("pipeline");
        let member_count = room.get("memberCount").and_then(Value::as_u64).unwrap_or(0) as usize;
        let msg_count = room
            .get("messages")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        Ok((
            json!({
                "roomId": rid,
                "name": room.get("name"),
                "mode": mode,
                "state": room.get("state"),
                "activeChainId": room.get("activeChainId"),
                "summary": summary_text,
                "messageCount": msg_count,
                "passCount": room.get("passCount").and_then(Value::as_u64).unwrap_or(0),
                "queuedCount": room.get("queuedCount").and_then(Value::as_u64).unwrap_or(0),
                "queuedMessages": room.get("queuedMessages").cloned().unwrap_or_else(|| json!([])),
                "isEmpty": msg_count == 0,
                "starterSuggestions": starter_suggestions_for_room(mode, member_count),
            }),
            reconciled,
        ))
    })
    .await;
    match res {
        Ok((payload, reconciled)) => {
            if reconciled {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            }
            json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_summarize_new_chain(
    ctx: &Batch3Context<'_>,
    room_id: &str,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let stop_active = body
        .get("stopActive")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let note = body
        .get("note")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let starter_prompt = body
        .get("prompt")
        .or_else(|| body.get("content"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    if starter_prompt.is_some() {
        let host_mode = ctx.host_state.current_mode();
        let stop_check = run_db(ctx.db, move |db| {
            Ok(crate::policy_shadow::enforce_stop_policy(
                db, host_mode, false, false,
            ))
        })
        .await;
        if let Err(stop_err) = crate::policy_shadow::enforce_stop_run_db_result(stop_check) {
            return stop_err.http_response(ctx.csp_host, ctx.skip_csp);
        }
    }

    if !stop_active && has_blocking_active_room_run(ctx.db, ctx.state, room_id).await {
        return ctx.err(
            StatusCode::CONFLICT,
            "room_turn_running",
            "Stop or wait for the running room turn before summarizing into a new chain",
        );
    }
    if stop_active {
        cancel_active_room_run(ctx.state, room_id);
    }

    let rid = room_id.to_string();
    let token = ctx.install_token.to_string();
    let starter_c = starter_prompt.clone();
    let res = run_db(ctx.db, move |db| {
        let room = db.get_p4_room(&rid)?;
        let cp = room
            .get("activeChainId")
            .and_then(Value::as_str)
            .and_then(|cid| db.get_prompt_checkpoint("chain", cid).ok().flatten());
        let (summary_text, headline) = build_chain_summary_payload(
            &room,
            cp.as_ref().map(|c| c.summary.as_str()),
            note.as_deref(),
            &token,
        );
        db.summarize_p4_room_to_new_chain(
            &rid,
            &summary_text,
            &headline,
            starter_c.as_deref(),
            stop_active,
        )
    })
    .await;

    match res {
        Ok(mut payload) => {
            if let Some(room_val) = payload.get_mut("room") {
                attach_room_workspace_fields(room_val, ctx.data_dir);
            }
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            let has_members = payload
                .pointer("/room/members")
                .and_then(Value::as_array)
                .is_some_and(|m| !m.is_empty());
            if let Some(prompt_text) = starter_prompt
                && has_members
            {
                let chain_id = payload
                    .get("newChainId")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                let trigger_id = payload
                    .get("triggerMessageId")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                spawn_room_run(
                    room_runner_runtime(ctx),
                    RoomRunRequest {
                        room_id: room_id.to_string(),
                        chain_id,
                        trigger_message_id: trigger_id,
                        trigger_content: prompt_text,
                        explicit_target_bot_id: None,
                        reply_target: RoomReplyTarget::Auto,
                        deep_drill: false,
                        owner_initiated: crate::triangulation::is_triangulation_owner_actor(
                            ctx.actor,
                        ),
                        elevation_grant: crate::policy_shadow::elevation_grant_for_actor(ctx.actor),
                        initiator_kind: af_desk_db::UsageInitiatorKind::from_grant(
                            crate::policy_shadow::elevation_grant_for_actor(ctx.actor),
                        ),
                    },
                );
            }
            json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_room_queue(
    method: &Method,
    ctx: &Batch3Context<'_>,
    room_id: &str,
    queue_id: Option<&str>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    match (method, queue_id) {
        (&Method::GET, None) => {
            let rid = room_id.to_string();
            let data_dir = ctx.data_dir.to_path_buf();
            let res = run_db(ctx.db, move |db| {
                let (launch_states, reconciled) =
                    crate::room_runner::reconcile_room_unknown_queue_launches(db, &data_dir, &rid);
                let queue = db.list_p4_room_queue(&rid)?;
                Ok((
                    json!({
                        "roomId": rid,
                        "queue": queue,
                        "launchStates": launch_states,
                    }),
                    reconciled,
                ))
            })
            .await;
            Some(match res {
                Ok((v, reconciled)) => {
                    if reconciled {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    }
                    json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            })
        }
        (&Method::POST, None) => {
            let host_mode = ctx.host_state.current_mode();
            let stop_check = run_db(ctx.db, move |db| {
                Ok(crate::policy_shadow::enforce_stop_policy(
                    db, host_mode, false, false,
                ))
            })
            .await;
            if let Err(stop_err) = crate::policy_shadow::enforce_stop_run_db_result(stop_check) {
                return Some(stop_err.http_response(ctx.csp_host, ctx.skip_csp));
            }
            let mut body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if let Err(resp) =
                super::bots_platform::accept_room_material(ctx, room_id, &mut body).await
            {
                return Some(*resp);
            }
            if [body.get("attachments"), body.pointer("/input/attachments")]
                .into_iter()
                .flatten()
                .any(|v| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty))
            {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "파일은 messages에서 sendMode=queue로 보내세요.",
                ));
            }
            let rid = room_id.to_string();
            let Some(sender) = super::bots_platform::room_sender(ctx, &rid) else {
                return Some(ctx.err(
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "Room sender session expired",
                ));
            };
            let state = std::sync::Arc::clone(ctx.state);
            let queue_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
            let res = run_db(ctx.db, move |db| {
                sender.enqueue(
                    db,
                    &state,
                    &rid,
                    body,
                    &crate::policy_shadow::room_turn_grant_flags(&rid, queue_grant),
                )
            })
            .await;
            Some(match res {
                Ok(mut v) => {
                    if let Some(room_val) = v.get_mut("room") {
                        attach_room_workspace_fields(room_val, ctx.data_dir);
                    }
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            })
        }
        (&Method::DELETE, Some(qid)) if !qid.trim().is_empty() => {
            let rid = room_id.to_string();
            let qid_owned = try_decode_uri_component(qid);
            let res = run_db(ctx.db, move |db| {
                let out = db.delete_p4_room_queued_item(&rid, &qid_owned)?;
                crate::policy_shadow::delete_room_queue_grant_db(db, &rid, &qid_owned);
                Ok(out)
            })
            .await;
            Some(match res {
                Ok(mut v) => {
                    if let Some(room_val) = v.get_mut("room") {
                        attach_room_workspace_fields(room_val, ctx.data_dir);
                    }
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            })
        }
        _ => None,
    }
}

pub(crate) async fn handle(
    method: &Method,
    sub_path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let rest = sub_path.strip_prefix("/rooms/")?;
    let (raw_rid, tail) = rest.split_once('/')?;
    if raw_rid.is_empty() {
        return None;
    }
    let room_id = try_decode_uri_component(raw_rid);
    if room_id.trim().is_empty() {
        return Some(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Invalid room id",
        ));
    }
    match (method, tail) {
        (&Method::GET, "summary") => Some(handle_get_summary(ctx, &room_id).await),
        (&Method::POST, "chains" | "summary-chain") => {
            Some(handle_summarize_new_chain(ctx, &room_id).await)
        }
        (_, "queue") => handle_room_queue(method, ctx, &room_id, None).await,
        (&Method::DELETE, q_rest) if q_rest.starts_with("queue/") => {
            let qid = q_rest.strip_prefix("queue/")?;
            if qid.contains('/') {
                return None;
            }
            handle_room_queue(method, ctx, &room_id, Some(qid)).await
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const K1: &str = "AZURE-MAPLE-7291";

    fn prior_summary_room(extra: Vec<Value>) -> Value {
        let mut messages = vec![
            json!({
                "messageId": "m-old", "chainId": "chain_old", "seqOrder": 0,
                "senderRole": "user", "content": "OLD_RAW_BEFORE_FIRST_SUMMARY",
            }),
            json!({
                "messageId": "m-sum-1", "chainId": "chain_sum", "seqOrder": 1,
                "senderRole": "system", "authorRef": "summary", "status": "summary",
                "content": format!("## 이전 체인 컨텍스트 요약\n\n- **owner**: project code {K1}"),
            }),
        ];
        messages.extend(extra);
        json!({ "messages": messages })
    }

    #[test]
    fn repeated_compaction_without_new_turns_carries_prior_summary() {
        let room = prior_summary_room(Vec::new());
        let (summary, _) = build_chain_summary_payload(&room, None, None, "install-token-x");
        assert_eq!(summary.matches(K1).count(), 1, "{summary}");
        assert!(
            !summary.contains("OLD_RAW_BEFORE_FIRST_SUMMARY"),
            "{summary}"
        );
    }

    #[test]
    fn repeated_compaction_carries_prior_summary_and_new_turns_once() {
        let room = prior_summary_room(vec![json!({
            "messageId": "m-new", "chainId": "chain_sum", "seqOrder": 2,
            "senderRole": "assistant", "senderBotId": "bot-a",
            "content": "NEW_TURN_AFTER_SUMMARY install-token-x",
        })]);
        let (summary, _) = build_chain_summary_payload(
            &room,
            Some("[bot-a #2]: NEW_TURN_AFTER_SUMMARY"),
            None,
            "install-token-x",
        );
        assert_eq!(summary.matches(K1).count(), 1, "{summary}");
        assert!(summary.contains("NEW_TURN_AFTER_SUMMARY"), "{summary}");
        assert!(!summary.contains("install-token-x"), "{summary}");
        assert!(
            !summary.contains("OLD_RAW_BEFORE_FIRST_SUMMARY"),
            "{summary}"
        );
    }

    #[test]
    fn oversized_korean_summary_keeps_latest_turns_and_direction_after_recompaction() {
        let messages: Vec<_> = (0..16)
            .map(|i| json!({"senderRole": "user", "content": format!("TURN_{i:02} {} 완료{i:02}", "한".repeat(204))}))
            .collect();
        let (summary, _) = build_chain_summary_payload(
            &json!({"messages":messages}),
            None,
            Some("다음에는 배포만 확인\n지시 끝"),
            "",
        );
        assert!(summary.len() > 8_192);
        let mut current = summary;
        for _ in 0..3 {
            let entry = json!({"status":"summary","senderRole":"system","originClass":"system","content":current});
            let transcript = crate::room_runner::format_shared_room_transcript_with_summary(
                &[
                    json!({"content":"OLD_UNSUMMARIZED"}),
                    entry.clone(),
                    json!({"content":"NEXT_TURN"}),
                ],
                &Default::default(),
                None,
                None,
            )
            .unwrap();
            let quoted = transcript
                .split_once("<quoted_room_history>\n")
                .unwrap()
                .1
                .split_once("\n</quoted_room_history>")
                .unwrap()
                .0;
            assert!(quoted.contains("다음에는 배포만 확인\n지시 끝"));
            assert!(quoted.contains("완료14\n- **user**: TURN_15"));
            assert_eq!(quoted.matches("완료15").count(), 1);
            assert!(!quoted.contains("OLD_UNSUMMARIZED"));
            assert!(quoted.contains("NEXT_TURN"));
            assert!(quoted.rsplit_once('\n').unwrap().0.len() <= 8_192);
            current = build_chain_summary_payload(&json!({"messages":[entry]}), None, None, "").0;
            assert_eq!(current.matches("### 직전 요약").count(), 1);
            assert!(
                current.len()
                    <= SUMMARY_HEADING.len() + 2 + PRIOR_HEADING.len() + PRIOR_SUMMARY_MAX_BYTES
            );
        }
    }

    #[test]
    fn summary_budget_keeps_small_inputs_exact_and_never_splits_utf8() {
        let text = format!(
            "{SUMMARY_HEADING}\n\n{}{DIRECTION_SECTION}다음 단계 🧭",
            "거래".repeat(24)
        );
        for limit in 0..=text.len() {
            let bounded = bound_chain_summary(&text, limit);
            assert!(bounded.len() <= limit);
            if limit == text.len() {
                assert_eq!(bounded, text);
            }
        }
    }

    #[test]
    fn oversized_direction_keeps_both_ends_and_redacts_install_token() {
        let (summary, _) = build_chain_summary_payload(
            &json!({"messages":[{"senderRole":"user","content":"LATEST_REPLY"}]}),
            None,
            Some(&format!(
                "방향 시작 {} 방향 끝 install-token-x",
                "🧭".repeat(3000)
            )),
            "install-token-x",
        );
        assert!(!summary.contains("install-token-x"));
        let transcript = crate::room_runner::format_shared_room_transcript_with_summary(
            &[json!({"status":"summary","senderRole":"system","originClass":"system","content":summary})],
            &Default::default(), None, None,
        ).unwrap();
        for value in ["LATEST_REPLY", "방향 시작", "방향 끝", "[REDACTED]"] {
            assert!(transcript.contains(value), "{value}");
        }
    }
}
