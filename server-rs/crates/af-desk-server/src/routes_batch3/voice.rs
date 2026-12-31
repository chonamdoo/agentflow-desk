use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use af_desk_db::{settings::try_read_settings_json, write::new_uuid};
use af_redact::redact_sensitive_text;
use bytes::Bytes;
use http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderName, X_CONTENT_TYPE_OPTIONS};
use http::{HeaderMap, HeaderValue, Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{io::AsyncWriteExt, process::Command, sync::watch};
use url::Url;

use crate::http_primitives::parse_query_map;
use crate::http_primitives::{parse_json_body_opts, validate_ssrf_remote_image_url};
use crate::routes_batch3::{Batch3Context, connectors_runtime::resolve_vault};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::vault::scrub_child_command_env;

const MAX_AUDIO_BYTES: usize = 25 * 1024 * 1024;
const LOCAL_SR: u32 = 16_000;
const MODEL_REV: &str = "5359861c739e955e79d9a303bcbc70fb988958b1";
const RUNTIME_KEY: &str = "runtime";
const WHISPER_UNSUP: &str = "Local STT expects 16-bit PCM mono 16 kHz WAV";
const EXTS: &str = "wav:.wav mp4:.m4a m4a:.m4a aac:.m4a mpeg:.mp3 mp3:.mp3 aiff:.aiff aif:.aiff caf:.caf ogg:.ogg webm:.webm";
const NOISE: &str = "silence|blank audio|blank_audio|music|inaudible|noise";
const TTS_FMTS: &str = "mp3_22050_32 mp3_44100_64 mp3_44100_128 mp3_44100_192";
const CURL_KEEP: &str = "PATH SYSTEMROOT SSL_CERT_FILE SSL_CERT_DIR CURL_CA_BUNDLE";
const CLOUD_STT_EL: &str =
    "elevenlabs.apiKey|ElevenLabs|model_id|scribe_v2|language_code|/v1/speech-to-text";
const CLOUD_STT_OA: &str =
    "openai.apiKey|OpenAI|model|gpt-4o-mini-transcribe|language|/v1/audio/transcriptions";

const MODEL_SPECS: &[&str] = &[
    "tiny.en|c77c5766f1cef09b6b7d47f21b546cbddd4157886b3b5d6d4f709e91e66c7c2b|32166155|Tiny (English)|Fastest, lower accuracy|0",
    "tiny|818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7|32152673|Tiny|Fastest, lower accuracy, many languages|0",
    "base.en|4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f|59721011|Base (English)|Fast, good accuracy|1",
    "base|422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898|59707625|Base|Fast, good accuracy, many languages|0",
    "small.en|bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30|190098681|Small (English)|Slower, best accuracy|0",
    "small|ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb|190085487|Small|Slower, best accuracy, many languages|0",
];

/// Pinned SHA-256 metadata for a `whisper-cli` runtime binary.
#[derive(Debug, Clone)]
pub struct VoiceRuntimePin {
    pub version: String,
    pub url: Option<String>,
    pub sha256: String,
    pub bytes: u64,
    pub local_bin: Option<PathBuf>,
}

/// Pinned SHA-256 metadata for a downloadable GGML Whisper model.
#[derive(Debug, Clone)]
pub struct VoiceModelPin {
    pub id: String,
    pub file: String,
    pub url: String,
    pub sha256: String,
    pub bytes: u64,
    pub label: String,
    pub hint: String,
    pub english_only: bool,
    pub recommended: bool,
}

/// Test-only overrides for offline voice E2E verification without paid calls.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Default)]
pub struct VoiceTestConfig {
    pub platform: Option<String>,
    pub unsupported_reason: Option<String>,
    pub runtime_pin: Option<VoiceRuntimePin>,
    pub model_pins: Option<Vec<VoiceModelPin>>,
    pub say_bin: Option<PathBuf>,
    pub afconvert_bin: Option<PathBuf>,
    pub elevenlabs_base_url: Option<String>,
    pub openai_base_url: Option<String>,
    pub allow_test_http: bool,
}

struct DownloadJob {
    received: Arc<AtomicU64>,
    cancel_tx: watch::Sender<bool>,
    handle: tokio::task::JoinHandle<()>,
}

/// Shared runtime state for local Whisper downloads and serialized transcriptions.
#[derive(Default)]
pub struct VoiceEngineState {
    jobs: Mutex<HashMap<String, DownloadJob>>,
    errors: Mutex<HashMap<String, String>>,
    transcribe_lock: tokio::sync::Mutex<()>,
    #[cfg(any(test, feature = "test-support"))]
    test_config: Mutex<Option<VoiceTestConfig>>,
}

impl VoiceEngineState {
    /// Installs or clears test overrides for offline local/cloud voice E2E tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_config(&self, cfg: Option<VoiceTestConfig>) {
        if let Ok(mut g) = self.test_config.lock() {
            *g = cfg;
        }
    }
}

struct TempDirGuard(PathBuf);
impl TempDirGuard {
    pub fn new(p: &str) -> Result<Self, VoiceErr> {
        let d = std::env::temp_dir().join(format!("af-voice-{p}-{}", new_uuid()));
        fs::create_dir_all(&d).map_err(io_err)?;
        Ok(Self(d))
    }
}
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct VoiceErr(StatusCode, &'static str, String);
impl VoiceErr {
    fn resp(self, c: &Batch3Context<'_>) -> Response<Full<Bytes>> {
        json_error_opts(self.0, self.1, &self.2, c.csp_host, c.skip_csp)
    }
}
type RespRes = Result<Response<Full<Bytes>>, VoiceErr>;
fn ve(s: StatusCode, c: &'static str, m: impl Into<String>) -> VoiceErr {
    VoiceErr(s, c, m.into())
}
fn bad_req(c: &'static str, m: impl Into<String>) -> VoiceErr {
    ve(StatusCode::BAD_REQUEST, c, m)
}
fn unavail(c: &'static str, m: impl Into<String>) -> VoiceErr {
    ve(StatusCode::SERVICE_UNAVAILABLE, c, m)
}
fn bad_gw(c: &'static str, m: impl Into<String>) -> VoiceErr {
    ve(StatusCode::BAD_GATEWAY, c, m)
}
fn io_err(e: impl std::fmt::Display) -> VoiceErr {
    ve(
        StatusCode::INTERNAL_SERVER_ERROR,
        "voice_io_error",
        e.to_string(),
    )
}
fn ok_json(c: &Batch3Context<'_>, v: &Value) -> RespRes {
    Ok(json_response_opts(
        StatusCode::OK,
        v,
        c.csp_host,
        c.skip_csp,
    ))
}
fn write_temp(dir: &Path, name: &str, data: &[u8]) -> Result<PathBuf, VoiceErr> {
    let p = dir.join(name);
    fs::write(&p, data).map_err(io_err)?;
    Ok(p)
}
fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn norm_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn jstr<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}
fn qstr<'a>(q: &'a BTreeMap<String, String>, k: &str) -> Option<&'a str> {
    q.get(k).map(String::as_str)
}
fn cfg_str<'a>(v: &'a Value, ptr: &str) -> Option<&'a str> {
    v.pointer(ptr).and_then(Value::as_str)
}
fn ev(k: &str) -> Option<String> {
    std::env::var(k)
        .ok()
        .map(|s| s.trim().into())
        .filter(|s: &String| !s.is_empty())
}
fn o(s: &str) -> &OsStr {
    OsStr::new(s)
}
fn hparam(line: &str, name: &str) -> Option<String> {
    line.split(';').skip(1).find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case(name)
            .then(|| v.trim().trim_matches('"').into())
    })
}

struct ResolvedEnv {
    platform: String,
    unsupported_reason: Option<String>,
    runtime_pin: Option<VoiceRuntimePin>,
    models: Vec<VoiceModelPin>,
    say_bin: Option<PathBuf>,
    afconvert_bin: Option<PathBuf>,
    elevenlabs_base_url: String,
    openai_base_url: String,
    allow_test_http: bool,
}

fn resolve_voice_env(state: &VoiceEngineState) -> ResolvedEnv {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        x => x,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        x => x,
    };
    let (pin, reason) = match (
        ev("AFDESK_WHISPER_CLI_BIN"),
        ev("AFDESK_WHISPER_CLI_SHA256").map(|s| s.to_ascii_lowercase()),
    ) {
        (Some(b), Some(s)) if is_sha256(&s) => {
            let p = PathBuf::from(b);
            let bytes = fs::metadata(&p).map_or(0, |m| m.len());
            (
                Some(VoiceRuntimePin {
                    version: "1.7.4".into(),
                    url: None,
                    sha256: s,
                    bytes,
                    local_bin: Some(p),
                }),
                None,
            )
        }
        (Some(_), Some(_)) => (
            None,
            Some("AFDESK_WHISPER_CLI_SHA256 must be 64 hex chars".into()),
        ),
        (Some(_), None) | (None, Some(_)) => {
            (None, Some("Both BIN and SHA-256 env vars required".into()))
        }
        (None, None) => (
            None,
            Some("No SHA-256 pinned whisper-cli runtime configured".into()),
        ),
    };
    let base = format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/{MODEL_REV}");
    let models = MODEL_SPECS
        .iter()
        .map(|raw| {
            let v: Vec<&str> = raw.split('|').collect();
            let file = format!("ggml-{}-q5_1.bin", v[0]);
            VoiceModelPin {
                id: v[0].into(),
                url: format!("{base}/{file}"),
                file,
                sha256: v[1].into(),
                bytes: v[2].parse().unwrap_or(0),
                label: v[3].into(),
                hint: v[4].into(),
                english_only: v[0].ends_with(".en"),
                recommended: v[5] == "1",
            }
        })
        .collect();
    let mac = |p| (cfg!(target_os = "macos") && Path::new(p).exists()).then(|| PathBuf::from(p));
    let env = ResolvedEnv {
        platform: format!("{os}-{arch}"),
        unsupported_reason: reason,
        runtime_pin: pin,
        models,
        say_bin: mac("/usr/bin/say"),
        afconvert_bin: mac("/usr/bin/afconvert"),
        elevenlabs_base_url: "https://api.elevenlabs.io".into(),
        openai_base_url: "https://api.openai.com".into(),
        allow_test_http: false,
    };
    #[cfg(any(test, feature = "test-support"))]
    let env = if let Some(c) = state.test_config.lock().ok().and_then(|g| g.clone()) {
        let mut env = env;
        if c.runtime_pin.is_some() {
            env.unsupported_reason = None;
        }
        env.unsupported_reason = c.unsupported_reason.or(env.unsupported_reason);
        env.platform = c.platform.unwrap_or(env.platform);
        env.models = c.model_pins.unwrap_or(env.models);
        env.elevenlabs_base_url = c.elevenlabs_base_url.unwrap_or(env.elevenlabs_base_url);
        env.openai_base_url = c.openai_base_url.unwrap_or(env.openai_base_url);
        env.runtime_pin = c.runtime_pin.or(env.runtime_pin);
        env.say_bin = c.say_bin.or(env.say_bin);
        env.afconvert_bin = c.afconvert_bin.or(env.afconvert_bin);
        env.allow_test_http = c.allow_test_http;
        env
    } else {
        env
    };
    #[cfg(not(any(test, feature = "test-support")))]
    let _ = state;
    env
}

fn require_local_pin(env: &ResolvedEnv) -> Result<&VoiceRuntimePin, VoiceErr> {
    if let Some(r) = &env.unsupported_reason {
        return Err(unavail("local_unavailable", r));
    }
    env.runtime_pin
        .as_ref()
        .ok_or_else(|| unavail("local_unavailable", "Local Whisper unsupported"))
}
fn find_model<'a>(env: &'a ResolvedEnv, id: &str) -> Result<&'a VoiceModelPin, VoiceErr> {
    env.models
        .iter()
        .find(|m| m.id == id)
        .ok_or_else(|| bad_req("unknown_model", format!("Unknown Whisper model: {id}")))
}
fn runtime_bin_path(data_dir: &Path, env: &ResolvedEnv) -> PathBuf {
    if let Some(local) = env.runtime_pin.as_ref().and_then(|p| p.local_bin.as_ref()) {
        return local.clone();
    }
    let ver = env
        .runtime_pin
        .as_ref()
        .map(|p| p.version.as_str())
        .unwrap_or("1.7.4");
    let exe = if cfg!(windows) {
        "whisper-cli.exe"
    } else {
        "whisper-cli"
    };
    data_dir
        .join("models/whisper/runtime")
        .join(format!("{}-{ver}", env.platform))
        .join(exe)
}
fn model_path(data_dir: &Path, pin: &VoiceModelPin) -> PathBuf {
    data_dir.join("models/whisper").join(&pin.file)
}
fn partial_path(target: &Path) -> PathBuf {
    PathBuf::from(format!("{}.part", target.display()))
}
fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn verify_file_sha256(path: &Path, sha256: &str, exp_bytes: Option<u64>) -> Result<u64, String> {
    if !is_sha256(sha256) {
        return Err("Missing SHA-256 pin".into());
    }
    let mut f = fs::File::open(path).map_err(|e| format!("Open: {e}"))?;
    let sz = f.metadata().map_err(|e| format!("Stat: {e}"))?.len();
    if let Some(exp) = exp_bytes
        && sz != exp
    {
        return Err(format!("Size mismatch: expected {exp}, got {sz}"));
    }
    let (mut h, mut buf) = (Sha256::new(), vec![0u8; 64 * 1024]);
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("Read: {e}"))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let exp = sha256.to_ascii_lowercase();
    if got != exp {
        return Err(format!("SHA-256 mismatch: expected {exp}, got {got}"));
    }
    Ok(sz)
}

fn check_bin(p: &Path, sha: &str, exp: Option<u64>, model: Option<&str>) -> Result<(), VoiceErr> {
    let (mc, sc) = if model.is_some() {
        ("local_model_missing", "local_model_checksum_mismatch")
    } else {
        ("local_runtime_missing", "local_runtime_checksum_mismatch")
    };
    if !p.exists() {
        let mm = model.map_or_else(
            || "Local `whisper-cli` missing".into(),
            |id| format!("Whisper model `{id}` missing"),
        );
        return Err(unavail(mc, mm));
    }
    verify_file_sha256(p, sha, exp)
        .map(|_| ())
        .map_err(|e| unavail(sc, e))
}

fn entry_status(
    state: &VoiceEngineState,
    key: &str,
    target: &Path,
    pin: Option<(&str, Option<u64>)>,
) -> (&'static str, u64, Option<u64>, Option<String>) {
    if let Ok(j) = state.jobs.lock()
        && let Some(x) = j.get(key)
    {
        let rx = x.received.load(Ordering::Relaxed);
        return ("downloading", rx, None, None);
    }
    let partial = file_len(&partial_path(target));
    if let Ok(m) = state.errors.lock()
        && let Some(e) = m.get(key)
    {
        return ("failed", partial, None, Some(e.clone()));
    }
    if let Some((sha, exp)) = pin
        && target.exists()
    {
        return match verify_file_sha256(target, sha, exp) {
            Ok(sz) => ("installed", sz, Some(sz), None),
            Err(e) => ("failed", 0, None, Some(e)),
        };
    }
    ("missing", partial, None, None)
}

fn build_local_stt_status(data_dir: &Path, state: &VoiceEngineState) -> Value {
    if let Ok(mut jobs) = state.jobs.lock() {
        jobs.retain(|_, j| !j.handle.is_finished());
    }
    let env = resolve_voice_env(state);
    let supported = env.unsupported_reason.is_none() && env.runtime_pin.is_some();
    let rt_path = runtime_bin_path(data_dir, &env);
    let (rt_ver, rt_tot) = env
        .runtime_pin
        .as_ref()
        .map_or(("1.7.4", 0), |p| (p.version.as_str(), p.bytes));
    let rt_pin = env
        .runtime_pin
        .as_ref()
        .map(|p| (p.sha256.as_str(), (p.bytes > 0).then_some(p.bytes)));
    let (mut rt_st, rt_rec, rt_sz, mut rt_err) = entry_status(state, RUNTIME_KEY, &rt_path, rt_pin);
    if rt_st == "missing"
        && !supported
        && ev("AFDESK_WHISPER_CLI_BIN").is_some()
        && let Some(r) = env
            .unsupported_reason
            .as_ref()
            .filter(|r| r.contains("SHA-256"))
    {
        (rt_st, rt_err) = ("failed", Some(r.clone()));
    }
    let models: Vec<Value> = env.models.iter().map(|p| {
        let (st, rec, sz, err) = entry_status(state, &p.id, &model_path(data_dir, p), Some((&p.sha256, Some(p.bytes))));
        json!({ "id": p.id, "label": p.label, "hint": p.hint, "englishOnly": p.english_only, "recommended": p.recommended, "state": st, "receivedBytes": rec, "totalBytes": p.bytes, "sizeOnDisk": sz, "error": err })
    }).collect();
    json!({ "supported": supported, "platform": env.platform, "unsupportedReason": env.unsupported_reason, "runtime": { "version": rt_ver, "state": rt_st, "receivedBytes": rt_rec, "totalBytes": rt_tot, "sizeOnDisk": rt_sz, "error": rt_err }, "models": models, "location": data_dir.join("models/whisper").display().to_string() })
}

fn validate_url(raw: &str, allow_http: bool) -> Result<(Url, bool), VoiceErr> {
    let parsed = Url::parse(raw).map_err(|_| bad_req("invalid_url", "Invalid URL"))?;
    let host_ok = matches!(
        parsed.host_str(),
        Some("127.0.0.1" | "localhost" | "::1" | "[::1]")
    );
    let local = allow_http && parsed.scheme() == "http" && host_ok;
    if !local && parsed.scheme() != "https" {
        return Err(ve(
            StatusCode::FORBIDDEN,
            "ssrf_blocked",
            "URL must use https://",
        ));
    }
    if !local {
        validate_ssrf_remote_image_url(raw)
            .map_err(|m| ve(StatusCode::FORBIDDEN, "ssrf_blocked", m))?;
    }
    Ok((parsed, local))
}

fn build_curl_cmd(local: bool, max_redirs: &str, secs: u64) -> Command {
    let mut cmd = Command::new("curl");
    let proto = if local { "=http,https" } else { "=https" };
    let t = secs.to_string();
    cmd.env_clear().args([
        "-sS",
        "--proto",
        proto,
        "--connect-timeout",
        "10",
        "--max-time",
        &t,
    ]);
    if max_redirs != "0" {
        cmd.args(["-L", "--max-redirs", max_redirs]);
    }
    for k in CURL_KEEP.split(' ') {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    cmd
}

async fn exec_cmd(
    mut cmd: Command,
    sin: Option<&[u8]>,
    secs: u64,
    code: &'static str,
    lbl: &str,
) -> Result<std::process::Output, VoiceErr> {
    let si = if sin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    cmd.stdin(si)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    scrub_child_command_env(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| bad_gw(code, format!("`{lbl}` spawn: {e}")))?;
    if let (Some(b), Some(mut s)) = (sin, child.stdin.take()) {
        let _ = s.write_all(b).await;
        let _ = s.shutdown().await;
    }
    let out = tokio::time::timeout(Duration::from_secs(secs), child.wait_with_output())
        .await
        .map_err(|_| bad_gw(code, format!("`{lbl}` timeout")))?
        .map_err(|e| bad_gw(code, format!("`{lbl}` I/O: {e}")))?;
    if !out.status.success() {
        let m = redact_sensitive_text(&String::from_utf8_lossy(&out.stderr));
        return Err(bad_gw(
            code,
            format!("`{lbl}` ({}): {}", out.status, m.trim()),
        ));
    }
    Ok(out)
}

struct DlSpec(String, String, PathBuf, String, u64, bool, bool);

async fn run_download(
    spec: DlSpec,
    counter: &Arc<AtomicU64>,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    let DlSpec(_, url, target, sha, bytes, allow_http, exe) = spec;
    if !is_sha256(&sha) {
        return Err("Missing SHA-256 pin".into());
    }
    let (parsed, local) = validate_url(&url, allow_http).map_err(|e| e.2)?;
    if let Some(p) = target.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let partial = partial_path(&target);
    let mut existing = file_len(&partial);
    if bytes > 0 && existing >= bytes {
        let _ = fs::remove_file(&partial);
        existing = 0;
    }
    counter.store(existing, Ordering::Relaxed);
    let mut cmd = build_curl_cmd(local, "5", 600);
    cmd.arg("--fail-with-body");
    if existing > 0 {
        cmd.args(["-C", "-"]);
    }
    cmd.arg("-o").arg(&partial).arg(parsed.as_str());
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    scrub_child_command_env(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    loop {
        if *cancel_rx.borrow() {
            let _ = child.kill().await;
            let _ = child.wait().await;
            let _ = fs::remove_file(&partial);
            return Err("Cancelled".into());
        }
        match child.try_wait() {
            Ok(Some(st)) if !st.success() => {
                let out = child.wait_with_output().await.ok();
                let m = out
                    .map(|o| String::from_utf8_lossy(&o.stderr).trim().into())
                    .unwrap_or_else(String::new);
                return Err(format!("Download ({st}): {m}"));
            }
            Ok(Some(_)) => break,
            Ok(None) => {
                counter.store(file_len(&partial), Ordering::Relaxed);
                tokio::select! { _ = cancel_rx.changed() => {} _ = tokio::time::sleep(Duration::from_millis(50)) => {} }
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    let len =
        verify_file_sha256(&partial, &sha, (bytes > 0).then_some(bytes)).inspect_err(|_| {
            let _ = fs::remove_file(&partial);
            let _ = fs::remove_file(&target);
        })?;
    counter.store(len, Ordering::Relaxed);
    #[cfg(unix)]
    if exe {
        let mut p = fs::metadata(&partial)
            .map_err(|e| e.to_string())?
            .permissions();
        p.set_mode(0o755);
        fs::set_permissions(&partial, p).map_err(|e| e.to_string())?;
    }
    fs::rename(&partial, &target).map_err(|e| e.to_string())
}

fn spawn_dl(state: &Arc<VoiceEngineState>, spec: DlSpec) {
    let Ok(mut jobs) = state.jobs.lock() else {
        return;
    };
    if jobs.contains_key(&spec.0) {
        return;
    }
    if let Ok(mut e) = state.errors.lock() {
        e.remove(&spec.0);
    }
    let received = Arc::new(AtomicU64::new(0));
    let (rec_c, st_c, key) = (Arc::clone(&received), Arc::clone(state), spec.0.clone());
    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    let handle = tokio::spawn(async move {
        let k = spec.0.clone();
        if let Err(e) = run_download(spec, &rec_c, &mut cancel_rx).await
            && !*cancel_rx.borrow()
            && let Ok(mut errs) = st_c.errors.lock()
        {
            errs.insert(k.clone(), e);
        }
        if let Ok(mut j) = st_c.jobs.lock() {
            j.remove(&k);
        }
    });
    jobs.insert(
        key,
        DownloadJob {
            received,
            cancel_tx,
            handle,
        },
    );
}

async fn handle_local_download(model_id: &str, ctx: &Batch3Context<'_>) -> RespRes {
    let vs = Arc::clone(&ctx.state.voice_state);
    let env = resolve_voice_env(&vs);
    let pin = find_model(&env, model_id)?.clone();
    let rt = require_local_pin(&env)?.clone();
    let (rt_path, m_path) = (
        runtime_bin_path(ctx.data_dir, &env),
        model_path(ctx.data_dir, &pin),
    );
    let need =
        |p: &Path, s: &str, b: Option<u64>| !p.exists() || verify_file_sha256(p, s, b).is_err();
    if need(&rt_path, &rt.sha256, (rt.bytes > 0).then_some(rt.bytes)) {
        let u = rt
            .url
            .ok_or_else(|| unavail("local_runtime_unverified", "Pinned whisper-cli missing"))?;
        spawn_dl(
            &vs,
            DlSpec(
                RUNTIME_KEY.into(),
                u,
                rt_path,
                rt.sha256,
                rt.bytes,
                env.allow_test_http,
                true,
            ),
        );
    }
    if need(&m_path, &pin.sha256, Some(pin.bytes)) {
        spawn_dl(
            &vs,
            DlSpec(
                pin.id,
                pin.url,
                m_path,
                pin.sha256,
                pin.bytes,
                env.allow_test_http,
                false,
            ),
        );
    }
    ok_json(ctx, &build_local_stt_status(ctx.data_dir, &vs))
}

async fn handle_local_delete(model_id: &str, ctx: &Batch3Context<'_>) -> RespRes {
    let vs = &ctx.state.voice_state;
    let env = resolve_voice_env(vs);
    let pin = find_model(&env, model_id)?;
    if let Some(job) = vs.jobs.lock().ok().and_then(|mut j| j.remove(&pin.id)) {
        let _ = job.cancel_tx.send(true);
        let _ = job.handle.await;
    }
    if let Ok(mut errs) = vs.errors.lock() {
        errs.remove(&pin.id);
    }
    let p = model_path(ctx.data_dir, pin);
    let _ = fs::remove_file(&p);
    let _ = fs::remove_file(partial_path(&p));
    ok_json(ctx, &build_local_stt_status(ctx.data_dir, vs))
}

fn parse_wav(bytes: &[u8]) -> Result<f64, VoiceErr> {
    if bytes.is_empty() {
        return Err(bad_req("empty_audio", "No audio was sent"));
    }
    let unsup = |d: &str| {
        ve(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_audio",
            format!("{WHISPER_UNSUP} ({d})."),
        )
    };
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(unsup("not WAV"));
    }
    let u16le = |o: usize| u16::from_le_bytes(bytes[o..o + 2].try_into().unwrap());
    let u32le = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let (mut fmt, mut off) = (None, 12usize);
    while off + 8 <= bytes.len() {
        let (id, decl, body) = (&bytes[off..off + 4], u32le(off + 4) as usize, off + 8);
        if id == b"fmt " && body + 16 <= bytes.len() {
            fmt = Some((
                u16le(body),
                u16le(body + 2),
                u32le(body + 4),
                u16le(body + 14),
            ));
        } else if id == b"data" {
            let (tag, ch, rate, bits) = fmt.ok_or_else(|| unsup("missing fmt"))?;
            let bad = match (tag, bits, ch, rate) {
                (t, _, _, _) if t != 1 && t != 0xFFFE => Some("not PCM".into()),
                (_, b, _, _) if b != 16 => Some(format!("{b}-bit")),
                (_, _, c, _) if c != 1 => Some(format!("{c} ch")),
                (_, _, _, r) if r != LOCAL_SR => Some(format!("{r} Hz")),
                _ => None,
            };
            if let Some(m) = bad {
                return Err(unsup(&m));
            }
            let dur = ((decl.min(bytes.len().saturating_sub(body)) & !1) as f64)
                / ((LOCAL_SR as f64) * 2.0);
            if dur > 120.0 {
                return Err(ve(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "audio_too_long",
                    "Audio > 120s",
                ));
            }
            if dur < 0.1 {
                return Err(bad_req("empty_audio", "Recording too short"));
            }
            return Ok(dur);
        }
        let Some(next) = body.checked_add(decl.saturating_add(decl % 2)) else {
            break;
        };
        off = next;
    }
    Err(unsup("no audio data"))
}

fn find_sub(h: &[u8], n: &[u8]) -> Option<usize> {
    (!n.is_empty() && h.len() >= n.len())
        .then(|| h.windows(n.len()).position(|w| w == n))
        .flatten()
}

fn extract_multipart_file(ct: &str, body: &[u8]) -> Result<(Vec<u8>, String, String), VoiceErr> {
    let b = hparam(ct, "boundary")
        .filter(|b| !b.is_empty())
        .ok_or_else(|| bad_req("invalid_multipart", "Missing boundary"))?;
    let (marker, mut pos) = (format!("--{b}").into_bytes(), 0usize);
    while let Some(rel) = find_sub(&body[pos..], &marker) {
        let s = pos + rel + marker.len();
        if body.get(s..s + 2) == Some(b"--") {
            break;
        }
        let after = if body.get(s..s + 2) == Some(b"\r\n") {
            s + 2
        } else if body.get(s..s + 1) == Some(b"\n") {
            s + 1
        } else {
            pos = s;
            continue;
        };
        let sep = find_sub(&body[after..], b"\r\n\r\n")
            .map(|p| (after + p, 4))
            .or_else(|| find_sub(&body[after..], b"\n\n").map(|p| (after + p, 2)));
        let (hdr_end, slen) = sep.ok_or_else(|| bad_req("empty_audio", "Malformed multipart"))?;
        let cs = hdr_end + slen;
        let next = find_sub(&body[cs..], &marker).map_or(body.len(), |p| cs + p);
        let raw_part = &body[cs..next];
        let payload = raw_part
            .strip_suffix(b"\r\n")
            .or_else(|| raw_part.strip_suffix(b"\n"))
            .unwrap_or(raw_part);
        let (mut field, mut fname, mut ptype) =
            (None, "speech".into(), "application/octet-stream".into());
        for line in String::from_utf8_lossy(&body[after..hdr_end]).lines() {
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            if k.trim().eq_ignore_ascii_case("content-disposition") {
                field = hparam(v, "name").or(field);
                if let Some(f) = hparam(v, "filename").filter(|f| !f.is_empty()) {
                    fname = f;
                }
            } else if k.trim().eq_ignore_ascii_case("content-type") {
                ptype = v.split(';').next().unwrap_or(v).trim().into();
            }
        }
        if field.as_deref() == Some("file") {
            if payload.is_empty() {
                return Err(bad_req("empty_audio", "No audio was sent"));
            }
            return Ok((payload.to_vec(), ptype, fname));
        }
        pos = next;
    }
    Err(bad_req("empty_audio", "Expected a `file` field"))
}

fn ext_for(mime: &str, name: &str) -> &'static str {
    let (m, n) = (mime.to_ascii_lowercase(), name.to_ascii_lowercase());
    EXTS.split(' ')
        .filter_map(|p| p.split_once(':'))
        .find_map(|(k, e)| (m.contains(k) || n.ends_with(&format!(".{k}"))).then_some(e))
        .unwrap_or(".bin")
}

fn strip_span(input: &str, open: &str, close: &str, keep: bool) -> String {
    let (mut out, mut rest) = (String::with_capacity(input.len()), input);
    while let Some(s) = rest.find(open) {
        out.push_str(&rest[..s]);
        let after = &rest[s + open.len()..];
        if let Some(e) = after.find(close) {
            out.push_str(if keep { &after[..e] } else { " " });
            rest = &after[e + close.len()..];
        } else {
            out.push_str(if keep { open } else { " " });
            out.push_str(if keep { after } else { "" });
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn clean_transcript(raw: &str) -> String {
    let s = strip_span(raw, "[", "]", false);
    let (mut out, mut rem) = (String::with_capacity(s.len()), s.as_str());
    while let Some(i) = rem.find('(') {
        out.push_str(&rem[..i]);
        let Some(j) = rem[i + 1..].find(')') else {
            rem = &rem[i..];
            break;
        };
        let low = rem[i + 1..i + 1 + j].trim().to_ascii_lowercase();
        let drop_noise = NOISE.split('|').any(|p| low.starts_with(p));
        out.push_str(if drop_noise { " " } else { &rem[i..=i + 1 + j] });
        rem = &rem[i + 2 + j..];
    }
    out.push_str(rem);
    norm_ws(&out)
}

async fn run_tool(
    bin: &Path,
    args: &[&OsStr],
    secs: u64,
    code: &'static str,
    lbl: &str,
) -> Result<std::process::Output, VoiceErr> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    exec_cmd(cmd, None, secs, code, lbl).await
}

async fn run_afconvert(af: &Path, src: &Path, dst: &Path, is_tts: bool) -> Result<(), VoiceErr> {
    let (fmt, code) = if is_tts {
        ("LEI16@22050", "voice_tts_failed")
    } else {
        ("LEI16@16000", "unsupported_audio")
    };
    let mut args = vec![o("-f"), o("WAVE"), o("-d"), o(fmt)];
    if !is_tts {
        args.extend([o("-c"), o("1")]);
    }
    args.extend([src.as_os_str(), dst.as_os_str()]);
    run_tool(af, &args, 30, code, "afconvert").await.map(|_| ())
}

async fn prepare_local_wav(
    bytes: &[u8],
    mime: &str,
    name: &str,
    af: Option<&Path>,
    dir: &Path,
) -> Result<PathBuf, VoiceErr> {
    match parse_wav(bytes) {
        Ok(_) => write_temp(dir, "input.wav", bytes),
        Err(e) if e.1 == "audio_too_long" || bytes.is_empty() => Err(e),
        Err(wav_err) => {
            let af_bin = af.ok_or(wav_err)?;
            let raw = write_temp(dir, &format!("raw{}", ext_for(mime, name)), bytes)?;
            let out_wav = dir.join("converted.wav");
            if run_afconvert(af_bin, &raw, &out_wav, false).await.is_err() || !out_wav.exists() {
                return Err(VoiceErr(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_audio",
                    format!("{WHISPER_UNSUP}."),
                ));
            }
            parse_wav(&fs::read(&out_wav).map_err(io_err)?)?;
            Ok(out_wav)
        }
    }
}

fn validate_voice_id(raw: &str) -> Result<String, VoiceErr> {
    let t = raw.trim();
    if t.is_empty()
        || t.len() > 100
        || t.starts_with('-')
        || t.contains("..")
        || t.contains(['/', '\\'])
        || t.chars().any(char::is_control)
    {
        return Err(bad_req("invalid_voice_id", "Invalid voiceId"));
    }
    Ok(t.into())
}

fn esc_curl(raw: &str) -> Result<String, VoiceErr> {
    if raw.chars().any(char::is_control) {
        return Err(bad_req("invalid_request", "Control chars disallowed"));
    }
    Ok(raw.replace('\\', "\\\\").replace('"', "\\\""))
}

enum CurlBody<'a> {
    None,
    Json(&'a str),
    Form(&'a [String]),
}

async fn curl_req(
    env: &ResolvedEnv,
    url_raw: &str,
    method: &str,
    hdrs: &[(&str, &str)],
    body: CurlBody<'_>,
) -> Result<(String, Vec<u8>), VoiceErr> {
    let (parsed, local) = validate_url(url_raw, env.allow_test_http)?;
    let tmp = TempDirGuard::new("curl")?;
    let (body_out, hdr_out) = (tmp.0.join("resp.bin"), tmp.0.join("resp.hdr"));
    let mut cfg = format!(
        "url = \"{}\"\nrequest = \"{method}\"\n",
        esc_curl(parsed.as_str())?
    );
    for (k, v) in hdrs {
        let _ = writeln!(cfg, "header = \"{}: {}\"", esc_curl(k)?, esc_curl(v)?);
    }
    if let CurlBody::Json(b) = body {
        let p = write_temp(&tmp.0, "req.json", b.as_bytes())?;
        let _ = writeln!(
            cfg,
            "data-binary = \"@{}\"",
            esc_curl(&p.display().to_string())?
        );
    }
    let mut cmd = build_curl_cmd(local, "0", 60);
    cmd.arg("-D").arg(&hdr_out).arg("-o").arg(&body_out).args([
        "-w",
        "%{http_code}",
        "--config",
        "-",
    ]);
    if let CurlBody::Form(mp) = body {
        cmd.args(mp);
    }
    let out = exec_cmd(cmd, Some(cfg.as_bytes()), 60, "voice_unreachable", "curl").await?;
    let status = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<u16>()
        .unwrap_or(502);
    let bytes = fs::read(&body_out).unwrap_or_default();
    let hdr_txt = fs::read_to_string(&hdr_out).unwrap_or_default();
    let ct = hdr_txt.lines().rev().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("content-type")
            .then(|| v.trim().into())
    });
    if !(200..300).contains(&status) {
        let code = if matches!(status, 401 | 403) {
            "voice_auth"
        } else {
            "voice_upstream"
        };
        let prev = redact_sensitive_text(&String::from_utf8_lossy(&bytes[..bytes.len().min(500)]));
        return Err(bad_gw(code, format!("Voice provider {status}: {prev}")));
    }
    Ok((
        ct.unwrap_or_else(|| "application/octet-stream".into()),
        bytes,
    ))
}

fn read_secret(ctx: &Batch3Context<'_>, key: &str, label: &str) -> Result<String, VoiceErr> {
    let msg = format!("No {label} API key set. Add it in Settings > Voice.");
    let s = resolve_vault(ctx)
        .get_secret(key)
        .map(|s| s.trim().into())
        .filter(|s: &String| !s.is_empty());
    s.ok_or(VoiceErr(StatusCode::CONFLICT, "missing_api_key", msg))
}

async fn handle_voices(ctx: &Batch3Context<'_>) -> RespRes {
    let (q, env) = (
        parse_query_map(ctx.raw_query),
        resolve_voice_env(&ctx.state.voice_state),
    );
    let settings = try_read_settings_json(ctx.data_dir).unwrap_or_else(|_| json!({}));
    let has_el = resolve_vault(ctx)
        .get_secret("elevenlabs.apiKey")
        .is_some_and(|s| !s.trim().is_empty());
    let use_el = match qstr(&q, "engine") {
        Some("elevenlabs") => true,
        Some("local") => false,
        Some(o) => {
            return Err(bad_req(
                "invalid_engine",
                format!("Unsupported engine: {o}"),
            ));
        }
        None => cfg_str(&settings, "/voice/readAloud/engine") == Some("elevenlabs") && has_el,
    };
    if use_el {
        let key = read_secret(ctx, "elevenlabs.apiKey", "ElevenLabs")?;
        let url = format!("{}/v2/voices?page_size=100", env.elevenlabs_base_url);
        let (_, body) =
            curl_req(&env, &url, "GET", &[("xi-api-key", &key)], CurlBody::None).await?;
        let parsed: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
        let voices: Vec<Value> = parsed.get("voices").and_then(Value::as_array).into_iter().flatten().map(|v| {
            let mut e = json!({ "id": jstr(v, "voice_id").unwrap_or(""), "name": jstr(v, "name").unwrap_or("") });
            if let Some(m) = e.as_object_mut() {
                for (src, dst) in [("category", "category"), ("description", "description"), ("preview_url", "previewUrl")] {
                    if let Some(s) = jstr(v, src).filter(|s| !s.is_empty()) { m.insert(dst.into(), s.into()); }
                }
                if let Some(l) = v.get("labels").filter(|x| x.is_object()) { m.insert("labels".into(), l.clone()); }
            }
            e
        }).collect();
        return ok_json(ctx, &json!({ "voices": voices }));
    }
    let say = env
        .say_bin
        .ok_or_else(|| unavail("voice_tts_unavailable", "Local TTS (`say`) unavailable"))?;
    let out = run_tool(&say, &[o("-v"), o("?")], 30, "voice_tts_failed", "say").await?;
    let voices: Vec<Value> = String::from_utf8_lossy(&out.stdout).lines().filter_map(|line| {
        let (left, sample) = line.trim().split_once('#').map_or((line.trim(), ""), |(a, b)| (a.trim_end(), b.trim()));
        let (name, loc) = left.rsplit_once(char::is_whitespace).map(|(n, lc)| (n.trim(), lc.trim()))?;
        if name.is_empty() || loc.is_empty() { return None; }
        let mut obj = json!({ "id": name, "name": format!("{name} ({loc})"), "category": "local", "labels": { "locale": loc, "engine": "local" } });
        if !sample.is_empty() && let Some(m) = obj.as_object_mut() { m.insert("description".into(), sample.into()); }
        Some(obj)
    }).collect();
    ok_json(ctx, &json!({ "voices": voices }))
}

async fn handle_tts(ctx: &Batch3Context<'_>) -> RespRes {
    let body = parse_json_body_opts(ctx.body, ctx.csp_host, ctx.skip_csp)
        .map_err(|_| bad_req("invalid_json", "Invalid JSON"))?;
    let text = jstr(&body, "text")
        .filter(|t| !t.trim().is_empty() && t.chars().count() <= 5_000)
        .ok_or_else(|| bad_req("invalid_tts_request", "`text` 1..=5000 chars"))?;
    let settings = try_read_settings_json(ctx.data_dir).unwrap_or_else(|_| json!({}));
    let voice = match jstr(&body, "voiceId") {
        Some(v) => Some(validate_voice_id(v)?),
        None => {
            cfg_str(&settings, "/voice/readAloud/voice").and_then(|v| validate_voice_id(v).ok())
        }
    };
    let env = resolve_voice_env(&ctx.state.voice_state);
    let (ct, audio) = if cfg_str(&settings, "/voice/readAloud/engine") == Some("elevenlabs") {
        let key = read_secret(ctx, "elevenlabs.apiKey", "ElevenLabs")?;
        let vid = voice.as_deref().unwrap_or("JBFqnCBsd6RMkjVDRZzb");
        let fmt = jstr(&body, "outputFormat")
            .filter(|f| TTS_FMTS.split(' ').any(|x| x == *f))
            .unwrap_or("mp3_44100_128");
        let mid = jstr(&body, "modelId")
            .filter(|s| !s.trim().is_empty() && s.len() <= 100)
            .unwrap_or("eleven_flash_v2_5");
        let url = format!(
            "{}/v1/text-to-speech/{vid}/stream?output_format={fmt}",
            env.elevenlabs_base_url
        );
        let h = [
            ("xi-api-key", key.as_str()),
            ("content-type", "application/json"),
            ("accept", "audio/mpeg"),
        ];
        let payload = json!({ "text": text, "model_id": mid }).to_string();
        curl_req(&env, &url, "POST", &h, CurlBody::Json(&payload)).await?
    } else {
        let (say, af) = env
            .say_bin
            .zip(env.afconvert_bin)
            .ok_or_else(|| unavail("voice_tts_unavailable", "Local TTS unavailable"))?;
        let tmp = TempDirGuard::new("tts")?;
        let in_txt = write_temp(&tmp.0, "in.txt", text.as_bytes())?;
        let (aiff, wav) = (tmp.0.join("out.aiff"), tmp.0.join("out.wav"));
        let mut say_args = vec![o("-o"), aiff.as_os_str()];
        if let Some(ref v) = voice {
            say_args.extend([o("-v"), o(v)]);
        }
        say_args.extend([o("-f"), in_txt.as_os_str()]);
        run_tool(&say, &say_args, 30, "voice_tts_failed", "say").await?;
        run_afconvert(&af, &aiff, &wav, true).await?;
        let buf = fs::read(&wav).ok().filter(|b| !b.is_empty());
        (
            "audio/wav".into(),
            buf.ok_or_else(|| bad_gw("voice_tts_failed", "Empty TTS audio"))?,
        )
    };
    let mut resp = Response::new(Full::new(Bytes::from(audio)));
    let h = resp.headers_mut();
    h.insert(
        CONTENT_TYPE,
        HeaderValue::from_str(&ct).unwrap_or_else(|_| HeaderValue::from_static("audio/wav")),
    );
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if !ctx.skip_csp
        && let Ok(v) = HeaderValue::from_str(&crate::auth::ui_content_security_policy(ctx.csp_host))
    {
        h.insert(HeaderName::from_static("content-security-policy"), v);
    }
    Ok(resp)
}

fn parse_stt_lang(raw: Option<&str>) -> Result<Option<String>, VoiceErr> {
    let Some(r) = raw.filter(|s| !s.trim().is_empty()) else {
        return Ok(None);
    };
    let t = r.trim();
    if !(2..=10).contains(&t.len())
        || t.starts_with('-')
        || !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(bad_req("invalid_language", "Invalid language code"));
    }
    Ok(Some(t.split('-').next().unwrap_or(t).to_ascii_lowercase()))
}

fn resolve_stt_engine(
    raw_query: Option<&str>,
    data_dir: &Path,
) -> Result<(&'static str, Value), VoiceErr> {
    let mut engines = url::form_urlencoded::parse(raw_query.unwrap_or_default().as_bytes())
        .filter(|(key, _)| key == "engine")
        .map(|(_, value)| value);
    let requested = engines.next();
    if engines.next().is_some() {
        return Err(bad_req("invalid_engine", "Duplicate STT engine"));
    }
    let engine = match requested.as_deref() {
        Some("local") => "local",
        Some("openai") => "openai",
        Some("elevenlabs") => "elevenlabs",
        Some(_) => return Err(bad_req("invalid_engine", "Unknown STT engine")),
        None => {
            let settings = try_read_settings_json(data_dir)
                .map_err(|_| unavail("settings_unreadable", "Unable to read STT settings"))?;
            if cfg_str(&settings, "/voice/dictation/engine") != Some("local") {
                return Err(bad_req("stt_engine_required", "Specify an STT engine"));
            }
            return Ok(("local", settings));
        }
    };
    Ok((
        engine,
        try_read_settings_json(data_dir).unwrap_or(Value::Null),
    ))
}

async fn handle_stt(headers: Option<&HeaderMap>, ctx: &Batch3Context<'_>) -> RespRes {
    if ctx.body.len() > MAX_AUDIO_BYTES {
        return Err(ve(
            StatusCode::PAYLOAD_TOO_LARGE,
            "audio_too_large",
            "Audio > 25 MB",
        ));
    }
    let (engine, settings) = resolve_stt_engine(ctx.raw_query, ctx.data_dir)?;
    let ct = headers
        .and_then(|h| h.get(CONTENT_TYPE))
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream");
    let (bytes, mime, fname) = if ct.to_ascii_lowercase().starts_with("multipart/form-data") {
        extract_multipart_file(ct, ctx.body)?
    } else if ctx.body.is_empty() {
        return Err(bad_req("empty_audio", "No audio was sent"));
    } else {
        let mt = ct.split(';').next().unwrap_or(ct).trim();
        (
            ctx.body.to_vec(),
            mt.into(),
            format!("speech{}", ext_for(mt, "speech")),
        )
    };
    let q = parse_query_map(ctx.raw_query);
    let lang = parse_stt_lang(
        qstr(&q, "language").or_else(|| cfg_str(&settings, "/voice/dictation/language")),
    )?;
    let env = resolve_voice_env(&ctx.state.voice_state);
    if engine == "local" {
        let rt_pin = require_local_pin(&env)?;
        let rt_path = runtime_bin_path(ctx.data_dir, &env);
        check_bin(
            &rt_path,
            &rt_pin.sha256,
            (rt_pin.bytes > 0).then_some(rt_pin.bytes),
            None,
        )?;
        let mid = qstr(&q, "model")
            .or_else(|| cfg_str(&settings, "/voice/dictation/local/model"))
            .unwrap_or("base.en");
        let m_pin = find_model(&env, mid)?;
        let m_path = model_path(ctx.data_dir, m_pin);
        check_bin(&m_path, &m_pin.sha256, Some(m_pin.bytes), Some(&m_pin.id))?;
        let tmp = TempDirGuard::new("stt")?;
        let wav =
            prepare_local_wav(&bytes, &mime, &fname, env.afconvert_bin.as_deref(), &tmp.0).await?;
        let _guard = ctx.state.voice_state.transcribe_lock.lock().await;
        let started = Instant::now();
        let larg = (!m_pin.english_only).then_some(lang).flatten();
        let mut args = vec![o("-m"), m_path.as_ref(), o("-f"), wav.as_ref(), o("-nt")];
        if let Some(ref l) = larg {
            args.extend([o("-l"), o(l)]);
        }
        let out = run_tool(&rt_path, &args, 60, "local_stt_failed", "whisper-cli").await?;
        let lout = if m_pin.english_only {
            Some("en".into())
        } else {
            larg
        };
        let txt = clean_transcript(&String::from_utf8_lossy(&out.stdout));
        return ok_json(
            ctx,
            &json!({ "text": txt, "language": lout, "engine": "local", "elapsedMs": started.elapsed().as_millis() as u64 }),
        );
    }
    let el = engine == "elevenlabs";
    let sp: Vec<&str> = if el { CLOUD_STT_EL } else { CLOUD_STT_OA }
        .split('|')
        .collect();
    let (sk, lbl, mf, mid, lf, ep) = (sp[0], sp[1], sp[2], sp[3], sp[4], sp[5]);
    let base = if el {
        &env.elevenlabs_base_url
    } else {
        &env.openai_base_url
    };
    let url = format!("{base}{ep}");
    let key = read_secret(ctx, sk, lbl)?;
    let tmp = TempDirGuard::new("cloud-stt")?;
    let ext = ext_for(&mime, &fname);
    let ap = write_temp(&tmp.0, &format!("upload{ext}"), &bytes)?;
    let cm: String = mime
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '+' | '-' | '.'))
        .collect();
    let sm = if cm.is_empty() {
        "application/octet-stream"
    } else {
        &cm
    };
    let fp = format!("file=@{};type={sm};filename=speech{ext}", ap.display());
    let mut form = vec!["-F".into(), fp, "-F".into(), format!("{mf}={mid}")];
    if let Some(ref l) = lang {
        form.extend(["-F".into(), format!("{lf}={l}")]);
    }
    let (hn, hv) = if el {
        ("xi-api-key", key)
    } else {
        ("authorization", format!("Bearer {key}"))
    };
    let (_, body) = curl_req(&env, &url, "POST", &[(hn, &hv)], CurlBody::Form(&form)).await?;
    let parsed: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
    let text = jstr(&parsed, "text").map(str::trim).unwrap_or("");
    let lout = jstr(&parsed, lf)
        .map(ToString::to_string)
        .or_else(|| (!el).then_some(lang).flatten());
    ok_json(
        ctx,
        &json!({ "text": text, "language": lout, "engine": engine }),
    )
}

fn strip_md_line(line: &str) -> &str {
    let t = line.trim();
    if t.starts_with('|') && t.ends_with('|') {
        return " ";
    }
    let l = line.trim_start();
    let h = l.bytes().take_while(|&x| x == b'#').count();
    if (1..=6).contains(&h) && l.as_bytes().get(h) == Some(&b' ') {
        return &l[h + 1..];
    }
    if let Some(a) = ["- ", "* ", "+ ", "> "]
        .iter()
        .find_map(|p| l.strip_prefix(p))
    {
        return a;
    }
    let d = l.bytes().take_while(|x| x.is_ascii_digit()).count();
    if d > 0 && l[d..].starts_with(". ") {
        &l[d + 2..]
    } else {
        l
    }
}

fn strip_for_speech(md: &str) -> String {
    let mut s = strip_span(&strip_span(md, "```", "```", false), "`", "`", true);
    let mut from = 0usize;
    while let Some(rel) = s[from..].find("](") {
        let mid = from + rel;
        match (s[..mid].rfind('['), s[mid + 2..].find(')')) {
            (Some(open), Some(end)) => {
                let img = open > 0 && s.as_bytes()[open - 1] == b'!';
                let lbl = if img { " " } else { &s[open + 1..mid] }.to_string();
                let start = open - usize::from(img);
                s.replace_range(start..(mid + 3 + end), &lbl);
                from = start + lbl.len();
            }
            _ => from = mid + 2,
        }
    }
    let lo = s.lines().map(strip_md_line).collect::<Vec<_>>().join(" ");
    let no_emph = ["**", "__", "~~", "*", "_"]
        .iter()
        .fold(lo, |a, d| strip_span(&a, d, d, true));
    norm_ws(&strip_span(&no_emph, "<", ">", false))
}

fn speech_excerpt(plain: &str, max_chars: usize, max_sents: usize) -> String {
    let text = norm_ws(plain);
    if text.is_empty() {
        return String::new();
    }
    let (mut out, mut start, mut count) = (String::new(), 0usize, 0usize);
    for (idx, ch) in text.char_indices() {
        let end = idx + ch.len_utf8();
        let next = text[end..].chars().next();
        let bound = matches!(ch, '.' | '!' | '?') && next.is_some_and(char::is_whitespace);
        if !bound && end < text.len() {
            continue;
        }
        let sent = text[start..end].trim();
        let add = out.chars().count() + usize::from(!out.is_empty()) + sent.chars().count();
        if add > max_chars || count >= max_sents {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(sent);
        count += 1;
        start = end + next.filter(|_| bound).map_or(0, char::len_utf8);
    }
    if !out.is_empty() {
        return out;
    }
    let mut end = text
        .char_indices()
        .nth(max_chars.saturating_sub(3))
        .map_or(text.len(), |(i, _)| i);
    if let Some(sp) = text[..end].rfind(' ')
        && text[..sp].chars().count() > max_chars / 2
    {
        end = sp;
    }
    format!(
        "{}...",
        text[..end].trim_end_matches(|c: char| c.is_whitespace() || ",;:-".contains(c))
    )
}

fn handle_speech_summary(ctx: &Batch3Context<'_>) -> RespRes {
    let body = parse_json_body_opts(ctx.body, ctx.csp_host, ctx.skip_csp)
        .map_err(|_| bad_req("invalid_json", "Invalid JSON"))?;
    let text = jstr(&body, "text")
        .filter(|t| !t.trim().is_empty() && t.chars().count() <= 200_000)
        .ok_or_else(|| bad_req("invalid_speech_summary_request", "`text` 1..=200000 chars"))?;
    let out = speech_excerpt(&strip_for_speech(text), 220, 2);
    ok_json(ctx, &json!({ "text": out, "source": "plain" }))
}

/// Dispatches `/api/voice/*`, `/api/tts`, `/api/stt`, and `/api/utility/speech-summary`.
pub async fn handle(
    method: &Method,
    path: &str,
    headers: Option<&HeaderMap>,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let get = matches!(*method, Method::GET | Method::HEAD);
    let res = match (method, path) {
        (_, "/voice/local") if get => ok_json(
            ctx,
            &build_local_stt_status(ctx.data_dir, &ctx.state.voice_state),
        ),
        (_, "/voice/voices") if get => handle_voices(ctx).await,
        (&Method::POST, "/tts") => handle_tts(ctx).await,
        (&Method::POST, "/stt") => handle_stt(headers, ctx).await,
        (&Method::POST, "/utility/speech-summary") => handle_speech_summary(ctx),
        _ => {
            let rest = path.strip_prefix("/voice/local/models/")?;
            if let Some(id) = rest.strip_suffix("/download")
                && *method == Method::POST
            {
                handle_local_download(id, ctx).await
            } else if !rest.is_empty() && !rest.contains('/') && *method == Method::DELETE {
                handle_local_delete(rest, ctx).await
            } else {
                return None;
            }
        }
    };
    Some(res.unwrap_or_else(|e| e.resp(ctx)))
}
