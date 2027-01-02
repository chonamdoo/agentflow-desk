#![forbid(unsafe_code)]

use std::ops::Deref;

use af_desk_db_core::DbHandle;

pub struct SessionsDb<'a>(pub &'a DbHandle);

impl Deref for SessionsDb<'_> {
    type Target = DbHandle;

    fn deref(&self) -> &DbHandle {
        self.0
    }
}

pub mod af_attach_worker_sessions;
pub mod approved_recall;
pub mod archived_turns;
pub mod conversation_recall;
pub mod derived_sessions;
pub mod lsp_install_intents;
pub mod memory_scope;
pub mod pm_swarm;
pub mod restart_cut;
pub mod role_sessions;
pub mod secret_requests;
pub mod session_cli_processes;
pub mod session_flow;
pub mod session_lifecycle;
pub mod session_purge;
pub mod session_read;
pub mod session_schedules;
pub mod session_team;
pub mod session_todos;
pub mod session_tool_approvals;
pub mod subagent_stop;
pub mod tool_call_items;
pub mod work_items;
pub mod worktree_claims;

#[cfg(test)]
mod memory_scope_tests;
