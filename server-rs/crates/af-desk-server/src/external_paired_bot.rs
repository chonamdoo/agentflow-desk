use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Mutex;

use af_desk_db::external_paired_bots::{
    EXTERNAL_PAIRED_BOT_DEFAULT_PROVIDER_ID, EXTERNAL_PAIRED_BOT_STATUS_ACTIVE,
    EXTERNAL_PAIRED_BOT_STATUS_REVOKED, EXTERNAL_PAIRED_BOT_TOKEN_ACCESS,
    EXTERNAL_PAIRED_BOT_TOKEN_REFRESH, ExternalPairedBotCodeRow, ExternalPairedBotRow,
    ExternalPairedBotSnapshot, ExternalPairedBotTokenRow,
};
use af_desk_db::write::now_millis;
use af_desk_db::{DbError, DeskDb};
use af_protocol::{
    PAIRED_BOT_TOOL_POLICY_NO_TOOLS, PAIRED_BOT_WRITE_MODE_READ_ONLY, PairedBotAvailability,
    PairedBotGrantType, PairedBotMessage, PairedBotPairingRequest, PairedBotRosterEntry,
    PairedBotToolPolicy, PairedBotUsageReport, PairedBotUsageTrust, PairedBotWriteMode,
    validate_paired_bot_id,
};
pub use af_remote_secure::{
    IssuedPairingCode, PairedBotConfig, PairedBotError, PairedBotRecordSnapshot, PairedBotRegistry,
    PairedBotRegistrySnapshot, PairedBotSecret, PairedBotTokenPair, PairedBotTransport,
    StoredPairingCodeSnapshot, StoredTokenSnapshot,
};
use bytes::Bytes;
use http::header::{ALLOW, CACHE_CONTROL};
use http::{HeaderValue, Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::auth::IngressMode;
use crate::http_primitives::run_db;
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub const EXTERNAL_PAIRED_BOTS_ENV_VAR: &str = "AFDESK_EXTERNAL_PAIRED_BOTS";
pub const MAX_EXTERNAL_BOT_REQUEST_BODY_BYTES: usize = 64 * 1024;
const MAX_ENDPOINT_URL_LEN: usize = 512;
const MAX_PROVIDER_ID_LEN: usize = 64;

#[derive(Debug, Clone, Default)]
struct PendingBotMeta {
    provider_id: String,
    endpoint_url: Option<String>,
}

struct ExternalPairedBotState {
    config: PairedBotConfig,
    registry: Option<PairedBotRegistry>,
    loaded_version: u64,
    high_water_now_ms: u64,
    code_ids: BTreeMap<String, String>,
    bot_meta: BTreeMap<String, PendingBotMeta>,
    bot_created_at_ms: BTreeMap<String, u64>,
    token_created_at_ms: BTreeMap<String, u64>,
}

impl ExternalPairedBotState {
    fn new(config: PairedBotConfig) -> Self {
        Self {
            config,
            registry: None,
            loaded_version: 0,
            high_water_now_ms: 0,
            code_ids: BTreeMap::new(),
            bot_meta: BTreeMap::new(),
            bot_created_at_ms: BTreeMap::new(),
            token_created_at_ms: BTreeMap::new(),
        }
    }

    fn clear_cache(&mut self) {
        self.registry = None;
        self.loaded_version = 0;
        self.code_ids.clear();
        self.bot_meta.clear();
        self.bot_created_at_ms.clear();
        self.token_created_at_ms.clear();
    }
}

pub struct ExternalPairedBotRuntime {
    inner: Mutex<ExternalPairedBotState>,
}

impl Default for ExternalPairedBotRuntime {
    fn default() -> Self {
        Self::disabled()
    }
}

impl ExternalPairedBotRuntime {
    pub fn disabled() -> Self {
        Self {
            inner: Mutex::new(ExternalPairedBotState::new(PairedBotConfig::default())),
        }
    }

    pub fn new(config: PairedBotConfig) -> Result<Self, PairedBotError> {
        config.validate()?;
        Ok(Self {
            inner: Mutex::new(ExternalPairedBotState::new(config)),
        })
    }

    pub fn from_env() -> Self {
        let enabled = std::env::var(EXTERNAL_PAIRED_BOTS_ENV_VAR)
            .is_ok_and(|raw| raw.trim() == "1" || raw.trim().eq_ignore_ascii_case("true"));
        if !enabled {
            return Self::disabled();
        }
        let cfg = PairedBotConfig {
            enabled: true,
            ..PairedBotConfig::default()
        };
        Self::new(cfg).unwrap_or_else(|_| Self::disabled())
    }

    pub fn is_enabled(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .config
            .enabled
    }

    pub fn set_config(&self, config: PairedBotConfig) -> Result<(), PairedBotError> {
        config.validate()?;
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.config = config;
        guard.clear_cache();
        Ok(())
    }

    pub fn reload_from_db(&self, db: &DeskDb) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let config = guard.config.clone();
        let db_snap = db
            .load_external_paired_bot_snapshot()
            .map_err(|e| e.to_string())?;
        hydrate_state_from_snapshot(&mut guard, config, db_snap).map_err(|e| e.to_string())
    }

    pub fn reload_from_db_at(&self, db: &DeskDb, now_ms: u64) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let config = guard.config.clone();
        let db_snap = db
            .load_external_paired_bot_snapshot_at(now_ms)
            .map_err(|e| e.to_string())?;
        hydrate_state_from_snapshot(&mut guard, config, db_snap).map_err(|e| e.to_string())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn debug_aux_map_sizes(&self) -> (usize, usize, usize, usize) {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        (
            guard.code_ids.len(),
            guard.bot_meta.len(),
            guard.bot_created_at_ms.len(),
            guard.token_created_at_ms.len(),
        )
    }

    fn ensure_hydrated_locked(
        guard: &mut ExternalPairedBotState,
        db: &DeskDb,
        now_ms: u64,
    ) -> Result<(), PairedBotError> {
        if guard.registry.is_some() {
            return Ok(());
        }
        let db_snap = db
            .load_external_paired_bot_snapshot_at(now_ms)
            .map_err(|_| PairedBotError::InternalState)?;
        hydrate_state_from_snapshot(guard, guard.config.clone(), db_snap)
    }

    fn export_db_snapshot_locked(
        guard: &mut ExternalPairedBotState,
        now_ms: u64,
    ) -> Result<ExternalPairedBotSnapshot, PairedBotError> {
        let effective_now = {
            let reg = guard
                .registry
                .as_mut()
                .ok_or(PairedBotError::InternalState)?;
            let next_now = guard.high_water_now_ms.max(now_ms);
            reg.prune_expired(next_now);
            next_now
        };
        let snap = guard
            .registry
            .as_ref()
            .ok_or(PairedBotError::InternalState)?
            .export_snapshot();
        guard.high_water_now_ms = guard
            .high_water_now_ms
            .max(snap.high_water_now_ms)
            .max(effective_now);
        let mut bots = Vec::with_capacity(snap.bots.len());
        let mut live_bot_ids = BTreeSet::new();
        for b in snap.bots {
            live_bot_ids.insert(b.bot_id.clone());
            let meta = guard.bot_meta.get(&b.bot_id);
            let created_at_ms = *guard
                .bot_created_at_ms
                .entry(b.bot_id.clone())
                .or_insert(effective_now);
            let (status, availability, availability_reason, retry_after_ms) =
                encode_availability(&b.availability, b.removed);
            bots.push(ExternalPairedBotRow {
                bot_id: b.bot_id,
                display_name: b.display_name,
                role: b.role,
                avatar: b.avatar,
                color: b.color,
                provider_id: meta
                    .map(|m| m.provider_id.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| EXTERNAL_PAIRED_BOT_DEFAULT_PROVIDER_ID.to_owned()),
                endpoint_url: meta.and_then(|m| m.endpoint_url.clone()),
                allowed_room_ids: b.allowed_room_ids,
                pairing_epoch: b.pairing_epoch,
                status: status.to_owned(),
                availability: availability.to_owned(),
                availability_reason,
                retry_after_ms,
                revoked_at_ms: b.revoked_at_ms,
                created_at_ms,
                updated_at_ms: effective_now.max(created_at_ms),
            });
        }
        let mut codes = Vec::with_capacity(snap.codes.len());
        let mut live_code_hashes = BTreeSet::new();
        for c in snap.codes {
            let code_hash = hex_encode(&c.code_hash);
            live_code_hashes.insert(code_hash.clone());
            let code_id = guard
                .code_ids
                .entry(code_hash.clone())
                .or_insert_with(|| format!("code-{}", &code_hash[..16]))
                .clone();
            codes.push(ExternalPairedBotCodeRow {
                code_hash,
                code_id,
                grant_type: c.grant_type.as_str().to_owned(),
                target_bot_id: c.target_bot_id,
                code_challenge_s256: c.code_challenge_s256,
                allowed_room_ids: c.allowed_room_ids,
                issued_at_ms: c.issued_at_ms,
                expires_at_ms: c.expires_at_ms,
                attempts: c.attempts,
                consumed: c.consumed,
            });
        }
        let mut tokens = Vec::with_capacity(snap.access_tokens.len() + snap.refresh_tokens.len());
        let mut live_token_hashes = BTreeSet::new();
        for t in snap.access_tokens {
            let token_hash = hex_encode(&t.token_hash);
            live_token_hashes.insert(token_hash.clone());
            let created_at_ms = *guard
                .token_created_at_ms
                .entry(token_hash.clone())
                .or_insert(effective_now);
            tokens.push(ExternalPairedBotTokenRow {
                token_hash,
                token_kind: EXTERNAL_PAIRED_BOT_TOKEN_ACCESS.to_owned(),
                bot_id: t.bot_id,
                pairing_epoch: t.pairing_epoch,
                token_family_id: t.token_family_id,
                expires_at_ms: t.expires_at_ms,
                consumed: false,
                revoked: t.revoked,
                created_at_ms,
            });
        }
        for t in snap.refresh_tokens {
            let token_hash = hex_encode(&t.token_hash);
            live_token_hashes.insert(token_hash.clone());
            let created_at_ms = *guard
                .token_created_at_ms
                .entry(token_hash.clone())
                .or_insert(effective_now);
            tokens.push(ExternalPairedBotTokenRow {
                token_hash,
                token_kind: EXTERNAL_PAIRED_BOT_TOKEN_REFRESH.to_owned(),
                bot_id: t.bot_id,
                pairing_epoch: t.pairing_epoch,
                token_family_id: t.token_family_id,
                expires_at_ms: t.expires_at_ms,
                consumed: t.consumed,
                revoked: t.revoked,
                created_at_ms,
            });
        }
        guard.code_ids.retain(|k, _| live_code_hashes.contains(k));
        guard
            .token_created_at_ms
            .retain(|k, _| live_token_hashes.contains(k));
        guard.bot_meta.retain(|k, _| live_bot_ids.contains(k));
        guard
            .bot_created_at_ms
            .retain(|k, _| live_bot_ids.contains(k));
        Ok(ExternalPairedBotSnapshot {
            version: guard.loaded_version,
            bots,
            codes,
            tokens,
        })
    }

    fn persist_snapshot_or_clear_cache(
        guard: &mut ExternalPairedBotState,
        db: &DeskDb,
        now_ms: u64,
    ) -> Result<(), PairedBotError> {
        let expected_version = guard.loaded_version;
        let snap = match Self::export_db_snapshot_locked(guard, now_ms) {
            Ok(snap) => snap,
            Err(err) => {
                guard.clear_cache();
                return Err(err);
            }
        };
        if db
            .persist_external_paired_bot_snapshot(&snap, expected_version)
            .is_err()
        {
            guard.clear_cache();
            return Err(PairedBotError::InternalState);
        }
        guard.loaded_version = expected_version
            .checked_add(1)
            .ok_or(PairedBotError::CounterExhausted)?;
        Ok(())
    }

    pub fn list_bots(&self, db: &DeskDb) -> Result<Vec<Value>, PairedBotError> {
        self.list_bots_at(db, current_epoch_ms())
    }

    pub fn list_bots_at(&self, db: &DeskDb, now_ms: u64) -> Result<Vec<Value>, PairedBotError> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if !guard.config.enabled {
            return Err(PairedBotError::FeatureDisabled);
        }
        Self::ensure_hydrated_locked(&mut guard, db, now_ms)?;
        let rows = db
            .list_external_paired_bots()
            .map_err(|_| PairedBotError::InternalState)?;
        let reg = guard
            .registry
            .as_ref()
            .ok_or(PairedBotError::InternalState)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(format_bot_row_json(reg, &row, now_ms));
        }
        Ok(out)
    }

    pub fn issue_code(
        &self,
        db: &DeskDb,
        allowed_room_ids: Vec<String>,
        target_bot_id: Option<String>,
        code_challenge_s256: Option<String>,
        ttl_ms: Option<u64>,
        now_ms: u64,
    ) -> Result<IssuedPairingCode, PairedBotError> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if !guard.config.enabled {
            return Err(PairedBotError::FeatureDisabled);
        }
        Self::ensure_hydrated_locked(&mut guard, db, now_ms)?;
        let reg = guard
            .registry
            .as_mut()
            .ok_or(PairedBotError::InternalState)?;
        let issued = match (target_bot_id, code_challenge_s256) {
            (Some(bot_id), Some(challenge)) => reg.issue_reconnect_authorization_code(
                bot_id,
                challenge,
                allowed_room_ids,
                ttl_ms,
                now_ms,
            )?,
            (Some(bot_id), None) => {
                reg.issue_reconnect_code(bot_id, allowed_room_ids, ttl_ms, now_ms)?
            }
            (None, Some(challenge)) => {
                reg.issue_authorization_code(challenge, allowed_room_ids, ttl_ms, now_ms)?
            }
            (None, None) => reg.issue_pairing_code(allowed_room_ids, ttl_ms, now_ms)?,
        };
        let code_hash_hex = hex_encode(&PairedBotRegistry::code_hash_for(issued.code.expose()));
        guard.code_ids.insert(code_hash_hex, issued.code_id.clone());
        Self::persist_snapshot_or_clear_cache(&mut guard, db, now_ms)?;
        Ok(issued)
    }

    pub fn pair_bot(
        &self,
        db: &DeskDb,
        req: &PairedBotPairingRequest,
        provider_id: Option<String>,
        endpoint_url: Option<String>,
        now_ms: u64,
    ) -> Result<PairedBotTokenPair, PairedBotError> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if !guard.config.enabled {
            return Err(PairedBotError::FeatureDisabled);
        }
        Self::ensure_hydrated_locked(&mut guard, db, now_ms)?;
        let reg = guard
            .registry
            .as_ref()
            .ok_or(PairedBotError::InternalState)?;
        let clean_provider = validate_provider_id(reg, provider_id.as_deref())?;
        let clean_endpoint = validate_endpoint_url(reg, endpoint_url.as_deref())?;
        let result = {
            let reg_mut = guard
                .registry
                .as_mut()
                .ok_or(PairedBotError::InternalState)?;
            reg_mut.exchange_pairing_code(req, now_ms)
        };
        if result.is_ok() {
            guard.bot_meta.insert(
                req.bot_id.clone(),
                PendingBotMeta {
                    provider_id: clean_provider,
                    endpoint_url: clean_endpoint,
                },
            );
            guard
                .bot_created_at_ms
                .entry(req.bot_id.clone())
                .or_insert(now_ms);
        }
        Self::persist_snapshot_or_clear_cache(&mut guard, db, now_ms)?;
        result
    }

    pub fn refresh_token(
        &self,
        db: &DeskDb,
        bot_id: &str,
        refresh_token: &str,
        now_ms: u64,
    ) -> Result<PairedBotTokenPair, PairedBotError> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if !guard.config.enabled {
            return Err(PairedBotError::FeatureDisabled);
        }
        Self::ensure_hydrated_locked(&mut guard, db, now_ms)?;
        let result = {
            let reg_mut = guard
                .registry
                .as_mut()
                .ok_or(PairedBotError::InternalState)?;
            reg_mut.refresh_token(bot_id, refresh_token, now_ms)
        };
        Self::persist_snapshot_or_clear_cache(&mut guard, db, now_ms)?;
        result
    }

    pub fn revoke_bot(
        &self,
        db: &DeskDb,
        bot_id: &str,
        now_ms: u64,
    ) -> Result<Value, PairedBotError> {
        validate_paired_bot_id(bot_id)?;
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if !guard.config.enabled {
            return Err(PairedBotError::FeatureDisabled);
        }
        Self::ensure_hydrated_locked(&mut guard, db, now_ms)?;
        let effective_now = now_ms.max(guard.high_water_now_ms);
        let entry = {
            let reg_mut = guard
                .registry
                .as_mut()
                .ok_or(PairedBotError::InternalState)?;
            reg_mut.revoke_paired_bot_at(bot_id, effective_now)?
        };
        guard.high_water_now_ms = effective_now;
        Self::persist_snapshot_or_clear_cache(&mut guard, db, effective_now)?;
        let reg = guard
            .registry
            .as_ref()
            .ok_or(PairedBotError::InternalState)?;
        let row = db
            .get_external_paired_bot(bot_id)
            .map_err(|_| PairedBotError::InternalState)?;
        match row {
            Some(row) => Ok(format_bot_row_json(reg, &row, effective_now)),
            None => Ok(format_roster_entry_json(reg, &entry, effective_now)),
        }
    }

    pub fn update_availability(
        &self,
        db: &DeskDb,
        bot_id: &str,
        availability: PairedBotAvailability,
        now_ms: u64,
    ) -> Result<PairedBotRosterEntry, PairedBotError> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if !guard.config.enabled {
            return Err(PairedBotError::FeatureDisabled);
        }
        Self::ensure_hydrated_locked(&mut guard, db, now_ms)?;
        let effective_now = now_ms.max(guard.high_water_now_ms);
        let entry = {
            let reg_mut = guard
                .registry
                .as_mut()
                .ok_or(PairedBotError::InternalState)?;
            if availability == PairedBotAvailability::Revoked {
                reg_mut.revoke_paired_bot_at(bot_id, effective_now)?
            } else {
                reg_mut.update_availability(bot_id, availability)?
            }
        };
        guard.high_water_now_ms = effective_now;
        Self::persist_snapshot_or_clear_cache(&mut guard, db, effective_now)?;
        Ok(entry)
    }

    pub fn check_public_text(
        &self,
        text: &str,
        active_access_token: Option<&str>,
    ) -> Result<(), PairedBotError> {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(reg) = guard.registry.as_ref() {
            reg.check_public_text(text, active_access_token)
        } else if PairedBotRegistry::contains_loopback(text)
            || PairedBotRegistry::contains_secret_prefix(text)
            || active_access_token.is_some_and(|tok| !tok.is_empty() && text.contains(tok))
        {
            Err(PairedBotError::SecretLeakDetected)
        } else {
            Ok(())
        }
    }

    pub fn sanitize_error_message(&self, msg: &str, active_access_token: Option<&str>) -> String {
        match active_access_token {
            Some(tok) => self.sanitize_error_message_many(msg, &[tok]),
            None => self.sanitize_error_message_many(msg, &[]),
        }
    }

    pub fn sanitize_error_message_many(&self, msg: &str, sensitives: &[&str]) -> String {
        if PairedBotRegistry::contains_loopback(msg)
            || PairedBotRegistry::contains_secret_prefix(msg)
            || sensitives
                .iter()
                .any(|secret| !secret.is_empty() && msg.contains(secret))
        {
            return "redacted sensitive paired bot error".to_owned();
        }
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(reg) = guard.registry.as_ref() {
            if reg.check_public_text(msg, None).is_err() {
                "redacted sensitive paired bot error".to_owned()
            } else {
                msg.to_owned()
            }
        } else {
            msg.to_owned()
        }
    }

    pub fn dispatch_turn<T: PairedBotTransport, F: FnMut() -> u64>(
        &self,
        db: Option<&DeskDb>,
        transport: &mut T,
        input: &PairedBotBridgeInput,
        mut now_ms_fn: F,
    ) -> PairedBotTurnOutcome {
        let (request, dispatched_token_hash) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if !guard.config.enabled {
                return make_skip_outcome(
                    input.scope,
                    PairedBotFaultReason::FeatureDisabled,
                    None,
                    "외부 연결 봇 기능이 꺼져 있어요.",
                );
            }
            let now_start = now_ms_fn();
            if let Some(db) = db
                && Self::ensure_hydrated_locked(&mut guard, db, now_start).is_err()
            {
                return make_skip_outcome(
                    input.scope,
                    PairedBotFaultReason::TransportError,
                    None,
                    "외부 연결 봇 상태를 불러오지 못했어요.",
                );
            }
            let active_token = Some(input.access_token.as_str());
            {
                let Some(reg) = guard.registry.as_ref() else {
                    return make_skip_outcome(
                        input.scope,
                        PairedBotFaultReason::TransportError,
                        None,
                        "외부 연결 봇 저장소가 준비되지 않았어요.",
                    );
                };
                if reg.check_public_text(&input.room_id, active_token).is_err()
                    || reg.check_public_text(&input.bot_id, active_token).is_err()
                    || reg.check_public_text(&input.turn_id, active_token).is_err()
                    || input.allowed_messages.iter().any(|m| {
                        reg.check_public_text(&m.text, active_token).is_err()
                            || reg.check_public_text(&m.sender_id, active_token).is_err()
                            || reg.check_public_text(&m.message_id, active_token).is_err()
                    })
                {
                    return make_skip_outcome(
                        input.scope,
                        PairedBotFaultReason::SecretLeakDetected,
                        None,
                        "보안상 허용되지 않은 주소나 인증 정보가 포함되어 요청을 차단했어요.",
                    );
                }
            }
            let request = {
                let Some(reg) = guard.registry.as_mut() else {
                    return make_skip_outcome(
                        input.scope,
                        PairedBotFaultReason::TransportError,
                        None,
                        "외부 연결 봇 저장소가 준비되지 않았어요.",
                    );
                };
                match reg.prepare_turn_request(
                    &input.bot_id,
                    input.turn_id.clone(),
                    input.room_id.clone(),
                    input.allowed_messages.clone(),
                    now_start,
                ) {
                    Ok(req) => req,
                    Err(err) => {
                        return map_error_to_skip(input.scope, &err, now_start);
                    }
                }
            };
            if let Some(expected_epoch) = input.expected_pairing_epoch
                && request.pairing_epoch != expected_epoch
            {
                return make_skip_outcome(
                    input.scope,
                    PairedBotFaultReason::StalePairingEpoch,
                    None,
                    "연결 세대가 변경되어 이전 요청을 중단했어요.",
                );
            }
            let Some(reg) = guard.registry.as_mut() else {
                return make_skip_outcome(
                    input.scope,
                    PairedBotFaultReason::TransportError,
                    None,
                    "외부 연결 봇 저장소가 준비되지 않았어요.",
                );
            };
            if let Err(err) = reg.preflight_turn_dispatch(&input.access_token, &request, now_start)
            {
                return map_error_to_skip(input.scope, &err, now_start);
            }
            let dispatched_token_hash =
                PairedBotRegistry::access_token_hash_for(&input.access_token);
            (request, dispatched_token_hash)
        };

        let send_result = transport.send_turn(&request);

        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if !guard.config.enabled {
            return make_skip_outcome(
                input.scope,
                PairedBotFaultReason::FeatureDisabled,
                None,
                "외부 연결 봇 기능이 꺼져 있어요.",
            );
        }
        let now_end = now_ms_fn();
        if let Some(db) = db
            && Self::ensure_hydrated_locked(&mut guard, db, now_end).is_err()
        {
            return make_skip_outcome(
                input.scope,
                PairedBotFaultReason::TransportError,
                None,
                "외부 연결 봇 상태를 불러오지 못했어요.",
            );
        }
        match send_result {
            Ok(resp) => {
                if let Some(entry) = guard
                    .registry
                    .as_ref()
                    .and_then(|reg| reg.get_roster_entry(&input.bot_id))
                {
                    if entry.removed {
                        return make_skip_outcome(
                            input.scope,
                            PairedBotFaultReason::Revoked,
                            None,
                            "외부 봇 연결이 해제됐어요.",
                        );
                    }
                    if entry.pairing_epoch != request.pairing_epoch {
                        return make_skip_outcome(
                            input.scope,
                            PairedBotFaultReason::StalePairingEpoch,
                            None,
                            "연결 세대가 변경되어 이전 요청을 중단했어요.",
                        );
                    }
                }
                let Some(reg) = guard.registry.as_mut() else {
                    return make_skip_outcome(
                        input.scope,
                        PairedBotFaultReason::TransportError,
                        None,
                        "외부 연결 봇 저장소가 준비되지 않았어요.",
                    );
                };
                if let Err(err) =
                    reg.validate_turn_response(&request, &input.access_token, &resp, now_end)
                {
                    return map_error_to_skip(input.scope, &err, now_end);
                }
                let usage = resp.usage.map(|mut u| {
                    u.trust = PairedBotUsageTrust::Unverified;
                    u
                });
                PairedBotTurnOutcome::Executed {
                    executed: true,
                    bot_id: resp.bot_id,
                    room_id: resp.room_id,
                    turn_id: resp.turn_id,
                    pairing_epoch: resp.pairing_epoch,
                    write_mode: PairedBotWriteMode::ReadOnly,
                    tool_policy: PairedBotToolPolicy::NoTools,
                    no_host_access: true,
                    text: resp.text,
                    model: resp.model,
                    usage,
                    handoff_bot_id: resp.handoff_bot_id,
                }
            }
            Err(err) => {
                if let PairedBotError::BotUnavailable(avail) = &err
                    && !matches!(avail, PairedBotAvailability::Ready)
                {
                    let same_active_turn = guard.registry.as_ref().is_some_and(|reg| {
                        reg.is_access_token_hash_active(
                            &input.bot_id,
                            request.pairing_epoch,
                            &dispatched_token_hash,
                            now_end,
                        )
                    });
                    if same_active_turn {
                        let effective_now = now_end.max(guard.high_water_now_ms);
                        if let PairedBotAvailability::SubscriptionSuspended { reason } = avail
                            && (PairedBotRegistry::contains_loopback(reason)
                                || PairedBotRegistry::contains_secret_prefix(reason)
                                || reason.contains(&input.access_token))
                        {
                            return make_skip_outcome(
                                input.scope,
                                PairedBotFaultReason::SecretLeakDetected,
                                None,
                                "보안상 허용되지 않은 주소나 인증 정보가 포함되어 차단했어요.",
                            );
                        }
                        let update_res = {
                            let Some(reg) = guard.registry.as_mut() else {
                                return make_skip_outcome(
                                    input.scope,
                                    PairedBotFaultReason::TransportError,
                                    None,
                                    "외부 연결 봇 저장소가 준비되지 않았어요.",
                                );
                            };
                            if matches!(avail, PairedBotAvailability::Revoked) {
                                reg.revoke_paired_bot_at(&input.bot_id, effective_now)
                            } else {
                                reg.update_availability(&input.bot_id, avail.clone())
                            }
                        };
                        if let Err(update_err) = update_res {
                            return map_error_to_skip(input.scope, &update_err, effective_now);
                        }
                        guard.high_water_now_ms = effective_now;
                        if let Some(db) = db
                            && let Err(persist_err) =
                                Self::persist_snapshot_or_clear_cache(&mut guard, db, effective_now)
                        {
                            return map_error_to_skip(input.scope, &persist_err, effective_now);
                        }
                    } else if let Some(entry) = guard
                        .registry
                        .as_ref()
                        .and_then(|reg| reg.get_roster_entry(&input.bot_id))
                    {
                        if entry.removed {
                            return make_skip_outcome(
                                input.scope,
                                PairedBotFaultReason::Revoked,
                                None,
                                "외부 봇 연결이 해제됐어요.",
                            );
                        }
                        if entry.pairing_epoch != request.pairing_epoch {
                            return make_skip_outcome(
                                input.scope,
                                PairedBotFaultReason::StalePairingEpoch,
                                None,
                                "연결 세대가 변경되어 이전 요청을 중단했어요.",
                            );
                        }
                        return make_skip_outcome(
                            input.scope,
                            PairedBotFaultReason::TokenInvalid,
                            None,
                            "외부 봇 인증 토큰이 유효하지 않아요.",
                        );
                    }
                }
                map_error_to_skip(input.scope, &err, now_end)
            }
        }
    }
}

fn hydrate_state_from_snapshot(
    guard: &mut ExternalPairedBotState,
    config: PairedBotConfig,
    db_snap: ExternalPairedBotSnapshot,
) -> Result<(), PairedBotError> {
    let mut code_ids = BTreeMap::new();
    let mut bot_meta = BTreeMap::new();
    let mut bot_created_at_ms = BTreeMap::new();
    let mut token_created_at_ms = BTreeMap::new();
    let mut high_water_now_ms = guard.high_water_now_ms;

    let mut codes = Vec::with_capacity(db_snap.codes.len());
    for c in db_snap.codes {
        let code_hash = hex_decode_32(&c.code_hash)?;
        let grant_type = parse_grant_type(&c.grant_type)?;
        high_water_now_ms = high_water_now_ms.max(c.issued_at_ms);
        code_ids.insert(c.code_hash, c.code_id);
        codes.push(StoredPairingCodeSnapshot {
            code_hash,
            grant_type,
            target_bot_id: c.target_bot_id,
            code_challenge_s256: c.code_challenge_s256,
            allowed_room_ids: c.allowed_room_ids,
            issued_at_ms: c.issued_at_ms,
            expires_at_ms: c.expires_at_ms,
            attempts: c.attempts,
            consumed: c.consumed,
        });
    }

    let mut bots = Vec::with_capacity(db_snap.bots.len());
    for b in db_snap.bots {
        high_water_now_ms = high_water_now_ms.max(b.updated_at_ms);
        if let Some(rev) = b.revoked_at_ms {
            high_water_now_ms = high_water_now_ms.max(rev);
        }
        bot_created_at_ms.insert(b.bot_id.clone(), b.created_at_ms);
        bot_meta.insert(
            b.bot_id.clone(),
            PendingBotMeta {
                provider_id: b.provider_id,
                endpoint_url: b.endpoint_url,
            },
        );
        let removed = b.status == EXTERNAL_PAIRED_BOT_STATUS_REVOKED || b.availability == "revoked";
        let availability = decode_availability(
            &b.availability,
            b.availability_reason.as_deref(),
            b.retry_after_ms,
            removed,
        )?;
        bots.push(PairedBotRecordSnapshot {
            bot_id: b.bot_id,
            display_name: b.display_name,
            role: b.role,
            avatar: b.avatar,
            color: b.color,
            removed,
            revoked_at_ms: b.revoked_at_ms,
            availability,
            pairing_epoch: b.pairing_epoch,
            write_mode: PairedBotWriteMode::ReadOnly,
            tool_policy: PairedBotToolPolicy::NoTools,
            allowed_room_ids: b.allowed_room_ids,
        });
    }

    let mut access_tokens = Vec::new();
    let mut refresh_tokens = Vec::new();
    for t in db_snap.tokens {
        let token_hash = hex_decode_32(&t.token_hash)?;
        high_water_now_ms = high_water_now_ms.max(t.created_at_ms);
        token_created_at_ms.insert(t.token_hash, t.created_at_ms);
        let entry = StoredTokenSnapshot {
            token_hash,
            bot_id: t.bot_id,
            pairing_epoch: t.pairing_epoch,
            token_family_id: t.token_family_id,
            expires_at_ms: t.expires_at_ms,
            consumed: t.consumed,
            revoked: t.revoked,
        };
        match t.token_kind.as_str() {
            EXTERNAL_PAIRED_BOT_TOKEN_ACCESS => access_tokens.push(entry),
            EXTERNAL_PAIRED_BOT_TOKEN_REFRESH => refresh_tokens.push(entry),
            _ => return Err(PairedBotError::InternalState),
        }
    }

    let registry = PairedBotRegistry::restore_snapshot(
        config,
        PairedBotRegistrySnapshot {
            high_water_now_ms,
            codes,
            bots,
            access_tokens,
            refresh_tokens,
        },
    )?;
    guard.loaded_version = db_snap.version;
    guard.high_water_now_ms = high_water_now_ms;
    guard.code_ids = code_ids;
    guard.bot_meta = bot_meta;
    guard.bot_created_at_ms = bot_created_at_ms;
    guard.token_created_at_ms = token_created_at_ms;
    guard.registry = Some(registry);
    Ok(())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(10 + b - b'a'),
        b'A'..=b'F' => Some(10 + b - b'A'),
        _ => None,
    }
}

fn hex_decode_32(raw: &str) -> Result<[u8; 32], PairedBotError> {
    let bytes = raw.as_bytes();
    if bytes.len() != 64 {
        return Err(PairedBotError::InternalState);
    }
    let mut out = [0u8; 32];
    let (chunks, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return Err(PairedBotError::InternalState);
    }
    for (idx, chunk) in chunks.iter().enumerate() {
        let hi = hex_nibble(chunk[0]).ok_or(PairedBotError::InternalState)?;
        let lo = hex_nibble(chunk[1]).ok_or(PairedBotError::InternalState)?;
        out[idx] = (hi << 4) | lo;
    }
    Ok(out)
}

fn parse_grant_type(raw: &str) -> Result<PairedBotGrantType, PairedBotError> {
    match raw {
        "urn:nara:bot-pairing" => Ok(PairedBotGrantType::Pairing),
        "authorization_code" => Ok(PairedBotGrantType::AuthorizationCode),
        _ => Err(PairedBotError::InternalState),
    }
}

fn encode_availability(
    availability: &PairedBotAvailability,
    removed: bool,
) -> (&'static str, &'static str, Option<String>, Option<u64>) {
    if removed {
        return (EXTERNAL_PAIRED_BOT_STATUS_REVOKED, "revoked", None, None);
    }
    match availability {
        PairedBotAvailability::Ready => (EXTERNAL_PAIRED_BOT_STATUS_ACTIVE, "ready", None, None),
        PairedBotAvailability::QuotaCooldown { resets_at_ms } => (
            EXTERNAL_PAIRED_BOT_STATUS_ACTIVE,
            "quota_cooldown",
            None,
            *resets_at_ms,
        ),
        PairedBotAvailability::SubscriptionSuspended { reason } => (
            EXTERNAL_PAIRED_BOT_STATUS_ACTIVE,
            "subscription_suspended",
            Some(reason.clone()),
            None,
        ),
        PairedBotAvailability::AuthExpired => (
            EXTERNAL_PAIRED_BOT_STATUS_ACTIVE,
            "auth_expired",
            None,
            None,
        ),
        PairedBotAvailability::Revoked => {
            (EXTERNAL_PAIRED_BOT_STATUS_REVOKED, "revoked", None, None)
        }
    }
}

fn decode_availability(
    raw: &str,
    reason: Option<&str>,
    retry_after_ms: Option<u64>,
    removed: bool,
) -> Result<PairedBotAvailability, PairedBotError> {
    if removed {
        return Ok(PairedBotAvailability::Revoked);
    }
    match raw {
        "ready" => Ok(PairedBotAvailability::Ready),
        "quota_cooldown" => Ok(PairedBotAvailability::QuotaCooldown {
            resets_at_ms: retry_after_ms,
        }),
        "subscription_suspended" => Ok(PairedBotAvailability::SubscriptionSuspended {
            reason: reason.unwrap_or("subscription_suspended").to_owned(),
        }),
        "auth_expired" => Ok(PairedBotAvailability::AuthExpired),
        "revoked" => Ok(PairedBotAvailability::Revoked),
        _ => Err(PairedBotError::InternalState),
    }
}

fn status_label_ko(availability: &str) -> &'static str {
    match availability {
        "ready" => "연결됨",
        "quota_cooldown" => "사용 한도에 도달했어요.",
        "subscription_suspended" => "이 계정에서 사용할 수 있는 이용권이 없어요.",
        "auth_expired" => "로그인이 만료됐어요.",
        "revoked" => "외부 봇 연결이 해제됐어요.",
        _ => "상태를 확인할 수 없어요.",
    }
}

fn security_locks_json() -> Value {
    json!({
        "readOnly": true,
        "noTools": true,
        "noHostAccess": true,
        "writeMode": PAIRED_BOT_WRITE_MODE_READ_ONLY,
        "toolPolicy": PAIRED_BOT_TOOL_POLICY_NO_TOOLS,
        "hostAccess": "no_host_access",
    })
}

fn format_bot_row_json(reg: &PairedBotRegistry, row: &ExternalPairedBotRow, now_ms: u64) -> Value {
    let availability_obj = match row.availability.as_str() {
        "quota_cooldown" => json!({
            "status": "quota_cooldown",
            "resetsAtMs": row.retry_after_ms,
        }),
        "subscription_suspended" => json!({
            "status": "subscription_suspended",
            "reason": row
                .availability_reason
                .as_deref()
                .map(|r| reg.sanitize_public_error_message(r, None))
                .unwrap_or_else(|| "subscription_suspended".to_owned()),
        }),
        other => json!({ "status": other }),
    };
    let safe_endpoint = row
        .endpoint_url
        .as_deref()
        .filter(|url| reg.check_public_text(url, None).is_ok());
    let removed = row.status == EXTERNAL_PAIRED_BOT_STATUS_REVOKED || row.availability == "revoked";
    let retry_after_ms = row.retry_after_ms.map(|ts| ts.saturating_sub(now_ms));
    json!({
        "botId": row.bot_id,
        "displayName": reg.sanitize_public_error_message(&row.display_name, None),
        "role": reg.sanitize_public_error_message(&row.role, None),
        "avatar": row.avatar,
        "color": row.color,
        "providerId": row.provider_id,
        "endpointUrl": safe_endpoint,
        "allowedRoomIds": row.allowed_room_ids,
        "pairingEpoch": row.pairing_epoch,
        "status": row.status,
        "removed": removed,
        "availability": availability_obj,
        "statusCode": row.availability,
        "statusLabelKo": status_label_ko(&row.availability),
        "retryAfterMs": retry_after_ms,
        "resetsAtMs": row.retry_after_ms,
        "revokedAtMs": row.revoked_at_ms,
        "createdAtMs": row.created_at_ms,
        "updatedAtMs": row.updated_at_ms,
        "writeMode": PAIRED_BOT_WRITE_MODE_READ_ONLY,
        "toolPolicy": PAIRED_BOT_TOOL_POLICY_NO_TOOLS,
        "hostAccess": "no_host_access",
        "securityLocks": security_locks_json(),
    })
}

fn format_roster_entry_json(
    reg: &PairedBotRegistry,
    entry: &PairedBotRosterEntry,
    now_ms: u64,
) -> Value {
    let (status, availability, reason, resets_at_ms) =
        encode_availability(&entry.availability, entry.removed);
    let availability_obj = match availability {
        "quota_cooldown" => json!({ "status": "quota_cooldown", "resetsAtMs": resets_at_ms }),
        "subscription_suspended" => json!({
            "status": "subscription_suspended",
            "reason": reason
                .as_deref()
                .map(|r| reg.sanitize_public_error_message(r, None))
                .unwrap_or_else(|| "subscription_suspended".to_owned()),
        }),
        other => json!({ "status": other }),
    };
    let retry_after_ms = resets_at_ms.map(|ts| ts.saturating_sub(now_ms));
    json!({
        "botId": entry.bot_id,
        "displayName": reg.sanitize_public_error_message(&entry.display_name, None),
        "role": reg.sanitize_public_error_message(&entry.role, None),
        "avatar": entry.avatar,
        "color": entry.color,
        "providerId": EXTERNAL_PAIRED_BOT_DEFAULT_PROVIDER_ID,
        "endpointUrl": Value::Null,
        "allowedRoomIds": entry.allowed_room_ids,
        "pairingEpoch": entry.pairing_epoch,
        "status": status,
        "removed": entry.removed,
        "availability": availability_obj,
        "statusCode": availability,
        "statusLabelKo": status_label_ko(availability),
        "retryAfterMs": retry_after_ms,
        "resetsAtMs": resets_at_ms,
        "revokedAtMs": entry.removed.then_some(now_ms),
        "writeMode": PAIRED_BOT_WRITE_MODE_READ_ONLY,
        "toolPolicy": PAIRED_BOT_TOOL_POLICY_NO_TOOLS,
        "hostAccess": "no_host_access",
        "securityLocks": security_locks_json(),
    })
}

fn validate_provider_id(
    reg: &PairedBotRegistry,
    raw: Option<&str>,
) -> Result<String, PairedBotError> {
    let Some(raw) = raw else {
        return Ok(EXTERNAL_PAIRED_BOT_DEFAULT_PROVIDER_ID.to_owned());
    };
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_PROVIDER_ID_LEN
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    {
        return Err(PairedBotError::InvalidConfig("provider_id"));
    }
    reg.check_public_text(trimmed, None)?;
    Ok(trimmed.to_owned())
}

fn validate_endpoint_url(
    reg: &PairedBotRegistry,
    raw: Option<&str>,
) -> Result<Option<String>, PairedBotError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_ENDPOINT_URL_LEN
        || trimmed.chars().any(char::is_control)
    {
        return Err(PairedBotError::InvalidConfig("endpoint_url"));
    }
    reg.check_public_text(trimmed, None)?;
    let parsed = Url::parse(trimmed).map_err(|_| PairedBotError::InvalidConfig("endpoint_url"))?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(PairedBotError::InvalidConfig("endpoint_url"));
    }
    let Some(host) = parsed.host_str() else {
        return Err(PairedBotError::InvalidConfig("endpoint_url"));
    };
    if PairedBotRegistry::contains_loopback(host) {
        return Err(PairedBotError::SecretLeakDetected);
    }
    Ok(Some(trimmed.to_owned()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairedBotChatScope {
    Direct,
    GroupRoom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairedBotFaultReason {
    FeatureDisabled,
    RateLimited,
    SubscriptionSuspended,
    AuthExpired,
    Revoked,
    StalePairingEpoch,
    RoomNotAllowed,
    PolicyViolation,
    SecretLeakDetected,
    TokenInvalid,
    TokenExpired,
    BotNotFound,
    TransportError,
}

impl PairedBotFaultReason {
    pub const fn as_outcome_code(self) -> &'static str {
        match self {
            Self::FeatureDisabled => "feature_disabled",
            Self::RateLimited => "skipped_quota",
            Self::SubscriptionSuspended => "skipped_subscription",
            Self::AuthExpired => "skipped_auth",
            Self::Revoked => "skipped_revoked",
            Self::StalePairingEpoch => "stale_pairing_epoch",
            Self::RoomNotAllowed => "room_not_allowed",
            Self::PolicyViolation => "policy_violation",
            Self::SecretLeakDetected => "secret_leak_detected",
            Self::TokenInvalid => "token_invalid",
            Self::TokenExpired => "skipped_auth",
            Self::BotNotFound => "bot_not_found",
            Self::TransportError => "failed",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct PairedBotBridgeInput {
    pub bot_id: String,
    pub turn_id: String,
    pub room_id: String,
    pub scope: PairedBotChatScope,
    pub access_token: String,
    pub allowed_messages: Vec<PairedBotMessage>,
    pub expected_pairing_epoch: Option<u64>,
}

impl fmt::Debug for PairedBotBridgeInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairedBotBridgeInput")
            .field("bot_id", &self.bot_id)
            .field("turn_id", &self.turn_id)
            .field("room_id", &self.room_id)
            .field("scope", &self.scope)
            .field("access_token", &"[REDACTED]")
            .field("allowed_messages_len", &self.allowed_messages.len())
            .field("expected_pairing_epoch", &self.expected_pairing_epoch)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairedBotTurnOutcome {
    Executed {
        executed: bool,
        bot_id: String,
        room_id: String,
        turn_id: String,
        pairing_epoch: u64,
        write_mode: PairedBotWriteMode,
        tool_policy: PairedBotToolPolicy,
        no_host_access: bool,
        text: String,
        model: Option<String>,
        usage: Option<PairedBotUsageReport>,
        handoff_bot_id: Option<String>,
    },
    Skipped {
        executed: bool,
        scope: PairedBotChatScope,
        reason: PairedBotFaultReason,
        outcome_code: &'static str,
        message_ko: &'static str,
        retry_after_ms: Option<u64>,
        auto_fallback: bool,
        stop_conversation: bool,
    },
}

fn make_skip_outcome(
    scope: PairedBotChatScope,
    reason: PairedBotFaultReason,
    retry_after_ms: Option<u64>,
    message_ko: &'static str,
) -> PairedBotTurnOutcome {
    PairedBotTurnOutcome::Skipped {
        executed: false,
        scope,
        reason,
        outcome_code: reason.as_outcome_code(),
        message_ko,
        retry_after_ms,
        auto_fallback: false,
        stop_conversation: matches!(scope, PairedBotChatScope::Direct),
    }
}

fn map_error_to_skip(
    scope: PairedBotChatScope,
    err: &PairedBotError,
    now_ms: u64,
) -> PairedBotTurnOutcome {
    match err {
        PairedBotError::FeatureDisabled => make_skip_outcome(
            scope,
            PairedBotFaultReason::FeatureDisabled,
            None,
            "외부 연결 봇 기능이 꺼져 있어요.",
        ),
        PairedBotError::BotUnavailable(PairedBotAvailability::QuotaCooldown { resets_at_ms }) => {
            let retry_after_ms = resets_at_ms.map(|ts| ts.saturating_sub(now_ms));
            make_skip_outcome(
                scope,
                PairedBotFaultReason::RateLimited,
                retry_after_ms,
                "사용 한도에 도달했어요.",
            )
        }
        PairedBotError::BotUnavailable(PairedBotAvailability::SubscriptionSuspended { .. }) => {
            make_skip_outcome(
                scope,
                PairedBotFaultReason::SubscriptionSuspended,
                None,
                "이 계정에서 사용할 수 있는 이용권이 없어요.",
            )
        }
        PairedBotError::BotUnavailable(PairedBotAvailability::AuthExpired) => make_skip_outcome(
            scope,
            PairedBotFaultReason::AuthExpired,
            None,
            "로그인이 만료됐어요.",
        ),
        PairedBotError::BotUnavailable(PairedBotAvailability::Revoked)
        | PairedBotError::BotRevoked => make_skip_outcome(
            scope,
            PairedBotFaultReason::Revoked,
            None,
            "외부 봇 연결이 해제됐어요.",
        ),
        PairedBotError::BotUnavailable(PairedBotAvailability::Ready) => make_skip_outcome(
            scope,
            PairedBotFaultReason::TransportError,
            None,
            "외부 봇 응답을 처리하지 못했어요.",
        ),
        PairedBotError::StalePairingEpoch { .. } => make_skip_outcome(
            scope,
            PairedBotFaultReason::StalePairingEpoch,
            None,
            "연결 세대가 변경되어 이전 요청을 중단했어요.",
        ),
        PairedBotError::RoomNotAllowed => make_skip_outcome(
            scope,
            PairedBotFaultReason::RoomNotAllowed,
            None,
            "이 방에는 외부 봇이 참여할 수 없어요.",
        ),
        PairedBotError::WriteModeEscalation
        | PairedBotError::ToolPolicyEscalation
        | PairedBotError::HostAccessEscalation
        | PairedBotError::BotIdMismatch
        | PairedBotError::TurnIdMismatch
        | PairedBotError::Validation(_) => make_skip_outcome(
            scope,
            PairedBotFaultReason::PolicyViolation,
            None,
            "보안 정책을 위반한 응답을 차단했어요.",
        ),
        PairedBotError::SecretLeakDetected => make_skip_outcome(
            scope,
            PairedBotFaultReason::SecretLeakDetected,
            None,
            "보안상 허용되지 않은 주소나 인증 정보가 포함되어 차단했어요.",
        ),
        PairedBotError::TokenExpired => make_skip_outcome(
            scope,
            PairedBotFaultReason::TokenExpired,
            None,
            "로그인이 만료됐어요.",
        ),
        PairedBotError::TokenInvalid | PairedBotError::RefreshTokenReplayed => make_skip_outcome(
            scope,
            PairedBotFaultReason::TokenInvalid,
            None,
            "외부 봇 인증 토큰이 유효하지 않아요.",
        ),
        PairedBotError::BotNotFound => make_skip_outcome(
            scope,
            PairedBotFaultReason::BotNotFound,
            None,
            "연결된 외부 봇을 찾을 수 없어요.",
        ),
        _ => make_skip_outcome(
            scope,
            PairedBotFaultReason::TransportError,
            None,
            "외부 봇 통신에 실패했어요.",
        ),
    }
}

pub struct PairedBotTurnBridge<'a> {
    runtime: &'a ExternalPairedBotRuntime,
    db: Option<&'a DeskDb>,
}

impl<'a> PairedBotTurnBridge<'a> {
    pub fn new(runtime: &'a ExternalPairedBotRuntime, db: Option<&'a DeskDb>) -> Self {
        Self { runtime, db }
    }

    pub fn dispatch<T: PairedBotTransport, F: FnMut() -> u64>(
        &self,
        transport: &mut T,
        input: &PairedBotBridgeInput,
        now_ms_fn: F,
    ) -> PairedBotTurnOutcome {
        dispatch_paired_bot_turn(self.runtime, self.db, transport, input, now_ms_fn)
    }

    pub fn dispatch_group_room<T: PairedBotTransport, F: FnMut() -> u64>(
        &self,
        transport: &mut T,
        inputs: &[PairedBotBridgeInput],
        mut now_ms_fn: F,
    ) -> Vec<PairedBotTurnOutcome> {
        dispatch_group_room_paired_bot_turns(
            self.runtime,
            self.db,
            transport,
            inputs,
            &mut now_ms_fn,
        )
    }
}

pub fn dispatch_paired_bot_turn<T: PairedBotTransport, F: FnMut() -> u64>(
    runtime: &ExternalPairedBotRuntime,
    db: Option<&DeskDb>,
    transport: &mut T,
    input: &PairedBotBridgeInput,
    now_ms_fn: F,
) -> PairedBotTurnOutcome {
    runtime.dispatch_turn(db, transport, input, now_ms_fn)
}

pub fn dispatch_group_room_paired_bot_turns<T: PairedBotTransport, F: FnMut() -> u64>(
    runtime: &ExternalPairedBotRuntime,
    db: Option<&DeskDb>,
    transport: &mut T,
    inputs: &[PairedBotBridgeInput],
    mut now_ms_fn: F,
) -> Vec<PairedBotTurnOutcome> {
    let mut outcomes = Vec::with_capacity(inputs.len());
    for input in inputs {
        let mut group_input = input.clone();
        group_input.scope = PairedBotChatScope::GroupRoom;
        outcomes.push(dispatch_paired_bot_turn(
            runtime,
            db,
            transport,
            &group_input,
            &mut now_ms_fn,
        ));
    }
    outcomes
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IssuePairingCodeBody {
    #[serde(default)]
    allowed_room_ids: Vec<String>,
    #[serde(default)]
    bot_id: Option<String>,
    #[serde(default)]
    code_challenge_s256: Option<String>,
    #[serde(default)]
    ttl_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PairBotBody {
    grant_type: PairedBotGrantType,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    bot_id: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    avatar: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    code_verifier: Option<String>,
    #[serde(default)]
    code_challenge_s256: Option<String>,
    #[serde(default)]
    provider_id: Option<String>,
    #[serde(default)]
    endpoint_url: Option<String>,
}

impl fmt::Debug for PairBotBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairBotBody")
            .field("grant_type", &self.grant_type)
            .field("code", &self.code.as_ref().map(|_| "[REDACTED]"))
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("bot_id", &self.bot_id)
            .field(
                "code_verifier",
                &self.code_verifier.as_ref().map(|_| "[REDACTED]"),
            )
            .field("provider_id", &self.provider_id)
            .field("endpoint_url", &self.endpoint_url)
            .finish()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RefreshTokenBody {
    bot_id: String,
    refresh_token: String,
}

impl fmt::Debug for RefreshTokenBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshTokenBody")
            .field("bot_id", &self.bot_id)
            .field("refresh_token", &"[REDACTED]")
            .finish()
    }
}

fn require_local_owner(ctx: &Batch3Context<'_>) -> Result<(), Box<Response<Full<Bytes>>>> {
    if matches!(ctx.ingress_mode, IngressMode::Local) && ctx.actor.starts_with("desktop_owner:") {
        Ok(())
    } else {
        Err(Box::new(no_store(json_error_opts(
            StatusCode::FORBIDDEN,
            "local_confirmation_required",
            "Local Nara owner session required",
            ctx.csp_host,
            ctx.skip_csp,
        ))))
    }
}

fn no_store(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn paired_bot_error_code(err: &PairedBotError) -> &'static str {
    match err {
        PairedBotError::FeatureDisabled => "feature_disabled",
        PairedBotError::InvalidConfig(_) => "invalid_config",
        PairedBotError::Validation(_) => "validation_failed",
        PairedBotError::BotIdTaken => "bot_id_taken",
        PairedBotError::BotNotFound => "bot_not_found",
        PairedBotError::PairingCodeInvalid => "pairing_code_invalid",
        PairedBotError::PairingCodeExpired => "pairing_code_expired",
        PairedBotError::PairingCodeConsumed => "pairing_code_consumed",
        PairedBotError::TooManyAttempts => "too_many_attempts",
        PairedBotError::PkceInvalid => "pkce_invalid",
        PairedBotError::TokenInvalid => "token_invalid",
        PairedBotError::TokenExpired => "token_expired",
        PairedBotError::RefreshTokenReplayed => "refresh_token_replayed",
        PairedBotError::BotRevoked => "bot_revoked",
        PairedBotError::BotUnavailable(_) => "bot_unavailable",
        PairedBotError::StalePairingEpoch { .. } => "stale_pairing_epoch",
        PairedBotError::BotIdMismatch => "bot_id_mismatch",
        PairedBotError::TurnIdMismatch => "turn_id_mismatch",
        PairedBotError::RoomNotAllowed => "room_not_allowed",
        PairedBotError::WriteModeEscalation => "write_mode_escalation",
        PairedBotError::ToolPolicyEscalation => "tool_policy_escalation",
        PairedBotError::HostAccessEscalation => "host_access_escalation",
        PairedBotError::SecretLeakDetected => "secret_leak_detected",
        PairedBotError::CacheFull => "cache_full",
        PairedBotError::RngFailed => "rng_failed",
        PairedBotError::CounterExhausted => "counter_exhausted",
        PairedBotError::InternalState => "internal_state_error",
    }
}

fn error_resp(
    ctx: &Batch3Context<'_>,
    err: &PairedBotError,
    sensitive: Option<&str>,
) -> Response<Full<Bytes>> {
    match sensitive {
        Some(secret) => error_resp_many(ctx, err, &[secret]),
        None => error_resp_many(ctx, err, &[]),
    }
}

fn error_resp_many(
    ctx: &Batch3Context<'_>,
    err: &PairedBotError,
    sensitives: &[&str],
) -> Response<Full<Bytes>> {
    let status =
        StatusCode::from_u16(err.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let sanitized = ctx
        .state
        .external_paired_bots
        .sanitize_error_message_many(&err.to_string(), sensitives);
    no_store(json_error_opts(
        status,
        paired_bot_error_code(err),
        &sanitized,
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

fn method_not_allowed_resp(ctx: &Batch3Context<'_>, allow: &'static str) -> Response<Full<Bytes>> {
    let mut resp = no_store(json_error_opts(
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        "Method not allowed",
        ctx.csp_host,
        ctx.skip_csp,
    ));
    resp.headers_mut()
        .insert(ALLOW, HeaderValue::from_static(allow));
    resp
}

fn not_found_resp(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    no_store(json_error_opts(
        StatusCode::NOT_FOUND,
        "not_found",
        "External paired bot route not found",
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

fn ok_resp(ctx: &Batch3Context<'_>, status: StatusCode, body: &Value) -> Response<Full<Bytes>> {
    no_store(json_response_opts(status, body, ctx.csp_host, ctx.skip_csp))
}

fn parse_strict_json<T: for<'de> Deserialize<'de>>(
    ctx: &Batch3Context<'_>,
) -> Result<T, Box<Response<Full<Bytes>>>> {
    if ctx.body.len() > MAX_EXTERNAL_BOT_REQUEST_BODY_BYTES {
        return Err(Box::new(no_store(json_error_opts(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "Request body exceeds maximum allowed size",
            ctx.csp_host,
            ctx.skip_csp,
        ))));
    }
    serde_json::from_slice::<T>(ctx.body).map_err(|_| {
        Box::new(no_store(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "Invalid request payload",
            ctx.csp_host,
            ctx.skip_csp,
        )))
    })
}

fn current_epoch_ms() -> u64 {
    u64::try_from(now_millis().max(0)).unwrap_or(0)
}

fn db_err_to_paired(err: DbError) -> PairedBotError {
    let _ = err;
    PairedBotError::InternalState
}

pub async fn try_handle(
    method: &Method,
    trimmed: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if trimmed != "/external-bots" && !trimmed.starts_with("/external-bots/") {
        return None;
    }
    if let Err(resp) = require_local_owner(ctx) {
        return Some(*resp);
    }
    if !ctx.state.external_paired_bots.is_enabled() {
        return Some(error_resp(ctx, &PairedBotError::FeatureDisabled, None));
    }
    if ctx.body.len() > MAX_EXTERNAL_BOT_REQUEST_BODY_BYTES {
        return Some(no_store(json_error_opts(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "Request body exceeds maximum allowed size",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    let runtime = std::sync::Arc::clone(&ctx.state.external_paired_bots);
    let now_ms = current_epoch_ms();

    if trimmed == "/external-bots" {
        if *method != Method::GET {
            return Some(method_not_allowed_resp(ctx, "GET"));
        }
        let res = run_db(ctx.db, move |db| {
            Ok::<_, DbError>(runtime.list_bots_at(db, now_ms))
        })
        .await;
        return match res {
            Ok(Ok(bots)) => Some(ok_resp(ctx, StatusCode::OK, &json!({ "bots": bots }))),
            Ok(Err(err)) => Some(error_resp(ctx, &err, None)),
            Err(err) => Some(error_resp(ctx, &db_err_to_paired(err), None)),
        };
    }

    if trimmed == "/external-bots/pairing-codes" {
        if *method != Method::POST {
            return Some(method_not_allowed_resp(ctx, "POST"));
        }
        let body: IssuePairingCodeBody = match parse_strict_json(ctx) {
            Ok(b) => b,
            Err(resp) => return Some(*resp),
        };
        let res = run_db(ctx.db, move |db| {
            Ok::<_, DbError>(runtime.issue_code(
                db,
                body.allowed_room_ids,
                body.bot_id,
                body.code_challenge_s256,
                body.ttl_ms,
                now_ms,
            ))
        })
        .await;
        return match res {
            Ok(Ok(issued)) => Some(ok_resp(
                ctx,
                StatusCode::CREATED,
                &json!({
                    "codeId": issued.code_id,
                    "code": issued.code.expose(),
                    "grantType": issued.grant_type.as_str(),
                    "targetBotId": issued.target_bot_id,
                    "codeChallengeS256": issued.code_challenge_s256,
                    "allowedRoomIds": issued.allowed_room_ids,
                    "issuedAtMs": issued.issued_at_ms,
                    "expiresAtMs": issued.expires_at_ms,
                }),
            )),
            Ok(Err(err)) => Some(error_resp(ctx, &err, None)),
            Err(err) => Some(error_resp(ctx, &db_err_to_paired(err), None)),
        };
    }

    if trimmed == "/external-bots/pair" {
        if *method != Method::POST {
            return Some(method_not_allowed_resp(ctx, "POST"));
        }
        let body: PairBotBody = match parse_strict_json(ctx) {
            Ok(b) => b,
            Err(resp) => return Some(*resp),
        };
        let mut sensitives = Vec::new();
        if let Some(ref s) = body.code {
            sensitives.push(s.clone());
        }
        if let Some(ref s) = body.refresh_token {
            sensitives.push(s.clone());
        }
        if let Some(ref s) = body.code_verifier {
            sensitives.push(s.clone());
        }
        let req = PairedBotPairingRequest {
            grant_type: body.grant_type,
            code: body.code,
            refresh_token: body.refresh_token,
            bot_id: body.bot_id,
            display_name: body.display_name,
            role: body.role,
            avatar: body.avatar,
            color: body.color,
            code_verifier: body.code_verifier,
            code_challenge_s256: body.code_challenge_s256,
        };
        let provider_id = body.provider_id;
        let endpoint_url = body.endpoint_url;
        let res = run_db(ctx.db, move |db| {
            Ok::<_, DbError>(runtime.pair_bot(db, &req, provider_id, endpoint_url, now_ms))
        })
        .await;
        let sensitive_refs: Vec<&str> = sensitives.iter().map(String::as_str).collect();
        return match res {
            Ok(Ok(pair)) => Some(ok_resp(
                ctx,
                StatusCode::OK,
                &json!({
                    "botId": pair.bot_id,
                    "pairingEpoch": pair.pairing_epoch,
                    "tokenFamilyId": pair.token_family_id,
                    "accessToken": pair.access_token.expose(),
                    "accessExpiresAtMs": pair.access_expires_at_ms,
                    "refreshToken": pair.refresh_token.expose(),
                    "refreshExpiresAtMs": pair.refresh_expires_at_ms,
                    "writeMode": pair.write_mode.as_str(),
                    "toolPolicy": pair.tool_policy.as_str(),
                    "hostAccess": "no_host_access",
                    "securityLocks": security_locks_json(),
                }),
            )),
            Ok(Err(err)) => Some(error_resp_many(ctx, &err, &sensitive_refs)),
            Err(err) => Some(error_resp_many(
                ctx,
                &db_err_to_paired(err),
                &sensitive_refs,
            )),
        };
    }

    if trimmed == "/external-bots/token/refresh" {
        if *method != Method::POST {
            return Some(method_not_allowed_resp(ctx, "POST"));
        }
        let body: RefreshTokenBody = match parse_strict_json(ctx) {
            Ok(b) => b,
            Err(resp) => return Some(*resp),
        };
        let sensitive = body.refresh_token.clone();
        let res = run_db(ctx.db, move |db| {
            Ok::<_, DbError>(runtime.refresh_token(db, &body.bot_id, &body.refresh_token, now_ms))
        })
        .await;
        return match res {
            Ok(Ok(pair)) => Some(ok_resp(
                ctx,
                StatusCode::OK,
                &json!({
                    "botId": pair.bot_id,
                    "pairingEpoch": pair.pairing_epoch,
                    "tokenFamilyId": pair.token_family_id,
                    "accessToken": pair.access_token.expose(),
                    "accessExpiresAtMs": pair.access_expires_at_ms,
                    "refreshToken": pair.refresh_token.expose(),
                    "refreshExpiresAtMs": pair.refresh_expires_at_ms,
                    "writeMode": pair.write_mode.as_str(),
                    "toolPolicy": pair.tool_policy.as_str(),
                    "hostAccess": "no_host_access",
                    "securityLocks": security_locks_json(),
                }),
            )),
            Ok(Err(err)) => Some(error_resp(ctx, &err, Some(sensitive.as_str()))),
            Err(err) => Some(error_resp(
                ctx,
                &db_err_to_paired(err),
                Some(sensitive.as_str()),
            )),
        };
    }

    if let Some(bot_id) = trimmed
        .strip_prefix("/external-bots/")
        .and_then(|tail| tail.strip_suffix("/revoke"))
        && !bot_id.is_empty()
        && !bot_id.contains('/')
    {
        if *method != Method::POST {
            return Some(method_not_allowed_resp(ctx, "POST"));
        }
        let bot_id_owned = bot_id.to_owned();
        let res = run_db(ctx.db, move |db| {
            Ok::<_, DbError>(runtime.revoke_bot(db, &bot_id_owned, now_ms))
        })
        .await;
        return match res {
            Ok(Ok(bot)) => Some(ok_resp(ctx, StatusCode::OK, &json!({ "bot": bot }))),
            Ok(Err(err)) => Some(error_resp(ctx, &err, None)),
            Err(err) => Some(error_resp(ctx, &db_err_to_paired(err), None)),
        };
    }

    Some(not_found_resp(ctx))
}
