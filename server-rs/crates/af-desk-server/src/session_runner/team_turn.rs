use super::*;
use std::sync::atomic::AtomicBool;

struct TurnSaves {
    turn_db_ok: AtomicBool,
    owner: std::sync::OnceLock<String>,
}

tokio::task_local! {
    static TURN_SAVES: Arc<TurnSaves>;
}

pub(crate) fn turn_db_failed() {
    let _ = TURN_SAVES.try_with(|saves| saves.turn_db_ok.store(false, Ordering::Release));
}

pub(super) fn track_turn_saves<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    let shared = TURN_SAVES.try_with(Arc::clone).ok();
    async move {
        match shared {
            Some(saves) => TURN_SAVES.scope(saves, future).await,
            None => future.await,
        }
    }
}

fn pending_usage(db: &DeskDb, sid: &str) -> Result<bool, DbError> {
    let prefix = af_desk_db::write_usage::usage_open_turn_key_prefix(Some(sid));
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM desk_flags WHERE substr(key, 1, length(?1)) = ?1)",
            [prefix],
            |row| row.get(0),
        )?)
    })
}

pub async fn clear_idle_team_turn_dirs(
    db: &Arc<DeskDb>,
    state: &SessionRuntimeState,
    data_dir: &Path,
    sid: &str,
) {
    if !crate::agy_account::private_team_turn_session_dir(data_dir, sid)
        .is_some_and(|dir| dir.is_dir())
        || has_active_turn(state, sid)
        || !state
            .team_turns
            .lock()
            .is_ok_and(|turns| !turns.contains_key(sid))
    {
        return;
    }
    crate::cut_turn_usage::recover_cut_turns(db, Some(sid)).await;
    let key = sid.to_owned();
    if !matches!(
        run_db(db, move |db| pending_usage(db, &key)).await,
        Ok(false)
    ) {
        return;
    }
    let Ok(turns) = state.team_turns.lock() else {
        return;
    };
    if !turns.contains_key(sid) && !has_active_turn(state, sid) {
        crate::agy_account::remove_private_team_turns_for_session(data_dir, sid);
    }
}

pub(super) struct TeamTurnDirGuard {
    state: Arc<SessionRuntimeState>,
    db: Arc<DeskDb>,
    data_dir: PathBuf,
    sid: String,
    tid: String,
    saves: Arc<TurnSaves>,
    confirmed: bool,
}

impl TeamTurnDirGuard {
    pub(super) fn new(params: &SpawnTurnParams) -> Self {
        let sid = params.session.id.clone();
        let tid = params.turn_id.clone();
        params
            .state
            .team_turns
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(sid.clone())
            .or_default()
            .insert(tid.clone());
        Self {
            state: Arc::clone(&params.state),
            db: Arc::clone(&params.db),
            data_dir: params.data_dir.clone(),
            sid,
            tid,
            saves: Arc::new(TurnSaves {
                turn_db_ok: AtomicBool::new(true),
                owner: std::sync::OnceLock::new(),
            }),
            confirmed: false,
        }
    }

    pub(super) async fn run(mut self, body: impl std::future::Future<Output = ()>) {
        TURN_SAVES.scope(Arc::clone(&self.saves), body).await;
        if !self.saves.turn_db_ok.load(Ordering::Acquire) || self.saves.owner.get().is_none() {
            return;
        }
        let sid = self.sid.clone();
        let tid = self.tid.clone();
        self.confirmed = matches!(
            run_db(&self.db, move |db| {
                if db.session_cut_by_restart(&sid)? || pending_usage(db, &sid)? {
                    return Ok(false);
                }
                db.with_conn(|conn| Ok(conn.query_row(
                    "SELECT status IN ('completed', 'failed', 'interrupted', 'cancelled') FROM turns WHERE session_id = ?1 AND id = ?2",
                    [&sid, &tid], |row| row.get::<_, bool>(0)
                )?))
            }).await,
            Ok(true)
        );
    }
}

impl Drop for TeamTurnDirGuard {
    fn drop(&mut self) {
        let Ok(mut turns) = self.state.team_turns.lock() else {
            return;
        };
        let Some(active) = turns.get_mut(&self.sid) else {
            return;
        };
        if !active.remove(&self.tid) || !active.is_empty() {
            return;
        }
        turns.remove(&self.sid);
        if self.confirmed
            && !has_active_turn(&self.state, &self.sid)
            && let Some(owner) = self.saves.owner.get()
        {
            crate::agy_account::remove_private_team_turn_gemini_dir(
                &self.data_dir,
                &self.sid,
                owner,
            );
        }
    }
}

pub(super) async fn resolve_team_turn_dir(
    ctx: &GatedSessionAttemptCtx<'_>,
    transport: &TurnTransport,
) -> Result<Option<PathBuf>, CliTurnError> {
    let TurnTransport::AcpSession { plan, .. } = transport else {
        return Ok(None);
    };
    let team = plan.provider.descriptor().team;
    if !team.per_turn_private_dir
        || plan.private_store
        || !crate::providers::is_read_only_or_unattended_permission(
            plan.tool_profile,
            plan.permission_policy,
        )
    {
        return Ok(None);
    }
    let is_command = matches!(ctx.prompt, TurnPromptPayload::VerbatimTeamCommand(_));
    if !is_command
        && !crate::agy_account::private_team_turn_session_dir(ctx.data_dir, ctx.session_id)
            .is_some_and(|path| path.try_exists().unwrap_or(true))
    {
        return Ok(None);
    }
    let sid = ctx.session_id.to_owned();
    let tid = ctx.turn_id.to_owned();
    let cut_ids = run_db(ctx.db, move |db| {
        db.session_restart_cut_turn_ids(&sid, Some(&tid))
    })
    .await
    .map_err(|err| {
        CliTurnError::new(
            crate::providers::CAPABILITY_UNAVAILABLE_CODE,
            err.to_string(),
        )
    })?;
    let unavailable = |err: std::io::Error| {
        CliTurnError::new(
            crate::providers::CAPABILITY_UNAVAILABLE_CODE,
            format!("팀 기록 폴더를 준비하지 못했습니다: {err}"),
        )
    };
    let mut owner = None;
    for id in cut_ids {
        if crate::agy_account::existing_private_team_turn_gemini_dir(
            ctx.data_dir,
            ctx.session_id,
            &id,
        )
        .map_err(unavailable)?
        .is_some()
        {
            owner = Some(id);
            break;
        }
    }
    if owner.is_none() && !is_command {
        return Ok(None);
    }
    if crate::agy_account::is_isolated_agy_env(&transport.account_runtime_env().env) {
        return Err(CliTurnError::new(
            crate::providers::CAPABILITY_UNAVAILABLE_CODE,
            "격리 계정에서는 턴별 팀 기록 폴더를 분리할 수 없습니다",
        ));
    }
    let owner = owner.as_deref().unwrap_or(ctx.turn_id);
    let dir = crate::agy_account::prepare_private_team_turn_gemini_dir(
        ctx.data_dir,
        ctx.session_id,
        owner,
        None,
    )
    .map_err(unavailable)?;
    TURN_SAVES.with(|saves| {
        saves.owner.get_or_init(|| owner.to_owned());
    });
    if !crate::mcp_schema_compat::is_class_b_disabled()
        && let Some(hint) = team.read_only_file_hint
    {
        let staged = dir.join(uuid::Uuid::new_v4().to_string());
        std::fs::write(&staged, hint)
            .and_then(|()| std::fs::rename(staged, dir.join("GEMINI.md")))
            .map_err(unavailable)?;
    }
    Ok(Some(dir))
}

pub(super) async fn maybe_open_team_command_result_request(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    session_id: &str,
    turn_id: &str,
    framed: bool,
    leader_text: &str,
) {
    let trimmed = leader_text.trim();
    if trimmed.is_empty() {
        return;
    }
    let sid = session_id.to_string();
    let text = trimmed.to_string();
    let tid = turn_id.to_owned();
    let opened = run_db(db, move |d| {
        let Some(task) = d.pm_work_task_for_session(&sid)? else {
            return Ok(false);
        };
        if !task.is_team_command() || task.is_accepted() || task.open_request().is_some() {
            return Ok(false);
        }
        if framed && !d.with_conn(|conn| Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM items WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'subagent')",
            [&sid, &tid], |row| row.get::<_,bool>(0),
        )?))? {
            return Ok(false);
        }
        let redacted = af_redact::redact_sensitive_text(&text);
        let summary: String = redacted.chars().take(240).collect();
        let title = task
            .title
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or("팀 작업 결과")
            .to_string();
        let _ = d.open_pm_work_request(
            &sid,
            &af_desk_db::NewWorkRequest {
                request_type: af_desk_db::WorkRequestType::Result,
                title,
                body: String::new(),
                content: json!({
                    "summary": summary,
                    "format": "markdown",
                    "content": redacted,
                }),
                options: Vec::new(),
            },
        )?;
        Ok(true)
    })
    .await;
    match opened {
        Ok(true) => {
            sync_db_events_and_notify(db, realtime).await;
        }
        Ok(false) => {}
        Err(err) => {
            turn_db_failed();
            eprintln!("Failed to record team result: {err}");
        }
    }
}
