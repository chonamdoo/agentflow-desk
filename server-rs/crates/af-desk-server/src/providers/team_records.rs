use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::live_progress::{NormalizedProgressEvent, SubagentState, SubagentWait};
use super::team_usage::{MemberUsage, RecoverCutTurn, TeamShare};
use super::{AccountRuntimeEnv, ProviderDescriptor, SupportedProvider};
use af_desk_db::TokenCells;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordRange {
    pub start: u64,
    pub end: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamRecordRef {
    pub provider: String,
    pub base: RecordBase,
    pub dir: String,
    pub lead: Option<String>,
    pub member: String,
    pub turn: RecordRange,
}

impl TeamRecordRef {
    pub fn new(
        provider: &str,
        root: &Path,
        bases: RecordBases<'_>,
        lead: Option<&str>,
        member: &str,
        turn: RecordRange,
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
            turn,
        })
    }

    fn is_same_file(&self, other: &Self) -> bool {
        let file = |record: &Self| Self {
            turn: self.turn,
            ..record.clone()
        };
        file(self) == file(other)
    }

    pub fn to_wire_json(&self) -> Value {
        let mut wire = json!({
            "provider": self.provider,
            "base": self.base.as_str(),
            "dir": self.dir,
            "member": self.member,
            "start": self.turn.start,
            "end": self.turn.end,
        });
        if let Some(lead) = &self.lead {
            wire["lead"] = json!(lead);
        }
        wire
    }

    pub fn from_wire_json(wire: &Value) -> Option<Self> {
        let text = |key: &str| wire.get(key).and_then(Value::as_str);
        let offset = |key: &str| wire.get(key).and_then(Value::as_u64);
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
            turn: RecordRange {
                start: offset("start")?,
                end: offset("end")?,
            },
        })
    }

    pub fn read_result(&self, bases: RecordBases<'_>) -> Option<String> {
        if crate::mcp_schema_compat::is_class_b_disabled() {
            return None;
        }
        let spec = SupportedProvider::from_id(&self.provider)
            .ok()?
            .descriptor()
            .team
            .records?;
        let root = plain_dir_below(bases.path(self.base), &self.dir)?;
        let path = (spec.locate)(&root, self.lead.as_deref(), &self.member)?;
        let mut digest = spec.digest_at(&root, &path, self.turn.start).ok()?;
        for_each_record(&root, &path, self.turn, |record| digest.absorb(record)).ok()?;
        digest.summary().text
    }
}

fn plain_dir_below(base: &Path, dir: &str) -> Option<PathBuf> {
    let base = std::fs::canonicalize(base).ok()?;
    let dir = plain_path_below(&base, Path::new(dir)).ok()?;
    std::fs::canonicalize(dir)
        .ok()
        .filter(|real| real.starts_with(&base))
}

fn relative_dir(base: &Path, root: &Path) -> Option<String> {
    let below = match root.strip_prefix(base) {
        Ok(below) => below.to_path_buf(),
        Err(_) => std::fs::canonicalize(root)
            .ok()?
            .strip_prefix(std::fs::canonicalize(base).ok()?)
            .ok()?
            .to_path_buf(),
    };
    let dir = below.to_str().filter(|dir| is_plain_relative(dir))?;
    plain_dir_below(base, dir)?;
    Some(dir.to_string())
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

fn plain_path_below(root: &Path, below: &Path) -> Result<PathBuf, RecordError> {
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
    Ok(current)
}

pub fn open_record(root: &Path, path: &Path) -> Result<File, RecordError> {
    let below = path
        .strip_prefix(root)
        .map_err(|_| RecordError::Unreadable)?;
    let plain = plain_path_below(root, below)?;
    let (file, _) = af_skill_bundle::fs_no_follow::open_regular_no_follow(&plain)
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

pub fn read_whole_record(
    root: &Path,
    path: &Path,
    each: impl FnMut(&Value),
) -> Result<(), RecordError> {
    let end = open_record(root, path)?
        .metadata()
        .map_err(|_| RecordError::Unreadable)?
        .len();
    for_each_record(root, path, RecordRange { start: 0, end }, each)
}

pub fn recorded_at(record: &Value) -> Option<DateTime<Utc>> {
    ["timestamp", "created_at"]
        .iter()
        .find_map(|key| record[*key].as_str())
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|at| at.with_timezone(&Utc))
}

fn for_each_record(
    root: &Path,
    path: &Path,
    range: RecordRange,
    mut each: impl FnMut(&Value),
) -> Result<(), RecordError> {
    let mut file = open_record(root, path)?;
    let size = file.metadata().map_err(|_| RecordError::Unreadable)?.len();
    if range.start > range.end || range.end > size {
        return Err(RecordError::Unreadable);
    }
    file.seek(SeekFrom::Start(range.start))
        .map_err(|_| RecordError::Unreadable)?;
    let mut reader = BufReader::new(file.take(range.end - range.start));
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

    pub fn after_last_line(root: &Path, path: &Path) -> Result<Self, RecordError> {
        let mut file = open_record(root, path)?;
        let size = file.metadata().map_err(|_| RecordError::Unreadable)?.len();
        let tail_start = size.saturating_sub(MAX_GROWTH_BYTES);
        file.seek(SeekFrom::Start(tail_start))
            .map_err(|_| RecordError::Unreadable)?;
        let mut tail = Vec::new();
        file.take(size - tail_start)
            .read_to_end(&mut tail)
            .map_err(|_| RecordError::Unreadable)?;
        let after_line = tail
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map(|at| at + 1);
        match after_line {
            Some(at) => Ok(Self {
                offset: tail_start + at as u64,
            }),
            None if tail_start == 0 => Ok(Self::default()),
            None => Err(RecordError::Unreadable),
        }
    }

    pub fn offset(&self) -> u64 {
        self.offset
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
        let records = grown[..last_newline]
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.trim_ascii().is_empty())
            .map(|line| serde_json::from_slice(line).map_err(|_| RecordError::Unreadable))
            .collect::<Result<_, _>>()?;
        self.offset += last_newline as u64 + 1;
        Ok(records)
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
    pub usage: Option<TokenCells>,
}

pub trait RecordDigest: Send {
    fn absorb(&mut self, record: &Value);
    fn start_turn(&mut self);
    fn summary(&self) -> RecordSummary;
}

#[derive(Debug, Clone, Copy)]
pub struct TeamRecordSpec {
    pub locate: fn(root: &Path, lead: Option<&str>, member: &str) -> Option<PathBuf>,
    pub digest: fn() -> Box<dyn RecordDigest>,
    pub share: TeamShare,
    pub recover: Option<RecoverCutTurn>,
}

impl TeamRecordSpec {
    fn digest_at(
        &self,
        root: &Path,
        path: &Path,
        start: u64,
    ) -> Result<Box<dyn RecordDigest>, RecordError> {
        let mut digest = (self.digest)();
        let before = RecordRange {
            start: 0,
            end: start,
        };
        for_each_record(root, path, before, |record| digest.absorb(record))?;
        digest.start_turn();
        Ok(digest)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TeamSpec {
    pub work_session_control: bool,
    pub command: Option<&'static str>,
    pub per_turn_private_dir: bool,
    pub read_only_file_hint: Option<&'static str>,
    pub records: Option<TeamRecordSpec>,
}

impl TeamSpec {
    pub const NONE: Self = Self {
        work_session_control: false,
        command: None,
        per_turn_private_dir: false,
        read_only_file_hint: None,
        records: None,
    };

    pub fn is_command(&self, text: &str) -> bool {
        self.command
            .is_some_and(|command| text.split_whitespace().next() == Some(command))
    }
}

struct FollowedRecord {
    path: PathBuf,
    start: u64,
    cursor: RecordCursor,
    digest: Box<dyn RecordDigest>,
}

enum MemberReading {
    NotFound,
    Following(FollowedRecord),
    Lost,
}

struct MemberRecord {
    lead: Option<String>,
    id: String,
    reading: MemberReading,
    last: NormalizedProgressEvent,
}

impl MemberRecord {
    fn is_open(&self) -> bool {
        matches!(
            &self.last,
            NormalizedProgressEvent::Subagent { status, .. } if !status.is_terminal()
        )
    }
}

#[derive(Default)]
pub struct FinishedTeam {
    pub changed: Vec<NormalizedProgressEvent>,
    pub ended: Vec<NormalizedProgressEvent>,
}

pub struct LiveTeamRecords {
    provider: &'static str,
    spec: TeamRecordSpec,
    root: PathBuf,
    home: PathBuf,
    data: PathBuf,
    earlier: Vec<TeamRecordRef>,
    members: BTreeMap<String, MemberRecord>,
    next_poll: Option<Instant>,
}

impl LiveTeamRecords {
    pub fn for_turn(
        descriptor: &ProviderDescriptor,
        account_env: &AccountRuntimeEnv,
        home: &Path,
        data: &Path,
    ) -> Option<Self> {
        if crate::mcp_schema_compat::is_class_b_disabled() {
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
            earlier: Vec::new(),
            members: BTreeMap::new(),
            next_poll: None,
        })
    }

    pub fn spec(&self) -> TeamRecordSpec {
        self.spec
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn after(mut self, earlier: Vec<TeamRecordRef>) -> Self {
        self.earlier = earlier;
        self
    }

    pub fn next_poll(&self) -> Option<Instant> {
        self.next_poll
    }

    pub fn observe(&mut self, event: &mut NormalizedProgressEvent) {
        let NormalizedProgressEvent::Subagent {
            child_id, member, ..
        } = &*event
        else {
            return;
        };
        if member.record.is_some() {
            return;
        }
        let child_id = child_id.clone();
        let (lead, record_id) = (member.lead.clone(), member.record_id.clone());
        let mut record = self
            .members
            .remove(&child_id)
            .unwrap_or_else(|| MemberRecord {
                lead: None,
                id: child_id.clone(),
                reading: MemberReading::NotFound,
                last: event.clone(),
            });
        record.lead = lead.or(record.lead);
        record.id = record_id.unwrap_or(record.id);
        self.fill(&mut record, event);
        record.last = event.clone();
        self.members.insert(child_id, record);
        if !self.members.values().any(MemberRecord::is_open) {
            self.next_poll = None;
        } else if self.next_poll.is_none() {
            self.next_poll = Some(Instant::now() + TEAM_POLL_INTERVAL);
        }
    }

    pub fn poll(&mut self) -> Vec<NormalizedProgressEvent> {
        let mut changed = Vec::new();
        let mut members = std::mem::take(&mut self.members);
        for record in members.values_mut().filter(|record| record.is_open()) {
            let mut event = record.last.clone();
            self.fill(record, &mut event);
            if event != record.last {
                record.last = event.clone();
                changed.push(event);
            }
        }
        self.members = members;
        self.next_poll = self
            .members
            .values()
            .any(MemberRecord::is_open)
            .then(|| Instant::now() + TEAM_POLL_INTERVAL);
        changed
    }

    pub fn finish(mut self) -> FinishedTeam {
        let mut team = FinishedTeam::default();
        for mut record in std::mem::take(&mut self.members).into_values() {
            let mut event = record.last.clone();
            self.fill(&mut record, &mut event);
            let NormalizedProgressEvent::Subagent {
                status, summary, ..
            } = &mut event
            else {
                continue;
            };
            if !record.is_open() {
                team.ended.push(event);
                continue;
            }
            if let MemberReading::Following(followed) = &record.reading {
                let found = followed.digest.summary();
                if found.end == RecordedEnd::Finished {
                    *status = SubagentState::Completed;
                    *summary = found.text.map(Arc::from);
                }
            }
            if event != record.last {
                team.changed.push(event);
            }
        }
        team
    }

    fn record_of(&self, record: &MemberRecord, turn: RecordRange) -> Option<TeamRecordRef> {
        let bases = RecordBases {
            home: &self.home,
            data: &self.data,
        };
        let lead = record.lead.as_deref();
        TeamRecordRef::new(self.provider, &self.root, bases, lead, &record.id, turn)
    }

    fn follow(&self, root: &Path, record: &MemberRecord) -> MemberReading {
        let Some(path) = is_record_id(&record.id)
            .then(|| (self.spec.locate)(root, record.lead.as_deref(), &record.id))
            .flatten()
        else {
            return MemberReading::NotFound;
        };
        let start = self
            .record_of(record, RecordRange { start: 0, end: 0 })
            .and_then(|found| {
                self.earlier
                    .iter()
                    .rfind(|earlier| earlier.is_same_file(&found))
            })
            .map_or(0, |earlier| earlier.turn.end);
        match self.spec.digest_at(root, &path, start) {
            Ok(digest) => MemberReading::Following(FollowedRecord {
                path,
                start,
                cursor: RecordCursor { offset: start },
                digest,
            }),
            Err(RecordError::Missing) => MemberReading::NotFound,
            Err(RecordError::Unreadable) => MemberReading::Lost,
        }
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
        let Ok(root) = std::fs::canonicalize(&self.root) else {
            return;
        };
        if matches!(record.reading, MemberReading::NotFound) {
            record.reading = self.follow(&root, record);
        }
        let MemberReading::Following(followed) = &mut record.reading else {
            return;
        };
        match followed.cursor.read_all_growth(&root, &followed.path) {
            Ok(grown) => grown.iter().for_each(|row| followed.digest.absorb(row)),
            Err(RecordError::Missing) => return,
            Err(RecordError::Unreadable) => {
                record.reading = MemberReading::Lost;
                member.usage = MemberUsage::Unread;
                return;
            }
        }
        let found = followed.digest.summary();
        let turn = RecordRange {
            start: followed.start,
            end: followed.cursor.offset(),
        };
        member.record = self.record_of(record, turn);
        member.usage = found.usage.map_or(MemberUsage::Unread, MemberUsage::Read);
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
            (SubagentState::Completed, RecordedEnd::Running) => SubagentState::Unconfirmed,
            (
                SubagentState::Working
                | SubagentState::Waiting(_)
                | SubagentState::Unconfirmed
                | SubagentState::Completed,
                RecordedEnd::Interrupted,
            ) => SubagentState::Cancelled,
            (state, _) => state,
        };
        if *status == SubagentState::Completed && summary.is_none() {
            *summary = found.text.map(Arc::from);
        }
    }
}
