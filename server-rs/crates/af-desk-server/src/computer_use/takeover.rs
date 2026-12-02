use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use chrono::Utc;

use crate::computer_use::protocol::{ActiveComputerSessionDto, TakeoverMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArbiterOwner {
    None,
    Bot,
    User,
}

impl ArbiterOwner {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Bot => "bot",
            Self::User => "user",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakeoverState {
    Idle,
    BotControl,
    WaitingApproval,
    UserTakeover,
    Estopped,
}

impl TakeoverState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::BotControl => "bot_control",
            Self::WaitingApproval => "waiting_approval",
            Self::UserTakeover => "user_takeover",
            Self::Estopped => "estopped",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotTakeoverSession {
    pub bot_id: String,
    pub takeover_state: TakeoverState,
    pub arbiter_owner: ArbiterOwner,
    pub active_app: Option<String>,
    pub last_action_summary: Option<String>,
    pub updated_at: String,
    pub approval_expires_at: Option<Instant>,
    pub stop_generation: u64,
}

impl BotTakeoverSession {
    pub fn idle(bot_id: impl Into<String>) -> Self {
        Self {
            bot_id: bot_id.into(),
            takeover_state: TakeoverState::Idle,
            arbiter_owner: ArbiterOwner::None,
            active_app: None,
            last_action_summary: None,
            updated_at: Utc::now().to_rfc3339(),
            approval_expires_at: None,
            stop_generation: 0,
        }
    }

    pub fn to_dto(&self) -> ActiveComputerSessionDto {
        ActiveComputerSessionDto {
            bot_id: self.bot_id.clone(),
            takeover_state: self.takeover_state.as_str().to_string(),
            arbiter_owner: self.arbiter_owner.as_str().to_string(),
            active_app: self.active_app.clone(),
            last_action_summary: self.last_action_summary.clone(),
            updated_at: self.updated_at.clone(),
        }
    }

    fn clear_if_approval_expired(&mut self, now: Instant) {
        if self.takeover_state == TakeoverState::WaitingApproval
            && let Some(expires_at) = self.approval_expires_at
            && now >= expires_at
        {
            self.takeover_state = TakeoverState::Idle;
            self.arbiter_owner = ArbiterOwner::None;
            self.approval_expires_at = None;
            self.updated_at = Utc::now().to_rfc3339();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeoverError {
    UserTakeoverActive,
    EstopActive,
    StoppedByUser,
}

impl TakeoverError {
    pub const fn reason_code(&self) -> &'static str {
        match self {
            Self::UserTakeoverActive => "user_takeover_active",
            Self::EstopActive => "estop_active",
            Self::StoppedByUser => "stopped_by_user",
        }
    }
}

#[derive(Default)]
pub struct TakeoverRegistry {
    sessions: BTreeMap<String, BotTakeoverSession>,
}

impl TakeoverRegistry {
    pub fn prune_expired_approvals(&mut self, now: Instant) {
        for session in self.sessions.values_mut() {
            session.clear_if_approval_expired(now);
        }
    }

    pub fn stop_generation(&self, bot_id: &str) -> u64 {
        self.sessions
            .get(bot_id)
            .map(|s| s.stop_generation)
            .unwrap_or(0)
    }

    pub fn snapshot(&mut self, bot_id: &str) -> BotTakeoverSession {
        let now = Instant::now();
        if let Some(session) = self.sessions.get_mut(bot_id) {
            session.clear_if_approval_expired(now);
            return session.clone();
        }
        BotTakeoverSession::idle(bot_id)
    }

    pub fn ensure_bot_can_act(&mut self, bot_id: &str) -> Result<(), TakeoverError> {
        let now = Instant::now();
        let Some(session) = self.sessions.get_mut(bot_id) else {
            return Ok(());
        };
        session.clear_if_approval_expired(now);
        if session.takeover_state == TakeoverState::Estopped {
            return Err(TakeoverError::EstopActive);
        }
        if session.arbiter_owner == ArbiterOwner::User
            || session.takeover_state == TakeoverState::UserTakeover
        {
            return Err(TakeoverError::UserTakeoverActive);
        }
        Ok(())
    }

    pub fn begin_bot_action_checked(
        &mut self,
        bot_id: &str,
        active_app: Option<String>,
        expected_stop_gen: u64,
    ) -> Result<BotTakeoverSession, TakeoverError> {
        self.ensure_bot_can_act(bot_id)?;
        if self.stop_generation(bot_id) != expected_stop_gen {
            return Err(TakeoverError::StoppedByUser);
        }
        let entry = self
            .sessions
            .entry(bot_id.to_string())
            .or_insert_with(|| BotTakeoverSession::idle(bot_id));
        entry.takeover_state = TakeoverState::BotControl;
        entry.arbiter_owner = ArbiterOwner::Bot;
        entry.approval_expires_at = None;
        if let Some(app) = active_app {
            entry.active_app = Some(app);
        }
        entry.updated_at = Utc::now().to_rfc3339();
        Ok(entry.clone())
    }

    pub fn mark_waiting_approval(
        &mut self,
        bot_id: &str,
        active_app: Option<String>,
        ttl: Duration,
    ) -> BotTakeoverSession {
        let entry = self
            .sessions
            .entry(bot_id.to_string())
            .or_insert_with(|| BotTakeoverSession::idle(bot_id));
        if entry.arbiter_owner != ArbiterOwner::User
            && entry.takeover_state != TakeoverState::Estopped
        {
            entry.takeover_state = TakeoverState::WaitingApproval;
            entry.arbiter_owner = ArbiterOwner::None;
            entry.approval_expires_at = Some(Instant::now() + ttl);
        }
        if let Some(app) = active_app {
            entry.active_app = Some(app);
        }
        entry.updated_at = Utc::now().to_rfc3339();
        entry.clone()
    }

    pub fn finish_bot_action(
        &mut self,
        bot_id: &str,
        active_app: Option<String>,
        summary: Option<String>,
    ) -> BotTakeoverSession {
        let entry = self
            .sessions
            .entry(bot_id.to_string())
            .or_insert_with(|| BotTakeoverSession::idle(bot_id));
        if let Some(app) = active_app {
            entry.active_app = Some(app);
        }
        if let Some(text) = summary {
            entry.last_action_summary = Some(text);
        }
        if entry.takeover_state == TakeoverState::BotControl {
            entry.takeover_state = TakeoverState::Idle;
        }
        if entry.arbiter_owner == ArbiterOwner::Bot {
            entry.arbiter_owner = ArbiterOwner::None;
        }
        entry.updated_at = Utc::now().to_rfc3339();
        entry.clone()
    }

    pub fn apply_mode(
        &mut self,
        bot_id: &str,
        mode: TakeoverMode,
        estop_active: bool,
    ) -> Result<BotTakeoverSession, TakeoverError> {
        if estop_active && mode == TakeoverMode::ReleaseToBot {
            return Err(TakeoverError::EstopActive);
        }
        let entry = self
            .sessions
            .entry(bot_id.to_string())
            .or_insert_with(|| BotTakeoverSession::idle(bot_id));
        entry.approval_expires_at = None;
        match mode {
            TakeoverMode::UserTakeover => {
                entry.takeover_state = TakeoverState::UserTakeover;
                entry.arbiter_owner = ArbiterOwner::User;
            }
            TakeoverMode::ReleaseToBot => {
                entry.takeover_state = TakeoverState::Idle;
                entry.arbiter_owner = ArbiterOwner::None;
            }
            TakeoverMode::Stop => {
                entry.takeover_state = TakeoverState::Idle;
                entry.arbiter_owner = ArbiterOwner::None;
                entry.active_app = None;
                entry.stop_generation = entry.stop_generation.saturating_add(1);
            }
        }
        entry.updated_at = Utc::now().to_rfc3339();
        Ok(entry.clone())
    }

    pub fn stop_bot(&mut self, bot_id: &str) -> BotTakeoverSession {
        let entry = self
            .sessions
            .entry(bot_id.to_string())
            .or_insert_with(|| BotTakeoverSession::idle(bot_id));
        entry.takeover_state = TakeoverState::Idle;
        entry.arbiter_owner = ArbiterOwner::None;
        entry.active_app = None;
        entry.approval_expires_at = None;
        entry.stop_generation = entry.stop_generation.saturating_add(1);
        entry.updated_at = Utc::now().to_rfc3339();
        entry.clone()
    }

    pub fn apply_estop_all(&mut self) -> Vec<BotTakeoverSession> {
        let now = Utc::now().to_rfc3339();
        let mut updated = Vec::new();
        for session in self.sessions.values_mut() {
            session.takeover_state = TakeoverState::Estopped;
            session.arbiter_owner = ArbiterOwner::None;
            session.active_app = None;
            session.approval_expires_at = None;
            session.updated_at = now.clone();
            updated.push(session.clone());
        }
        updated
    }

    pub fn clear_estop_all(&mut self) {
        let now = Utc::now().to_rfc3339();
        for session in self.sessions.values_mut() {
            if session.takeover_state == TakeoverState::Estopped {
                session.takeover_state = TakeoverState::Idle;
                session.arbiter_owner = ArbiterOwner::None;
                session.updated_at = now.clone();
            }
        }
    }

    pub fn clear_estop_for_bot(&mut self, bot_id: &str) {
        if let Some(session) = self.sessions.get_mut(bot_id)
            && session.takeover_state == TakeoverState::Estopped
        {
            session.takeover_state = TakeoverState::Idle;
            session.arbiter_owner = ArbiterOwner::None;
            session.updated_at = Utc::now().to_rfc3339();
        }
    }

    pub fn active_sessions(&mut self) -> Vec<ActiveComputerSessionDto> {
        self.prune_expired_approvals(Instant::now());
        self.sessions
            .values()
            .filter(|s| {
                s.takeover_state != TakeoverState::Idle || s.arbiter_owner != ArbiterOwner::None
            })
            .map(BotTakeoverSession::to_dto)
            .collect()
    }
}
