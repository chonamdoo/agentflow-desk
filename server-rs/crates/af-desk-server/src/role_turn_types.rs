use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use serde_json::{Value, json};

use crate::providers::drivers::ProviderCli;
use crate::providers::{PmSwarmMcpAttachment, SupportedProvider, TurnTransport};
use crate::readonly_brief_mcp::{MAX_READONLY_CALLS_PER_TURN, TurnReadOnlyCallBudget};
use crate::turn_wake::{RoleScopeExec, TurnWake};

/// Per-turn inputs for starting `afdesk_pm` on a PM role session.
pub struct PmTurnSpec<'a> {
    pub session: &'a af_desk_db::SessionRecord,
    pub turn_wake: Option<&'a TurnWake>,
    pub provider: SupportedProvider,
    pub read_budget: SharedReadBudget,
}

/// Default per-turn call cap shared by `afdesk_ro` and the `afdesk_pm` read tools.
pub const MAX_SHARED_READS_PER_TURN: usize = 12;

pub const PM_WORK_TASKS_GUIDANCE: &str = "Parallel work is not the default: do the work in this conversation. \
     Split it into tasks only when the owner asks for that, in words, with a command, or with a skill, or when you judge that separate tasks are needed. \
     In every case the only way is plan_slices and then the owner's approval; never hand the split to a provider's built-in swarm or sub-agents. \
     Give each task a short `title` and `kind`. Set `completion` to `checks` for code with an acceptance command, `human_choice` when the owner picks one of several results, and `human_approval` when the owner approves one result. \
     Use `dependsOn` for a task that needs the result of another. The host starts, counts, and finishes tasks. Never report a task as complete unless the host counts it as done.";

/// Per-turn read-call counter shared between `afdesk_ro` and `afdesk_pm` read tools.
#[derive(Clone, Debug)]
pub struct SharedReadBudget {
    max: usize,
    used: Arc<AtomicUsize>,
    started_at: Instant,
}

impl SharedReadBudget {
    pub fn new(max: usize) -> Self {
        Self {
            max,
            used: Arc::new(AtomicUsize::new(0)),
            started_at: Instant::now(),
        }
    }

    pub fn default_turn() -> Self {
        Self::new(MAX_SHARED_READS_PER_TURN)
    }

    pub fn try_reserve(&self) -> Result<(), (&'static str, &'static str)> {
        loop {
            let current = self.used.load(Ordering::Acquire);
            if current >= self.max {
                return Err((
                    "call_cap_reached",
                    "Read tool call limit reached for this turn.",
                ));
            }
            if self
                .used
                .compare_exchange(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return Ok(());
            }
        }
    }

    pub fn used(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }

    pub fn max(&self) -> usize {
        self.max
    }

    pub fn remaining(&self) -> usize {
        self.max.saturating_sub(self.used())
    }

    pub fn elapsed_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    pub fn budget_meta(&self) -> Value {
        let used = self.used();
        json!({
            "com.agentflow.desk/budget": {
                "sharedReadsUsed": used,
                "sharedReadsRemaining": self.max.saturating_sub(used),
                "sharedReadLimit": self.max,
                "elapsedSecs": self.elapsed_secs(),
            }
        })
    }
}

/// Per-turn PM role additions shared by every launch path of one turn: the `afdesk_pm` attachment, the shared read budget, and the Linux role scope.
#[derive(Debug, Clone, Default)]
pub struct RoleTurnExtras {
    pub pm_swarm: Option<PmSwarmMcpAttachment>,
    pub read_budget: Option<SharedReadBudget>,
    pub role_scope: Option<RoleScopeExec>,
}

impl RoleTurnExtras {
    /// Returns the `afdesk_ro` budget that consumes the same per-turn read budget as `afdesk_pm`.
    pub fn read_only_budget(&self) -> Option<TurnReadOnlyCallBudget> {
        self.read_budget.clone().map(|shared| {
            TurnReadOnlyCallBudget::with_shared_reads(MAX_READONLY_CALLS_PER_TURN, shared)
        })
    }

    /// Returns the CLI and transport to spawn, wrapped by the role scope when available.
    pub fn exec_target<'a>(
        &self,
        cli: &'a ProviderCli,
        transport: &'a TurnTransport,
    ) -> (Cow<'a, ProviderCli>, Cow<'a, TurnTransport>) {
        match self
            .role_scope
            .as_ref()
            .and_then(|scope| scope.wrap(cli, transport))
        {
            Some((wrapped_cli, wrapped_transport)) => {
                (Cow::Owned(wrapped_cli), Cow::Owned(wrapped_transport))
            }
            None => (Cow::Borrowed(cli), Cow::Borrowed(transport)),
        }
    }
}
