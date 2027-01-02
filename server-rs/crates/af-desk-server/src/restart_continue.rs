use std::sync::Arc;

use af_desk_db::bot_restart_continue::{
    BotRestartContinue, BotRestartContinueCheck, BotRestartContinueReason, BotRestartKind,
};
use af_desk_db::restart_continue::{
    GONE_CODE, RestartContinue, RestartContinueCheck, RestartContinueReason,
};
use af_desk_db::session_cli_processes::PREVIOUS_CLI_UNVERIFIED_CODE;
use af_desk_db::team_budget::TEAM_BUDGET_SPENT;
use af_desk_db::turn_results::TurnNoticeInput;
use af_desk_db::{DbError, DeskDb};
use af_protocol::host_mode::HostMode;
use af_protocol::policy::PolicyDenyReason;
use serde_json::json;

use crate::event_hub::sync_db_events_and_notify;
use crate::http_primitives::run_db;
use crate::limit_resume::{
    LimitResumePolicyCheckError, LimitResumeRuntime, RestartLine, RestartStep, RestartStepFuture,
    WorkPlace, authorize_session_for_limit_resume_on_db, find_work_place,
};
use crate::policy_shadow::TurnProvenance;
use crate::provider_update::PROVIDER_UPDATE_IN_PROGRESS_CODE;
use crate::routes_batch3::sessions_inbox_orch::resume_recovery::{
    ResumeHost, ResumeStarter, resume_session,
};

const CONTINUED_CODE: &str = "continued_after_restart";
const CONTINUED_MESSAGE: &str = "서버가 다시 켜져 자동으로 이었어요";
const NOT_CONTINUED_CODE: &str = "not_continued_after_restart";
const WAITING_CODE: &str = "waiting_to_continue_after_restart";
const WAITING_MESSAGE: &str =
    "앞서 실행하던 프로세스가 끝났는지 확인하고 있어요. 확인되면 자동으로 이어 해요.";

enum Verdict {
    Ready { pm_enabled: bool },
    LineFirst,
    Held { waits_for_old_run: bool },
    Refused(RestartContinueReason),
    Gone,
}

pub struct ContinueAfterRestart;

impl RestartLine for ContinueAfterRestart {
    fn continue_next<'a>(
        &'a self,
        runtime: &'a LimitResumeRuntime,
        skipped: Vec<(String, String)>,
    ) -> RestartStepFuture<'a> {
        Box::pin(async move {
            let skipped_for_bots = skipped.clone();
            let next = run_db(&runtime.db, move |db| {
                db.next_restart_continue_except(&skipped)
            })
            .await;
            match next {
                Ok(Some(cut)) => continue_cut_turn(runtime, cut).await,
                Ok(None) => continue_next_bot(runtime, skipped_for_bots).await,
                Err(_) => RestartStep::Nothing,
            }
        })
    }
}

async fn continue_cut_turn(runtime: &LimitResumeRuntime, cut: RestartContinue) -> RestartStep {
    let policy_guard = runtime.state.env.limit_resume_policy_lock.lock().await;
    let session_lock = runtime.state.session_lock(&cut.session_id);
    let session_guard = session_lock.lock().await;
    let host_mode = runtime.state.current_host_mode();
    let later = || RestartStep::Later(cut.session_id.clone(), cut.cut_turn_id.clone());
    let settle = |closed: Result<bool, DbError>| {
        if closed.is_ok() {
            RestartStep::Settled
        } else {
            later()
        }
    };
    if host_mode != HostMode::Normal {
        return later();
    }
    crate::session_cli_process::refresh_unverified_for_session(&runtime.db, &cut.session_id).await;
    crate::cut_turn_usage::recover_cut_turns(&runtime.db, Some(&cut.session_id)).await;
    let data_dir = runtime.data_dir.clone();
    let looked_at = cut.clone();
    let verdict = run_db(&runtime.db, move |db| {
        look(db, &data_dir, host_mode, &looked_at)
    })
    .await
    .inspect_err(|err| eprintln!("{} was not checked: {err}", cut.session_id))
    .unwrap_or(Verdict::Held {
        waits_for_old_run: false,
    });
    let pm_enabled = match verdict {
        Verdict::Ready { pm_enabled } => pm_enabled,
        Verdict::Gone => return RestartStep::Settled,
        Verdict::LineFirst => {
            drop(session_guard);
            drop(policy_guard);
            send_the_line(runtime, &cut.session_id).await;
            return RestartStep::HandedOver(cut.session_id, cut.cut_turn_id);
        }
        Verdict::Held { waits_for_old_run } => {
            if waits_for_old_run {
                notice(
                    runtime,
                    &cut.session_id,
                    &cut.cut_turn_id,
                    WAITING_CODE,
                    WAITING_MESSAGE,
                    None,
                )
                .await;
            }
            return later();
        }
        Verdict::Refused(reason) => {
            let closed = close(runtime, &cut, reason).await;
            drop(session_guard);
            drop(policy_guard);
            if let Ok(true) = closed {
                send_the_line(runtime, &cut.session_id).await;
            }
            return settle(closed);
        }
    };
    let slot = match find_work_place(runtime, &cut.session_id, pm_enabled).await {
        Ok(WorkPlace::Chat) => None,
        Ok(WorkPlace::Admitted(slot)) => Some(slot),
        Ok(WorkPlace::Stopped) => {
            return settle(close(runtime, &cut, RestartContinueReason::Stopped).await);
        }
        Ok(WorkPlace::TeamsFull) => {
            crate::held_queue::tell_waiting_for_team_slot(
                &runtime.db,
                &runtime.realtime,
                &cut.session_id,
                &cut.cut_turn_id,
            )
            .await;
            return later();
        }
        Ok(WorkPlace::Full) | Err(_) => return later(),
    };
    let resumed = resume_session(
        ResumeHost {
            db: &runtime.db,
            state: &runtime.state,
            data_dir: &runtime.data_dir,
            host_mode,
        },
        &cut.session_id,
        ResumeStarter::AfterRestart {
            cut_turn_id: cut.cut_turn_id.clone(),
        },
    )
    .await;
    if let Some(slot) = slot {
        slot.release().await;
    }
    let turn = match resumed {
        Ok((_, Some(turn))) => turn,
        Ok((_, None)) => return later(),
        Err(DbError::Conflict {
            code: af_desk_db::team_budget::TEAM_SLOT_FULL,
            ..
        }) => {
            crate::held_queue::tell_waiting_for_team_slot(
                &runtime.db,
                &runtime.realtime,
                &cut.session_id,
                &cut.cut_turn_id,
            )
            .await;
            return later();
        }
        Err(DbError::Conflict { code, .. })
            if [
                GONE_CODE,
                PREVIOUS_CLI_UNVERIFIED_CODE,
                PROVIDER_UPDATE_IN_PROGRESS_CODE,
            ]
            .contains(&code) =>
        {
            return later();
        }
        Err(DbError::Conflict {
            code: "delivery_unsure",
            ..
        }) => {
            return settle(close(runtime, &cut, RestartContinueReason::WaitingForPerson).await);
        }
        Err(DbError::Conflict {
            code: TEAM_BUDGET_SPENT,
            ..
        }) => {
            let closed = close(runtime, &cut, RestartContinueReason::Budget).await;
            drop(session_guard);
            drop(policy_guard);
            if let Ok(true) = closed {
                send_the_line(runtime, &cut.session_id).await;
            }
            return settle(closed);
        }
        Err(DbError::Forbidden { .. }) => {
            return settle(close(runtime, &cut, RestartContinueReason::PolicyDenied).await);
        }
        Err(DbError::Conflict { .. } | DbError::NotFound { .. } | DbError::InvalidInput { .. }) => {
            return settle(close(runtime, &cut, RestartContinueReason::Unavailable).await);
        }
        Err(err) => {
            eprintln!("{} was not started: {err}", cut.session_id);
            return later();
        }
    };
    notice(
        runtime,
        &cut.session_id,
        &turn.turn_id,
        CONTINUED_CODE,
        CONTINUED_MESSAGE,
        None,
    )
    .await;
    turn.spawn(
        &runtime.db,
        &runtime.state,
        &runtime.realtime,
        &runtime.data_dir,
    );
    RestartStep::Started
}

async fn send_the_line(runtime: &LimitResumeRuntime, session_id: &str) {
    crate::session_runner::drain_next_queued_turn(
        &runtime.db,
        &runtime.state,
        &runtime.realtime,
        &runtime.data_dir,
        session_id,
    )
    .await;
}

fn look(
    db: &DeskDb,
    data_dir: &std::path::Path,
    host_mode: HostMode,
    cut: &RestartContinue,
) -> Result<Verdict, DbError> {
    if !matches!(
        crate::session_extensions::effective_sessions_limit_policy(db, data_dir),
        af_desk_db::settings::EffectiveSessionsLimitPolicy::Active { .. }
    ) {
        return Ok(Verdict::Held {
            waits_for_old_run: false,
        });
    }
    let Ok(settings) = db.provider_settings_for_limit_resume_check(data_dir) else {
        return Ok(Verdict::Held {
            waits_for_old_run: false,
        });
    };
    if !af_desk_db::settings::read_continue_after_restart(&settings) {
        return Ok(Verdict::Refused(RestartContinueReason::SettingOff));
    }
    let line_first = match db.check_restart_continue(&cut.session_id, &cut.cut_turn_id)? {
        RestartContinueCheck::Ready => false,
        RestartContinueCheck::LineFirst => true,
        RestartContinueCheck::Held => {
            return Ok(Verdict::Held {
                waits_for_old_run: true,
            });
        }
        RestartContinueCheck::Refused(reason) => return Ok(Verdict::Refused(reason)),
        RestartContinueCheck::Gone => return Ok(Verdict::Gone),
    };
    let provenance = crate::policy_shadow::get_last_turn_provenance_db(db, &cut.session_id)
        .unwrap_or_else(TurnProvenance::narrowest);
    Ok(
        match authorize_session_for_limit_resume_on_db(
            db,
            data_dir,
            host_mode,
            &cut.session_id,
            Some(cut.estop_epoch),
            provenance,
        ) {
            Err(
                LimitResumePolicyCheckError::SettingsUnreadable
                | LimitResumePolicyCheckError::Db(_)
                | LimitResumePolicyCheckError::PolicyDenied(PolicyDenyReason::HostBootHold),
            ) => Verdict::Held {
                waits_for_old_run: false,
            },
            Err(LimitResumePolicyCheckError::PolicyDenied(
                PolicyDenyReason::EstopActive
                | PolicyDenyReason::ScopePaused
                | PolicyDenyReason::ProjectPaused,
            )) => Verdict::Refused(RestartContinueReason::Stopped),
            _ if line_first => Verdict::LineFirst,
            Ok(_) => Verdict::Ready {
                pm_enabled: crate::capability::pm_work_tasks_enabled_for_data_dir(Some(data_dir)),
            },
            Err(
                LimitResumePolicyCheckError::HeadroomConfirmed
                | LimitResumePolicyCheckError::PolicyDenied(_),
            ) => Verdict::Refused(RestartContinueReason::PolicyDenied),
        },
    )
}

async fn close(
    runtime: &LimitResumeRuntime,
    cut: &RestartContinue,
    reason: RestartContinueReason,
) -> Result<bool, DbError> {
    let session_id = cut.session_id.clone();
    let (drains, message) = run_db(&runtime.db, move |db| {
        let message = if reason == RestartContinueReason::WaitingForPerson
            && db.has_unsure_delivery(&session_id)?
        {
            None
        } else {
            why_not_continued(reason)
        };
        Ok((db.close_restart_continue(&session_id, reason)?, message))
    })
    .await
    .inspect_err(|err| eprintln!("{} was not closed: {err}", cut.session_id))?;
    if let Some(message) = message {
        notice(
            runtime,
            &cut.session_id,
            &cut.cut_turn_id,
            NOT_CONTINUED_CODE,
            message,
            Some(reason),
        )
        .await;
    }
    sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
    Ok(drains)
}

const fn why_not_continued(reason: RestartContinueReason) -> Option<&'static str> {
    match reason {
        RestartContinueReason::WaitingForPerson => Some(
            "승인이나 답을 기다리던 중에 서버가 꺼졌어요. 자동으로 잇지 않았어요. 이어 하기를 누르면 계속해요.",
        ),
        RestartContinueReason::StartLimit => Some(
            "이어 할 때마다 서버가 꺼져서 3번 뒤에 멈췄어요. 이어 하기를 누르면 다시 시도해요.",
        ),
        RestartContinueReason::AccountChanged => Some(
            "제공자나 계정이 바뀌어 자동으로 잇지 않았어요. 이어 하기를 누르면 지금 설정으로 계속해요.",
        ),
        RestartContinueReason::DeviceRemoved => Some(
            "부탁을 보낸 기기의 연결이 풀려 자동으로 잇지 않았어요. 이어 하기를 누르면 계속해요.",
        ),
        RestartContinueReason::PolicyDenied => Some(
            "지금 설정이나 권한으로는 시작할 수 없어 자동으로 잇지 않았어요. 설정을 확인하고 이어 하기를 눌러 주세요.",
        ),
        RestartContinueReason::Budget => Some(
            "이 팀이 정한 양을 모두 써서 자동으로 잇지 않았어요. 이어 하기를 누르면 100만을 더 쓸 수 있어요.",
        ),
        RestartContinueReason::Unavailable => Some(
            "문제가 생겨 자동으로 잇지 않았어요. 작업 폴더와 첨부 파일이 그대로인지 보고 이어 하기를 눌러 주세요.",
        ),
        RestartContinueReason::Stopped
        | RestartContinueReason::Replaced
        | RestartContinueReason::SettingOff => None,
    }
}

async fn notice(
    runtime: &LimitResumeRuntime,
    session_id: &str,
    turn_id: &str,
    code: &'static str,
    message: &'static str,
    reason: Option<RestartContinueReason>,
) {
    let (sid, tid) = (session_id.to_string(), turn_id.to_string());
    let recorded = run_db(&runtime.db, move |db| {
        db.record_turn_notice(&TurnNoticeInput {
            session_id: &sid,
            turn_id: &tid,
            thread_id: None,
            level: if reason.is_some() { "warning" } else { "info" },
            code,
            message,
            data: reason.map(|reason| json!({ "reason": reason.as_str() })),
        })
    })
    .await;
    match recorded {
        Ok(notice) if !notice.inserted => {}
        Ok(_) => sync_db_events_and_notify(&runtime.db, &runtime.realtime).await,
        Err(err) => {
            eprintln!("restart continue notice failed for {session_id}:{turn_id}: {err}");
        }
    }
}

pub fn line() -> Arc<dyn RestartLine> {
    Arc::new(ContinueAfterRestart)
}

async fn continue_next_bot(
    runtime: &LimitResumeRuntime,
    skipped: Vec<(String, String)>,
) -> RestartStep {
    let next = run_db(&runtime.db, move |db| {
        db.next_bot_restart_continue_except(&skipped)
    })
    .await;
    match next {
        Ok(Some(cut)) => continue_cut_bot(runtime, cut).await,
        Ok(None) | Err(_) => RestartStep::Nothing,
    }
}

async fn continue_cut_bot(runtime: &LimitResumeRuntime, cut: BotRestartContinue) -> RestartStep {
    let policy_guard = runtime.state.env.limit_resume_policy_lock.lock().await;
    let host_mode = runtime.state.current_host_mode();
    let key_kind = format!("bot:{}", cut.kind.as_str());
    let later = || RestartStep::Later(key_kind.clone(), cut.cut_id.clone());
    if host_mode != HostMode::Normal {
        return later();
    }
    if !crate::restart_resume::enabled() {
        let _ = close_bot(runtime, &cut, BotRestartContinueReason::SettingOff).await;
        return RestartStep::Settled;
    }
    let data_dir = runtime.data_dir.clone();
    let settings_enabled = run_db(&runtime.db, move |db| {
        if !matches!(
            crate::session_extensions::effective_sessions_limit_policy(db, &data_dir),
            af_desk_db::settings::EffectiveSessionsLimitPolicy::Active { .. }
        ) {
            return Ok(None);
        }
        db.provider_settings_for_limit_resume_check(&data_dir)
            .map(|settings| Some(af_desk_db::settings::read_continue_after_restart(&settings)))
    })
    .await;
    match settings_enabled {
        Ok(Some(true)) => {}
        Ok(Some(false)) => {
            let _ = close_bot(runtime, &cut, BotRestartContinueReason::SettingOff).await;
            return RestartStep::Settled;
        }
        Ok(None) | Err(_) => return later(),
    }
    match cut.kind {
        BotRestartKind::BotMessage => {
            if let Some(conv_id) = cut.conversation_id.as_deref() {
                let _ = crate::session_cli_process::try_refresh_unverified_for_session_turn_prefix(
                    &runtime.db,
                    conv_id,
                    &cut.cut_id,
                )
                .await;
            }
        }
        BotRestartKind::RoutineRun => {
            if let Some(routine_id) = cut.routine_id.clone() {
                let bot_id = cut.bot_id.clone();
                let cut_id = cut.cut_id.clone();
                if let Ok(Some((conv_id, msg_id))) = run_db(&runtime.db, move |db| {
                    db.linked_routine_assistant_message_target(&bot_id, &routine_id, &cut_id)
                })
                .await
                {
                    let _ =
                        crate::session_cli_process::try_refresh_unverified_for_session_turn_prefix(
                            &runtime.db,
                            &conv_id,
                            &msg_id,
                        )
                        .await;
                }
            }
        }
    }
    let kind = cut.kind;
    let cut_id_check = cut.cut_id.clone();
    let checked = run_db(&runtime.db, move |db| {
        db.check_bot_restart_continue(kind, &cut_id_check)
    })
    .await;
    match checked {
        Ok(BotRestartContinueCheck::Ready) => {}
        Ok(BotRestartContinueCheck::Held) => return later(),
        Ok(BotRestartContinueCheck::Gone) => return RestartStep::Settled,
        Ok(BotRestartContinueCheck::Refused(reason)) => {
            let _ = close_bot(runtime, &cut, reason).await;
            return RestartStep::Settled;
        }
        Err(_) => return later(),
    }
    let bot_runtime = crate::bot_chat_runner::BotChatRuntime {
        db: Arc::clone(&runtime.db),
        state: Arc::clone(&runtime.state.bot),
        realtime: Arc::clone(&runtime.realtime),
        data_dir: runtime.data_dir.clone(),
    };
    match cut.kind {
        BotRestartKind::BotMessage => {
            let cut_id = cut.cut_id.clone();
            let bot_id = cut.bot_id.clone();
            let prepared = run_db(&runtime.db, move |db| {
                crate::bot_chat_runner::claim_and_prepare_resumed_bot_message_turn(
                    db, &cut_id, &bot_id,
                )
            })
            .await;
            drop(policy_guard);
            match prepared {
                Ok(turn) => {
                    sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
                    crate::bot_chat_runner::spawn_bot_chat_turn(bot_runtime, turn);
                    RestartStep::Started
                }
                Err(DbError::Conflict { code, .. })
                    if code == PREVIOUS_CLI_UNVERIFIED_CODE || code == GONE_CODE =>
                {
                    later()
                }
                Err(DbError::Forbidden { .. }) => {
                    let _ = close_bot(runtime, &cut, BotRestartContinueReason::PolicyDenied).await;
                    RestartStep::Settled
                }
                Err(_) => {
                    let _ = close_bot(runtime, &cut, BotRestartContinueReason::Unavailable).await;
                    RestartStep::Settled
                }
            }
        }
        BotRestartKind::RoutineRun => {
            let Some(resumed_id) = cut.resumed_id.clone() else {
                drop(policy_guard);
                let _ = close_bot(runtime, &cut, BotRestartContinueReason::Unavailable).await;
                return RestartStep::Settled;
            };
            let result = crate::schedule::start_resumed_routine_run(
                bot_runtime,
                cut.cut_id.clone(),
                resumed_id,
            )
            .await;
            drop(policy_guard);
            match result {
                Ok(()) => RestartStep::Started,
                Err(DbError::Conflict { code, .. })
                    if code == PREVIOUS_CLI_UNVERIFIED_CODE || code == GONE_CODE =>
                {
                    later()
                }
                Err(DbError::Forbidden { .. }) => {
                    let _ = close_bot(runtime, &cut, BotRestartContinueReason::PolicyDenied).await;
                    RestartStep::Settled
                }
                Err(_) => {
                    let _ = close_bot(runtime, &cut, BotRestartContinueReason::Unavailable).await;
                    RestartStep::Settled
                }
            }
        }
    }
}

async fn close_bot(
    runtime: &LimitResumeRuntime,
    cut: &BotRestartContinue,
    reason: BotRestartContinueReason,
) -> Result<bool, DbError> {
    let kind = cut.kind;
    let cut_id = cut.cut_id.clone();
    let closed = run_db(&runtime.db, move |db| {
        db.close_bot_restart_continue(kind, &cut_id, reason)
    })
    .await?;
    sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
    Ok(closed)
}
