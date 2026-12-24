use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use chrono::DateTime;
use serde::{Deserialize, Serialize};

pub const DEPLOYMENT_ROOT_ENV: &str = "AFDESK_SERVER_DEPLOYMENT_ROOT";

const RECORD_SCHEMA: u64 = 1;
const MAX_RECORD_BYTES: u64 = 64 * 1024;
const SERVER_FILE_NAME: &str = "af-desk-server";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentState {
    Confirmed,
    RolledBack,
    Cancelled,
    NeedsHuman,
    InProgress,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentKind {
    Deploy,
    Rollback,
    RestoreDb,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerDeployment {
    pub state: DeploymentState,
    pub kind: Option<DeploymentKind>,
    pub current_release: Option<String>,
    pub previous_release: Option<String>,
    pub target_release: Option<String>,
    pub reason: Option<String>,
    pub verified: bool,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Prepared,
    Stopping,
    BackedUp,
    Starting,
    Returning,
    Settled,
    Halted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Confirmed,
    RolledBack,
    Cancelled,
}

#[derive(Debug, Deserialize)]
struct Fallback {
    release: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    schema: u64,
    kind: DeploymentKind,
    phase: Phase,
    result: Option<Outcome>,
    reason: Option<String>,
    verified: bool,
    target: Option<String>,
    fallback: Option<Fallback>,
    updated_at: String,
}

impl ServerDeployment {
    fn unknown(current_release: Option<String>) -> Self {
        Self {
            state: DeploymentState::Unknown,
            kind: None,
            current_release,
            previous_release: None,
            target_release: None,
            reason: None,
            verified: false,
            finished_at: None,
        }
    }
}

pub fn deployment_root() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os(DEPLOYMENT_ROOT_ENV)?);
    root.is_absolute().then_some(root)
}

pub fn read_server_deployment(root: &Path) -> ServerDeployment {
    let releases = root.join("opt/afdesk/releases");
    let running = std::env::current_exe()
        .ok()
        .and_then(|exe| running_release(&releases, &exe));
    let raw = read_record(&root.join("var/lib/afdesk/deploy/record.json"));
    let selected = selected_release(&releases, &root.join("opt/afdesk/current"));
    describe(raw.as_deref(), running, selected.as_deref())
}

fn read_record(path: &Path) -> Option<Vec<u8>> {
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut raw = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut raw)
        .ok()?;
    (raw.len() as u64 <= MAX_RECORD_BYTES).then_some(raw)
}

fn running_release(releases: &Path, exe: &Path) -> Option<String> {
    let exe = fs::canonicalize(exe).ok()?;
    if exe.file_name()? != SERVER_FILE_NAME {
        return None;
    }
    release_in(releases, exe.parent()?)
}

fn selected_release(releases: &Path, current: &Path) -> Option<String> {
    release_in(releases, &fs::canonicalize(current).ok()?)
}

fn release_in(releases: &Path, folder: &Path) -> Option<String> {
    if folder.parent()? != fs::canonicalize(releases).ok()? {
        return None;
    }
    let name = folder.file_name()?.to_str()?;
    is_release_name(name).then(|| name.to_string())
}

fn is_release_name(name: &str) -> bool {
    let Some((version, digest)) = name.rsplit_once('-') else {
        return false;
    };
    (1..=64).contains(&version.len())
        && version.starts_with(|c: char| c.is_ascii_alphanumeric())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '+')
        && digest.len() == 8
        && digest.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

fn is_reason_code(reason: &str) -> bool {
    (1..=64).contains(&reason.len()) && reason.chars().all(|c| c.is_ascii_lowercase() || c == '_')
}

fn parse_record(raw: &[u8]) -> Option<Record> {
    let record: Record = serde_json::from_slice(raw).ok()?;
    let names_fit = record
        .target
        .iter()
        .chain(record.fallback.iter().map(|fallback| &fallback.release))
        .all(|name| is_release_name(name));
    let fits = record.schema == RECORD_SCHEMA
        && names_fit
        && record.reason.as_deref().is_none_or(is_reason_code)
        && record.result.is_some() == (record.phase == Phase::Settled)
        && DateTime::parse_from_rfc3339(&record.updated_at).is_ok();
    fits.then_some(record)
}

fn describe(
    raw: Option<&[u8]>,
    running: Option<String>,
    selected: Option<&str>,
) -> ServerDeployment {
    let Some(record) = raw.and_then(parse_record) else {
        return ServerDeployment::unknown(running);
    };
    let state = match (record.phase, record.result) {
        (Phase::Settled, Some(outcome)) => {
            let chosen = running.is_some() && running.as_deref() == selected;
            let deployed = record.target == running
                && record.kind == DeploymentKind::Deploy
                && record.verified;
            let returned = record.fallback.as_ref().map(|to| &to.release) == running.as_ref();
            match outcome {
                Outcome::Confirmed if chosen && deployed => DeploymentState::Confirmed,
                Outcome::RolledBack if chosen && returned => DeploymentState::RolledBack,
                Outcome::Cancelled if chosen => DeploymentState::Cancelled,
                _ => return ServerDeployment::unknown(running),
            }
        }
        (Phase::Settled, None) => return ServerDeployment::unknown(running),
        (Phase::Halted, _) => DeploymentState::NeedsHuman,
        _ => DeploymentState::InProgress,
    };
    let ended = matches!(record.phase, Phase::Settled | Phase::Halted);
    ServerDeployment {
        state,
        kind: Some(record.kind),
        previous_release: record
            .fallback
            .map(|fallback| fallback.release)
            .filter(|release| running.as_ref() != Some(release)),
        current_release: running,
        target_release: record.target,
        reason: record.reason,
        verified: record.verified,
        finished_at: ended.then_some(record.updated_at),
    }
}
