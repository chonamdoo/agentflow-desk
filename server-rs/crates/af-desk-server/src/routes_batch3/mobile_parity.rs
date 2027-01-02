use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_db::mobile_push::{MobilePushQuietHours, MobilePushTokenRecord};
use af_desk_db::personal_connections::actions::{
    PERSONAL_APPROVAL_ID_PREFIX, PersonalActionActor, PersonalActionActorKind, device_scope_allows,
};
use bytes::Bytes;
use chrono::{SecondsFormat, Utc};
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Response;
use serde_json::{Map, Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::{broadcast, watch};
use uuid::Uuid;

use crate::approved_recall::RecallProjectScope;
use crate::batch1_context::db_error_response;
use crate::batch2_state::Batch2State;
use crate::event_hub::Batch4State;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::is_owner_approval_actor;
use crate::http_primitives::run_db;
use crate::mobile_project_scope::bot_in_scope;
pub use crate::network_config_file::{
    filter_revoked_network_devices, read_network_json, sanitize_network_response,
};
use crate::routes_batch3::channels_ops::{BotTicketOp, handle_bot_ticket_route};
use crate::routes_batch3::mobile_crypto::{
    is_valid_p256_spki_b64, sign_jwt_es256, sign_jwt_rs256, verify_p256_der_signature,
};
use crate::routes_batch3::{Batch3Context, skill_script_approvals};
use crate::routes_wave0::json_response_opts;

pub mod crypto {
    pub use super::super::mobile_crypto::*;
}

const CHALLENGE_TTL: Duration = Duration::from_secs(60);
const MAX_ACTIVE_CHALLENGES: usize = 64;
const MAX_TRACKED_TICKET_OWNERS: usize = 512;
const APNS_PROD_ORIGIN: &str = "https://api.push.apple.com";
const APNS_SANDBOX_ORIGIN: &str = "https://api.sandbox.push.apple.com";
const APNS_JWT_TTL: Duration = Duration::from_secs(50 * 60);
const FCM_SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const FCM_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const FCM_TOKEN_SKEW: Duration = Duration::from_secs(60);
const FCM_SILENT_CHANNEL_ID: &str = "agentflow_approvals_silent";
const BOT_NAME_MAX_CHARS: usize = 40;

#[derive(Debug, Clone)]
struct ChallengeEntry {
    device_id: String,
    subject: String,
    signing_payload: String,
    expires_at: Instant,
}

#[derive(Default)]
struct ChallengeStore {
    entries: HashMap<String, ChallengeEntry>,
    order: VecDeque<String>,
}

enum ConsumeChallengeError {
    MissingOrInvalid,
}

impl ChallengeStore {
    fn issue(
        &mut self,
        device_id: &str,
        subject: String,
        payload_sha256: &str,
        now: Instant,
    ) -> (String, String, String) {
        self.prune_expired(now);
        while self.entries.len() >= MAX_ACTIVE_CHALLENGES {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        let id = format!("tbc_{}", Uuid::new_v4());
        let payload_hash = if payload_sha256.trim().is_empty() {
            "-"
        } else {
            payload_sha256.trim()
        };
        let signing_payload = format!("agentflow-bio-v1\n{id}\n{subject}\n{payload_hash}");
        let expires_at_iso =
            (Utc::now() + chrono::Duration::seconds(60)).to_rfc3339_opts(SecondsFormat::Secs, true);
        self.entries.insert(
            id.clone(),
            ChallengeEntry {
                device_id: device_id.to_string(),
                subject,
                signing_payload: signing_payload.clone(),
                expires_at: now + CHALLENGE_TTL,
            },
        );
        self.order.push_back(id.clone());
        (id, expires_at_iso, signing_payload)
    }

    fn consume(
        &mut self,
        id: &str,
        device_id: &str,
        expected_subject: &str,
        now: Instant,
    ) -> Result<String, ConsumeChallengeError> {
        self.prune_expired(now);
        let Some(entry) = self.entries.get(id) else {
            return Err(ConsumeChallengeError::MissingOrInvalid);
        };
        if entry.device_id != device_id {
            return Err(ConsumeChallengeError::MissingOrInvalid);
        }
        let entry = self
            .entries
            .remove(id)
            .ok_or(ConsumeChallengeError::MissingOrInvalid)?;
        if entry.expires_at <= now || entry.subject != expected_subject {
            return Err(ConsumeChallengeError::MissingOrInvalid);
        }
        Ok(entry.signing_payload)
    }

    fn prune_expired(&mut self, now: Instant) {
        self.entries.retain(|_, v| v.expires_at > now);
        self.order.retain(|id| self.entries.contains_key(id));
    }
}

#[derive(Default)]
struct TicketOwnerMap {
    owners: HashMap<String, String>,
    order: VecDeque<String>,
}

impl TicketOwnerMap {
    fn insert(&mut self, ticket_id: String, session_id: String) {
        while self.owners.len() >= MAX_TRACKED_TICKET_OWNERS {
            if let Some(oldest) = self.order.pop_front() {
                self.owners.remove(&oldest);
            } else {
                break;
            }
        }
        self.owners.insert(ticket_id.clone(), session_id);
        self.order.push_back(ticket_id);
    }

    fn owner(&self, ticket_id: &str) -> Option<&str> {
        self.owners.get(ticket_id).map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApnsConfig {
    pub key_path: String,
    pub key_id: String,
    pub team_id: String,
    pub topic: String,
    pub sandbox: bool,
    pub base_url_override: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FcmConfig {
    pub service_account_path: String,
    pub token_url_override: Option<String>,
    pub send_url_override: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PushConfig {
    pub apns: Option<ApnsConfig>,
    pub fcm: Option<FcmConfig>,
}

impl PushConfig {
    pub fn from_env() -> Self {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup<F>(lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let non_empty = |k: &str| {
            lookup(k)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let apns = match (
            non_empty("AFDESK_APNS_KEY_PATH"),
            non_empty("AFDESK_APNS_KEY_ID"),
            non_empty("AFDESK_APNS_TEAM_ID"),
            non_empty("AFDESK_APNS_TOPIC"),
        ) {
            (Some(key_path), Some(key_id), Some(team_id), Some(topic)) => Some(ApnsConfig {
                key_path,
                key_id,
                team_id,
                topic,
                sandbox: non_empty("AFDESK_APNS_ENV")
                    .is_some_and(|v| v.eq_ignore_ascii_case("sandbox")),
                base_url_override: non_empty("AFDESK_APNS_BASE_URL"),
            }),
            _ => None,
        };
        let fcm = non_empty("AFDESK_FCM_SERVICE_ACCOUNT_PATH").map(|path| FcmConfig {
            service_account_path: path,
            token_url_override: non_empty("AFDESK_FCM_TOKEN_URL"),
            send_url_override: non_empty("AFDESK_FCM_SEND_URL"),
        });
        Self { apns, fcm }
    }

    pub fn is_any_configured(&self) -> bool {
        self.apns.is_some() || self.fcm.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalPush {
    pub body: String,
    pub card_id: String,
}

pub struct PushMessage {
    pub body: String,
    pub data: Vec<(&'static str, String)>,
}

fn approval_kind_label_ko(action_class: &str) -> &'static str {
    match action_class {
        "financial" => "돈 쓰기",
        "destructive" => "되돌릴 수 없게 지우기",
        "send" => "보내기",
        "write_external" => "바깥으로 쓰기",
        "credential_fill" => "자격 증명 입력",
        "af_delegate" => "코딩 위임",
        "deliverable_signoff" => "산출물 검수",
        "resume_run" => "이어서 진행",
        _ => "작업",
    }
}

pub(super) fn clean_push_name(name: &str) -> String {
    name.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .chars()
        .take(BOT_NAME_MAX_CHARS)
        .collect()
}

pub fn build_approval_push(bot_name: &str, action_class: &str, card_id: &str) -> ApprovalPush {
    let clean_name = clean_push_name(bot_name);
    let display = if clean_name.is_empty() {
        "봇"
    } else {
        clean_name.as_str()
    };
    ApprovalPush {
        body: format!(
            "{display}: {} 승인 필요",
            approval_kind_label_ko(action_class)
        ),
        card_id: card_id.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushSendOutcome {
    Sent,
    InvalidToken,
    Failed,
}

pub type PushHttpFuture<'a> =
    Pin<Box<dyn Future<Output = Result<(u16, String), String>> + Send + 'a>>;

pub trait PushHttpClient: Send + Sync {
    fn post<'a>(
        &'a self,
        url: &'a str,
        headers: &'a [(&'a str, String)],
        body: &'a [u8],
        use_http2: bool,
    ) -> PushHttpFuture<'a>;
}

pub struct CurlPushHttpClient;

impl PushHttpClient for CurlPushHttpClient {
    fn post<'a>(
        &'a self,
        url: &'a str,
        headers: &'a [(&'a str, String)],
        body: &'a [u8],
        use_http2: bool,
    ) -> PushHttpFuture<'a> {
        Box::pin(async move {
            let mut cmd = Command::new("curl");
            cmd.arg("--silent")
                .arg("--show-error")
                .arg("--max-time")
                .arg("10")
                .arg("-X")
                .arg("POST")
                .arg("-w")
                .arg("\n%{http_code}")
                .arg("--data-binary")
                .arg("@-");
            if use_http2 && url.starts_with("https://") {
                cmd.arg("--http2");
            }
            for (name, value) in headers {
                cmd.arg("-H").arg(format!("{name}: {value}"));
            }
            cmd.arg(url)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = cmd
                .spawn()
                .map_err(|err| format!("failed to spawn curl: {err}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin
                    .write_all(body)
                    .await
                    .map_err(|err| format!("failed to write request body: {err}"))?;
                stdin
                    .shutdown()
                    .await
                    .map_err(|err| format!("failed to close curl stdin: {err}"))?;
            }
            let output = child
                .wait_with_output()
                .await
                .map_err(|err| format!("curl wait failed: {err}"))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(format!("curl failed ({}): {stderr}", output.status));
            }
            let stdout = String::from_utf8_lossy(&output.stdout);
            let Some((resp_body, code_str)) = stdout.rsplit_once('\n') else {
                return Err("missing curl status code".to_string());
            };
            let status: u16 = code_str
                .trim()
                .parse()
                .map_err(|_| "invalid curl status code".to_string())?;
            Ok((status, resp_body.to_string()))
        })
    }
}

struct CachedApnsJwt {
    token: String,
    minted_at: Instant,
}

struct CachedFcmAccessToken {
    token: String,
    expires_at: Instant,
}

#[derive(Default)]
struct SenderTokenCache {
    apns_jwt: tokio::sync::Mutex<Option<CachedApnsJwt>>,
    fcm_token: tokio::sync::Mutex<Option<CachedFcmAccessToken>>,
}

impl SenderTokenCache {
    async fn apns_bearer(&self, cfg: &ApnsConfig) -> Result<String, String> {
        let mut guard = self.apns_jwt.lock().await;
        let now = Instant::now();
        if let Some(cached) = guard.as_ref()
            && now.saturating_duration_since(cached.minted_at) < APNS_JWT_TTL
        {
            return Ok(cached.token.clone());
        }
        let key_pem = tokio::fs::read_to_string(&cfg.key_path)
            .await
            .map_err(|err| format!("failed to read APNs key: {err}"))?;
        let header = json!({ "alg": "ES256", "kid": cfg.key_id }).to_string();
        let iat = Utc::now().timestamp();
        let claims = json!({ "iss": cfg.team_id, "iat": iat }).to_string();
        let jwt = sign_jwt_es256(&header, &claims, &key_pem)
            .map_err(|err| format!("failed to sign APNs JWT: {err}"))?;
        *guard = Some(CachedApnsJwt {
            token: jwt.clone(),
            minted_at: now,
        });
        Ok(jwt)
    }

    async fn invalidate_apns(&self) {
        *self.apns_jwt.lock().await = None;
    }

    async fn fcm_access_token(
        &self,
        cfg: &FcmConfig,
        http: &dyn PushHttpClient,
    ) -> Result<(String, String), String> {
        let sa_raw = tokio::fs::read_to_string(&cfg.service_account_path)
            .await
            .map_err(|err| format!("failed to read FCM service account: {err}"))?;
        let sa: Value = serde_json::from_str(&sa_raw)
            .map_err(|err| format!("invalid FCM service account JSON: {err}"))?;
        let client_email = sa["client_email"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "missing FCM client_email".to_string())?;
        let private_key = sa["private_key"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "missing FCM private_key".to_string())?;
        let project_id = sa["project_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "missing FCM project_id".to_string())?
            .to_string();

        let mut guard = self.fcm_token.lock().await;
        let now = Instant::now();
        if let Some(cached) = guard.as_ref()
            && cached.expires_at > now + FCM_TOKEN_SKEW
        {
            return Ok((project_id, cached.token.clone()));
        }

        let token_url = cfg.token_url_override.as_deref().unwrap_or(FCM_TOKEN_URL);
        let iat = Utc::now().timestamp();
        let header = json!({ "alg": "RS256", "typ": "JWT" }).to_string();
        let claims = json!({
            "iss": client_email,
            "scope": FCM_SCOPE,
            "aud": FCM_TOKEN_URL,
            "iat": iat,
            "exp": iat + 3600,
        })
        .to_string();
        let assertion = sign_jwt_rs256(&header, &claims, private_key)
            .map_err(|err| format!("failed to sign FCM JWT: {err}"))?;
        let form = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer")
            .append_pair("assertion", &assertion)
            .finish();
        let headers = vec![(
            "content-type",
            "application/x-www-form-urlencoded".to_string(),
        )];
        let (status, body) = http
            .post(token_url, &headers, form.as_bytes(), false)
            .await?;
        if !(200..300).contains(&status) {
            return Err(format!("FCM OAuth2 failed with HTTP {status}"));
        }
        let parsed: Value = serde_json::from_str(&body)
            .map_err(|_| "invalid FCM OAuth2 JSON response".to_string())?;
        let access_token = parsed["access_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "missing FCM access_token".to_string())?
            .to_string();
        let expires_in = parsed["expires_in"].as_u64().unwrap_or(3600).max(120);
        *guard = Some(CachedFcmAccessToken {
            token: access_token.clone(),
            expires_at: now + Duration::from_secs(expires_in),
        });
        Ok((project_id, access_token))
    }

    async fn invalidate_fcm(&self) {
        *self.fcm_token.lock().await = None;
    }
}

fn encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if matches!(
            byte,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~'
        ) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub struct PushDispatcher {
    http: Arc<dyn PushHttpClient>,
    cache: SenderTokenCache,
}

impl Default for PushDispatcher {
    fn default() -> Self {
        Self::new(Arc::new(CurlPushHttpClient))
    }
}

fn is_quiet_hours_now(quiet: Option<&MobilePushQuietHours>, now_ms: i64) -> bool {
    let Some(quiet) = quiet.filter(|q| q.enabled) else {
        return false;
    };
    let value = json!({
        "start": quiet.start,
        "end": quiet.end,
        "timezone": quiet.timezone,
    });
    crate::schedule::is_in_quiet_hours_tz(now_ms, &value, None).unwrap_or(false)
}

fn parse_strict_hhmm(raw: Option<&Value>, field: &str) -> Result<String, String> {
    let err = || format!("quietHours.{field} must be HH:MM");
    let s = raw.and_then(Value::as_str).ok_or_else(err)?;
    let b = s.as_bytes();
    if b.len() != 5 || b[2] != b':' {
        return Err(err());
    }
    if !b[0].is_ascii_digit()
        || !b[1].is_ascii_digit()
        || !b[3].is_ascii_digit()
        || !b[4].is_ascii_digit()
    {
        return Err(err());
    }
    let hour = (b[0] - b'0') * 10 + (b[1] - b'0');
    let minute = (b[3] - b'0') * 10 + (b[4] - b'0');
    if hour > 23 || minute > 59 {
        return Err(err());
    }
    Ok(s.to_string())
}

fn parse_push_quiet_hours(body: &Value) -> Result<Option<MobilePushQuietHours>, String> {
    let Some(quiet) = body.get("quietHours").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let obj = quiet
        .as_object()
        .ok_or_else(|| "quietHours must be an object or null".to_string())?;
    let enabled = obj
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| "quietHours.enabled must be a boolean".to_string())?;
    let start = parse_strict_hhmm(obj.get("start"), "start")?;
    let end = parse_strict_hhmm(obj.get("end"), "end")?;
    crate::schedule::validate_quiet_hours_config(quiet)?;
    let timezone = obj
        .get("timezone")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "quietHours.timezone must be a non-empty IANA string".to_string())?
        .to_string();
    Ok(Some(MobilePushQuietHours {
        enabled,
        start,
        end,
        timezone,
    }))
}

struct PushTargetGroup {
    platform: String,
    token: String,
    device_ids: Vec<String>,
    quiet_hours: Vec<MobilePushQuietHours>,
}

fn group_push_targets(targets: Vec<MobilePushTokenRecord>) -> Vec<PushTargetGroup> {
    let mut index_by_key: HashMap<(String, String), usize> = HashMap::new();
    let mut groups: Vec<PushTargetGroup> = Vec::new();
    for entry in targets {
        let key = (entry.platform, entry.token);
        if let Some(&idx) = index_by_key.get(&key) {
            if !groups[idx].device_ids.contains(&entry.device_id) {
                groups[idx].device_ids.push(entry.device_id);
            }
            if let Some(qh) = entry.quiet_hours {
                groups[idx].quiet_hours.push(qh);
            }
        } else {
            let idx = groups.len();
            let quiet_hours = entry.quiet_hours.into_iter().collect();
            index_by_key.insert(key.clone(), idx);
            groups.push(PushTargetGroup {
                platform: key.0,
                token: key.1,
                device_ids: vec![entry.device_id],
                quiet_hours,
            });
        }
    }
    groups
}

impl PushDispatcher {
    pub fn new(http: Arc<dyn PushHttpClient>) -> Self {
        Self {
            http,
            cache: SenderTokenCache::default(),
        }
    }

    pub async fn send_apns(
        &self,
        cfg: &ApnsConfig,
        token: &str,
        push: &PushMessage,
        eval_silent: impl FnOnce() -> bool,
    ) -> PushSendOutcome {
        let Ok(bearer) = self.cache.apns_bearer(cfg).await else {
            return PushSendOutcome::Failed;
        };
        let silent = eval_silent();
        let origin = cfg.base_url_override.as_deref().unwrap_or(if cfg.sandbox {
            APNS_SANDBOX_ORIGIN
        } else {
            APNS_PROD_ORIGIN
        });
        let url = format!(
            "{}/3/device/{}",
            origin.trim_end_matches('/'),
            encode_uri_component(token)
        );
        let aps = if silent {
            json!({
                "alert": { "body": push.body },
            })
        } else {
            json!({
                "alert": { "body": push.body },
                "sound": "default",
            })
        };
        let mut payload = json!({
            "aps": aps,
        });
        for (key, value) in &push.data {
            payload[*key] = json!(value);
        }
        let payload = payload.to_string();
        let headers = vec![
            ("authorization", format!("bearer {bearer}")),
            ("apns-topic", cfg.topic.clone()),
            ("apns-push-type", "alert".to_string()),
            ("apns-priority", "10".to_string()),
            ("content-type", "application/json".to_string()),
        ];
        let Ok((status, resp_body)) = self
            .http
            .post(
                &url,
                &headers,
                payload.as_bytes(),
                cfg.base_url_override.is_none(),
            )
            .await
        else {
            return PushSendOutcome::Failed;
        };
        if (200..300).contains(&status) {
            return PushSendOutcome::Sent;
        }
        if status == 410
            || (status == 400
                && (resp_body.contains("BadDeviceToken")
                    || resp_body.contains("DeviceTokenNotForTopic")))
        {
            return PushSendOutcome::InvalidToken;
        }
        if status == 403 {
            self.cache.invalidate_apns().await;
        }
        PushSendOutcome::Failed
    }

    pub async fn send_fcm(
        &self,
        cfg: &FcmConfig,
        token: &str,
        push: &PushMessage,
        eval_silent: impl FnOnce() -> bool,
    ) -> PushSendOutcome {
        let Ok((project_id, access_token)) =
            self.cache.fcm_access_token(cfg, self.http.as_ref()).await
        else {
            return PushSendOutcome::Failed;
        };
        let silent = eval_silent();
        let send_url = match cfg.send_url_override.as_deref() {
            Some(override_url) => override_url.to_string(),
            None => format!("https://fcm.googleapis.com/v1/projects/{project_id}/messages:send"),
        };
        let data: Map<String, Value> = push
            .data
            .iter()
            .map(|(key, value)| ((*key).to_string(), json!(value)))
            .collect();
        let android = if silent {
            json!({
                "priority": "HIGH",
                "notification": {
                    "channel_id": FCM_SILENT_CHANNEL_ID,
                },
            })
        } else {
            json!({ "priority": "HIGH" })
        };
        let payload = json!({
            "message": {
                "token": token,
                "notification": { "body": push.body },
                "data": data,
                "android": android,
            }
        })
        .to_string();
        let headers = vec![
            ("authorization", format!("Bearer {access_token}")),
            ("content-type", "application/json".to_string()),
        ];
        let Ok((status, resp_body)) = self
            .http
            .post(&send_url, &headers, payload.as_bytes(), false)
            .await
        else {
            return PushSendOutcome::Failed;
        };
        if (200..300).contains(&status) {
            return PushSendOutcome::Sent;
        }
        if status == 404 && resp_body.contains("UNREGISTERED") {
            return PushSendOutcome::InvalidToken;
        }
        if status == 401 {
            self.cache.invalidate_fcm().await;
        }
        PushSendOutcome::Failed
    }

    pub async fn notify_approval(
        &self,
        db: &Arc<DeskDb>,
        live_device_ids: &HashSet<String>,
        cfg: &PushConfig,
        approval_id: &str,
        fallback_bot_id: Option<&str>,
        fallback_action_class: Option<&str>,
    ) -> usize {
        if !cfg.is_any_configured() || live_device_ids.is_empty() {
            return 0;
        }
        let aid = approval_id.to_string();
        let summary = run_db(db, move |conn_db| conn_db.get_approval_push_summary(&aid))
            .await
            .ok()
            .flatten();
        let (bot_name, action_class, bot_kind) = match summary {
            Some(s) => (s.bot_name, s.action_class, s.bot_kind),
            None => (
                fallback_bot_id.unwrap_or("봇").to_string(),
                fallback_action_class.unwrap_or("work").to_string(),
                String::new(),
            ),
        };
        if bot_kind == "ephemeral" {
            return 0;
        }
        let Ok(tokens) = run_db(db, |conn_db| conn_db.list_mobile_push_tokens()).await else {
            return 0;
        };
        let targets: Vec<_> = tokens
            .into_iter()
            .filter(|entry| live_device_ids.contains(&entry.device_id))
            .collect();
        if targets.is_empty() {
            return 0;
        }
        let push = build_approval_push(&bot_name, &action_class, &format!("apr:{approval_id}"));
        let message = PushMessage {
            body: push.body,
            data: vec![("cardId", push.card_id)],
        };
        self.deliver(db, cfg, targets, &message).await
    }

    pub(super) async fn deliver(
        &self,
        db: &Arc<DeskDb>,
        cfg: &PushConfig,
        targets: Vec<MobilePushTokenRecord>,
        push: &PushMessage,
    ) -> usize {
        self.deliver_with_clock(db, cfg, targets, push, || Utc::now().timestamp_millis())
            .await
    }

    pub(super) async fn deliver_with_clock<F>(
        &self,
        db: &Arc<DeskDb>,
        cfg: &PushConfig,
        targets: Vec<MobilePushTokenRecord>,
        push: &PushMessage,
        mut now_ms: F,
    ) -> usize
    where
        F: FnMut() -> i64,
    {
        let mut sent = 0usize;
        for group in group_push_targets(targets) {
            let quiet_hours = &group.quiet_hours;
            let eval_silent = || {
                let target_now_ms = now_ms();
                quiet_hours
                    .iter()
                    .any(|qh| is_quiet_hours_now(Some(qh), target_now_ms))
            };
            let outcome = match group.platform.as_str() {
                "apns" => match cfg.apns.as_ref() {
                    Some(apns_cfg) => {
                        self.send_apns(apns_cfg, &group.token, push, eval_silent)
                            .await
                    }
                    None => continue,
                },
                "fcm" => match cfg.fcm.as_ref() {
                    Some(fcm_cfg) => {
                        self.send_fcm(fcm_cfg, &group.token, push, eval_silent)
                            .await
                    }
                    None => continue,
                },
                _ => continue,
            };
            match outcome {
                PushSendOutcome::Sent => sent += 1,
                PushSendOutcome::InvalidToken => {
                    let device_ids = group.device_ids;
                    let platform = group.platform;
                    let token_val = group.token;
                    let _ = run_db(db, move |conn_db| {
                        for device_id in &device_ids {
                            conn_db
                                .delete_mobile_push_token_entry(device_id, &platform, &token_val)?;
                        }
                        Ok::<_, af_desk_db::DbError>(())
                    })
                    .await;
                }
                PushSendOutcome::Failed => {}
            }
        }
        sent
    }
}

#[derive(Debug, Clone)]
pub struct EstopClearedInfo {
    pub device_id: String,
    pub reason: Option<String>,
    pub at_iso: String,
}

pub struct MobileParityState {
    challenges: Mutex<ChallengeStore>,
    ticket_owners: Mutex<TicketOwnerMap>,
    push_config_override: RwLock<Option<PushConfig>>,
    last_estop_cleared: Mutex<Option<EstopClearedInfo>>,
    pub(super) dispatcher: Arc<PushDispatcher>,
}

impl Default for MobileParityState {
    fn default() -> Self {
        Self {
            challenges: Mutex::new(ChallengeStore::default()),
            ticket_owners: Mutex::new(TicketOwnerMap::default()),
            push_config_override: RwLock::new(None),
            last_estop_cleared: Mutex::new(None),
            dispatcher: Arc::new(PushDispatcher::default()),
        }
    }
}

impl MobileParityState {
    pub fn push_config(&self) -> PushConfig {
        if let Ok(guard) = self.push_config_override.read()
            && let Some(cfg) = guard.as_ref()
        {
            return cfg.clone();
        }
        PushConfig::from_env()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_push_config_override(&self, cfg: Option<PushConfig>) {
        if let Ok(mut guard) = self.push_config_override.write() {
            *guard = cfg;
        }
    }
}

async fn phones_for_approval(
    db: &Arc<DeskDb>,
    b2: &Batch2State,
    approval_id: &str,
) -> HashSet<String> {
    if !approval_id.starts_with(PERSONAL_APPROVAL_ID_PREFIX) {
        return b2.live_mobile_device_ids();
    }
    let personal_id = approval_id.to_string();
    let Ok(Some(scope)) = run_db(db, move |conn_db| {
        conn_db.personal_approval_device_scope(&personal_id)
    })
    .await
    else {
        return HashSet::new();
    };
    b2.live_standard_mobile_device_ids()
        .into_iter()
        .filter(|session_id| {
            let phone = PersonalActionActor {
                kind: PersonalActionActorKind::MobileStandard,
                actor: format!("mobile:standard:{session_id}"),
                device_id: format!("mobile:{session_id}"),
            };
            device_scope_allows(&scope, &phone)
        })
        .collect()
}

async fn phones_allowed_for_bot(
    db: &Arc<DeskDb>,
    b2: &Batch2State,
    phones: HashSet<String>,
    bot_id: Option<&str>,
) -> HashSet<String> {
    let mut allowed = HashSet::new();
    let mut limited = Vec::new();
    for id in phones {
        let Some(phone) = b2.verified_mobile_session_by_id(&id) else {
            continue;
        };
        let scope = RecallProjectScope::from_allowed(Some(phone.allowed_project_ids));
        if scope.is_restricted() {
            limited.push((id, scope));
        } else {
            allowed.insert(id);
        }
    }
    let Some(bot_id) = bot_id.filter(|_| !limited.is_empty()).map(str::to_string) else {
        return allowed;
    };
    let in_project = run_db(db, move |conn_db| {
        let aliases = Registry::aliases(conn_db)?;
        let mut ids = Vec::new();
        for (id, scope) in limited {
            if bot_in_scope(conn_db, &aliases, &scope, &bot_id)? {
                ids.push(id);
            }
        }
        Ok(ids)
    })
    .await;
    allowed.extend(in_project.unwrap_or_default());
    allowed
}

pub fn spawn_push_dispatcher(
    db: Arc<DeskDb>,
    b2: Arc<Batch2State>,
    realtime: Arc<Batch4State>,
    parity: Arc<MobileParityState>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    super::mobile_push_events::spawn(
        Arc::clone(&db),
        Arc::clone(&b2),
        &realtime,
        Arc::clone(&parity),
        shutdown_rx.clone(),
    );
    let mut rx = realtime.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
                ev = rx.recv() => {
                    match ev {
                        Ok(event) => {
                            if event.event_type == "bot.approval.created"
                                && let Some(approval_id) = event
                                    .payload
                                    .get("approvalId")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                            {
                                let cfg = parity.push_config();
                                if cfg.is_any_configured() {
                                    let in_scope = skill_script_approvals::phones_in_scope(
                                        &db,
                                        &b2,
                                        approval_id,
                                    )
                                    .await;
                                    let phones: HashSet<String> =
                                        phones_for_approval(&db, &b2, approval_id)
                                            .await
                                            .intersection(&in_scope)
                                            .cloned()
                                            .collect();
                                    let bot_id = event.bot_id.as_deref();
                                    let live = phones_allowed_for_bot(&db, &b2, phones, bot_id).await;
                                    let action_class = event
                                        .payload
                                        .get("actionClass")
                                        .and_then(Value::as_str);
                                    let _ = parity
                                        .dispatcher
                                        .notify_approval(
                                            &db,
                                            &live,
                                            &cfg,
                                            approval_id,
                                            event.bot_id.as_deref(),
                                            action_class,
                                        )
                                        .await;
                                }
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });
}

fn parse_json_or_empty(ctx: &Batch3Context<'_>) -> Result<Value, Box<Response<Full<Bytes>>>> {
    if ctx.body.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(ctx.body).map_err(|_| {
        Box::new(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "Request body must be valid JSON.",
        ))
    })
}

fn verified_mobile_session_id(ctx: &Batch3Context<'_>) -> Option<String> {
    if let Ok(Some(device)) = crate::auth::verified_mobile_device_for_ingress(
        ctx.ingress_mode,
        ctx.actor,
        ctx.bearer_token,
        |token| ctx.b2.verify_cds_token(token),
    ) {
        return Some(device.session_id);
    }
    ctx.bearer_token
        .and_then(|token| ctx.b2.verify_cds_token(token))
        .map(|session| session.session_id)
}

fn lookup_device_p256_key(
    data_dir: &Path,
    port: u16,
    device_id: &str,
) -> Result<String, &'static str> {
    let net = read_network_json(data_dir, port);
    let Some(devices) = net.get("devices").and_then(Value::as_array) else {
        return Err("biometric_key_missing");
    };
    let Some(key) = devices.iter().find_map(|dev| {
        if dev.get("id").and_then(Value::as_str) == Some(device_id) {
            dev.get("biometricPublicKey")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        } else {
            None
        }
    }) else {
        return Err("biometric_key_missing");
    };
    if !is_valid_p256_spki_b64(key) {
        return Err("biometric_key_missing");
    }
    Ok(key.to_string())
}

fn resolve_push_target_device_id_parts(
    session_id: Option<String>,
    actor: &str,
    body: &Value,
) -> Result<String, (StatusCode, &'static str, &'static str)> {
    if let Some(session_id) = session_id {
        return Ok(session_id);
    }
    if !is_owner_approval_actor(actor) {
        return Err((
            StatusCode::FORBIDDEN,
            "mobile_session_required",
            "A paired mobile session is required.",
        ));
    }
    if let Some(did) = body
        .get("deviceId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(did.to_string());
    }
    Err((
        StatusCode::BAD_REQUEST,
        "device_id_required",
        "deviceId is required when registering a push token without a mobile bearer session.",
    ))
}

fn resolve_push_target_device_id(
    ctx: &Batch3Context<'_>,
    body: &Value,
) -> Result<String, Box<Response<Full<Bytes>>>> {
    resolve_push_target_device_id_parts(verified_mobile_session_id(ctx), ctx.actor, body)
        .map_err(|(status, code, msg)| Box::new(ctx.err(status, code, msg)))
}

async fn handle_get_mobile_devices(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let caller_id = verified_mobile_session_id(ctx);
    let is_scoped = crate::routes_batch3::request_read_scope(ctx).is_restricted();
    let mut net = sanitize_network_response(read_network_json(ctx.data_dir, ctx.port));
    let revoked = match run_db(ctx.db, |db| db.list_revoked_mobile_device_ids()).await {
        Ok(ids) => ids,
        Err(err) => {
            let b1 = ctx.as_batch1();
            return db_error_response(err, &b1);
        }
    };
    filter_revoked_network_devices(&mut net, &revoked);
    if let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut) {
        for dev in arr {
            if let Some(obj) = dev.as_object_mut() {
                let is_curr = caller_id
                    .as_deref()
                    .is_some_and(|cid| obj.get("id").and_then(Value::as_str) == Some(cid));
                obj.insert("is_current".to_string(), json!(is_curr));
                if is_scoped && !is_curr {
                    obj.remove("projectIds");
                }
            }
        }
    }
    let push_cfg = ctx.state.mobile_parity.push_config();
    let allow_account_mgmt =
        af_desk_db::read_mobile_allow_account_management_from_dir(ctx.data_dir);
    let allow_conv_switch =
        af_desk_db::read_mobile_allow_conversation_account_switch_from_dir(ctx.data_dir);
    let allow_secret_requests =
        af_desk_db::read_mobile_allow_secret_requests_from_dir(ctx.data_dir);
    json_response_opts(
        StatusCode::OK,
        &json!({
            "devices": net["devices"],
            "push": {
                "apns": push_cfg.apns.is_some(),
                "fcm": push_cfg.fcm.is_some(),
            },
            "mobile": {
                "allowAccountManagement": allow_account_mgmt,
                "allowConversationAccountSwitch": allow_conv_switch,
                "allowSecretRequests": allow_secret_requests,
            }
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_mobile_push_token(
    method: &Method,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match parse_json_or_empty(ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let device_id = match resolve_push_target_device_id(ctx, &body) {
        Ok(id) => id,
        Err(r) => return *r,
    };
    match *method {
        Method::POST => {
            let platform = body
                .get("platform")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let token = body
                .get("token")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let quiet_hours = match parse_push_quiet_hours(&body) {
                Ok(q) => q,
                Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_quiet_hours", &msg),
            };
            let did = device_id;
            let plat = platform.to_string();
            let tok = token.to_string();
            let res = run_db(ctx.db, move |db| match quiet_hours {
                Some(qh) => {
                    db.upsert_mobile_push_token_with_quiet_hours(&did, &plat, &tok, Some(qh))
                }
                None => db.upsert_mobile_push_token(&did, &plat, &tok),
            })
            .await;
            match res {
                Ok(record) => {
                    let push_cfg = ctx.state.mobile_parity.push_config();
                    json_response_opts(
                        StatusCode::OK,
                        &json!({
                            "ok": true,
                            "registered": true,
                            "platform": record.platform,
                            "serverPushEnabled": push_cfg.is_any_configured(),
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            }
        }
        Method::DELETE => {
            let did = device_id;
            match run_db(ctx.db, move |db| db.delete_mobile_push_token(&did)).await {
                Ok(_) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "removed": true }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            }
        }
        _ => ctx.err(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "POST or DELETE is required for /api/mobile/push-token.",
        ),
    }
}

async fn handle_estop_release_challenge(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let Some(device_id) = verified_mobile_session_id(ctx) else {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "release_challenge_mobile_only",
            "E-STOP release challenges are only issued to paired mobile sessions.",
        );
    };
    let (active, _updated_at, epoch) = match run_db(ctx.db, |db| db.get_estop_state()).await {
        Ok(state) => state,
        Err(err) => return db_error_response(err, &b1),
    };
    if !active {
        return ctx.err(
            StatusCode::CONFLICT,
            "estop_not_active",
            "Emergency stop is not currently active.",
        );
    }
    if let Err(code) = lookup_device_p256_key(ctx.data_dir, ctx.port, &device_id) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            code,
            "A valid P-256 biometric key must be registered on this device first.",
        );
    }
    let (challenge_id, expires_at, signing_payload) = {
        let mut store = ctx
            .state
            .mobile_parity
            .challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        store.issue(
            &device_id,
            format!("estop-release:{epoch}"),
            "-",
            Instant::now(),
        )
    };
    json_response_opts(
        StatusCode::OK,
        &json!({
            "biometricChallengeId": challenge_id,
            "expiresAt": expires_at,
            "signingPayload": signing_payload,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_estop_post(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match parse_json_or_empty(ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let enabled = body
        .get("active")
        .or_else(|| body.get("enabled"))
        .or_else(|| body.get("estop"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if enabled {
        ctx.b2.personal_device_queries.revoke_all();
        return match crate::policy_shadow::activate_estop_and_sweep(
            ctx.db,
            &ctx.state.session,
            ctx.realtime,
        )
        .await
        {
            Ok(v) => {
                crate::project_materials::doc_draft_sweep::sweep_stale_doc_draft_artifacts_best_effort(
                    ctx.db,
                    ctx.data_dir,
                )
                .await;
                json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        };
    }

    let mobile_device_id = verified_mobile_session_id(ctx);
    if mobile_device_id.is_none() && is_owner_approval_actor(ctx.actor) {
        let res = run_db(ctx.db, move |db| db.set_estop(false)).await;
        if res.is_ok() {
            crate::orchestration::fleet_runtime::sync_global_hold_with_estop(
                ctx.db,
                &ctx.state.orchestration().fleet,
            )
            .await;
        }
        if res.is_ok() {
            ctx.realtime.computer_use.clear_estop_state();
        }
        return match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        };
    }

    let (active, _updated_at, epoch) = match run_db(ctx.db, |db| db.get_estop_state()).await {
        Ok(state) => state,
        Err(err) => return db_error_response(err, &b1),
    };
    if !active {
        return ctx.err(
            StatusCode::CONFLICT,
            "estop_not_active",
            "Emergency stop is not currently active.",
        );
    }
    let Some(device_id) = mobile_device_id else {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Releasing the E-STOP requires a verified mobile biometric signature.",
        );
    };
    let challenge_id = body
        .get("biometricChallengeId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let signature_b64 = body
        .get("biometricSignature")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (Some(challenge_id), Some(signature_b64)) = (challenge_id, signature_b64) else {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Releasing the E-STOP from mobile requires a signed biometric challenge.",
        );
    };
    if !challenge_id.starts_with("tbc_") {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Biometric challenge could not be verified.",
        );
    }
    let pubkey_b64 = match lookup_device_p256_key(ctx.data_dir, ctx.port, &device_id) {
        Ok(key) => key,
        Err(code) => {
            return ctx.err(
                StatusCode::FORBIDDEN,
                code,
                "This mobile device has no valid P-256 biometric key registered.",
            );
        }
    };
    let signing_payload = {
        let mut store = ctx
            .state
            .mobile_parity
            .challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        store.consume(
            challenge_id,
            &device_id,
            &format!("estop-release:{epoch}"),
            Instant::now(),
        )
    };
    let Ok(signing_payload) = signing_payload else {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "release_challenge_invalid",
            "Biometric release challenge is expired, already used, or stale.",
        );
    };
    if verify_p256_der_signature(&pubkey_b64, signing_payload.as_bytes(), signature_b64).is_err() {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Biometric signature verification failed.",
        );
    }

    let reason = body
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let res = run_db(ctx.db, move |db| db.set_estop(false)).await;
    if res.is_ok() {
        crate::orchestration::fleet_runtime::sync_global_hold_with_estop(
            ctx.db,
            &ctx.state.orchestration().fleet,
        )
        .await;
    }
    match res {
        Ok(mut val) => {
            ctx.realtime.computer_use.clear_estop_state();
            let now_iso = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
            if let Ok(mut cleared) = ctx.state.mobile_parity.last_estop_cleared.lock() {
                *cleared = Some(EstopClearedInfo {
                    device_id: device_id.clone(),
                    reason: reason.clone(),
                    at_iso: now_iso.clone(),
                });
            }
            if let Some(obj) = val.as_object_mut() {
                obj.insert("clearedBy".to_string(), json!(device_id));
                obj.insert("clearedAt".to_string(), json!(now_iso));
                if let Some(r) = reason {
                    obj.insert("reason".to_string(), json!(r));
                }
            }
            json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_ticket_biometric_challenge(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let Some(device_id) = verified_mobile_session_id(ctx) else {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_challenge_mobile_only",
            "Ticket biometric challenges require a paired mobile session.",
        );
    };
    let body = match parse_json_or_empty(ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(ticket_id) = body
        .get("ticketId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "missing_ticket_id",
            "ticketId is required.",
        );
    };
    let tid = ticket_id.to_string();
    let ticket = match run_db(ctx.db, move |db| db.load_bot_action_ticket(&tid)).await {
        Ok(Some(t)) => t,
        Ok(None) => {
            return ctx.err(
                StatusCode::NOT_FOUND,
                "approval_ticket_not_found",
                "Approval action ticket was not found.",
            );
        }
        Err(err) => return db_error_response(err, &b1),
    };
    if let Err(code) = lookup_device_p256_key(ctx.data_dir, ctx.port, &device_id) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            code,
            "A valid P-256 biometric key must be registered on this device first.",
        );
    }
    if ticket.consumed_at.is_some() {
        return ctx.err(
            StatusCode::CONFLICT,
            "ticket_already_consumed",
            "Approval action ticket has already been used.",
        );
    }
    {
        let owners = ctx
            .state
            .mobile_parity
            .ticket_owners
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(owner_session) = owners.owner(&ticket.ticket_id)
            && owner_session != device_id
        {
            return ctx.err(
                StatusCode::FORBIDDEN,
                "approval_ticket_device_mismatch",
                "This ticket belongs to a different paired device.",
            );
        }
    }
    if ticket.device_binding != ctx.actor {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "ticket_actor_mismatch",
            "Ticket actor binding does not match caller session.",
        );
    }
    let (challenge_id, expires_at, signing_payload) = {
        let mut store = ctx
            .state
            .mobile_parity
            .challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        store.issue(
            &device_id,
            format!("ticket:{}", ticket.ticket_id),
            &ticket.payload_sha256,
            Instant::now(),
        )
    };
    json_response_opts(
        StatusCode::OK,
        &json!({
            "biometricChallengeId": challenge_id,
            "expiresAt": expires_at,
            "signingPayload": signing_payload,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_tickets_issue(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let caller_id = verified_mobile_session_id(ctx);
    let resp = handle_bot_ticket_route(BotTicketOp::Issue, ctx).await;
    if resp.status() != StatusCode::CREATED || caller_id.is_none() {
        return resp;
    }
    let (parts, body) = resp.into_parts();
    let bytes = match body.collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => Bytes::new(),
    };
    if let (Some(session_id), Ok(val)) = (caller_id, serde_json::from_slice::<Value>(&bytes))
        && let Some(ticket_id) = val
            .get("ticket")
            .and_then(|t| t.get("ticketId"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        && let Ok(mut owners) = ctx.state.mobile_parity.ticket_owners.lock()
    {
        owners.insert(ticket_id.to_string(), session_id);
    }
    Response::from_parts(parts, Full::new(bytes))
}

pub(super) async fn verify_mobile_ticket_dispatch_biometric(
    ctx: &Batch3Context<'_>,
    body: &Value,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let b1 = ctx.as_batch1();
    let Some(ticket_id) = body
        .get("ticket")
        .and_then(Value::as_object)
        .and_then(|o| o.get("ticketId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    let mobile_device_id = verified_mobile_session_id(ctx);
    if mobile_device_id.is_none() && is_owner_approval_actor(ctx.actor) {
        return Ok(());
    }
    let tid = ticket_id.to_string();
    let Some(ticket) = run_db(ctx.db, move |db| db.load_bot_action_ticket(&tid))
        .await
        .map_err(|err| Box::new(db_error_response(err, &b1)))?
    else {
        return Ok(());
    };
    if let Some(ref device_id) = mobile_device_id {
        let mismatch = ctx
            .state
            .mobile_parity
            .ticket_owners
            .lock()
            .ok()
            .and_then(|owners| owners.owner(&ticket.ticket_id).map(|o| o != device_id));
        if mismatch == Some(true) {
            return Err(Box::new(ctx.err(
                StatusCode::FORBIDDEN,
                "approval_ticket_device_mismatch",
                "This ticket belongs to a different paired device.",
            )));
        }
    }
    let aid = ticket.approval_id.clone();
    let (summary, is_signoff_or_doc_draft, is_improvement) = run_db(ctx.db, move |db| {
        let summary = db.get_approval_push_summary(&aid)?;
        let is_doc_draft = db
            .is_signoff_or_doc_draft_approval("", &aid)?
            .unwrap_or(false);
        let is_impr = db.is_improvement_approval(&aid)?;
        Ok((summary, is_doc_draft, is_impr))
    })
    .await
    .map_err(|err| Box::new(db_error_response(err, &b1)))?;
    if is_improvement || af_protocol::is_improvement_approval_id(&ticket.approval_id) {
        return Err(Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Improvement approvals cannot be dispatched via action tickets.",
        )));
    }
    if is_signoff_or_doc_draft
        || summary
            .as_ref()
            .is_some_and(|s| s.action_class == "deliverable_signoff")
    {
        return Err(Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Document draft signoff approvals cannot be dispatched via action tickets.",
        )));
    }
    let is_high_risk_approve = ticket.action == "approve"
        && summary
            .as_ref()
            .is_some_and(|s| matches!(s.action_class.as_str(), "financial" | "destructive"));
    let challenge_id = body
        .get("biometricChallengeId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let signature_b64 = body
        .get("biometricSignature")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if !is_high_risk_approve && challenge_id.is_none() && signature_b64.is_none() {
        return Ok(());
    }
    let Some(device_id) = mobile_device_id else {
        return Err(Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Biometric approval requires a paired mobile session.",
        )));
    };
    let pubkey_b64 =
        lookup_device_p256_key(ctx.data_dir, ctx.port, &device_id).map_err(|code| {
            Box::new(ctx.err(
                StatusCode::FORBIDDEN,
                code,
                "A valid P-256 biometric key must be registered on this device.",
            ))
        })?;
    let (Some(challenge_id), Some(signature_b64)) = (challenge_id, signature_b64) else {
        return Err(Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Financial and destructive approvals require a verified biometric signature.",
        )));
    };
    let signing_payload = {
        let mut store = ctx
            .state
            .mobile_parity
            .challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        store.consume(
            challenge_id,
            &device_id,
            &format!("ticket:{}", ticket.ticket_id),
            Instant::now(),
        )
    }
    .map_err(|_| {
        Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Biometric challenge is missing, expired, or already used.",
        ))
    })?;
    verify_p256_der_signature(&pubkey_b64, signing_payload.as_bytes(), signature_b64).map_err(
        |_| {
            Box::new(ctx.err(
                StatusCode::FORBIDDEN,
                "biometric_required",
                "Biometric signature verification failed.",
            ))
        },
    )?;
    Ok(())
}

async fn handle_tickets_dispatch(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_or_empty(ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if let Err(resp) = verify_mobile_ticket_dispatch_biometric(ctx, &body).await {
        return *resp;
    }
    let kind = body
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("ticket")
        .to_string();
    let resp = handle_bot_ticket_route(BotTicketOp::Dispatch, ctx).await;
    if !resp.status().is_success() {
        return resp;
    }
    let (parts, resp_body) = resp.into_parts();
    let bytes = match resp_body.collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => return Response::from_parts(parts, Full::new(Bytes::new())),
    };
    if let Ok(mut val) = serde_json::from_slice::<Value>(&bytes)
        && let Some(obj) = val.as_object_mut()
    {
        obj.entry("dispatched".to_string())
            .or_insert_with(|| json!(true));
        obj.entry("kind".to_string()).or_insert_with(|| json!(kind));
        if let Ok(updated) = serde_json::to_vec(&val) {
            return Response::from_parts(parts, Full::new(Bytes::from(updated)));
        }
    }
    Response::from_parts(parts, Full::new(bytes))
}

pub async fn handle(
    method: &Method,
    trimmed: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    match (method, trimmed) {
        (&Method::GET, "/mobile/devices") => Some(handle_get_mobile_devices(ctx).await),
        (_, "/mobile/push-token") => Some(handle_mobile_push_token(method, ctx).await),
        (&Method::POST, "/bots/estop/release-challenge") => {
            Some(handle_estop_release_challenge(ctx).await)
        }
        (_, "/bots/estop/release-challenge") => Some(ctx.err(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "POST is required for /api/bots/estop/release-challenge.",
        )),
        (&Method::POST, "/bots/estop") => Some(handle_estop_post(ctx).await),
        (&Method::POST, "/bots/tickets/biometric-challenge") => {
            Some(handle_ticket_biometric_challenge(ctx).await)
        }
        (_, "/bots/tickets/biometric-challenge") => Some(ctx.err(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "POST is required for /api/bots/tickets/biometric-challenge.",
        )),
        (&Method::POST, "/bots/tickets/issue") => Some(handle_tickets_issue(ctx).await),
        (&Method::POST, "/bots/tickets/dispatch") => Some(handle_tickets_dispatch(ctx).await),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn push_config_parses_env_and_requires_all_apns_fields() {
        let mut env = HashMap::new();
        env.insert("AFDESK_APNS_KEY_ID".to_string(), "K1".to_string());
        env.insert("AFDESK_APNS_TEAM_ID".to_string(), "T1".to_string());
        env.insert(
            "AFDESK_APNS_TOPIC".to_string(),
            "ai.agentflow.ios".to_string(),
        );
        let incomplete = PushConfig::from_lookup(|k| env.get(k).cloned());
        assert!(incomplete.apns.is_none());

        env.insert(
            "AFDESK_APNS_KEY_PATH".to_string(),
            "/tmp/apns.p8".to_string(),
        );
        env.insert("AFDESK_APNS_ENV".to_string(), "sandbox".to_string());
        env.insert(
            "AFDESK_FCM_SERVICE_ACCOUNT_PATH".to_string(),
            "/tmp/fcm.json".to_string(),
        );
        let full = PushConfig::from_lookup(|k| env.get(k).cloned());
        let apns = full.apns.expect("apns");
        assert_eq!(apns.key_id, "K1");
        assert_eq!(apns.team_id, "T1");
        assert_eq!(apns.topic, "ai.agentflow.ios");
        assert!(apns.sandbox);
        assert_eq!(full.fcm.expect("fcm").service_account_path, "/tmp/fcm.json");
    }

    #[test]
    fn approval_push_message_sanitizes_control_chars_and_truncates() {
        let long_name = format!("Alpha\nBeta\tBot{}", "X".repeat(60));
        let push = build_approval_push(&long_name, "financial", "apr:appr-1");
        assert!(push.body.ends_with(": 돈 쓰기 승인 필요"), "{}", push.body);
        assert!(!push.body.contains('\n'));
        assert!(!push.body.contains('\t'));
        assert_eq!(push.card_id, "apr:appr-1");

        let empty = build_approval_push("   ", "unknown_class", "apr:appr-2");
        assert_eq!(empty.body, "봇: 작업 승인 필요");
    }

    #[test]
    fn resolve_push_target_rejects_non_owner_without_mobile_session() {
        let empty = json!({});
        let err = resolve_push_target_device_id_parts(None, "bot:b1", &empty)
            .expect_err("non-owner actor must be rejected");
        assert_eq!(err.0, StatusCode::FORBIDDEN);
        assert_eq!(err.1, "mobile_session_required");

        let owner_missing =
            resolve_push_target_device_id_parts(None, "desktop_owner:local", &empty)
                .expect_err("owner without deviceId must fail");
        assert_eq!(owner_missing.0, StatusCode::BAD_REQUEST);
        assert_eq!(owner_missing.1, "device_id_required");
    }

    struct ApnsBadDeviceToken;

    impl PushHttpClient for ApnsBadDeviceToken {
        fn post<'a>(
            &'a self,
            _url: &'a str,
            _headers: &'a [(&'a str, String)],
            _body: &'a [u8],
            _http2: bool,
        ) -> PushHttpFuture<'a> {
            Box::pin(async { Ok((400, r#"{"reason":"BadDeviceToken"}"#.to_string())) })
        }
    }

    struct TempPem(std::path::PathBuf);

    impl Drop for TempPem {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[tokio::test]
    async fn invalid_token_deletes_only_matching_device_platform_and_token() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        db.upsert_mobile_push_token("device-a", "fcm", "shared-tok")
            .expect("device a fcm");
        db.upsert_mobile_push_token("device-c", "apns", "shared-tok")
            .expect("device c apns");
        let target_b = db
            .upsert_mobile_push_token("device-b", "apns", "shared-tok")
            .expect("device b apns");
        assert!(
            !db.delete_mobile_push_token_entry("device-b", "apns", "other-tok")
                .expect("mismatch token"),
            "different token must not delete device-b"
        );
        let key = TempPem(std::env::temp_dir().join(format!(
            "af-push-invalid-token-{}.pem",
            uuid::Uuid::new_v4()
        )));
        let made = std::process::Command::new("openssl")
            .args([
                "ecparam",
                "-name",
                "prime256v1",
                "-genkey",
                "-noout",
                "-out",
            ])
            .arg(&key.0)
            .output()
            .expect("openssl");
        assert!(made.status.success());
        let cfg = PushConfig {
            apns: Some(ApnsConfig {
                key_path: key.0.display().to_string(),
                key_id: "KEY".to_string(),
                team_id: "TEAM".to_string(),
                topic: "ai.agentflow.ios".to_string(),
                sandbox: false,
                base_url_override: None,
            }),
            fcm: None,
        };
        let dispatcher = PushDispatcher::new(Arc::new(ApnsBadDeviceToken));
        let sent = dispatcher
            .deliver(
                &db,
                &cfg,
                vec![target_b],
                &PushMessage {
                    body: "test".to_string(),
                    data: vec![],
                },
            )
            .await;
        assert_eq!(sent, 0);
        let remaining = db.list_mobile_push_tokens().expect("list tokens");
        let remaining_keys: Vec<(&str, &str, &str)> = remaining
            .iter()
            .map(|r| (r.device_id.as_str(), r.platform.as_str(), r.token.as_str()))
            .collect();
        assert_eq!(remaining_keys.len(), 2, "{remaining:?}");
        assert!(remaining_keys.contains(&("device-a", "fcm", "shared-tok")));
        assert!(remaining_keys.contains(&("device-c", "apns", "shared-tok")));

        let target_b2 = db
            .upsert_mobile_push_token("device-b", "apns", "shared-tok")
            .expect("device b2 apns");
        let target_d = db
            .upsert_mobile_push_token("device-d", "apns", "shared-tok")
            .expect("device d apns");
        let sent_grouped = dispatcher
            .deliver(
                &db,
                &cfg,
                vec![target_b2, target_d],
                &PushMessage {
                    body: "test".to_string(),
                    data: vec![],
                },
            )
            .await;
        assert_eq!(sent_grouped, 0);
        let remaining_after_group = db
            .list_mobile_push_tokens()
            .expect("list tokens after group");
        let remaining_after_keys: Vec<(&str, &str, &str)> = remaining_after_group
            .iter()
            .map(|r| (r.device_id.as_str(), r.platform.as_str(), r.token.as_str()))
            .collect();
        assert_eq!(remaining_after_keys.len(), 2, "{remaining_after_group:?}");
        assert!(remaining_after_keys.contains(&("device-a", "fcm", "shared-tok")));
        assert!(remaining_after_keys.contains(&("device-c", "apns", "shared-tok")));
    }

    struct RecordingPushHttp {
        captured: Arc<Mutex<Vec<(String, Value)>>>,
    }

    impl PushHttpClient for RecordingPushHttp {
        fn post<'a>(
            &'a self,
            url: &'a str,
            _headers: &'a [(&'a str, String)],
            body: &'a [u8],
            _use_http2: bool,
        ) -> PushHttpFuture<'a> {
            let url = url.to_string();
            let body = body.to_vec();
            let captured = Arc::clone(&self.captured);
            Box::pin(async move {
                if url.ends_with("/oauth/token") {
                    return Ok((
                        200,
                        r#"{"access_token":"mock-fcm-access-token","expires_in":3600}"#.to_string(),
                    ));
                }
                let parsed = serde_json::from_slice(&body).unwrap_or(Value::Null);
                captured
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push((url, parsed));
                Ok((200, "{}".to_string()))
            })
        }
    }

    struct FakePushFixture {
        dir: std::path::PathBuf,
        cfg: PushConfig,
        captured: Arc<Mutex<Vec<(String, Value)>>>,
        dispatcher: PushDispatcher,
    }

    impl Drop for FakePushFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl FakePushFixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("af-quiet-push-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            let ec_raw = dir.join("apns_raw.pem");
            let ec_p8 = dir.join("apns.p8");
            let rsa = dir.join("fcm_rsa.pem");
            let run = |args: &[&str]| {
                let status = std::process::Command::new("openssl")
                    .args(args)
                    .status()
                    .expect("openssl");
                assert!(status.success(), "openssl {args:?}");
            };
            run(&[
                "ecparam",
                "-name",
                "prime256v1",
                "-genkey",
                "-noout",
                "-out",
                &ec_raw.to_string_lossy(),
            ]);
            run(&[
                "pkcs8",
                "-topk8",
                "-nocrypt",
                "-in",
                &ec_raw.to_string_lossy(),
                "-out",
                &ec_p8.to_string_lossy(),
            ]);
            run(&[
                "genpkey",
                "-algorithm",
                "RSA",
                "-pkeyopt",
                "rsa_keygen_bits:2048",
                "-out",
                &rsa.to_string_lossy(),
            ]);
            let service_account = dir.join("fcm-sa.json");
            std::fs::write(
                &service_account,
                json!({
                    "client_email": "push@agentflow.iam.gserviceaccount.com",
                    "private_key": std::fs::read_to_string(&rsa).expect("rsa pem"),
                    "project_id": "agentflow-push-test",
                })
                .to_string(),
            )
            .expect("write service account");
            let cfg = PushConfig {
                apns: Some(ApnsConfig {
                    key_path: ec_p8.to_string_lossy().into_owned(),
                    key_id: "APNSKEY1".to_string(),
                    team_id: "TEAMID1".to_string(),
                    topic: "ai.agentflow.ios".to_string(),
                    sandbox: false,
                    base_url_override: Some("http://127.0.0.1:9".to_string()),
                }),
                fcm: Some(FcmConfig {
                    service_account_path: service_account.to_string_lossy().into_owned(),
                    token_url_override: Some("http://127.0.0.1:9/oauth/token".to_string()),
                    send_url_override: Some("http://127.0.0.1:9/fcm/send".to_string()),
                }),
            };
            let captured = Arc::new(Mutex::new(Vec::new()));
            let dispatcher = PushDispatcher::new(Arc::new(RecordingPushHttp {
                captured: Arc::clone(&captured),
            }));
            Self {
                dir,
                cfg,
                captured,
                dispatcher,
            }
        }

        fn take_captured(&self) -> Vec<(String, Value)> {
            std::mem::take(
                &mut *self
                    .captured
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()),
            )
        }
    }

    fn ts_ms(rfc3339: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(rfc3339)
            .expect("rfc3339")
            .timestamp_millis()
    }

    #[tokio::test]
    async fn quiet_hours_window_inside_outside_and_midnight_crossing() {
        let midnight = MobilePushQuietHours {
            enabled: true,
            start: "22:00".to_string(),
            end: "07:00".to_string(),
            timezone: "Asia/Seoul".to_string(),
        };
        let empty = MobilePushQuietHours {
            enabled: true,
            start: "22:00".to_string(),
            end: "22:00".to_string(),
            timezone: "Asia/Seoul".to_string(),
        };

        let fixture = FakePushFixture::new();
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let msg = PushMessage {
            body: "봇: 보내기 승인 필요".to_string(),
            data: vec![("cardId", "apr:qh-1".to_string())],
        };
        let targets = vec![
            MobilePushTokenRecord {
                device_id: "ios-mid".to_string(),
                platform: "apns".to_string(),
                token: "apns-mid".to_string(),
                updated_at: 1,
                quiet_hours: Some(midnight.clone()),
            },
            MobilePushTokenRecord {
                device_id: "and-mid".to_string(),
                platform: "fcm".to_string(),
                token: "fcm-mid".to_string(),
                updated_at: 1,
                quiet_hours: Some(midnight),
            },
            MobilePushTokenRecord {
                device_id: "ios-empty".to_string(),
                platform: "apns".to_string(),
                token: "apns-empty".to_string(),
                updated_at: 1,
                quiet_hours: Some(empty),
            },
            MobilePushTokenRecord {
                device_id: "ios-bad-tz".to_string(),
                platform: "apns".to_string(),
                token: "apns-bad-tz".to_string(),
                updated_at: 1,
                quiet_hours: Some(MobilePushQuietHours {
                    enabled: true,
                    start: "22:00".to_string(),
                    end: "07:00".to_string(),
                    timezone: "No/Such_Zone".to_string(),
                }),
            },
        ];

        for inside in ["2026-01-15T22:00:00+09:00", "2026-01-16T06:59:00+09:00"] {
            let t = ts_ms(inside);
            assert_eq!(
                fixture
                    .dispatcher
                    .deliver_with_clock(&db, &fixture.cfg, targets.clone(), &msg, || t)
                    .await,
                4
            );
            let sent = fixture.take_captured();
            let apns_mid = sent
                .iter()
                .find(|(u, _)| u.ends_with("/3/device/apns-mid"))
                .expect("apns-mid");
            assert_eq!(apns_mid.1["aps"]["alert"]["body"], msg.body.as_str());
            assert_eq!(apns_mid.1["cardId"], "apr:qh-1");
            assert!(apns_mid.1["aps"].get("sound").is_none());

            let fcm_mid = sent
                .iter()
                .find(|(u, _)| u.ends_with("/fcm/send"))
                .expect("fcm-mid");
            assert_eq!(
                fcm_mid.1["message"]["notification"]["body"],
                msg.body.as_str()
            );
            assert_eq!(fcm_mid.1["message"]["data"]["cardId"], "apr:qh-1");
            assert_eq!(fcm_mid.1["message"]["android"]["priority"], "HIGH");
            assert_eq!(
                fcm_mid.1["message"]["android"]["notification"]["channel_id"],
                FCM_SILENT_CHANNEL_ID
            );

            let apns_empty = sent
                .iter()
                .find(|(u, _)| u.ends_with("/3/device/apns-empty"))
                .expect("apns-empty");
            assert_eq!(apns_empty.1["aps"]["sound"], "default");

            let apns_bad_tz = sent
                .iter()
                .find(|(u, _)| u.ends_with("/3/device/apns-bad-tz"))
                .expect("apns-bad-tz");
            assert_eq!(apns_bad_tz.1["aps"]["sound"], "default");
        }

        for outside in ["2026-01-15T21:59:00+09:00", "2026-01-16T07:00:00+09:00"] {
            let t = ts_ms(outside);
            assert_eq!(
                fixture
                    .dispatcher
                    .deliver_with_clock(&db, &fixture.cfg, targets.clone(), &msg, || t)
                    .await,
                4
            );
            let sent = fixture.take_captured();
            let apns_mid = sent
                .iter()
                .find(|(u, _)| u.ends_with("/3/device/apns-mid"))
                .expect("apns-mid");
            assert_eq!(apns_mid.1["aps"]["sound"], "default");

            let fcm_mid = sent
                .iter()
                .find(|(u, _)| u.ends_with("/fcm/send"))
                .expect("fcm-mid");
            assert_eq!(fcm_mid.1["message"]["android"]["priority"], "HIGH");
            assert!(
                fcm_mid.1["message"]["android"]
                    .get("notification")
                    .is_none()
            );
        }
    }

    #[tokio::test]
    async fn quiet_hours_per_device_db_and_legacy_app_compatibility() {
        let fixture = FakePushFixture::new();
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        db.upsert_mobile_push_token_with_quiet_hours(
            "dev-seoul",
            "apns",
            "apns-seoul",
            Some(MobilePushQuietHours {
                enabled: true,
                start: "22:00".to_string(),
                end: "07:00".to_string(),
                timezone: "Asia/Seoul".to_string(),
            }),
        )
        .expect("register seoul");
        db.upsert_mobile_push_token_with_quiet_hours(
            "dev-ny",
            "fcm",
            "fcm-ny",
            Some(MobilePushQuietHours {
                enabled: true,
                start: "22:00".to_string(),
                end: "07:00".to_string(),
                timezone: "America/New_York".to_string(),
            }),
        )
        .expect("register ny");
        db.upsert_mobile_push_token_with_quiet_hours(
            "dev-disabled",
            "apns",
            "apns-disabled",
            Some(MobilePushQuietHours {
                enabled: false,
                start: "22:00".to_string(),
                end: "07:00".to_string(),
                timezone: "Asia/Seoul".to_string(),
            }),
        )
        .expect("register disabled");
        db.upsert_mobile_push_token("dev-legacy", "apns", "apns-legacy")
            .expect("register legacy");

        let now_ms = ts_ms("2026-01-15T14:30:00Z");
        let msg = PushMessage {
            body: "봇: 보내기 승인 필요".to_string(),
            data: vec![("cardId", "apr:qh-2".to_string())],
        };
        let tokens = db.list_mobile_push_tokens().expect("list tokens");
        assert_eq!(
            fixture
                .dispatcher
                .deliver_with_clock(&db, &fixture.cfg, tokens, &msg, || now_ms)
                .await,
            4
        );
        let sent = fixture.take_captured();
        let seoul = sent
            .iter()
            .find(|(u, _)| u.ends_with("/3/device/apns-seoul"))
            .expect("seoul");
        assert!(seoul.1["aps"].get("sound").is_none());
        let ny = sent
            .iter()
            .find(|(u, _)| u.ends_with("/fcm/send"))
            .expect("ny");
        assert_eq!(ny.1["message"]["token"], "fcm-ny");
        assert!(ny.1["message"]["android"].get("notification").is_none());
        let disabled = sent
            .iter()
            .find(|(u, _)| u.ends_with("/3/device/apns-disabled"))
            .expect("disabled");
        assert_eq!(disabled.1["aps"]["sound"], "default");
        let legacy = sent
            .iter()
            .find(|(u, _)| u.ends_with("/3/device/apns-legacy"))
            .expect("legacy");
        assert_eq!(legacy.1["aps"]["sound"], "default");

        db.upsert_mobile_push_token("dev-seoul", "apns", "apns-seoul")
            .expect("clear seoul quiet hours");
        let tokens_after = db.list_mobile_push_tokens().expect("list tokens after");
        let seoul_row = tokens_after
            .iter()
            .find(|t| t.device_id == "dev-seoul")
            .expect("seoul row");
        assert!(seoul_row.quiet_hours.is_none());
        assert_eq!(
            fixture
                .dispatcher
                .deliver_with_clock(&db, &fixture.cfg, tokens_after, &msg, || now_ms)
                .await,
            4
        );
        let sent_after = fixture.take_captured();
        let seoul_after = sent_after
            .iter()
            .find(|(u, _)| u.ends_with("/3/device/apns-seoul"))
            .expect("seoul after");
        assert_eq!(seoul_after.1["aps"]["sound"], "default");
    }

    #[tokio::test]
    async fn quiet_hours_shared_token_silent_wins_in_both_registration_orders() {
        let fixture = FakePushFixture::new();
        let quiet = MobilePushQuietHours {
            enabled: true,
            start: "22:00".to_string(),
            end: "07:00".to_string(),
            timezone: "Asia/Seoul".to_string(),
        };
        let now_ms = ts_ms("2026-01-15T23:00:00+09:00");
        let msg = PushMessage {
            body: "봇: 보내기 승인 필요".to_string(),
            data: vec![("cardId", "apr:qh-shared".to_string())],
        };

        for (label, first_is_quiet) in [("quiet_first", true), ("loud_first", false)] {
            let db = Arc::new(
                DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                    .expect("open db"),
            );
            let (first_id, first_qh, second_id, second_qh) = if first_is_quiet {
                ("dev-a", Some(quiet.clone()), "dev-b", None)
            } else {
                ("dev-b", None, "dev-a", Some(quiet.clone()))
            };
            db.upsert_mobile_push_token_with_quiet_hours(
                first_id,
                "apns",
                "shared-apns-tok",
                first_qh,
            )
            .expect("register first");
            db.upsert_mobile_push_token_with_quiet_hours(
                second_id,
                "apns",
                "shared-apns-tok",
                second_qh,
            )
            .expect("register second");
            let updated_first: i64 = 1_000;
            let updated_second: i64 = 2_000;
            db.with_conn(|conn| {
                conn.execute_batch(&format!(
                    "UPDATE mobile_push_tokens SET updated_at = {updated_first} WHERE device_id = '{first_id}';
                     UPDATE mobile_push_tokens SET updated_at = {updated_second} WHERE device_id = '{second_id}';"
                ))?;
                Ok(())
            })
            .expect("order updated_at");

            let live: HashSet<String> = ["dev-a".to_string(), "dev-b".to_string()]
                .into_iter()
                .collect();
            let tokens: Vec<_> = db
                .list_mobile_push_tokens()
                .expect("list tokens")
                .into_iter()
                .filter(|entry| live.contains(&entry.device_id))
                .collect();
            assert_eq!(tokens.len(), 2, "{label}");
            assert_eq!(
                fixture
                    .dispatcher
                    .deliver_with_clock(&db, &fixture.cfg, tokens, &msg, || now_ms)
                    .await,
                1,
                "{label}"
            );
            let sent = fixture.take_captured();
            assert_eq!(sent.len(), 1, "{label}: {sent:?}");
            assert!(
                sent[0].0.ends_with("/3/device/shared-apns-tok"),
                "{label}: {sent:?}"
            );
            assert!(sent[0].1["aps"].get("sound").is_none(), "{label}: {sent:?}");

            let now_cfg = PushConfig {
                apns: fixture.cfg.apns.clone(),
                fcm: None,
            };
            let utc_now = Utc::now();
            let active_quiet = MobilePushQuietHours {
                enabled: true,
                start: (utc_now - chrono::Duration::hours(6))
                    .format("%H:%M")
                    .to_string(),
                end: (utc_now + chrono::Duration::hours(6))
                    .format("%H:%M")
                    .to_string(),
                timezone: "UTC".to_string(),
            };
            let quiet_dev = "dev-a";
            db.upsert_mobile_push_token_with_quiet_hours(
                quiet_dev,
                "apns",
                "shared-apns-tok",
                Some(active_quiet),
            )
            .expect("refresh quiet window to cover Utc::now");
            db.with_conn(|conn| {
                conn.execute_batch(&format!(
                    "UPDATE mobile_push_tokens SET updated_at = {updated_first} WHERE device_id = '{first_id}';
                     UPDATE mobile_push_tokens SET updated_at = {updated_second} WHERE device_id = '{second_id}';"
                ))?;
                Ok(())
            })
            .expect("restore updated_at order");
            assert_eq!(
                fixture
                    .dispatcher
                    .notify_approval(
                        &db,
                        &live,
                        &now_cfg,
                        "qh-shared-notify",
                        Some("봇"),
                        Some("write_external"),
                    )
                    .await,
                1,
                "{label}: notify_approval dedups shared token"
            );
            let notified = fixture.take_captured();
            assert_eq!(notified.len(), 1, "{label}: {notified:?}");
            assert!(
                notified[0].0.ends_with("/3/device/shared-apns-tok"),
                "{label}: {notified:?}"
            );
            assert!(
                notified[0].1["aps"].get("sound").is_none(),
                "{label}: notify_approval must be silent: {notified:?}"
            );
        }
    }

    #[tokio::test]
    async fn quiet_hours_per_target_clock_crosses_start_boundary() {
        let fixture = FakePushFixture::new();
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let quiet = MobilePushQuietHours {
            enabled: true,
            start: "22:00".to_string(),
            end: "07:00".to_string(),
            timezone: "Asia/Seoul".to_string(),
        };
        let targets = vec![
            MobilePushTokenRecord {
                device_id: "ios-first".to_string(),
                platform: "apns".to_string(),
                token: "apns-first".to_string(),
                updated_at: 2,
                quiet_hours: Some(quiet.clone()),
            },
            MobilePushTokenRecord {
                device_id: "and-second".to_string(),
                platform: "fcm".to_string(),
                token: "fcm-second".to_string(),
                updated_at: 1,
                quiet_hours: Some(quiet),
            },
        ];
        let msg = PushMessage {
            body: "봇: 보내기 승인 필요".to_string(),
            data: vec![("cardId", "apr:qh-clock".to_string())],
        };
        let mut ticks = [
            ts_ms("2026-01-15T21:59:59+09:00"),
            ts_ms("2026-01-15T22:00:01+09:00"),
        ]
        .into_iter();
        let mut calls = 0usize;
        assert_eq!(
            fixture
                .dispatcher
                .deliver_with_clock(&db, &fixture.cfg, targets, &msg, || {
                    calls += 1;
                    ticks.next().expect("clock tick")
                })
                .await,
            2
        );
        assert_eq!(calls, 2);
        let sent = fixture.take_captured();
        let apns_first = sent
            .iter()
            .find(|(u, _)| u.ends_with("/3/device/apns-first"))
            .expect("apns-first");
        assert_eq!(apns_first.1["aps"]["sound"], "default");
        let fcm_second = sent
            .iter()
            .find(|(u, _)| u.ends_with("/fcm/send"))
            .expect("fcm-second");
        assert_eq!(
            fcm_second.1["message"]["android"]["notification"]["channel_id"],
            FCM_SILENT_CHANNEL_ID
        );
    }

    #[test]
    fn quiet_hours_us_dst_spring_forward_and_fall_back() {
        let spring = MobilePushQuietHours {
            enabled: true,
            start: "02:30".to_string(),
            end: "03:30".to_string(),
            timezone: "America/New_York".to_string(),
        };
        assert!(!is_quiet_hours_now(
            Some(&spring),
            ts_ms("2026-03-08T06:59:00Z")
        ));
        assert!(is_quiet_hours_now(
            Some(&spring),
            ts_ms("2026-03-08T07:00:00Z")
        ));
        assert!(!is_quiet_hours_now(
            Some(&spring),
            ts_ms("2026-03-08T07:30:00Z")
        ));

        let spring_spanning = MobilePushQuietHours {
            enabled: true,
            start: "01:30".to_string(),
            end: "03:30".to_string(),
            timezone: "America/New_York".to_string(),
        };
        assert!(is_quiet_hours_now(
            Some(&spring_spanning),
            ts_ms("2026-03-08T06:30:00Z")
        ));
        assert!(is_quiet_hours_now(
            Some(&spring_spanning),
            ts_ms("2026-03-08T07:00:00Z")
        ));
        assert!(!is_quiet_hours_now(
            Some(&spring_spanning),
            ts_ms("2026-03-08T07:30:00Z")
        ));

        let fall_back = MobilePushQuietHours {
            enabled: true,
            start: "01:00".to_string(),
            end: "02:00".to_string(),
            timezone: "America/New_York".to_string(),
        };
        assert!(!is_quiet_hours_now(
            Some(&fall_back),
            ts_ms("2026-11-01T04:59:00Z")
        ));
        assert!(is_quiet_hours_now(
            Some(&fall_back),
            ts_ms("2026-11-01T05:00:00Z")
        ));
        assert!(is_quiet_hours_now(
            Some(&fall_back),
            ts_ms("2026-11-01T05:59:00Z")
        ));
        assert!(is_quiet_hours_now(
            Some(&fall_back),
            ts_ms("2026-11-01T06:00:00Z")
        ));
        assert!(is_quiet_hours_now(
            Some(&fall_back),
            ts_ms("2026-11-01T06:59:00Z")
        ));
        assert!(!is_quiet_hours_now(
            Some(&fall_back),
            ts_ms("2026-11-01T07:00:00Z")
        ));
    }

    struct AdvancingOauthPushHttp {
        clock: Arc<std::sync::atomic::AtomicI64>,
        advance_to: i64,
        oauth_calls: Arc<std::sync::atomic::AtomicUsize>,
        captured: Arc<Mutex<Vec<(String, Value)>>>,
    }

    impl PushHttpClient for AdvancingOauthPushHttp {
        fn post<'a>(
            &'a self,
            url: &'a str,
            _headers: &'a [(&'a str, String)],
            body: &'a [u8],
            _use_http2: bool,
        ) -> PushHttpFuture<'a> {
            let url = url.to_string();
            let body = body.to_vec();
            let clock = Arc::clone(&self.clock);
            let advance_to = self.advance_to;
            let oauth_calls = Arc::clone(&self.oauth_calls);
            let captured = Arc::clone(&self.captured);
            Box::pin(async move {
                if url.ends_with("/oauth/token") {
                    oauth_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    clock.store(advance_to, std::sync::atomic::Ordering::SeqCst);
                    return Ok((
                        200,
                        r#"{"access_token":"mock-fcm-access-token","expires_in":3600}"#.to_string(),
                    ));
                }
                let parsed = serde_json::from_slice(&body).unwrap_or(Value::Null);
                captured
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push((url, parsed));
                Ok((200, "{}".to_string()))
            })
        }
    }

    #[tokio::test]
    async fn quiet_hours_evaluates_clock_after_auth_token_acquisition() {
        let fixture = FakePushFixture::new();
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let clock = Arc::new(std::sync::atomic::AtomicI64::new(ts_ms(
            "2026-01-15T21:59:59+09:00",
        )));
        let oauth_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let captured = Arc::new(Mutex::new(Vec::new()));
        let dispatcher = PushDispatcher::new(Arc::new(AdvancingOauthPushHttp {
            clock: Arc::clone(&clock),
            advance_to: ts_ms("2026-01-15T22:00:01+09:00"),
            oauth_calls: Arc::clone(&oauth_calls),
            captured: Arc::clone(&captured),
        }));
        let quiet = MobilePushQuietHours {
            enabled: true,
            start: "22:00".to_string(),
            end: "07:00".to_string(),
            timezone: "Asia/Seoul".to_string(),
        };
        let msg = PushMessage {
            body: "봇: 보내기 승인 필요".to_string(),
            data: vec![("cardId", "apr:qh-oauth".to_string())],
        };
        let fcm_target = vec![MobilePushTokenRecord {
            device_id: "and-oauth".to_string(),
            platform: "fcm".to_string(),
            token: "fcm-oauth".to_string(),
            updated_at: 1,
            quiet_hours: Some(quiet.clone()),
        }];
        let mut fcm_clock_calls = 0usize;
        assert_eq!(
            dispatcher
                .deliver_with_clock(&db, &fixture.cfg, fcm_target, &msg, || {
                    fcm_clock_calls += 1;
                    clock.load(std::sync::atomic::Ordering::SeqCst)
                })
                .await,
            1
        );
        assert_eq!(oauth_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(fcm_clock_calls, 1);
        let sent = std::mem::take(
            &mut *captured
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        assert_eq!(sent.len(), 1);
        assert!(sent[0].0.ends_with("/fcm/send"));
        assert_eq!(
            sent[0].1["message"]["android"]["notification"]["channel_id"],
            FCM_SILENT_CHANNEL_ID
        );

        let apns_target = vec![MobilePushTokenRecord {
            device_id: "ios-auth".to_string(),
            platform: "apns".to_string(),
            token: "apns-auth".to_string(),
            updated_at: 1,
            quiet_hours: Some(quiet),
        }];
        let bad_apns_cfg = PushConfig {
            apns: Some(ApnsConfig {
                key_path: fixture
                    .dir
                    .join("missing.p8")
                    .to_string_lossy()
                    .into_owned(),
                key_id: "APNSKEY1".to_string(),
                team_id: "TEAMID1".to_string(),
                topic: "ai.agentflow.ios".to_string(),
                sandbox: false,
                base_url_override: Some("http://127.0.0.1:9".to_string()),
            }),
            fcm: None,
        };
        let mut failed_clock_calls = 0usize;
        assert_eq!(
            dispatcher
                .deliver_with_clock(&db, &bad_apns_cfg, apns_target.clone(), &msg, || {
                    failed_clock_calls += 1;
                    clock.load(std::sync::atomic::Ordering::SeqCst)
                })
                .await,
            0
        );
        assert_eq!(failed_clock_calls, 0);

        let mut ok_clock_calls = 0usize;
        assert_eq!(
            dispatcher
                .deliver_with_clock(&db, &fixture.cfg, apns_target, &msg, || {
                    ok_clock_calls += 1;
                    clock.load(std::sync::atomic::Ordering::SeqCst)
                })
                .await,
            1
        );
        assert_eq!(ok_clock_calls, 1);
        let apns_sent = captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(apns_sent.len(), 1);
        assert!(apns_sent[0].0.ends_with("/3/device/apns-auth"));
        assert!(apns_sent[0].1["aps"].get("sound").is_none());
    }

    #[test]
    fn parse_push_quiet_hours_enforces_strict_hhmm_and_timezone() {
        assert_eq!(
            parse_push_quiet_hours(&json!({
                "quietHours": {
                    "enabled": true,
                    "start": "22:00",
                    "end": "07:00",
                    "timezone": "Asia/Seoul",
                }
            }))
            .expect("valid midnight range"),
            Some(MobilePushQuietHours {
                enabled: true,
                start: "22:00".to_string(),
                end: "07:00".to_string(),
                timezone: "Asia/Seoul".to_string(),
            })
        );
        assert!(
            parse_push_quiet_hours(&json!({
                "quietHours": {
                    "enabled": true,
                    "start": "22:00",
                    "end": "22:00",
                    "timezone": "Asia/Seoul",
                }
            }))
            .expect("valid empty range")
            .is_some()
        );
        assert!(
            parse_push_quiet_hours(&json!({ "quietHours": null }))
                .expect("null clears")
                .is_none()
        );
        assert!(
            parse_push_quiet_hours(&json!({}))
                .expect("missing clears")
                .is_none()
        );
        for bad in [
            json!("night"),
            json!({ "start": "22:00", "end": "07:00", "timezone": "Asia/Seoul" }),
            json!({ "enabled": "yes", "start": "22:00", "end": "07:00", "timezone": "Asia/Seoul" }),
            json!({ "enabled": true, "start": "22:00", "end": "07:00", "timezone": "No/Such_Zone" }),
            json!({ "enabled": true, "start": "22:00", "end": "07:00", "timezone": "   " }),
            json!({ "enabled": true, "start": "22:00", "end": "07:00" }),
            json!({ "enabled": true, "start": "24:00", "end": "07:00", "timezone": "Asia/Seoul" }),
            json!({ "enabled": true, "start": "7:5", "end": "07:00", "timezone": "Asia/Seoul" }),
            json!({ "enabled": true, "start": "07 : 05", "end": "07:00", "timezone": "Asia/Seoul" }),
            json!({ "enabled": true, "start": "007:005", "end": "07:00", "timezone": "Asia/Seoul" }),
            json!({ "enabled": true, "start": "+09:+05", "end": "07:00", "timezone": "Asia/Seoul" }),
            json!({ "enabled": true, "start": "22:00", "end": "07:60", "timezone": "Asia/Seoul" }),
            json!({ "enabled": true, "start": "night", "end": "07:00", "timezone": "Asia/Seoul" }),
        ] {
            assert!(
                parse_push_quiet_hours(&json!({ "quietHours": bad })).is_err(),
                "expected reject for {bad}"
            );
        }
    }
}
