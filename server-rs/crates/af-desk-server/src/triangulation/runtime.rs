use std::{
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    time::Duration,
};

use af_desk_db::{
    DbError, DeskDb, UsageInitiatorKind, is_provider_disabled, models::RateLimitWindowRecord,
    read_disabled_providers,
};
use bytes::Bytes;
use http::StatusCode as S;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};

use super::{
    RawSecondVote, SanitizedSecondVoteInput, SecondVoteRunner, SubscriptionCandidate,
    TriangulationCardInput, TriangulationOptionInput, TriangulationPlan, TriangulationPlanInput,
    build_second_vote_prompt, collect_usable_subscription_providers,
    extract_second_vote_from_turn_output, has_valid_proposer_recommendation,
    is_triangulation_disabled, is_triangulation_owner_actor, plan_triangulation, run_triangulation,
};
use crate::http_primitives::run_db;
use crate::{
    agy_routing::{RoutingCall, RoutingToolset},
    cli_turn_types::UsageSnapshotSink,
    decision_evidence::{CardEvidence, CardTriangulation, OptionClaims},
    event_hub::{Batch4State, sync_db_events_and_notify},
    http_primitives::RouteRequest,
    providers::{
        AccountRuntimeEnv, BotRouting, IsolationScope, ProfileDirEnv, ResolvedPermission,
        SupportedProvider, TurnInstructions, TurnRequest, TurnTransport,
        drivers::{ProviderCli, TurnHandles, run_turn},
    },
    routes_wave0::json_response_opts,
    runtime_state::ExecEnvState,
    session_runner::{ToolProfile, TurnPermissionPolicy},
    workspace_isolation::ensure_scratch_session_workspace_dir,
};

pub const SECOND_VOTE_TIMEOUT: Duration = Duration::from_secs(45);
const GENUI_SLOTS: [&str; 4] = ["/content/payload", "/content", "/payload", ""];

pub struct AutoRoomTriangulationRequest {
    pub db: Arc<DeskDb>,
    pub state: Arc<ExecEnvState>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
    pub room_id: String,
    pub card_id: String,
    pub proposer_provider: Option<SupportedProvider>,
}

pub fn build_second_vote_transport(
    data_dir: Option<&Path>,
    checker: &SubscriptionCandidate,
    input: &SanitizedSecondVoteInput,
    account_env: &AccountRuntimeEnv,
    cwd: &Path,
) -> Result<TurnTransport, crate::providers::ProviderError> {
    let use_mcp = matches!(
        checker.provider.descriptor().capabilities.bot_routing,
        BotRouting::DeskMcpTools
    );
    let prompt = build_second_vote_prompt(input, use_mcp);
    let (instructions, ids) = (TurnInstructions::empty(), input.allowed_option_ids.clone());
    let permission = ResolvedPermission::from_parts(
        ToolProfile::NoTools,
        TurnPermissionPolicy::UnattendedReject,
        true,
    );
    let routing = use_mcp.then_some(RoutingToolset::Triangulation { option_ids: ids });
    checker.provider.try_launch_in(
        data_dir,
        &TurnRequest {
            prompt: &prompt,
            resume_token: None,
            model: checker.default_model.as_deref(),
            effort: checker.default_effort.as_deref(),
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission,
            isolation: IsolationScope::Bot,
            account_env,
            routing,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(cwd),
        },
    )
}

pub struct TriangulationUsageScope {
    pub session_id: String,
    pub project_id: Option<String>,
    pub initiator_kind: UsageInitiatorKind,
}

pub struct HostSecondVoteRunner {
    pub db: Arc<DeskDb>,
    pub state: Arc<ExecEnvState>,
    pub data_dir: PathBuf,
    pub cwd: PathBuf,
    pub timeout: Duration,
    pub usage_scope: Option<TriangulationUsageScope>,
}

impl HostSecondVoteRunner {
    pub fn new(db: Arc<DeskDb>, state: Arc<ExecEnvState>, data_dir: PathBuf, cwd: PathBuf) -> Self {
        Self {
            db,
            state,
            data_dir,
            cwd,
            timeout: SECOND_VOTE_TIMEOUT,
            usage_scope: None,
        }
    }

    pub fn with_usage_scope(mut self, scope: TriangulationUsageScope) -> Self {
        self.usage_scope = Some(scope);
        self
    }
}

impl SecondVoteRunner for HostSecondVoteRunner {
    fn request_vote<'a>(
        &'a self,
        checker: &'a SubscriptionCandidate,
        input: &'a SanitizedSecondVoteInput,
    ) -> Pin<Box<dyn Future<Output = Result<RawSecondVote, String>> + Send + 'a>> {
        Box::pin(async move {
            let second_vote_perm = ResolvedPermission::from_parts(
                ToolProfile::NoTools,
                TurnPermissionPolicy::UnattendedReject,
                true,
            );
            crate::providers::ensure_provider_supports_permission(
                Some(&self.data_dir),
                checker.provider,
                second_vote_perm,
            )
            .map_err(|err| format!("{}: {}", err.code(), err.message()))?;
            let disabled = read_disabled_providers(&self.data_dir);
            if is_provider_disabled(checker.provider.id(), &disabled) {
                return Err("provider_disabled".into());
            }
            let pid = checker.provider.id();
            let canon_data = std::fs::canonicalize(&self.data_dir).map_err(|e| e.to_string())?;
            let canon_cwd = std::fs::canonicalize(&self.cwd).map_err(|e| e.to_string())?;
            if !canon_cwd.is_dir() || canon_cwd.starts_with(&canon_data) {
                return Err("isolated_cwd_required".into());
            }
            let cli =
                ProviderCli::resolve(&self.state, checker.provider, &self.data_dir, &canon_cwd)
                    .map_err(|e| e.message)?;
            let mut res = crate::bot_chat_runner::resolve_account_runtime_env(
                &self.db,
                &self.data_dir,
                pid,
                Some(&checker.account_id),
                None,
                true,
            )
            .await
            .map_err(|e| e.message)?;
            if checker.provider.descriptor().account_env.profile_dir == ProfileDirEnv::AgyHome {
                for (k, v) in crate::session_runner::resolve_agy_env_for_session(
                    &self.state,
                    &self.db,
                    &self.data_dir,
                    Some(&checker.account_id),
                )
                .await
                {
                    res.env.entry(k).or_insert(v);
                }
            }
            let acc_env = AccountRuntimeEnv {
                env: res.env,
                env_remove: res.env_remove,
            };
            let mut estop_rx = self.state.subscribe_estop_sweep();
            let tri_host_mode = self.state.current_host_mode();
            let tri_data_dir = self.data_dir.clone();
            let tri_pid = pid.to_string();
            let tri_model = checker.default_model.clone();
            let tri_account = checker.account_id.clone();
            let tri_policy = crate::http_primitives::run_db(&self.db, move |db| {
                let tri_settings = af_desk_db::read_settings_json(&tri_data_dir);
                let tri_autonomy = crate::policy_shadow::autonomy_input_for_kind(
                    crate::policy_shadow::ExecutionAutonomyKind::Triangulation,
                    &tri_settings,
                    af_protocol::policy::ElevationGrant::Absent,
                    crate::policy_shadow::is_blackbox_model(
                        &tri_settings,
                        &tri_pid,
                        tri_model.as_deref(),
                    ),
                );
                Ok(crate::policy_shadow::enforce_provider_policy(
                    crate::policy_shadow::ProviderPolicyParams {
                        db,
                        data_dir: &tri_data_dir,
                        host_mode: tri_host_mode,
                        scope_paused: false,
                        project_paused: false,
                        requested_provider: &tri_pid,
                        requested_model: tri_model.as_deref(),
                        requested_account: Some(&tri_account),
                        account_ready: true,
                        backup_accounts: Vec::new(),
                        write_targets: crate::policy_shadow::WriteTargetsInput::empty(),
                        autonomy: tri_autonomy,
                    },
                ))
            })
            .await;
            let resolved_model = match tri_policy {
                Ok(Ok(resolved)) => {
                    crate::policy_shadow::resolved_model_for_cli(&resolved.resolved_model)
                }
                Ok(Err(reason)) => {
                    return Err(format!(
                        "{}: {}",
                        reason.as_str(),
                        crate::policy_shadow::stop_deny_message(reason)
                    ));
                }
                Err(err) => {
                    crate::policy_shadow::log_stop_state_unavailable(&err);
                    return Err(format!(
                        "internal_error: {}",
                        crate::policy_shadow::STOP_STATE_UNAVAILABLE_MESSAGE
                    ));
                }
            };
            let _provider_turn_guard = self
                .state
                .provider_update
                .try_acquire_turn_guard(checker.provider)
                .map_err(|_| {
                    format!(
                        "{}: {}",
                        crate::provider_update::PROVIDER_UPDATE_IN_PROGRESS_CODE,
                        crate::provider_update::PROVIDER_UPDATE_IN_PROGRESS_MESSAGE
                    )
                })?;
            let mut effective_checker = checker.clone();
            effective_checker.default_model = resolved_model.clone();
            let cached_discovery = self
                .state
                .model_discovery
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            effective_checker.default_effort =
                crate::bot_chat_runner::filter_effort_for_cached_model(
                    cached_discovery.as_deref(),
                    checker.provider,
                    effective_checker.default_model.as_deref(),
                    effective_checker.default_effort.as_deref(),
                )
                .map(str::to_string);
            let shadow_db = Arc::clone(&self.db);
            let shadow_data_dir = self.data_dir.clone();
            let shadow_host_mode = self.state.current_host_mode();
            let shadow_pid = pid.to_string();
            let shadow_req_model = checker.default_model.clone();
            let shadow_actual_model = resolved_model.clone();
            let shadow_account = checker.account_id.clone();
            crate::policy_shadow::spawn_shadow_task("triangulation_second_vote", move || {
                let _ = crate::policy_shadow::evaluate_provider_site_shadow(
                    crate::policy_shadow::ProviderShadowParams {
                        db: &shadow_db,
                        data_dir: &shadow_data_dir,
                        host_mode: shadow_host_mode,
                        site: "triangulation_second_vote",
                        session_id: None,
                        ctx: crate::policy_shadow::ShadowContext::default(),
                        scope_paused: false,
                        project_paused: false,
                        requested_provider: &shadow_pid,
                        requested_model: shadow_req_model.as_deref(),
                        requested_account: Some(&shadow_account),
                        account_ready: true,
                        backup_accounts: Vec::new(),
                        write_target: None,
                        requested_autonomy: af_protocol::policy::AutonomyLevel::ReadOnly,
                        shape_cap: af_protocol::policy::AutonomyLevel::ReadOnly,
                        parent_cap: af_protocol::policy::AutonomyLevel::Full,
                        grant: af_protocol::policy::ElevationGrant::Owner,
                        attended: false,
                        is_blackbox: false,
                        actual: crate::policy_shadow::ActualExecution {
                            will_start: true,
                            deny_reason: None,
                            provider: Some(shadow_pid.clone()),
                            model: shadow_actual_model.clone(),
                            account: Some(shadow_account.clone()),
                            autonomy: Some(af_protocol::policy::AutonomyLevel::ReadOnly),
                            ask: Some(af_protocol::policy::ApprovalAskPolicy::Reject),
                        },
                    },
                );
            });
            let transport = build_second_vote_transport(
                Some(&self.data_dir),
                &effective_checker,
                input,
                &acc_env,
                &cli.cwd,
            )
            .map_err(|err| format!("{}: {}", err.code(), err.message()))?;
            let (acp_cancel_tx, acp_cancel_rx) = tokio::sync::oneshot::channel::<()>();
            let usage_sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
            let handles = TurnHandles {
                provider_label: pid,
                disabled_providers: &disabled,
                heartbeat_interval: self.state.progress_heartbeat_interval(),
                usage_sink: Some(Arc::clone(&usage_sink)),
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: Some(acp_cancel_rx),
            };
            let started_at = chrono::Utc::now().timestamp_millis();
            let turn_kind = "utility:triangulation";
            let turn_id = format!("{turn_kind}:{}", af_desk_db::write::new_uuid());
            let scope = self.usage_scope.as_ref();
            let mut turn_fut = std::pin::pin!(run_turn(&cli, &transport, handles, |_| {}));
            let out = tokio::select! {
                biased;
                _ = estop_rx.changed() => {
                    let _ = acp_cancel_tx.send(());
                    let _ = tokio::time::timeout(Duration::from_millis(600), &mut turn_fut).await;
                    let snap = usage_sink.lock().ok().and_then(|g| g.clone());
                    crate::utility_model::record_auxiliary_usage_best_effort(
                        &self.db,
                        crate::utility_model::AuxiliaryUsageRecord {
                            session_id: scope.map(|s| s.session_id.as_str()),
                            thread_id: "triangulation",
                            turn_id,
                            project_id: scope.and_then(|s| s.project_id.as_deref()),
                            provider: pid,
                            account_id: Some(&checker.account_id),
                            model: resolved_model.as_deref(),
                            turn_kind,
                            initiator_kind: scope.map(|s| s.initiator_kind),
                            started_at,
                            outcome: crate::utility_model::AuxiliaryUsageOutcome::Cancelled {
                                usage: snap.as_ref(),
                                error_text: Some("estop_active"),
                            },
                        },
                    )
                    .await;
                    return Err("estop_active: Nara emergency stop is active.".to_string());
                }
                res = tokio::time::timeout(self.timeout, &mut turn_fut) => {
                    match res {
                        Err(_) => {
                            let _ = acp_cancel_tx.send(());
                            let _ = tokio::time::timeout(Duration::from_millis(600), &mut turn_fut).await;
                            let snap = usage_sink.lock().ok().and_then(|g| g.clone());
                            crate::utility_model::record_auxiliary_usage_best_effort(
                                &self.db,
                                crate::utility_model::AuxiliaryUsageRecord {
                                    session_id: scope.map(|s| s.session_id.as_str()),
                                    thread_id: "triangulation",
                                    turn_id,
                                    project_id: scope.and_then(|s| s.project_id.as_deref()),
                                    provider: pid,
                                    account_id: Some(&checker.account_id),
                                    model: resolved_model.as_deref(),
                                    turn_kind,
                                    initiator_kind: scope.map(|s| s.initiator_kind),
                                    started_at,
                                    outcome: crate::utility_model::AuxiliaryUsageOutcome::TimedOut {
                                        usage: snap.as_ref(),
                                        error_text: Some("triangulation_timeout"),
                                    },
                                },
                            )
                            .await;
                            return Err("triangulation_timeout".to_string());
                        }
                        Ok(Ok(ok_out)) => ok_out,
                        Ok(Err(e)) => {
                            let snap = e
                                .usage
                                .as_deref()
                                .cloned()
                                .or_else(|| usage_sink.lock().ok().and_then(|g| g.clone()));
                            crate::utility_model::record_auxiliary_usage_best_effort(
                                &self.db,
                                crate::utility_model::AuxiliaryUsageRecord {
                                    session_id: scope.map(|s| s.session_id.as_str()),
                                    thread_id: "triangulation",
                                    turn_id,
                                    project_id: scope.and_then(|s| s.project_id.as_deref()),
                                    provider: pid,
                                    account_id: Some(&checker.account_id),
                                    model: resolved_model.as_deref(),
                                    turn_kind,
                                    initiator_kind: scope.map(|s| s.initiator_kind),
                                    started_at,
                                    outcome: crate::utility_model::AuxiliaryUsageOutcome::Failed {
                                        usage: snap.as_ref(),
                                        error_text: Some(&e.message),
                                    },
                                },
                            )
                            .await;
                            return Err(e.message);
                        }
                    }
                }
            };
            let snap = out
                .usage
                .clone()
                .or_else(|| usage_sink.lock().ok().and_then(|g| g.clone()));
            crate::utility_model::record_auxiliary_usage_best_effort(
                &self.db,
                crate::utility_model::AuxiliaryUsageRecord {
                    session_id: scope.map(|s| s.session_id.as_str()),
                    thread_id: "triangulation",
                    turn_id,
                    project_id: scope.and_then(|s| s.project_id.as_deref()),
                    provider: pid,
                    account_id: Some(&checker.account_id),
                    model: resolved_model.as_deref(),
                    turn_kind,
                    initiator_kind: scope.map(|s| s.initiator_kind),
                    started_at,
                    outcome: crate::utility_model::AuxiliaryUsageOutcome::Completed(snap.as_ref()),
                },
            )
            .await;
            let mcp = match out.routing_call.map(|b| *b) {
                Some(RoutingCall::TriangulationVote(v)) => Some(v),
                _ => None,
            };
            extract_second_vote_from_turn_output(
                checker.provider,
                &out.parsed.text,
                mcp,
                &input.allowed_option_ids,
            )
        })
    }
}

fn non_empty(val: Option<&Value>) -> Option<String> {
    let s = val?.as_str()?.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn parse_claims(obj: &Map<String, Value>) -> OptionClaims {
    let f = |k| {
        obj.get(k)
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    };
    OptionClaims {
        impact: f("impact"),
        pros: f("pros"),
        cons: f("cons"),
    }
}

fn mk_opt(
    id: &str,
    act: Option<String>,
    o: &Map<String, Value>,
    k: [&str; 4],
) -> TriangulationOptionInput {
    let pick = |a, b: &str| {
        non_empty(o.get(a)).or_else(|| (!b.is_empty()).then(|| non_empty(o.get(b))).flatten())
    };
    TriangulationOptionInput {
        option_id: id.into(),
        action_kind: act,
        label: pick(k[0], k[1]).unwrap_or_default(),
        description: pick(k[2], k[3]),
        claims: parse_claims(o),
    }
}

fn room_options_array(card: &Value) -> Option<Vec<Value>> {
    let val = match card.get("optionsJson")? {
        Value::String(s) => serde_json::from_str::<Value>(s).ok()?,
        other => other.clone(),
    };
    val.as_array().filter(|a| !a.is_empty()).cloned()
}

pub fn extract_room_card_input(
    card: &Value,
    proposer_provider: Option<SupportedProvider>,
    repo_root: Option<PathBuf>,
) -> Option<TriangulationCardInput> {
    let options = room_options_array(card)?
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let o = item.as_object()?;
            let id = non_empty(o.get("optionId")).unwrap_or_else(|| format!("opt-{}", i + 1));
            Some(mk_opt(
                &id,
                non_empty(o.get("actionKind")),
                o,
                ["label", "", "description", ""],
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    let evidence: CardEvidence = match card.get("evidenceJson") {
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_default(),
        Some(Value::Object(m)) => {
            serde_json::from_value(Value::Object(m.clone())).unwrap_or_default()
        }
        _ => CardEvidence::default(),
    };
    let question = non_empty(card.get("prompt"))
        .or_else(|| non_empty(card.get("reason")))
        .unwrap_or_default();
    Some(TriangulationCardInput {
        question,
        options,
        evidence,
        proposer_provider,
        repo_root,
    })
}

fn genui_slot(block: &Value) -> Option<&'static str> {
    GENUI_SLOTS.into_iter().find(|&ptr| {
        block
            .pointer(ptr)
            .and_then(Value::as_object)
            .is_some_and(|o| {
                o.get("options").is_some_and(Value::is_array)
                    || o.get("items").is_some_and(Value::is_array)
            })
    })
}

pub fn extract_genui_block_input(
    block: &Value,
    proposer_provider: Option<SupportedProvider>,
    repo_root: Option<PathBuf>,
) -> Option<TriangulationCardInput> {
    let c = block.pointer(genui_slot(block)?)?.as_object()?;
    let arr = c
        .get("options")
        .or_else(|| c.get("items"))
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())?;
    let options = arr
        .iter()
        .map(|item| {
            let o = item.as_object()?;
            Some(mk_opt(
                &non_empty(o.get("id"))?,
                None,
                o,
                ["title", "label", "subtitle", "description"],
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    let evidence: CardEvidence =
        serde_json::from_value(Value::Object(c.clone())).unwrap_or_default();
    let question = non_empty(block.get("title"))
        .or_else(|| non_empty(c.get("title")))
        .or_else(|| non_empty(block.pointer("/content/title")))
        .unwrap_or_default();
    Some(TriangulationCardInput {
        question,
        options,
        evidence,
        proposer_provider,
        repo_root,
    })
}

pub fn merge_genui_block_triangulation(block: &mut Value, tri: &CardTriangulation) -> bool {
    if block["status"].as_str().unwrap_or("open") != "open" {
        return false;
    }
    let (Some(ptr), Ok(val)) = (genui_slot(block), serde_json::to_value(tri)) else {
        return false;
    };
    block
        .pointer_mut(ptr)
        .and_then(Value::as_object_mut)
        .map(|m| m.insert("triangulation".into(), val))
        .is_some()
}

fn candidate_project_id(card: &Value) -> Option<String> {
    let mut found: Option<String> = None;
    for opt in room_options_array(card)? {
        if let Some(pid) = non_empty(opt.pointer("/params/projectId")) {
            match &found {
                None => found = Some(pid),
                Some(prev) if *prev == pid => {}
                Some(_) => return None,
            }
        }
    }
    found
}

pub use crate::session_genui::genui_block_project_id;

pub use crate::registered_repo::registered_repo_root;

fn bot_configured_provider(db: &DeskDb, bot_id: &str) -> Option<SupportedProvider> {
    let pref = db
        .get_bot_provider_preference(bot_id)
        .ok()
        .flatten()
        .and_then(|p| p.harness);
    pref.or_else(|| db.get_active_bot_binding_harness(bot_id).ok().flatten())
        .and_then(|h| SupportedProvider::from_id(&h).ok())
}

fn room_card_proposer(db: &DeskDb, room: &Value, card: &Value) -> Option<SupportedProvider> {
    let (bot_id, chain) = (
        non_empty(card.get("botId"))?,
        non_empty(card.get("chainId")),
    );
    if let Some(msgs) = room["messages"].as_array()
        && let Some(prov) = msgs.iter().rev().find_map(|m| {
            let ok = m["senderBotId"].as_str() == Some(bot_id.as_str())
                && chain
                    .as_deref()
                    .is_none_or(|c| m["chainId"].as_str() == Some(c));
            ok.then(|| m["provider"].as_str())
                .flatten()
                .and_then(|p| SupportedProvider::from_id(p).ok())
        })
    {
        return Some(prov);
    }
    bot_configured_provider(db, &bot_id)
}

type HostQuota = (Vec<Value>, Vec<RateLimitWindowRecord>);

struct LoadedRoomCard {
    room: Value,
    card: Value,
    quota: HostQuota,
    repo_root: Option<PathBuf>,
    proposer: Option<SupportedProvider>,
}

async fn load_card_ctx(
    db: &Arc<DeskDb>,
    room_id: &str,
    card_id: &str,
    explicit: Option<SupportedProvider>,
) -> Result<LoadedRoomCard, DbError> {
    let (rid, cid) = (room_id.to_string(), card_id.to_string());
    run_db(db, move |d| {
        let (room, card) = (d.get_p4_room(&rid)?, d.get_p4_room_owner_card(&rid, &cid)?);
        let quota = (d.list_provider_accounts()?, d.usage_limits()?.windows);
        let repo_root = registered_repo_root(d, candidate_project_id(&card).as_deref());
        let proposer = explicit.or_else(|| room_card_proposer(d, &room, &card));
        Ok(LoadedRoomCard {
            room,
            card,
            quota,
            repo_root,
            proposer,
        })
    })
    .await
}

async fn plan_and_run(
    db: &Arc<DeskDb>,
    state: &Arc<ExecEnvState>,
    data_dir: &Path,
    input: &TriangulationCardInput,
    quota: &HostQuota,
    requested_manual: bool,
    usage_scope: Option<TriangulationUsageScope>,
) -> Option<CardTriangulation> {
    let disabled = read_disabled_providers(data_dir);
    let probe_cwd = std::env::temp_dir();
    let usable = collect_usable_subscription_providers(&quota.0, &|p| {
        !is_provider_disabled(p.id(), &disabled)
            && crate::providers::ensure_provider_supports_permission(
                Some(data_dir),
                p,
                ResolvedPermission::from_parts(
                    ToolProfile::NoTools,
                    TurnPermissionPolicy::UnattendedReject,
                    true,
                ),
            )
            .is_ok()
            && ProviderCli::resolve(state, p, data_dir, &probe_cwd).is_ok()
    });
    let kinds: Vec<String> = input
        .options
        .iter()
        .filter_map(|o| o.action_kind.clone())
        .collect();
    let plan = plan_triangulation(&TriangulationPlanInput {
        class_b_off: is_triangulation_disabled(),
        has_valid_proposer_recommendation: has_valid_proposer_recommendation(input),
        option_action_kinds: &kinds,
        proposer_provider: input.proposer_provider,
        usable_providers: &usable,
        rate_limit_windows: &quota.1,
        requested_manual,
    });
    if !matches!(plan, TriangulationPlan::Run { .. }) {
        return None;
    }
    let cwd = ensure_scratch_session_workspace_dir(data_dir, "triangulation").ok()?;
    let mut runner =
        HostSecondVoteRunner::new(Arc::clone(db), Arc::clone(state), data_dir.into(), cwd);
    if let Some(scope) = usage_scope {
        runner = runner.with_usage_scope(scope);
    }
    run_triangulation(input, &plan, &runner).await
}

type HttpErr = Box<Response<Full<Bytes>>>;

pub struct TriangulationContext<'a> {
    pub request: RouteRequest<'a>,
    pub env: &'a Arc<ExecEnvState>,
}

fn he(ctx: &RouteRequest<'_>, st: S, code: &str, msg: &str) -> HttpErr {
    Box::new(ctx.err(st, code, msg))
}

fn check_access(ctx: &RouteRequest<'_>) -> Result<(), HttpErr> {
    if !is_triangulation_owner_actor(ctx.actor) {
        let code = "subscription_owner_only_required";
        return Err(he(ctx, S::FORBIDDEN, code, "Owner required"));
    }
    if is_triangulation_disabled() {
        let code = "triangulation_disabled";
        return Err(he(ctx, S::SERVICE_UNAVAILABLE, code, "AFDESK_B_OFF"));
    }
    Ok(())
}

async fn run_manual(
    ctx: &RouteRequest<'_>,
    env: &Arc<ExecEnvState>,
    input: &TriangulationCardInput,
    quota: &HostQuota,
    usage_scope: TriangulationUsageScope,
) -> Result<CardTriangulation, HttpErr> {
    if !has_valid_proposer_recommendation(input) {
        let code = "no_proposer_recommendation";
        return Err(he(ctx, S::BAD_REQUEST, code, "No recommendation"));
    }
    plan_and_run(
        ctx.db,
        env,
        ctx.data_dir,
        input,
        quota,
        true,
        Some(usage_scope),
    )
    .await
    .ok_or_else(|| he(ctx, S::CONFLICT, "triangulation_unavailable", "Unavailable"))
}

pub fn spawn_auto_room_card_triangulation(req: AutoRoomTriangulationRequest) {
    if is_triangulation_disabled() {
        return;
    }
    tokio::spawn(async move {
        if is_triangulation_disabled() {
            return;
        }
        let Ok(ld) =
            load_card_ctx(&req.db, &req.room_id, &req.card_id, req.proposer_provider).await
        else {
            return;
        };
        if ld.room["state"].as_str() == Some("ARCHIVED")
            || ld.card["kind"].as_str() != Some("action_proposal")
            || ld.card["status"].as_str() != Some("pending")
        {
            return;
        }
        let Some(input) = extract_room_card_input(&ld.card, ld.proposer, ld.repo_root) else {
            return;
        };
        let scope = TriangulationUsageScope {
            session_id: format!("triangulation:room:{}", req.room_id),
            project_id: candidate_project_id(&ld.card),
            initiator_kind: UsageInitiatorKind::Agent,
        };
        let Some(tri) = plan_and_run(
            &req.db,
            &req.state,
            &req.data_dir,
            &input,
            &ld.quota,
            false,
            Some(scope),
        )
        .await
        else {
            return;
        };
        let Ok(val) = serde_json::to_value(&tri) else {
            return;
        };
        let (rid, cid) = (req.room_id, req.card_id);
        if let Ok(Some(_)) = run_db(&req.db, move |d| {
            d.merge_p4_room_owner_card_triangulation(&rid, &cid, &val)
        })
        .await
        {
            sync_db_events_and_notify(&req.db, &req.realtime).await;
        }
    });
}

fn check_room_card_pending(
    room: &Value,
    card: &Value,
    ctx: &RouteRequest<'_>,
) -> Result<(), HttpErr> {
    if room["state"].as_str() == Some("ARCHIVED") {
        return Err(he(ctx, S::CONFLICT, "room_archived", "Archived"));
    }
    if card["kind"].as_str() != Some("action_proposal") {
        let code = "card_not_action_proposal";
        return Err(he(ctx, S::BAD_REQUEST, code, "Invalid kind"));
    }
    match card["status"].as_str().unwrap_or("pending") {
        "pending" => Ok(()),
        "expired" => Err(he(ctx, S::GONE, "card_expired", "Card expired")),
        _ => Err(he(ctx, S::CONFLICT, "card_already_settled", "Settled")),
    }
}

pub async fn handle_room_card_triangulate(
    room_id: &str,
    card_id: &str,
    context: &TriangulationContext<'_>,
) -> Response<Full<Bytes>> {
    let TriangulationContext { request: ctx, env } = context;
    if let Err(resp) = check_access(ctx) {
        return *resp;
    }
    let ld = match load_card_ctx(ctx.db, room_id, card_id, None).await {
        Ok(v) => v,
        Err(err) => return ctx.db_error(err),
    };
    if let Err(resp) = check_room_card_pending(&ld.room, &ld.card, ctx) {
        return *resp;
    }
    let Some(input) = extract_room_card_input(&ld.card, ld.proposer, ld.repo_root) else {
        return ctx.err(S::BAD_REQUEST, "invalid_card_options", "Invalid options");
    };
    let scope = TriangulationUsageScope {
        session_id: format!("triangulation:room:{room_id}"),
        project_id: candidate_project_id(&ld.card),
        initiator_kind: UsageInitiatorKind::from_grant(
            crate::policy_shadow::elevation_grant_for_actor(ctx.actor),
        ),
    };
    let tri = match run_manual(ctx, env, &input, &ld.quota, scope).await {
        Ok(t) => t,
        Err(resp) => return *resp,
    };
    let Ok(tri_val) = serde_json::to_value(&tri) else {
        let code = "triangulation_serialize_failed";
        return ctx.err(S::INTERNAL_SERVER_ERROR, code, "Serialize failed");
    };
    let (rid, cid, tri_db) = (room_id.to_string(), card_id.to_string(), tri_val.clone());
    match run_db(ctx.db, move |d| {
        d.merge_p4_room_owner_card_triangulation(&rid, &cid, &tri_db)
    })
    .await
    {
        Ok(Some(card)) => {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            let body = json!({ "roomId": room_id, "cardId": card_id, "card": card, "triangulation": tri_val });
            json_response_opts(S::OK, &body, ctx.csp_host, ctx.skip_csp)
        }
        Ok(None) => {
            let (r_id, c_id) = (room_id.to_string(), card_id.to_string());
            let cur = run_db(ctx.db, move |d| {
                Ok((
                    d.get_p4_room(&r_id)?,
                    d.get_p4_room_owner_card(&r_id, &c_id)?,
                ))
            })
            .await;
            cur.ok()
                .and_then(|(r, c)| check_room_card_pending(&r, &c, ctx).err().map(|b| *b))
                .unwrap_or_else(|| ctx.err(S::CONFLICT, "card_already_settled", "Card not pending"))
        }
        Err(err) => ctx.db_error(err),
    }
}

pub use crate::session_genui::build_genui_ws_content;

pub async fn handle_bot_genui_triangulate(
    bot_id: &str,
    block_id: &str,
    context: &TriangulationContext<'_>,
) -> Response<Full<Bytes>> {
    let TriangulationContext { request: ctx, env } = context;
    if let Err(resp) = check_access(ctx) {
        return *resp;
    }
    let bid_load = bot_id.to_string();
    let blk_load = block_id.to_string();
    let snapshot = match run_db(ctx.db, move |d| {
        let Some(block) = d.get_bot_genui_block(&bid_load, &blk_load)? else {
            return Err(DbError::NotFound {
                code: "block_not_found",
                message: "Not found".to_string(),
            });
        };
        if block["status"].as_str().unwrap_or("open") != "open" {
            return Err(DbError::Conflict {
                code: "block_already_submitted",
                message: "Block not open".to_string(),
            });
        }
        Ok(block)
    })
    .await
    {
        Ok(v) => v,
        Err(err) => return ctx.db_error(err),
    };
    let bid_db = bot_id.to_string();
    let pid = genui_block_project_id(&snapshot);
    let explicit =
        non_empty(snapshot.get("provider")).and_then(|p| SupportedProvider::from_id(&p).ok());
    let loaded = run_db(ctx.db, move |d| {
        let root = match pid.as_deref() {
            Some(p) => registered_repo_root(d, Some(p)),
            None => d.resolve_bot_project_dir(&bid_db).ok().flatten(),
        };
        let proposer = explicit.or_else(|| bot_configured_provider(d, &bid_db));
        Ok((
            (d.list_provider_accounts()?, d.usage_limits()?.windows),
            root,
            proposer,
        ))
    })
    .await;
    let (quota, repo_root, proposer) = match loaded {
        Ok(v) => v,
        Err(err) => return ctx.db_error(err),
    };
    let Some(input) = extract_genui_block_input(&snapshot, proposer, repo_root) else {
        return ctx.err(S::BAD_REQUEST, "invalid_genui_block", "No decision options");
    };
    let scope = TriangulationUsageScope {
        session_id: format!("triangulation:bot:{bot_id}"),
        project_id: genui_block_project_id(&snapshot),
        initiator_kind: UsageInitiatorKind::from_grant(
            crate::policy_shadow::elevation_grant_for_actor(ctx.actor),
        ),
    };
    let tri = match run_manual(ctx, env, &input, &quota, scope).await {
        Ok(t) => t,
        Err(resp) => return *resp,
    };
    let bid_upd = bot_id.to_string();
    let blk_upd = block_id.to_string();
    let tri_for_db = tri.clone();
    let merged = match run_db(ctx.db, move |d| {
        d.update_open_bot_genui_block_with(&bid_upd, &blk_upd, |entry| {
            merge_genui_block_triangulation(entry, &tri_for_db)
        })
    })
    .await
    {
        Ok(v) => v,
        Err(err) => return ctx.db_error(err),
    };
    let ws_c = build_genui_ws_content(&merged);
    let mut ws_p = json!({ "blockId": block_id, "botId": bot_id, "runId": merged["runId"], "status": merged["status"].as_str().unwrap_or("open"), "content": ws_c, "updatedAt": chrono::Utc::now().to_rfc3339() });
    if let Some(pid) = genui_block_project_id(&merged)
        && let Some(obj) = ws_p.as_object_mut()
    {
        obj.insert("projectId".to_string(), Value::String(pid));
    }
    ctx.realtime
        .publish_ephemeral_event("bot.genui_block", Some(bot_id.to_string()), None, ws_p);
    let body =
        json!({ "botId": bot_id, "blockId": block_id, "block": merged, "triangulation": tri });
    json_response_opts(S::OK, &body, ctx.csp_host, ctx.skip_csp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decision_evidence::{TriangulationEvidenceCheck, TriangulationVote};
    use crate::providers::StreamDialect as D;
    use crate::triangulation::sanitize_second_vote_input;
    use crate::workspace_isolation::sibling_workspace_root;
    use SupportedProvider as P;
    use TurnTransport as T;

    fn cand(provider: P) -> SubscriptionCandidate {
        SubscriptionCandidate {
            account_id: format!("acc-{}", provider.id()),
            provider,
            priority: 1,
            created_at: "2026-12-06T00:00:00Z".into(),
            default_model: Some("test-model".into()),
            default_effort: None,
        }
    }

    fn pj(s: &str) -> Value {
        serde_json::from_str(s).expect("json")
    }

    #[test]
    fn transport_and_extractors_enforce_no_tools_anchoring_and_genui_containers() {
        let raw_card = pj(
            r#"{"cardId":"c1","kind":"action_proposal","status":"pending","prompt":"Pick","optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"start_coding_new_branch\",\"label\":\"A\",\"params\":{\"projectId\":\"proj-1\"},\"pros\":[{\"text\":\"Fast\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/lib.rs\",\"line\":1},{\"kind\":\"link\",\"url\":\"https://example.com/spec\"}]}]},{\"optionId\":\"opt-2\",\"actionKind\":\"dismiss\",\"label\":\"Hold\",\"params\":{\"projectId\":\"proj-1\"}}]","evidenceJson":"{\"recommendation\":{\"optionId\":\"opt-1\",\"reason\":\"SECRET_PROPOSER_ANCHOR\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/lib.rs\",\"line\":1}]},\"unverified\":[{\"text\":\"PROPOSER_UNV_LEAK\",\"field\":\"recommendation\",\"origin\":\"host\"},{\"text\":\"KEEP_OPEN_RISK\",\"field\":\"cons\",\"origin\":\"agent\"}]}"}"#,
        );
        let card = extract_room_card_input(&raw_card, Some(P::Claude), None).expect("card");
        assert!(has_valid_proposer_recommendation(&card));
        let san = sanitize_second_vote_input(&card, "cross_provider");
        let (env, cwd) = (AccountRuntimeEnv::default(), Path::new("/tmp"));
        let c = |p: P, d: D, b: &str, r: &[&str]| {
            let t =
                build_second_vote_transport(None, &cand(p), &san, &env, cwd).expect("second vote");
            let T::OneShotCli { spawn, dialect, .. } = t else {
                panic!("{p:?}")
            };
            let txt = [spawn.args.join("\n"), spawn.input.unwrap_or_default()].join("\n");
            assert!(dialect == d && !txt.contains(b) && !txt.contains("WebFetch"));
            assert!(r.iter().all(|x| txt.contains(x)) && txt.contains("KEEP_OPEN_RISK"));
            assert!(txt.contains("link:https://example.com/spec"));
            assert!(!txt.contains("SECRET_PROPOSER_ANCHOR") && !txt.contains("PROPOSER_UNV_LEAK"));
        };
        let cr = &["--tools", "dontAsk"];
        let xr = &["approval_policy=\"never\"", "read-only"];
        c(P::Claude, D::ClaudeStreamJson, "--resume", cr);
        c(P::Codex, D::CodexJsonl, "--search", xr);

        let agy_err = build_second_vote_transport(None, &cand(P::Agy), &san, &env, cwd)
            .expect_err("agy second vote must fail closed");
        assert!(matches!(
            agy_err,
            crate::providers::ProviderError::CapabilityUnavailable {
                capability: af_protocol::capabilities::CapabilityId::ProvidersAgyReadOnly,
                ..
            }
        ));

        assert_eq!(candidate_project_id(&raw_card).as_deref(), Some("proj-1"));
        let diff = pj(
            r#"{"optionsJson":"[{\"optionId\":\"a\",\"params\":{\"projectId\":\"p1\"}},{\"optionId\":\"b\",\"params\":{\"projectId\":\"p2\"}}]"}"#,
        );
        assert!(candidate_project_id(&diff).is_none());
        assert!(extract_room_card_input(&json!({ "optionsJson": "[]" }), None, None).is_none());
        let form = pj(r#"{"status":"open","content":{"fields":[{"name":"x"}]}}"#);
        assert!(extract_genui_block_input(&form, None, None).is_none());

        let tri = CardTriangulation {
            mode: "manual".into(),
            independence: "same_provider".into(),
            votes: vec![TriangulationVote {
                source: "proposer".into(),
                option_id: "a".into(),
                reason: "ok".into(),
                evidence_refs: vec![],
            }],
            outcome: "agree".into(),
            evidence_check: TriangulationEvidenceCheck::default(),
        };
        let b = r#"{"options":[{"id":"a","title":"A"},{"id":"b","title":"B"}],"recommendation":{"optionId":"a","reason":"Backed","evidence":[{"kind":"measured_value","metric":"n","value":"1"}]}}"#;
        let top = r#"{"status":"open","options":[{"id":"a","title":"A"}],"recommendation":{"optionId":"a","reason":"R","evidence":[{"kind":"measured_value","metric":"n","value":"1"}]}}"#;
        let s1 = format!(r#"{{"status":"open","content":{{"payload":{b}}}}}"#);
        let s2 = format!(r#"{{"status":"open","content":{b}}}"#);
        let s3 = format!(r#"{{"status":"open","payload":{b}}}"#);
        let (c1, c2, c3, c4) = ("/content/payload", "/content", "/payload", "");
        for (raw, k) in [(s1, c1), (s2, c2), (s3, c3), (top.into(), c4)] {
            let mut blk = pj(&raw);
            let ex = extract_genui_block_input(&blk, Some(P::Claude), None).expect("ex");
            let ok = has_valid_proposer_recommendation(&ex);
            assert!(ok && merge_genui_block_triangulation(&mut blk, &tri));
            let ptr = format!("{k}/triangulation/outcome");
            assert_eq!(blk.pointer(&ptr).and_then(Value::as_str), Some("agree"));
        }
        let mut closed = pj(&format!(r#"{{"status":"submitted","content":{b}}}"#));
        assert!(!merge_genui_block_triangulation(&mut closed, &tri));

        let w1 = r#"{"kind":"choice_list","title":"T1","subtitle":"S1","content":null,"payload":{"options":[{"id":"a"}],"triangulation":{"outcome":"agree"}}}"#;
        let ws1 = build_genui_ws_content(&pj(w1));
        assert!(ws1["kind"] == "choice_list" && ws1["title"] == "T1");
        assert!(ws1["subtitle"] == "S1" && ws1["triangulation"]["outcome"] == "agree");
        let w2 = r#"{"kind":"choice_list","subtitle":"S2","content":{"title":"Meta"},"payload":{"options":[{"id":"a"}],"triangulation":{"outcome":"split"}}}"#;
        let ws2 = build_genui_ws_content(&pj(w2));
        assert!(ws2["kind"] == "choice_list" && ws2["title"] == "Meta");
        assert!(ws2["subtitle"] == "S2" && ws2["payload"]["triangulation"]["outcome"] == "split");
    }

    #[tokio::test]
    async fn host_second_vote_runner_rejects_data_dir_or_blocked_scratch_cwd() {
        let root = std::env::temp_dir().join(format!("af-tri-cwd-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        std::fs::create_dir_all(&data_dir).expect("mkdir");
        let mig = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&mig)).expect("db"));
        let env = Arc::new(crate::runtime_state::ExecEnvState::default());
        let iso = ensure_scratch_session_workspace_dir(&data_dir, "triangulation").expect("iso");
        assert!(iso.is_dir() && !iso.starts_with(std::fs::canonicalize(&data_dir).expect("c")));
        let c = pj(r#"{"prompt":"Q","optionsJson":"[{\"optionId\":\"a\",\"label\":\"A\"}]"}"#);
        let inp = extract_room_card_input(&c, None, None).expect("c");
        let san = sanitize_second_vote_input(&inp, "same_provider");
        let runner =
            HostSecondVoteRunner::new(db, Arc::clone(&env), data_dir.clone(), data_dir.clone());
        let res = runner.request_vote(&cand(P::Claude), &san).await;
        assert_eq!(res.unwrap_err(), "isolated_cwd_required");
        let _ = std::fs::remove_dir_all(sibling_workspace_root(&data_dir));
        std::fs::write(sibling_workspace_root(&data_dir), "block").expect("file");
        assert!(ensure_scratch_session_workspace_dir(&data_dir, "triangulation").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn second_vote_transport_passes_configured_default_effort() {
        let raw_card = pj(
            r#"{"cardId":"c1","kind":"action_proposal","status":"pending","prompt":"Pick","optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"dismiss\",\"label\":\"A\"}]","evidenceJson":"{}"}"#,
        );
        let card = extract_room_card_input(&raw_card, Some(P::Claude), None).expect("card");
        let san = sanitize_second_vote_input(&card, "cross_provider");
        let (env, cwd) = (AccountRuntimeEnv::default(), Path::new("/tmp"));

        let mut claude = cand(P::Claude);
        claude.default_effort = Some("high".to_string());
        let T::OneShotCli { spawn: cs, .. } =
            build_second_vote_transport(None, &claude, &san, &env, cwd).expect("claude")
        else {
            panic!("expected OneShotCli")
        };
        assert!(cs.args.windows(2).any(|w| w == ["--effort", "high"]));

        let mut codex = cand(P::Codex);
        codex.default_effort = Some("high".to_string());
        let T::OneShotCli { spawn: xs, .. } =
            build_second_vote_transport(None, &codex, &san, &env, cwd).expect("codex")
        else {
            panic!("expected OneShotCli")
        };
        assert!(
            xs.args.iter().any(|a| a == "model_reasoning_effort=high"),
            "{:?}",
            xs.args
        );
    }

    #[tokio::test]
    async fn host_second_vote_runner_records_triangulation_usage_on_success_and_timeout() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("af-tri-usage-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        std::fs::create_dir_all(&data_dir).expect("mkdir");
        let cwd = ensure_scratch_session_workspace_dir(&data_dir, "triangulation").expect("cwd");
        let mig = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open_in_memory(Some(&mig)).expect("db"));
        db.ensure_limit_resume_install_origin(
            af_desk_db::settings::LimitResumeInstallOrigin::VerifiedNewInstall,
        )
        .expect("seed origin");
        let acc = db
            .create_provider_account(&json!({
                "providerKind": "claude",
                "label": "claude-tri-test",
                "authMode": "subscription_cli",
                "enabled": true
            }))
            .expect("create provider account");
        let acc_id = acc["id"].as_str().expect("account id").to_string();
        db.patch_settings_json(
            &data_dir,
            &json!({
                "providers": {
                    "allowlist": [{
                        "provider": "claude",
                        "model": "test-model",
                        "account": acc_id
                    }]
                }
            }),
        )
        .expect("patch settings");
        let env = Arc::new(crate::runtime_state::ExecEnvState::default());

        let ok_cli = root.join("fake-tri-ok");
        std::fs::write(
            &ok_cli,
            "#!/bin/sh\n\
printf '%s\\n' '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"tri-1\"}'\n\
printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"id\":\"m1\",\"model\":\"claude-haiku-4-5\",\"content\":[{\"type\":\"text\",\"text\":\"<triangulation_vote>{\\\"optionId\\\":\\\"a\\\",\\\"reason\\\":\\\"ok\\\",\\\"evidenceRefs\\\":[]}</triangulation_vote>\"}],\"usage\":{\"input_tokens\":23,\"output_tokens\":12}}}'\n\
printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"tri-1\",\"result\":\"<triangulation_vote>{\\\"optionId\\\":\\\"a\\\",\\\"reason\\\":\\\"ok\\\",\\\"evidenceRefs\\\":[]}</triangulation_vote>\",\"usage\":{\"input_tokens\":23,\"output_tokens\":12}}'\n",
        )
        .expect("write ok cli");
        std::fs::set_permissions(&ok_cli, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        *env.test_provider_bin.lock().expect("lock") = Some(ok_cli);

        let card_json =
            pj(r#"{"prompt":"Q","optionsJson":"[{\"optionId\":\"a\",\"label\":\"A\"}]"}"#);
        let inp = extract_room_card_input(&card_json, None, None).expect("card");
        let san = sanitize_second_vote_input(&inp, "same_provider");
        let mut checker = cand(P::Claude);
        checker.account_id = acc_id;
        let runner = HostSecondVoteRunner::new(
            Arc::clone(&db),
            Arc::clone(&env),
            data_dir.clone(),
            cwd.clone(),
        )
        .with_usage_scope(TriangulationUsageScope {
            session_id: "triangulation:room:r1".to_string(),
            project_id: None,
            initiator_kind: UsageInitiatorKind::Owner,
        });
        let vote_res = runner.request_vote(&checker, &san).await;
        assert!(vote_res.is_ok(), "unexpected vote failure: {vote_res:?}");

        let (src, tk, inp_t, out_t, obs): (String, String, i64, i64, i64) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT source, turn_kind, input_tokens, output_tokens, tokens_observed FROM usage_ledger WHERE session_id = 'triangulation:room:r1' LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )?)
            })
            .expect("triangulation ok row");
        assert_eq!(src, "utility");
        assert_eq!(tk, "utility:triangulation");
        assert_eq!((inp_t, out_t, obs), (23, 12, 1));

        let slow_cli = root.join("fake-tri-slow");
        std::fs::write(
            &slow_cli,
            "#!/bin/sh\n\
printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"id\":\"m1\",\"model\":\"claude-haiku-4-5\",\"content\":[{\"type\":\"text\",\"text\":\"half\"}],\"usage\":{\"input_tokens\":15,\"output_tokens\":2}}}'\n\
sleep 5\n",
        )
        .expect("write slow cli");
        std::fs::set_permissions(&slow_cli, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        *env.test_provider_bin.lock().expect("lock") = Some(slow_cli);
        let mut slow_runner =
            HostSecondVoteRunner::new(Arc::clone(&db), Arc::clone(&env), data_dir.clone(), cwd)
                .with_usage_scope(TriangulationUsageScope {
                    session_id: "triangulation:room:r2".to_string(),
                    project_id: None,
                    initiator_kind: UsageInitiatorKind::Agent,
                });
        slow_runner.timeout = Duration::from_millis(400);
        assert_eq!(
            slow_runner.request_vote(&checker, &san).await.unwrap_err(),
            "triangulation_timeout"
        );
        let (t_in, t_out, t_obs): (i64, i64, i64) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT input_tokens, output_tokens, tokens_observed FROM usage_ledger WHERE session_id = 'triangulation:room:r2' LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .expect("triangulation timeout row");
        assert_eq!((t_in, t_out, t_obs), (15, 2, 1));
        let _ = std::fs::remove_dir_all(&root);
    }
}
