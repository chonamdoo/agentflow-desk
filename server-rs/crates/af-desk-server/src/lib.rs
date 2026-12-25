#![forbid(unsafe_code)]

pub use af_desk_routes::account_auth_runtime;
pub use af_desk_routes::account_failover;
pub(crate) use af_desk_routes::account_selection;
pub use af_desk_routes::agent_instructions;
pub use af_desk_routes::agy_account;
pub use af_desk_routes::agy_acp;
pub use af_desk_routes::agy_routing;
pub use af_desk_routes::approved_recall;
pub use af_desk_routes::artifact_security;
pub use af_desk_routes::auth;
pub use af_desk_routes::automation_engine;
pub use af_desk_routes::automations_catalog;
#[cfg(any(test, feature = "test-support"))]
pub use af_desk_routes::batch1_context;
#[cfg(not(any(test, feature = "test-support")))]
pub(crate) use af_desk_routes::batch1_context;
pub use af_desk_routes::batch2_state;
pub use af_desk_routes::body_limit;
pub use af_desk_routes::boot_hold;
pub use af_desk_routes::bot_account_gate;
pub use af_desk_routes::bot_answer;
pub use af_desk_routes::bot_chat_runner;
pub use af_desk_routes::bot_write_scope;
pub use af_desk_routes::budget_alerts;
pub use af_desk_routes::budget_store;
pub use af_desk_routes::capability;
pub use af_desk_routes::capability_status;
pub use af_desk_routes::chat_attachments;
#[cfg(any(test, feature = "test-support"))]
pub use af_desk_routes::cli_turn_types;
#[cfg(not(any(test, feature = "test-support")))]
#[cfg(any(test, feature = "test-support"))]
pub(crate) use af_desk_routes::cli_turn_types;
pub use af_desk_routes::comment_policy;
pub use af_desk_routes::completion_checks;
pub use af_desk_routes::computer_use;
pub use af_desk_routes::config;
pub use af_desk_routes::conversation_grounding;
pub use af_desk_routes::conversation_recall;
pub use af_desk_routes::decision_evidence;
pub use af_desk_routes::decision_grounding;
pub use af_desk_routes::decision_grounding_scalars;
pub use af_desk_routes::decision_metrics;
pub use af_desk_routes::direct_api;
pub use af_desk_routes::disk_guard;
pub(crate) use af_desk_routes::durable_json;
pub use af_desk_routes::event_hub;
pub use af_desk_routes::factory;
pub use af_desk_routes::fair_limits;
pub mod features;
pub use af_desk_routes::file_line_check;
pub use af_desk_routes::fleet_projector;
pub use af_desk_routes::git_env;
pub mod hill_climb_runs;
pub(crate) use af_desk_routes::hill_climb_value;
pub use af_desk_routes::host_adopt;
pub mod host_cli;
pub(crate) use af_desk_routes::http_primitives;
pub use af_desk_routes::http1;
pub(crate) use af_desk_routes::incident_store;
pub use af_desk_routes::limit_resume;
pub use af_desk_routes::lock;
pub use af_desk_routes::lsp_manager;
pub(crate) use af_desk_routes::mcp_caller;
pub use af_desk_routes::mcp_contract;
pub use af_desk_routes::mcp_marketplace_runtime;
pub use af_desk_routes::mcp_schema_compat;
use af_desk_routes::mobile_project_guard;
pub use af_desk_routes::mobile_project_scope;
pub use af_desk_routes::model_discovery;
pub(crate) use af_desk_routes::network_config_file;
pub mod oncall_repro;
pub use af_desk_routes::oncall_repro_switch;
pub use af_desk_routes::orchestration;
pub use af_desk_routes::personal_access;
pub use af_desk_routes::personal_connections;
pub use af_desk_routes::personal_host;
pub use af_desk_routes::phone_send;
mod policy_api;
pub use af_desk_routes::policy_shadow;
pub use af_desk_routes::power_gate;
pub use af_desk_routes::project_materials;
pub use af_desk_routes::prompt_compaction;
pub(crate) use af_desk_routes::provider_headroom;
pub use af_desk_routes::provider_secrets_store;
pub use af_desk_routes::provider_update;
pub use af_desk_routes::provider_update_auto;
pub use af_desk_routes::providers;
pub use af_desk_routes::proxy;
pub use af_desk_routes::pty_registry;
pub use af_desk_routes::publish_credential;
use af_desk_routes::qa_browser;
pub use af_desk_routes::qa_mcp;
pub(crate) use af_desk_routes::quota_summary;
pub use af_desk_routes::readonly_brief_mcp;
pub(crate) mod report_mcp;
pub use af_desk_routes::room_runner;
pub use af_desk_routes::root_instruction_fallback;
pub mod routes_batch1;
pub mod routes_batch2;
pub use af_desk_routes::routes_batch3;
pub mod routes_batch4;
pub use af_desk_routes::routes_personal_assist;
pub use af_desk_routes::routes_wave0;
pub use af_desk_routes::runtime_state;
pub use af_desk_routes::schedule;
pub use af_desk_routes::self_improvement;
pub use af_desk_routes::send_execute;
pub mod server;
pub use af_desk_routes::server_deployment;
pub use af_desk_routes::session_extensions;
pub use af_desk_routes::session_genui;
pub use af_desk_routes::session_pr_feedback;
pub use af_desk_routes::session_runner;
pub use af_desk_routes::session_state;
pub use af_desk_routes::setup_status;
pub use af_desk_routes::shadow_log;
use af_desk_routes::skill_evaluation;
pub use af_desk_routes::skill_mcp;
#[cfg(feature = "skills-sync")]
pub mod skills_sync;
pub use af_desk_routes::ssh_attach;
pub use af_desk_routes::ssh_config;
pub mod starter_issues;
pub use af_desk_routes::static_web;
pub mod storage_maintenance_task;
pub use af_desk_routes::subagent_control;
pub use af_desk_routes::swarm_scope_core;
pub mod tailscale_serve;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
use af_desk_routes::github_gh;
#[cfg(test)]
use af_desk_routes::github_remote;
#[cfg(test)]
use af_desk_routes::personal_release;
pub use af_desk_routes::timezone;
pub use af_desk_routes::tool_approvals;
pub use af_desk_routes::triangulation;
#[cfg(any(test, feature = "test-support"))]
pub use af_desk_routes::turn_files;
#[cfg(not(any(test, feature = "test-support")))]
#[cfg(any(test, feature = "test-support"))]
use af_desk_routes::turn_files;
pub use af_desk_routes::utility_model;
pub use af_desk_routes::vault;
pub use af_desk_routes::wake_coalesce;
pub use af_desk_routes::work_items;
pub use af_desk_routes::workflow_runtime;
pub use af_desk_routes::workspace_isolation;
pub use af_desk_routes::worktree_identity;
#[cfg(test)]
mod tests;
pub use af_desk_routes::worktree_retirement;
