use super::{
    Arc, Cancel, DRAFT_LIFETIME_MS, DeskDb, DraftAccess, DraftCompletion, DraftJob, invalidated,
    now, verify,
};
use crate::providers::drivers::LaunchGateFuture;
use crate::routes_batch3::Batch3State;
use crate::routes_batch3::bot_genui_skills::HostTextOnlyModelExecutor;
use crate::routes_batch3::qa_summary_turn::{
    ModelOneShotRequest, TextOnlyProviderTarget, provider_capabilities_for_harness,
};
use crate::session_runner::CliTurnError;
use af_desk_db::{
    DbError, DefaultProviderKind, read_settings_json, resolve_default_provider_for_kind,
};
use std::path::PathBuf;

pub(super) fn invoke<A: DraftAccess>(
    db: Arc<DeskDb>,
    state: Arc<Batch3State>,
    data_dir: PathBuf,
    grant: A,
    job: DraftJob,
    input: String,
    cancel: Cancel,
) -> DraftCompletion {
    let provider_id = resolve_default_provider_for_kind(
        DefaultProviderKind::Session,
        &read_settings_json(&data_dir),
    );
    let target = TextOnlyProviderTarget {
        capabilities: provider_capabilities_for_harness(&provider_id),
        provider_id,
    };
    if !target.capabilities.text_only_one_shot {
        return DraftCompletion::Failed;
    }
    let request = ModelOneShotRequest {
        instructions_md: "입력한 내용에 맞는 개인 답장 초안 본문만 작성하세요. 도구를 사용하거나 메시지를 발송하지 마세요.".to_owned(),
        user_prompt: input,
        tool_mode: "none",
        stream: false,
        allowed_mcp_tools: Vec::new(),
        optional_mcp_tools: None,
        required_capabilities: vec!["textOnlyOneShot"],
    };
    let executor = HostTextOnlyModelExecutor {
        db: Arc::clone(&db),
        state,
        data_dir,
        bot_id: format!("draft-{}", job.request_id),
        account_id: None,
    };
    let launch = |mut command: tokio::process::Command| -> LaunchGateFuture<'_> {
        let grant = grant.clone();
        let job = job.clone();
        let db = Arc::clone(&db);
        Box::pin(async move {
            grant
                .confirm(|| {
                    verify(&grant, &job.scope)?;
                    if now() >= job.created_at_ms.saturating_add(DRAFT_LIFETIME_MS)
                        || !db.personal_draft_pending(&job)?
                    {
                        return Err(invalidated());
                    }
                    command.spawn().map_err(DbError::Io)
                })
                .map_err(|_| CliTurnError::new("draft_failed", "Draft launch is unavailable"))
        })
    };
    match executor.invoke_guarded(&target, &request, Some(&launch), Some(cancel)) {
        Ok(out) if out.tool_call.is_none() => DraftCompletion::Success(out.prose),
        Err("draft_cancelled" | "estop_active") => DraftCompletion::Cancelled,
        _ => DraftCompletion::Failed,
    }
}
