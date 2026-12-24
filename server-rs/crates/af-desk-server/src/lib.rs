#![forbid(unsafe_code)]

pub use af_desk_bots::account_auth_runtime;
pub use af_desk_bots::account_failover;
pub(crate) use af_desk_bots::account_selection;
pub(crate) use af_desk_bots::af_exec;
pub use af_desk_bots::agent_instructions;
pub use af_desk_bots::agy_account;
pub use af_desk_bots::agy_acp;
pub use af_desk_bots::agy_routing;
pub use af_desk_bots::approved_recall;
pub use af_desk_bots::artifact_security;
pub use af_desk_bots::auth;
pub use af_desk_bots::automation_engine;
pub use af_desk_bots::automations_catalog;
#[cfg(any(test, feature = "test-support"))]
pub use af_desk_bots::batch1_context;
#[cfg(not(any(test, feature = "test-support")))]
pub(crate) use af_desk_bots::batch1_context;
pub mod batch2_state;
pub use af_desk_bots::body_limit;
pub use af_desk_bots::boot_hold;
pub use af_desk_bots::bot_chat_runner;
pub use af_desk_bots::bot_write_scope;
pub use af_desk_bots::capability;
pub use af_desk_bots::capability_status;
pub(crate) use af_desk_bots::chain_summary;
pub use af_desk_bots::chat_attachments;
#[cfg(any(test, feature = "test-support"))]
pub use af_desk_bots::cli_turn_types;
#[cfg(not(any(test, feature = "test-support")))]
#[cfg(any(test, feature = "test-support"))]
pub(crate) use af_desk_bots::cli_turn_types;
pub use af_desk_bots::comment_policy;
pub use af_desk_bots::computer_use;
pub use af_desk_bots::config;
pub use af_desk_bots::conversation_grounding;
pub use af_desk_bots::conversation_recall;
pub use af_desk_bots::decision_evidence;
pub use af_desk_bots::decision_grounding;
pub use af_desk_bots::decision_grounding_scalars;
pub use af_desk_bots::decision_metrics;
pub use af_desk_bots::direct_api;
pub use af_desk_bots::disk_guard;
pub(crate) use af_desk_bots::durable_json;
pub use af_desk_bots::event_hub;
pub use af_desk_bots::factory;
pub use af_desk_bots::fair_limits;
pub mod features;
pub use af_desk_bots::file_line_check;
pub use af_desk_bots::fleet_projector;
pub(crate) use af_desk_bots::git_checkpoint;
pub use af_desk_bots::git_env;
pub(crate) use af_desk_bots::harness_issue_tool;
pub mod hill_climb_runs;
pub(crate) use af_desk_bots::hill_climb_value;
pub use af_desk_bots::host_adopt;
pub mod host_cli;
pub(crate) use af_desk_bots::http_primitives;
pub use af_desk_bots::http1;
pub(crate) use af_desk_bots::incident_store;
pub(crate) use af_desk_bots::isolated_git;
pub use af_desk_bots::lock;
pub use af_desk_bots::lsp_manager;
pub(crate) use af_desk_bots::mcp_caller;
pub use af_desk_bots::mcp_contract;
pub use af_desk_bots::mcp_marketplace_runtime;
pub use af_desk_bots::mcp_schema_compat;
use af_desk_bots::mobile_project_guard;
pub use af_desk_bots::mobile_project_scope;
pub use af_desk_bots::model_discovery;
pub(crate) use af_desk_bots::network_config_file;
pub mod oncall_repro;
pub use af_desk_bots::oncall_repro_switch;
pub use af_desk_bots::orchestration;
pub(crate) use af_desk_bots::p256_verify;
pub mod personal_access;
pub mod personal_connections;
pub(crate) mod personal_drafts;
pub mod personal_host;
pub(crate) use af_desk_bots::personal_release;
mod policy_api;
pub use af_desk_bots::policy_shadow;
pub use af_desk_bots::power_gate;
pub use af_desk_bots::project_materials;
pub use af_desk_bots::prompt_compaction;
pub(crate) use af_desk_bots::provider_headroom;
pub use af_desk_bots::provider_secrets_store;
pub use af_desk_bots::provider_update;
pub use af_desk_bots::provider_update_auto;
pub use af_desk_bots::providers;
pub use af_desk_bots::proxy;
pub use af_desk_bots::pty_registry;
pub use af_desk_bots::publish_credential;
use af_desk_bots::qa_browser;
pub use af_desk_bots::qa_mcp;
pub(crate) use af_desk_bots::quota_summary;
pub use af_desk_bots::readonly_brief_mcp;
pub(crate) mod report_mcp;
pub(crate) use af_desk_bots::role_turn_types;
pub use af_desk_bots::room_runner;
pub use af_desk_bots::root_instruction_fallback;
pub mod routes_batch1;
pub mod routes_batch2;
pub mod routes_batch3;
pub mod routes_batch4;
pub mod routes_personal_assist;
pub use af_desk_bots::routes_wave0;
pub use af_desk_bots::runtime_state;
pub use af_desk_bots::schedule;
pub mod self_improvement;
pub(crate) use af_desk_bots::self_improvement_learnings;
pub mod server;
pub use af_desk_bots::server_deployment;
pub use af_desk_bots::session_extensions;
pub use af_desk_bots::session_genui;
pub use af_desk_bots::session_pr_feedback;
pub use af_desk_bots::session_runner;
pub use af_desk_bots::session_state;
pub use af_desk_bots::setup_status;
pub use af_desk_bots::shadow_log;
mod skill_evaluation;
pub use af_desk_bots::skill_mcp;
#[cfg(feature = "skills-sync")]
pub mod skills_sync;
pub(crate) use af_desk_bots::slash_skill;
pub use af_desk_bots::ssh_attach;
pub use af_desk_bots::ssh_config;
pub mod starter_issues;
pub use af_desk_bots::static_web;
pub mod storage_maintenance_task;
pub use af_desk_bots::subagent_control;
pub use af_desk_bots::swarm_scope_core;
pub mod tailscale_serve;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub use af_desk_bots::tool_approvals;
pub use af_desk_bots::triangulation;
#[cfg(any(test, feature = "test-support"))]
pub use af_desk_bots::turn_files;
#[cfg(not(any(test, feature = "test-support")))]
#[cfg(any(test, feature = "test-support"))]
use af_desk_bots::turn_files;
pub(crate) use af_desk_bots::turn_git_checkpoint;
pub use af_desk_bots::utility_model;
pub use af_desk_bots::vault;
use af_desk_bots::visual_choice;
pub use af_desk_bots::wake_coalesce;
pub use af_desk_bots::work_items;
pub mod workflow_runtime;
#[cfg(test)]
use af_desk_bots::github_gh;
#[cfg(test)]
use af_desk_bots::github_remote;
pub use af_desk_bots::workspace_isolation;
pub use af_desk_bots::worktree_identity;
#[cfg(test)]
mod cross_layer_tests;
pub use af_desk_bots::worktree_retirement;
