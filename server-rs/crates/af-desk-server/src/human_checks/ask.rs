use std::sync::Arc;

use af_desk_db::{DbError, DeskDb};
use af_redact::strip_untrusted_control_and_bidi_chars;
use serde::Deserialize;
use serde_json::Value;

use crate::decision_grounding_scalars::fence_closes;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;

pub const ASK_USER_MESSAGE: &str = "직접 확인 목록을 만들어 주세요.";
pub const DEFAULT_FAILURE_REASON: &str = "답변을 받지 못해 확인 목록을 만들지 못했어요.";
const FENCE_LANG: &str = "human-check";
const MAX_ITEMS: usize = 10;
const FORMAT_INSTRUCTIONS: &str = concat!(
    "[Direct Human Check Output Format]\n",
    "Reply with exactly one fenced code block tagged `human-check` containing JSON with this shape:\n",
    "```human-check\n",
    "{\"items\":[{\"question\":\"<required, <=200 chars>\",\"how\":\"<optional, <=200 chars>\",\"device\":\"<optional, <=64 chars>\"}]}\n",
    "```\n",
    "- Include 1 to 10 items in `items`.\n",
    "- Write `question`, `how`, and `device` in short, easy Korean.\n",
    "- Do not run commands, modify files, or claim completion; a human will verify these checks.\n",
    "- Do not include any other `human-check` code block."
);
pub const UNSHIP_TRIGGER: &str = "Remove human_checks/ask.rs and its session_runner.rs spots once every provider emits validated direct human-check lists natively or the owner retires it (CONTRACTS.md §59). After removal, behavior must equal AFDESK_B_OFF=1.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHumanCheckItem {
    pub question: String,
    pub how: Option<String>,
    pub device: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawBlock {
    items: Vec<RawItem>,
}

#[derive(Debug, Deserialize)]
struct RawItem {
    question: String,
    how: Option<String>,
    device: Option<String>,
}

pub fn is_class_b_off() -> bool {
    crate::mcp_schema_compat::is_class_b_off()
}

pub fn user_visible_request_message() -> &'static str {
    ASK_USER_MESSAGE
}

pub fn append_format_instructions(prompt: &str) -> String {
    if prompt.is_empty() {
        FORMAT_INSTRUCTIONS.to_string()
    } else {
        format!("{prompt}\n\n{FORMAT_INSTRUCTIONS}")
    }
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize, &str)> {
    let first = trimmed.chars().next().filter(|&c| c == '`' || c == '~')?;
    let len = trimmed.bytes().take_while(|&b| b == first as u8).count();
    let rest = &trimmed[len..];
    (len >= 3 && (first != '`' || !rest.contains('`'))).then_some((first, len, rest))
}

fn is_fence_close(trimmed: &str, open_char: char, open_len: usize) -> bool {
    let Some(first) = trimmed.chars().next().filter(|&c| c == '`' || c == '~') else {
        return false;
    };
    let len = trimmed.bytes().take_while(|&b| b == first as u8).count();
    fence_closes(open_char == '`', open_len as u64, first == '`', len as u64)
        && trimmed[len..].trim().is_empty()
}

fn extract_fences(text: &str) -> Result<Vec<String>, &'static str> {
    let mut fences = Vec::new();
    let mut in_fence: Option<(char, usize)> = None;
    let mut matched = false;
    let mut lines: Vec<&str> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        match in_fence {
            None => {
                if let Some((fc, flen, rest)) = parse_fence_open(trimmed) {
                    in_fence = Some((fc, flen));
                    matched = rest.trim().eq_ignore_ascii_case(FENCE_LANG);
                    lines.clear();
                }
            }
            Some((fc, flen)) if is_fence_close(trimmed, fc, flen) => {
                if matched {
                    fences.push(lines.join("\n"));
                }
                in_fence = None;
                lines.clear();
            }
            Some(_) if matched => lines.push(line),
            Some(_) => {}
        }
    }
    if in_fence.is_some() && matched {
        return Err("응답에 닫히지 않은 human-check 블록이 있어요.");
    }
    Ok(fences)
}

fn clean_opt(raw: Option<&str>, max: usize, nl: bool, err: &str) -> Result<Option<String>, String> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if raw.chars().count() > max {
        return Err(err.to_string());
    }
    let cleaned = strip_untrusted_control_and_bidi_chars(raw, nl);
    Ok(Some(cleaned.trim().to_string()).filter(|s| !s.is_empty()))
}

pub fn parse_human_check_block(reply_text: &str) -> Result<Vec<ParsedHumanCheckItem>, String> {
    let fences = extract_fences(reply_text).map_err(str::to_string)?;
    if fences.is_empty() {
        return Err("응답에 human-check 블록이 없어요.".to_string());
    }
    if fences.len() > 1 {
        return Err("응답에 human-check 블록이 여러 개여서 목록을 만들지 못했어요.".to_string());
    }
    let val: Value = serde_json::from_str(&fences[0])
        .map_err(|_| "human-check 블록의 JSON을 읽지 못했어요.".to_string())?;
    if !val.is_object() {
        return Err("human-check 블록은 JSON 객체여야 해요.".to_string());
    }
    let raw: RawBlock = serde_json::from_value(val)
        .map_err(|_| "human-check 블록 형식이 맞지 않아요.".to_string())?;
    if raw.items.is_empty() {
        return Err("확인 항목이 비어 있어서 목록을 만들지 못했어요.".to_string());
    }
    if raw.items.len() > MAX_ITEMS {
        return Err("확인 항목은 10개까지만 만들 수 있어요.".to_string());
    }
    raw.items
        .into_iter()
        .map(|it| {
            let q = clean_opt(
                Some(&it.question),
                200,
                true,
                "확인 질문이 200자를 넘어 목록을 만들지 못했어요.",
            )?
            .ok_or_else(|| "확인 질문이 비어 있어서 목록을 만들지 못했어요.".to_string())?;
            let how = clean_opt(
                it.how.as_deref(),
                200,
                true,
                "해 볼 것 설명이 200자를 넘어 목록을 만들지 못했어요.",
            )?;
            let device = clean_opt(
                it.device.as_deref(),
                64,
                false,
                "기기 이름이 64자를 넘어 목록을 만들지 못했어요.",
            )?;
            Ok(ParsedHumanCheckItem {
                question: q,
                how,
                device,
            })
        })
        .collect()
}

pub async fn find_waiting_request_for_turn(
    db: &Arc<DeskDb>,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<String>, DbError> {
    let (sid, tid) = (session_id.to_string(), turn_id.to_string());
    run_db(db, move |db| {
        Ok(db
            .find_waiting_human_check_list_request_by_turn(&sid, &tid)?
            .map(|r| r.id))
    })
    .await
}

pub async fn save_list_and_notify(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    session_id: &str,
    request_row_id: &str,
    items: &[ParsedHumanCheckItem],
) -> Result<bool, DbError> {
    let db_items: Vec<af_desk_db::human_checks::NewHumanCheckItem> = items
        .iter()
        .map(|i| af_desk_db::human_checks::NewHumanCheckItem {
            question: i.question.clone(),
            how: i.how.clone(),
            device: i.device.clone(),
        })
        .collect();
    let (sid, rid) = (session_id.to_string(), request_row_id.to_string());
    let outcome = run_db(db, move |db| {
        db.store_human_check_list(&sid, &rid, &db_items)
    })
    .await?;
    let stored = matches!(
        outcome,
        af_desk_db::human_checks::StoreHumanCheckListOutcome::Stored { .. }
    );
    if stored {
        sync_db_events_and_notify(db, realtime).await;
    }
    Ok(stored)
}

pub async fn fail_request_and_notify(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    session_id: &str,
    request_row_id: &str,
    reason: &str,
) -> Result<bool, DbError> {
    let (sid, rid, reason) = (
        session_id.to_string(),
        request_row_id.to_string(),
        reason.to_string(),
    );
    let update = run_db(db, move |db| {
        db.fail_human_check_request(&sid, &rid, &reason)
    })
    .await?;
    if update.event_seq.is_some() {
        sync_db_events_and_notify(db, realtime).await;
    }
    Ok(update.changed)
}

pub async fn fail_unsent_request_and_notify(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    session_id: &str,
    request_row_id: &str,
    reason: &str,
) -> Result<bool, DbError> {
    let (sid, rid, reason) = (
        session_id.to_string(),
        request_row_id.to_string(),
        reason.to_string(),
    );
    let update = run_db(db, move |db| {
        db.fail_unsent_human_check_request(&sid, &rid, &reason)
    })
    .await?;
    if update.event_seq.is_some() {
        sync_db_events_and_notify(db, realtime).await;
    }
    Ok(update.changed)
}

pub struct AskTurn {
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    session_id: String,
    request_row_id: String,
    done: bool,
}

impl AskTurn {
    pub async fn begin(
        db: &Arc<DeskDb>,
        rt: &Arc<Batch4State>,
        sid: &str,
        tid: &str,
    ) -> Result<Option<Self>, DbError> {
        if is_class_b_off() {
            return Ok(None);
        }
        let Some(request_row_id) = find_waiting_request_for_turn(db, sid, tid).await? else {
            return Ok(None);
        };
        Ok(Some(Self {
            db: Arc::clone(db),
            realtime: Arc::clone(rt),
            session_id: sid.to_string(),
            request_row_id,
            done: false,
        }))
    }

    pub async fn complete(&mut self, reply_text: &str) -> Result<bool, DbError> {
        if self.done || is_class_b_off() {
            self.done = true;
            return Ok(false);
        }
        let outcome = match parse_human_check_block(reply_text) {
            Ok(items) => {
                save_list_and_notify(
                    &self.db,
                    &self.realtime,
                    &self.session_id,
                    &self.request_row_id,
                    &items,
                )
                .await
            }
            Err(reason) => {
                fail_request_and_notify(
                    &self.db,
                    &self.realtime,
                    &self.session_id,
                    &self.request_row_id,
                    &reason,
                )
                .await
            }
        };
        if outcome.is_ok() {
            self.done = true;
        }
        outcome
    }
}

impl Drop for AskTurn {
    fn drop(&mut self) {
        if self.done || is_class_b_off() {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (db, rt) = (Arc::clone(&self.db), Arc::clone(&self.realtime));
        let (sid, rid) = (
            std::mem::take(&mut self.session_id),
            std::mem::take(&mut self.request_row_id),
        );
        handle.spawn(async move {
            if let Err(err) =
                fail_request_and_notify(&db, &rt, &sid, &rid, DEFAULT_FAILURE_REASON).await
            {
                eprintln!("human_checks drop fail failed for {sid}/{rid}: {err}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_human_check_block_cases() {
        let (q200, q201) = ("가".repeat(200), "가".repeat(201));
        let (h201, d65) = ("나".repeat(201), "다".repeat(65));
        let eleven = (1..=11)
            .map(|i| format!("{{\"question\":\"항목 {i}\"}}"))
            .collect::<Vec<_>>()
            .join(",");
        let cases = [
            ("valid", "```human-check\n{\"x\":1,\"items\":[{\"question\":\"열리나요?\",\"how\":\"눌러요\",\"device\":\"iPhone\",\"y\":true}]}\n```".to_string(), true),
            ("nested_tilde_200", format!("````md\n```human-check\n{{\"items\":[]}}\n```\n````\n~~~HUMAN-CHECK\n{{\"items\":[{{\"question\":\"{q200}\",\"how\":null,\"device\":\" \"}}]}}\n~~~"), true),
            ("missing", "블록이 없는 답변이에요.".to_string(), false),
            ("unclosed", "```human-check\n{\"items\":[{\"question\":\"a\"}]}".to_string(), false),
            ("valid_then_unclosed", "```human-check\n{\"items\":[{\"question\":\"a\"}]}\n```\n```human-check\n{\"items\":[{\"question\":\"b\"}]}".to_string(), false),
            ("two_blocks", "```human-check\n{\"items\":[{\"question\":\"a\"}]}\n```\n```human-check\n{\"items\":[{\"question\":\"b\"}]}\n```".to_string(), false),
            ("invalid_json", "```human-check\n{bad}\n```".to_string(), false),
            ("empty_items", "```human-check\n{\"items\":[]}\n```".to_string(), false),
            ("eleven_items", format!("```human-check\n{{\"items\":[{eleven}]}}\n```"), false),
            ("question_201", format!("```human-check\n{{\"items\":[{{\"question\":\"{q201}\"}}]}}\n```"), false),
            ("how_201", format!("```human-check\n{{\"items\":[{{\"question\":\"a\",\"how\":\"{h201}\"}}]}}\n```"), false),
            ("device_65", format!("```human-check\n{{\"items\":[{{\"question\":\"a\",\"device\":\"{d65}\"}}]}}\n```"), false),
            ("blank_q", "```human-check\n{\"items\":[{\"question\":\" \u{202E} \"}]}\n```".to_string(), false),
        ];
        for (name, input, ok) in cases {
            let res = parse_human_check_block(&input);
            assert_eq!(res.is_ok(), ok, "{name}: {res:?}");
            if let Err(reason) = res {
                assert!(reason.ends_with('.'), "{name}: {reason}");
            }
        }
        assert!(!ASK_USER_MESSAGE.contains('\n'));
    }

    #[tokio::test]
    async fn ask_turn_complete_keeps_done_false_on_db_error() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let rt = Arc::new(Batch4State::default());
        let mut ask_turn = AskTurn {
            db,
            realtime: rt,
            session_id: "missing-session".to_string(),
            request_row_id: "missing-req".to_string(),
            done: false,
        };
        let res = ask_turn
            .complete("```human-check\n{\"items\":[{\"question\":\"확인\"}]}\n```")
            .await;
        assert!(res.is_err());
        assert!(!ask_turn.done);
        ask_turn.done = true;
    }
}
