use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;

use super::live_progress::{NormalizedProgressEvent, SubagentState, SubagentWait};
use super::{AccountRuntimeEnv, ProviderDescriptor, SupportedProvider};

pub const TEAM_POLL_INTERVAL: Duration = Duration::from_secs(5);
pub const MAX_RESULT_BYTES: usize = 1024 * 1024;
const MAX_GROWTH_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ID_CHARS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordBase {
    Home,
    Data,
}

impl RecordBase {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Data => "data",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "home" => Some(Self::Home),
            "data" => Some(Self::Data),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RecordBases<'a> {
    pub home: &'a Path,
    pub data: &'a Path,
}

impl RecordBases<'_> {
    fn path(&self, base: RecordBase) -> &Path {
        match base {
            RecordBase::Home => self.home,
            RecordBase::Data => self.data,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamRecordRef {
    pub provider: String,
    pub base: RecordBase,
    pub dir: String,
    pub lead: Option<String>,
    pub member: String,
}

impl TeamRecordRef {
    pub fn new(
        provider: &str,
        root: &Path,
        bases: RecordBases<'_>,
        lead: Option<&str>,
        member: &str,
    ) -> Option<Self> {
        let (base, dir) = [RecordBase::Data, RecordBase::Home]
            .into_iter()
            .find_map(|base| Some((base, relative_dir(bases.path(base), root)?)))?;
        Some(Self {
            provider: provider.to_string(),
            base,
            dir,
            lead: lead.filter(|id| is_record_id(id)).map(str::to_string),
            member: is_record_id(member).then(|| member.to_string())?,
        })
    }

    pub fn to_wire_json(&self) -> Value {
        let mut wire = json!({
            "provider": self.provider,
            "base": self.base.as_str(),
            "dir": self.dir,
            "member": self.member,
        });
        if let Some(lead) = &self.lead {
            wire["lead"] = json!(lead);
        }
        wire
    }

    pub fn from_wire_json(wire: &Value) -> Option<Self> {
        let text = |key: &str| wire.get(key).and_then(Value::as_str);
        let lead = text("lead");
        if lead.is_some_and(|id| !is_record_id(id)) {
            return None;
        }
        Some(Self {
            provider: text("provider")?.to_string(),
            base: RecordBase::parse(text("base")?)?,
            dir: text("dir")
                .filter(|dir| is_plain_relative(dir))?
                .to_string(),
            lead: lead.map(str::to_string),
            member: text("member").filter(|id| is_record_id(id))?.to_string(),
        })
    }

    pub fn read_result(&self, bases: RecordBases<'_>) -> Option<String> {
        let spec = SupportedProvider::from_id(&self.provider)
            .ok()?
            .descriptor()
            .team
            .records?;
        let root = std::fs::canonicalize(bases.path(self.base).join(&self.dir)).ok()?;
        let path = (spec.locate)(&root, self.lead.as_deref(), &self.member)?;
        let mut digest = (spec.digest)();
        for_each_record(&root, &path, |record| digest.absorb(record)).ok()?;
        digest.summary().text
    }
}

fn relative_dir(base: &Path, root: &Path) -> Option<String> {
    let canonical = |path: &Path| std::fs::canonicalize(path).ok();
    let below = root
        .strip_prefix(base)
        .map(Path::to_path_buf)
        .ok()
        .or_else(|| {
            canonical(root)?
                .strip_prefix(canonical(base)?)
                .map(Path::to_path_buf)
                .ok()
        })?;
    below
        .to_str()
        .filter(|dir| is_plain_relative(dir))
        .map(str::to_string)
}

fn is_plain_relative(dir: &str) -> bool {
    !dir.is_empty()
        && !dir.contains('\0')
        && Path::new(dir)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

pub fn is_record_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_CHARS
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordError {
    Missing,
    Unreadable,
}

fn record_error(err: &std::io::Error) -> RecordError {
    if err.kind() == std::io::ErrorKind::NotFound {
        RecordError::Missing
    } else {
        RecordError::Unreadable
    }
}

pub fn open_record(root: &Path, path: &Path) -> Result<File, RecordError> {
    let below = path
        .strip_prefix(root)
        .map_err(|_| RecordError::Unreadable)?;
    let mut current = root.to_path_buf();
    for part in below.components() {
        let Component::Normal(name) = part else {
            return Err(RecordError::Unreadable);
        };
        current.push(name);
        let meta = std::fs::symlink_metadata(&current).map_err(|err| record_error(&err))?;
        if meta.file_type().is_symlink() {
            return Err(RecordError::Unreadable);
        }
    }
    let (file, _) = af_skill_bundle::fs_no_follow::open_regular_no_follow(path)
        .map_err(|_| RecordError::Unreadable)?;
    Ok(file)
}

pub fn child_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

fn for_each_record(
    root: &Path,
    path: &Path,
    mut each: impl FnMut(&Value),
) -> Result<(), RecordError> {
    let mut reader = BufReader::new(open_record(root, path)?);
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = (&mut reader)
            .take(MAX_GROWTH_BYTES)
            .read_until(b'\n', &mut line)
            .map_err(|_| RecordError::Unreadable)?;
        if read == 0 || !line.ends_with(b"\n") {
            return Ok(());
        }
        if let Ok(record) = serde_json::from_slice::<Value>(&line) {
            each(&record);
        }
    }
}

#[derive(Debug, Default)]
pub struct RecordCursor {
    offset: u64,
}

impl RecordCursor {
    pub fn at_end(root: &Path, path: &Path) -> Result<Self, RecordError> {
        let mut cursor = Self::default();
        while !cursor.read_growth(root, path)?.is_empty() {}
        Ok(cursor)
    }

    pub fn read_growth(&mut self, root: &Path, path: &Path) -> Result<Vec<Value>, RecordError> {
        let mut file = open_record(root, path)?;
        let size = file.metadata().map_err(|_| RecordError::Unreadable)?.len();
        if size < self.offset {
            return Err(RecordError::Unreadable);
        }
        file.seek(SeekFrom::Start(self.offset))
            .map_err(|_| RecordError::Unreadable)?;
        let mut grown = Vec::new();
        file.take(MAX_GROWTH_BYTES)
            .read_to_end(&mut grown)
            .map_err(|_| RecordError::Unreadable)?;
        let Some(last_newline) = grown.iter().rposition(|byte| *byte == b'\n') else {
            return if grown.len() as u64 == MAX_GROWTH_BYTES {
                Err(RecordError::Unreadable)
            } else {
                Ok(Vec::new())
            };
        };
        self.offset += last_newline as u64 + 1;
        grown[..last_newline]
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.trim_ascii().is_empty())
            .map(|line| serde_json::from_slice(line).map_err(|_| RecordError::Unreadable))
            .collect()
    }

    pub fn read_all_growth(&mut self, root: &Path, path: &Path) -> Result<Vec<Value>, RecordError> {
        let mut records = Vec::new();
        loop {
            let grown = self.read_growth(root, path)?;
            if grown.is_empty() {
                return Ok(records);
            }
            records.extend(grown);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecordedEnd {
    #[default]
    NotSeen,
    Running,
    Finished,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecordSummary {
    pub name: Option<String>,
    pub role: Option<String>,
    pub model: Option<String>,
    pub tokens: Option<u64>,
    pub duration_ms: Option<u64>,
    pub text: Option<String>,
    pub end: RecordedEnd,
}

pub trait RecordDigest: Send {
    fn absorb(&mut self, record: &Value);
    fn summary(&self) -> RecordSummary;
}

#[derive(Debug, Clone, Copy)]
pub struct TeamRecordSpec {
    pub locate: fn(root: &Path, lead: Option<&str>, member: &str) -> Option<PathBuf>,
    pub digest: fn() -> Box<dyn RecordDigest>,
}

#[derive(Debug, Clone, Copy)]
pub struct TeamSpec {
    pub command: Option<&'static str>,
    pub records: Option<TeamRecordSpec>,
}

impl TeamSpec {
    pub const NONE: Self = Self {
        command: None,
        records: None,
    };

    pub fn is_command(&self, text: &str) -> bool {
        self.command
            .is_some_and(|command| text.split_whitespace().next() == Some(command))
    }
}

struct MemberRecord {
    lead: Option<String>,
    id: String,
    path: Option<PathBuf>,
    cursor: RecordCursor,
    digest: Box<dyn RecordDigest>,
    last: NormalizedProgressEvent,
}

pub struct LiveTeamRecords {
    provider: &'static str,
    spec: TeamRecordSpec,
    root: PathBuf,
    home: PathBuf,
    data: PathBuf,
    open: BTreeMap<String, MemberRecord>,
    next_poll: Option<Instant>,
}

impl LiveTeamRecords {
    pub fn for_turn(
        descriptor: &ProviderDescriptor,
        account_env: &AccountRuntimeEnv,
        home: &Path,
        data: &Path,
    ) -> Option<Self> {
        if crate::mcp_schema_compat::is_class_b_off() {
            return None;
        }
        let spec = descriptor.team.records?;
        let variable = descriptor.account_env.profile_dir.env_var_name();
        let root = account_env
            .env
            .get(variable)
            .cloned()
            .or_else(|| {
                let removed = account_env.env_remove.iter().any(|key| key == variable);
                std::env::var(variable).ok().filter(|_| !removed)
            })
            .filter(|dir| !dir.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| Some(home.join(descriptor.config_root?.dir)))?;
        Some(Self {
            provider: descriptor.id,
            spec,
            root,
            home: home.to_path_buf(),
            data: data.to_path_buf(),
            open: BTreeMap::new(),
            next_poll: None,
        })
    }

    pub fn next_poll(&self) -> Option<Instant> {
        self.next_poll
    }

    pub fn observe(&mut self, event: &mut NormalizedProgressEvent) {
        let NormalizedProgressEvent::Subagent {
            child_id,
            status,
            member,
            ..
        } = &mut *event
        else {
            return;
        };
        if member.record.is_some() {
            return;
        }
        let (child_id, terminal) = (child_id.clone(), status.is_terminal());
        let (lead, record_id) = (member.lead.clone(), member.record_id.clone());
        let mut record = self.open.remove(&child_id).unwrap_or_else(|| MemberRecord {
            lead: None,
            id: child_id.clone(),
            path: None,
            cursor: RecordCursor::default(),
            digest: (self.spec.digest)(),
            last: event.clone(),
        });
        record.lead = lead.or(record.lead);
        record.id = record_id.unwrap_or(record.id);
        self.fill(&mut record, event);
        if !terminal {
            record.last = event.clone();
            self.open.insert(child_id, record);
            self.next_poll
                .get_or_insert_with(|| Instant::now() + TEAM_POLL_INTERVAL);
        } else if self.open.is_empty() {
            self.next_poll = None;
        }
    }

    pub fn poll(&mut self) -> Vec<NormalizedProgressEvent> {
        self.next_poll = (!self.open.is_empty()).then(|| Instant::now() + TEAM_POLL_INTERVAL);
        let mut changed = Vec::new();
        for (child_id, mut record) in std::mem::take(&mut self.open) {
            let mut event = record.last.clone();
            self.fill(&mut record, &mut event);
            if event != record.last {
                record.last = event.clone();
                changed.push(event);
            }
            self.open.insert(child_id, record);
        }
        changed
    }

    pub fn finish(&mut self) -> Vec<NormalizedProgressEvent> {
        let mut finished = self.poll();
        self.next_poll = None;
        finished.clear();
        for (_, record) in std::mem::take(&mut self.open) {
            let summary = record.digest.summary();
            if summary.end != RecordedEnd::Finished {
                continue;
            }
            let mut event = record.last;
            if let NormalizedProgressEvent::Subagent {
                status,
                summary: text,
                ..
            } = &mut event
            {
                *status = SubagentState::Completed;
                *text = summary.text.map(Arc::from);
            }
            finished.push(event);
        }
        finished
    }

    fn fill(&self, record: &mut MemberRecord, event: &mut NormalizedProgressEvent) {
        let NormalizedProgressEvent::Subagent {
            status,
            agent_type,
            description,
            summary,
            stats,
            member,
            ..
        } = event
        else {
            return;
        };
        if !is_record_id(&record.id) {
            return;
        }
        let Ok(root) = std::fs::canonicalize(&self.root) else {
            return;
        };
        if record.path.is_none() {
            record.path = (self.spec.locate)(&root, record.lead.as_deref(), &record.id);
        }
        let Some(path) = &record.path else {
            return;
        };
        let Ok(grown) = record.cursor.read_all_growth(&root, path) else {
            return;
        };
        for row in &grown {
            record.digest.absorb(row);
        }
        let found = record.digest.summary();
        member.record = TeamRecordRef::new(
            self.provider,
            &self.root,
            RecordBases {
                home: &self.home,
                data: &self.data,
            },
            record.lead.as_deref(),
            &record.id,
        );
        if member.model.is_none() {
            member.model = found.model;
        }
        if agent_type.is_none() {
            *agent_type = found.role;
        }
        if description.is_none() {
            *description = found.name.map(Arc::from);
        }
        if found.tokens.is_some() || found.duration_ms.is_some() {
            let stats = stats.get_or_insert_default();
            stats.total_tokens = found.tokens.or(stats.total_tokens);
            stats.duration_ms = stats.duration_ms.or(found.duration_ms);
        }
        *status = match (*status, found.end) {
            (SubagentState::Working, RecordedEnd::Finished) => {
                SubagentState::Waiting(SubagentWait::Turn)
            }
            (SubagentState::Waiting(SubagentWait::Turn), RecordedEnd::Running) => {
                SubagentState::Working
            }
            (SubagentState::Unconfirmed, RecordedEnd::Finished) => SubagentState::Completed,
            (SubagentState::Unconfirmed, RecordedEnd::Interrupted) => SubagentState::Cancelled,
            (SubagentState::Completed, RecordedEnd::Running) => SubagentState::Unconfirmed,
            (SubagentState::Completed, RecordedEnd::Interrupted) => SubagentState::Cancelled,
            (state, _) => state,
        };
        if *status == SubagentState::Completed && summary.is_none() {
            *summary = found.text.map(Arc::from);
        }
    }
}
