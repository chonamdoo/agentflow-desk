use std::path::{Path, PathBuf};
use std::sync::Arc;

use af_desk_db::{DbError, DeskDb, SessionRecord};
use af_protocol::host_mode::HostMode;
use serde_json::Value;

use super::{
    agy_ro_conflict_err, authorize_session_turn_with_host_mode, extract_prompt_text,
    find_last_user_prompt, rehydrate_saved_attachments_checked, session_violates_agy_read_only,
};
use crate::chat_attachments::SavedChatAttachment;
use crate::event_hub::Batch4State;
use crate::http_primitives::run_db;
use crate::policy_shadow::TurnProvenance;
use crate::session_runner::SpawnTurnParams;
use crate::session_state::SessionRuntimeState;

#[derive(Clone, Copy)]
pub(crate) struct ResumeHost<'a> {
    pub(crate) db: &'a Arc<DeskDb>,
    pub(crate) state: &'a Arc<SessionRuntimeState>,
    pub(crate) data_dir: &'a Path,
    pub(crate) host_mode: HostMode,
}

#[derive(Debug, Clone)]
pub(crate) enum ResumeStarter {
    Person(TurnProvenance),
    AfterRestart { cut_turn_id: String },
}

pub(crate) struct ResumedTurn {
    session: SessionRecord,
    thread_id: String,
    pub(crate) turn_id: String,
    prompt: String,
    attachments: Vec<SavedChatAttachment>,
    provenance: TurnProvenance,
}

impl ResumedTurn {
    pub(crate) fn spawn(
        self,
        db: &Arc<DeskDb>,
        state: &Arc<SessionRuntimeState>,
        realtime: &Arc<Batch4State>,
        data_dir: &Path,
    ) {
        crate::session_runner::spawn_session_turn_with_provenance(
            SpawnTurnParams {
                db: Arc::clone(db),
                state: Arc::clone(state),
                realtime: Arc::clone(realtime),
                data_dir: data_dir.to_path_buf(),
                session: self.session,
                thread_id: self.thread_id,
                turn_id: self.turn_id,
                prompt: self.prompt,
                attachments: self.attachments,
                is_queued_recovery: true,
                turn_wake: None,
            },
            self.provenance,
        );
    }
}

pub(crate) async fn resume_session(
    host: ResumeHost<'_>,
    session_id: &str,
    starter: ResumeStarter,
) -> Result<(Value, Option<ResumedTurn>), DbError> {
    let has_live_runner = host
        .state
        .active_turns
        .lock()
        .ok()
        .is_some_and(|guard| guard.contains_key(session_id));
    let sid_c = session_id.to_string();
    let data_dir: PathBuf = host.data_dir.to_path_buf();
    let host_mode = host.host_mode;
    let provider_update = Arc::clone(&host.state.env.provider_update);
    let cut_turn_id = match &starter {
        ResumeStarter::Person(_) => None,
        ResumeStarter::AfterRestart { cut_turn_id } => Some(cut_turn_id.clone()),
    };
    run_db(host.db, move |db| {
        let current = db.get_session(&sid_c)?;
        current.validate_wire_role()?;
        if db.has_unsure_delivery(&sid_c)? {
            return Err(DbError::Conflict {
                code: "delivery_unsure",
                message: "Resolve the unconfirmed delivery before resuming".to_string(),
            });
        }
        crate::routes_batch3::prior_work_attempt::reject_if_prior_attempt_on_db(db, &sid_c)?;
        let settings = af_desk_db::read_settings_json(&data_dir);
        let raw =
            crate::session_runner::resolve_raw_session_autonomy_on_db(db, &settings, &current);
        let (fallback_prompt, fallback_turn_id) = find_last_user_prompt(db, &sid_c, &data_dir)?;
        let ((last_prompt, last_attachments, last_sender), recovery_source) =
            if cut_turn_id.is_some() {
                crate::restart_resume::automatic_input(
                    db,
                    &current,
                    &data_dir,
                    crate::policy_shadow::get_last_turn_provenance_db(db, &sid_c)
                        .unwrap_or_else(TurnProvenance::narrowest),
                    extract_prompt_text,
                )?
            } else {
                crate::restart_resume::input_after_restart(
                    db,
                    &sid_c,
                    &data_dir,
                    fallback_prompt,
                    extract_prompt_text,
                )?
            };
        let rec_provenance = match starter {
            ResumeStarter::Person(person) => person,
            ResumeStarter::AfterRestart { .. } => last_sender,
        };
        let preview_stored_prov = if cut_turn_id.is_none()
            && let Some((_, ref q_tid, _, _)) =
                db.next_queued_session_turn_with_attachments(&sid_c)?
        {
            crate::policy_shadow::peek_queued_turn_provenance_db(db, &sid_c, q_tid)
                .unwrap_or_else(crate::policy_shadow::TurnProvenance::narrowest)
        } else {
            last_sender
        };
        let preview_eff_prov =
            crate::policy_shadow::narrow_turn_provenance(preview_stored_prov, rec_provenance);
        let autonomy = crate::policy_shadow::build_session_autonomy_input(
            db,
            &settings,
            &current,
            &raw,
            current.model.as_deref(),
            Some(preview_eff_prov),
        );
        let write_targets =
            crate::policy_shadow::resolve_session_write_targets_on_db(db, &current, &autonomy);
        let rec_policy_account = crate::policy_shadow::precheck_account(
            db,
            &current.provider,
            current.account_id.as_deref(),
        );
        if let Err(reason) = crate::policy_shadow::enforce_provider_policy(
            crate::policy_shadow::ProviderPolicyParams {
                db,
                data_dir: &data_dir,
                host_mode,
                scope_paused: false,
                project_paused: false,
                requested_provider: &current.provider,
                requested_model: current.model.as_deref(),
                requested_account: rec_policy_account,
                account_ready: true,
                backup_accounts: Vec::new(),
                write_targets,
                autonomy,
            },
        ) {
            if cut_turn_id.is_none()
                && reason.is_provider_contract_reason()
                && !has_live_runner
                && current.archived_at.is_none()
                && current.status != "archived"
                && let Some((q_thread, q_turn, _, _)) =
                    db.next_queued_session_turn_with_attachments(&sid_c)?
                && db.turn_subscription_model(&sid_c, &q_turn)?.is_none()
            {
                let failed = db.fail_session_turn(
                    &sid_c,
                    &q_thread,
                    &q_turn,
                    reason.as_str(),
                    crate::policy_shadow::stop_deny_message(reason),
                    None,
                )?;
                if failed.get("ok").and_then(Value::as_bool) == Some(true) {
                    crate::policy_shadow::take_queued_turn_provenance_db(db, &sid_c, &q_turn);
                }
            }
            return Err(crate::policy_shadow::stop_deny_db_error_for_account(
                db,
                &current.provider,
                rec_policy_account,
                reason,
            ));
        }
        if !current.is_af_bound() && provider_update.is_provider_id_updating(&current.provider) {
            return Err(crate::provider_update::provider_update_in_progress_db_error());
        }
        if session_violates_agy_read_only(db, &data_dir, &current, None) {
            return Err(agy_ro_conflict_err());
        }
        authorize_session_turn_with_host_mode(
            db,
            host_mode,
            &current.role,
            current.project_id.as_deref(),
        )?;
        let source_turn_id = match recovery_source {
            crate::restart_resume::RecoverySource::Unchanged => fallback_turn_id,
            crate::restart_resume::RecoverySource::Turn(source_turn_id) => source_turn_id,
        };
        let val = db.queue_prepared_recovery(
            &sid_c,
            source_turn_id.as_deref(),
            cut_turn_id.as_deref(),
            &last_prompt,
        )?;
        if has_live_runner {
            if val.get("alreadyQueued").and_then(Value::as_bool) == Some(false)
                && let Some(turn_id) = val.get("turnId").and_then(Value::as_str)
            {
                crate::policy_shadow::park_queued_turn_provenance_db(
                    db,
                    &sid_c,
                    turn_id,
                    crate::policy_shadow::narrow_turn_provenance(last_sender, rec_provenance),
                )?;
            }
            return Ok((val, None));
        }
        if val.get("alreadyQueued").and_then(Value::as_bool) == Some(false) {
            let eff_prov =
                crate::policy_shadow::narrow_turn_provenance(last_sender, rec_provenance);
            let session = db.get_session(&sid_c)?;
            let thread_id = val
                .get("threadId")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .or_else(|| session.root_thread_id.clone())
                .unwrap_or_else(|| session.id.clone());
            let turn_id = val
                .get("turnId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            Ok((
                val,
                Some(ResumedTurn {
                    session,
                    thread_id,
                    turn_id,
                    prompt: last_prompt,
                    attachments: last_attachments,
                    provenance: eff_prov,
                }),
            ))
        } else if let Some((thread_id, turn_id, prompt, raw_attachments)) =
            db.next_queued_session_turn_with_attachments(&sid_c)?
        {
            let stored_queued =
                crate::policy_shadow::peek_queued_turn_provenance_db(db, &sid_c, &turn_id)
                    .unwrap_or_else(crate::policy_shadow::TurnProvenance::narrowest);
            let eff_prov =
                crate::policy_shadow::narrow_turn_provenance(stored_queued, rec_provenance);
            crate::policy_shadow::record_last_turn_provenance_db(db, &sid_c, eff_prov)?;
            let session = db.get_session(&sid_c)?;
            let attachments =
                rehydrate_saved_attachments_checked(&raw_attachments, &data_dir, Some(db))
                    .map_err(|err| DbError::Conflict {
                        code: err.code,
                        message: err.message,
                    })?;
            db.with_write_tx(|tx| {
                af_desk_db::pm_swarm::work::revoke_session_work_task_tokens_on_conn(tx, &sid_c)?;
                af_desk_db::pm_swarm::work::clear_auto_pause_for_session_on_conn(tx, &sid_c)?;
                Ok(())
            })?;
            Ok((
                val,
                Some(ResumedTurn {
                    session,
                    thread_id,
                    turn_id,
                    prompt,
                    attachments,
                    provenance: eff_prov,
                }),
            ))
        } else {
            Ok((val, None))
        }
    })
    .await
}
