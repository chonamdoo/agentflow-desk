use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use af_desk_db::TokenCells;
use af_desk_db::session_team::TeammateKind;
use af_desk_db::write_usage::RecoveredUsage;
use chrono::{DateTime, FixedOffset, Timelike};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use super::live_progress::{
    NormalizedProgressEvent, NormalizedSubagentStats, SubagentMember, SubagentState, SubagentWait,
};
use super::team_records::{
    RecordBases, RecordCursor, RecordDigest, RecordError, RecordRange, RecordSummary, RecordedEnd,
    TeamRecordRef, TeamRecordSpec, TeamSpec, open_record, read_whole_record, recorded_at,
};
use super::team_usage::{CutTurn, MemberUsage, TeamShare};
use crate::cli_turn_types::UsagePrecision;

pub const UNSHIP_TRIGGER: &str = "Remove agy_team.rs, its TeamSpec in the agy descriptor and the TeamWatch calls in agy_acp.rs once agy acp sends each teammate's start, end and tokens itself (ADR-0041 §7.4). After removal the behavior must equal AFDESK_B_OFF=1.";

pub const GEMINI_DIR_FLAG: &str = "--gemini-dir";
pub const APP_DATA_DIR_FLAG: &str = "--app-data-dir";
pub const READ_ONLY_TEAM_FILE_READ_HINT: &str = "This is a read-only team turn. Use file reading tools instead of shell commands because shell commands are denied and will stop the turn.";
const DEFAULT_APP_DATA_DIR: &str = "antigravity-cli";
const DEFAULT_GEMINI_DIR: &str = ".gemini";
const BRAIN_DIR: &str = "brain";
const RECORDS_DIR: &str = ".system_generated";
const MAX_ROSTER_BYTES: u64 = 4 * 1024 * 1024;
const LEADER_ROLE: &str = "coordinator";
const NOTICE_OPENING: &str = "\n<SYSTEM_MESSAGE>\n[Message] ";
const WAITING_RESULT: &str = "Waiting for a message that calls on you by name";
const ALL_STOPPED: &str = "[Notice] All your subagents and background tasks have been stopped";
const GONE_IDLE: &str = "has gone idle";
const TEAMMATE_ERROR: &str =
    "encountered an error and has either stopped or failed to start execution";

pub const TEAM: TeamSpec = TeamSpec {
    work_session_control: false,
    command: Some("/swarm"),
    per_turn_private_dir: true,
    read_only_file_hint: Some(READ_ONLY_TEAM_FILE_READ_HINT),
    records: Some(TeamRecordSpec {
        locate,
        digest: || Box::new(AgyTeammate::default()),
        share: TeamShare::AddedToLeader,
        recover: Some(recover),
    }),
};

fn transcript_path(brain: &Path, conversation: &str) -> PathBuf {
    brain
        .join(conversation)
        .join(RECORDS_DIR)
        .join("logs")
        .join("transcript.jsonl")
}

fn locate(root: &Path, _lead: Option<&str>, member: &str) -> Option<PathBuf> {
    uuid::Uuid::parse_str(member).ok()?;
    Some(transcript_path(root, member))
}

pub fn brain_dir<'a>(
    args: impl Iterator<Item = &'a OsStr>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let args: Vec<&OsStr> = args.collect();
    let value_of = |flag: &str| {
        let at = args.iter().rposition(|arg| *arg == flag)?;
        args.get(at + 1).map(PathBuf::from)
    };
    let gemini = value_of(GEMINI_DIR_FLAG).or_else(|| Some(home?.join(DEFAULT_GEMINI_DIR)))?;
    let app_data =
        value_of(APP_DATA_DIR_FLAG).unwrap_or_else(|| PathBuf::from(DEFAULT_APP_DATA_DIR));
    Some(gemini.join(app_data).join(BRAIN_DIR))
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Activity {
    #[default]
    Queued,
    Working,
    Resting,
    OverLimit(String),
    Broken(String),
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LastRequest {
    #[default]
    Other,
    WaitForMessage,
}

#[derive(Default)]
pub struct AgyTeammate {
    activity: Activity,
    last_request: LastRequest,
    last_at: Option<DateTime<FixedOffset>>,
    spent: Option<TokenCells>,
    tool_uses: Option<u64>,
    model: Option<String>,
    text: Option<String>,
}

fn answer_usage(record: &Value) -> Option<TokenCells> {
    if record["type"] != "PLANNER_RESPONSE" {
        return None;
    }
    let count = |key: &str| record[key].as_i64().map(|tokens| tokens.max(0));
    let (input, cached, output) = (
        count("input_tokens"),
        count("cache_read_tokens"),
        count("output_tokens"),
    );
    input.or(cached).or(output)?;
    Some(TokenCells {
        input_tokens: input.unwrap_or(0),
        output_tokens: output.unwrap_or(0),
        cache_read_tokens: cached.unwrap_or(0),
        ..TokenCells::default()
    })
}

fn recover(turn: &CutTurn) -> Option<RecoveredUsage> {
    uuid::Uuid::parse_str(&turn.lead).ok()?;
    let from = turn.started_at.with_nanosecond(0)?;
    let mut asked = false;
    let mut spent = TokenCells::default();
    read_whole_record(
        &turn.root,
        &transcript_path(&turn.root, &turn.lead),
        |record| {
            asked |=
                record["type"] == "USER_INPUT" && recorded_at(record).is_some_and(|at| at >= from);
            if asked && let Some(cells) = answer_usage(record) {
                spent = spent.plus(cells);
            }
        },
    )
    .ok()?;
    for mate in rostered(&turn.root, &turn.lead).unwrap_or_default() {
        let _ = read_whole_record(
            &turn.root,
            &transcript_path(&turn.root, &mate.id),
            |record| {
                if recorded_at(record).is_some_and(|at| at >= from)
                    && let Some(cells) = answer_usage(record)
                {
                    spent = spent.plus(cells);
                }
            },
        );
    }
    Some(RecoveredUsage::AtLeast(spent))
}

impl AgyTeammate {
    fn tokens(&self) -> Option<u64> {
        u64::try_from(self.spent?.total()).ok()
    }

    fn absorb_answer(&mut self, record: &Value) {
        let calls = record["tool_calls"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        let posted = calls
            .iter()
            .filter(|call| call["name"] == "post_message")
            .filter_map(|call| call["args"]["text"].as_str())
            .map(|raw| serde_json::from_str::<String>(raw).unwrap_or_else(|_| raw.to_string()));
        let said = record["content"].as_str().map(str::to_string);
        self.text = said
            .into_iter()
            .chain(posted)
            .rfind(|text| !text.trim().is_empty())
            .or(self.text.take());
        self.model = record["model"]
            .as_str()
            .map(str::to_string)
            .or(self.model.take());
        if let Some(cells) = answer_usage(record) {
            self.spent = Some(self.spent.unwrap_or_default().plus(cells));
        }
        self.tool_uses = Some(self.tool_uses.unwrap_or(0) + calls.len() as u64);
        self.last_request = if calls.iter().any(|call| call["name"] == "swarm_wait") {
            LastRequest::WaitForMessage
        } else {
            LastRequest::Other
        };
        self.activity = if calls.is_empty() && record["status"] == "DONE" {
            Activity::Resting
        } else {
            Activity::Working
        };
    }

    fn wait_has_begun(&self, record: &Value) -> bool {
        self.last_request == LastRequest::WaitForMessage
            && record["content"].as_str().is_some_and(|content| {
                content
                    .lines()
                    .find(|line| {
                        !line.starts_with("Created At:") && !line.starts_with("Completed At:")
                    })
                    .is_some_and(|line| line.starts_with(WAITING_RESULT))
            })
    }
}

impl RecordDigest for AgyTeammate {
    fn absorb(&mut self, record: &Value) {
        if let Some(at) = record["created_at"].as_str().and_then(parse_time) {
            self.last_at = Some(self.last_at.map_or(at, |before| before.max(at)));
        }
        if record["source"] != "MODEL" {
            return;
        }
        let kind = record["type"].as_str().unwrap_or_default();
        let status = record["status"].as_str().unwrap_or_default();
        if kind == "PLANNER_RESPONSE" {
            self.absorb_answer(record);
        } else if self.wait_has_begun(record) {
            self.activity = Activity::Resting;
        }
        if matches!(status, "CANCELED" | "CANCELLED") {
            self.activity = Activity::Cancelled;
        } else if kind == "ERROR_MESSAGE" || status == "ERROR" {
            let reason = record["content"].as_str().unwrap_or_default().to_string();
            self.activity = if reason.contains("RESOURCE_EXHAUSTED") || reason.contains("429") {
                Activity::OverLimit(reason)
            } else {
                Activity::Broken(reason)
            };
        }
    }

    fn start_turn(&mut self) {
        self.spent = None;
        self.tool_uses = None;
        self.text = None;
    }

    fn summary(&self) -> RecordSummary {
        RecordSummary {
            name: None,
            role: None,
            model: self.model.clone(),
            tokens: self.tokens(),
            duration_ms: None,
            text: self.text.as_deref().map(plain_report),
            end: RecordedEnd::NotSeen,
            usage: self.spent,
        }
    }
}

fn plain_report(text: &str) -> String {
    let mut rest = text.trim();
    loop {
        let next = if let Some(mention) = rest.strip_prefix('@') {
            mention
                .split_once(char::is_whitespace)
                .map_or("", |(_, after)| after)
        } else if let Some(after) = rest.strip_prefix("[done]") {
            after
        } else if let Some((id, after)) = rest.split_once(':')
            && uuid::Uuid::parse_str(id).is_ok()
        {
            after
        } else {
            return rest.to_string();
        };
        rest = next.trim();
    }
}

fn parse_time(raw: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(raw).ok()
}

struct Notice<'a> {
    at: DateTime<FixedOffset>,
    content: &'a str,
}

impl<'a> Notice<'a> {
    fn from_system(record: &'a Value) -> Option<Self> {
        if record["source"] != "SYSTEM" || record["type"] != "SYSTEM_MESSAGE" {
            return None;
        }
        let (_, body) = record["content"].as_str()?.split_once(NOTICE_OPENING)?;
        let (header, content) = body.split_once(" content=")?;
        let field = |name: &str| {
            header
                .split(' ')
                .find_map(|part| part.strip_prefix(name)?.strip_prefix('='))
        };
        if field("sender") != Some("system") {
            return None;
        }
        Some(Self {
            at: parse_time(field("timestamp")?)?,
            content: content.trim_start(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    Good,
    Lost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attendance {
    EarlierTurn,
    ThisTurn,
}

struct Mate {
    name: String,
    role: String,
    model: Option<String>,
    start: u64,
    cursor: RecordCursor,
    record: AgyTeammate,
    reading: Reading,
    attendance: Attendance,
    shown: Option<NormalizedProgressEvent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamEnd {
    TurnFinished,
    TurnStopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Roster {
    Absent,
    Present,
    Unreadable,
}

#[derive(Debug, Clone)]
pub struct KeptRecords {
    pub home: PathBuf,
    pub data: PathBuf,
}

struct Place {
    brain: PathBuf,
    root: PathBuf,
    kept: Option<KeptRecords>,
    lead: String,
    tx: UnboundedSender<NormalizedProgressEvent>,
}

impl Place {
    fn record_of(&self, member: &str, turn: RecordRange) -> Option<TeamRecordRef> {
        let kept = self.kept.as_ref()?;
        let bases = RecordBases {
            home: &kept.home,
            data: &kept.data,
        };
        let provider = crate::providers::SupportedProvider::Agy.id();
        TeamRecordRef::new(provider, &self.brain, bases, Some(&self.lead), member, turn)
    }
}

pub struct AgyTeam {
    place: Place,
    lead_cursor: RecordCursor,
    mates: BTreeMap<String, Mate>,
    roster: Roster,
}

impl AgyTeam {
    pub fn begin(
        brain: &Path,
        kept: Option<KeptRecords>,
        lead: &str,
        tx: UnboundedSender<NormalizedProgressEvent>,
    ) -> Option<Self> {
        uuid::Uuid::parse_str(lead).ok()?;
        let root = std::fs::canonicalize(brain).unwrap_or_else(|_| brain.to_path_buf());
        let mut team = Self {
            lead_cursor: RecordCursor::at_end(&root, &transcript_path(&root, lead))
                .unwrap_or_default(),
            place: Place {
                brain: brain.to_path_buf(),
                root,
                kept,
                lead: lead.to_string(),
                tx,
            },
            mates: BTreeMap::new(),
            roster: Roster::Absent,
        };
        team.read_roster(Attendance::EarlierTurn);
        for (id, mate) in &mut team.mates {
            match RecordCursor::at_end(&team.place.root, &transcript_path(&team.place.root, id)) {
                Ok(cursor) => {
                    mate.start = cursor.offset();
                    mate.cursor = cursor;
                }
                Err(RecordError::Missing) => {}
                Err(RecordError::Unreadable) => mate.reading = Reading::Lost,
            }
        }
        Some(team)
    }

    pub fn has_no_teammates(&self) -> bool {
        self.roster != Roster::Present
            || !self.mates.values().any(|mate| {
                let may_have_come =
                    mate.attendance == Attendance::ThisTurn || mate.reading == Reading::Lost;
                may_have_come && TeammateKind::of_role(Some(&mate.role)) == TeammateKind::Member
            })
    }

    pub fn usage_precision(&self) -> UsagePrecision {
        match self.roster {
            Roster::Absent | Roster::Present => UsagePrecision::Exact,
            Roster::Unreadable => UsagePrecision::Approximate,
        }
    }

    pub fn poll(&mut self, awaiting_approval: &HashSet<String>) {
        self.read();
        for (id, mate) in &mut self.mates {
            let state = match &mate.record.activity {
                _ if awaiting_approval.contains(id) => {
                    SubagentState::Waiting(SubagentWait::Approval)
                }
                Activity::Queued | Activity::Resting => SubagentState::Waiting(SubagentWait::Turn),
                Activity::OverLimit(_) => SubagentState::Waiting(SubagentWait::UsageLimit),
                Activity::Working | Activity::Broken(_) | Activity::Cancelled => {
                    SubagentState::Working
                }
            };
            mate.show(id, state, None, &self.place);
        }
    }

    pub fn end(&mut self, end: TeamEnd) {
        self.read();
        for (id, mate) in &mut self.mates {
            let (state, text) = match (&mate.record.activity, mate.reading, end) {
                (Activity::Resting, Reading::Good, _) => {
                    (SubagentState::Completed, mate.record.summary().text)
                }
                (Activity::Broken(reason) | Activity::OverLimit(reason), Reading::Good, _) => {
                    (SubagentState::Failed, Some(reason.clone()))
                }
                (Activity::Cancelled, Reading::Good, _) | (_, _, TeamEnd::TurnStopped) => {
                    (SubagentState::Cancelled, None)
                }
                (Activity::Queued | Activity::Working, Reading::Good, TeamEnd::TurnFinished)
                | (_, Reading::Lost, TeamEnd::TurnFinished) => (SubagentState::Unconfirmed, None),
            };
            mate.show(id, state, text, &self.place);
        }
    }

    fn read(&mut self) {
        self.read_roster(Attendance::ThisTurn);
        if self.mates.is_empty() {
            return;
        }
        for (id, mate) in &mut self.mates {
            if mate.reading == Reading::Lost {
                continue;
            }
            let path = transcript_path(&self.place.root, id);
            match mate.cursor.read_all_growth(&self.place.root, &path) {
                Ok(grown) => {
                    for record in &grown {
                        if record["source"] == "MODEL" && mate.attendance == Attendance::EarlierTurn
                        {
                            mate.attendance = Attendance::ThisTurn;
                        }
                        mate.record.absorb(record);
                    }
                }
                Err(RecordError::Missing) => {}
                Err(RecordError::Unreadable) => mate.reading = Reading::Lost,
            }
        }
        let path = transcript_path(&self.place.root, &self.place.lead);
        let notices = self
            .lead_cursor
            .read_all_growth(&self.place.root, &path)
            .unwrap_or_default();
        for notice in notices.iter().filter_map(Notice::from_system) {
            self.heed(&notice);
        }
    }

    fn heed(&mut self, notice: &Notice<'_>) {
        for (id, mate) in &mut self.mates {
            if mate.record.last_at.is_some_and(|last| last > notice.at) {
                continue;
            }
            let first_line = notice.content.lines().next().unwrap_or_default();
            let about_mate = first_line.contains(id.as_str());
            if notice.content.starts_with(ALL_STOPPED) {
                if mate.record.activity != Activity::Resting {
                    mate.record.activity = Activity::Cancelled;
                }
            } else if about_mate
                && let Some((_, reason)) = notice.content.split_once(TEAMMATE_ERROR)
            {
                let reason = reason.trim_start_matches(':').trim();
                mate.record.activity = Activity::Broken(reason.to_string());
            } else if about_mate && first_line.contains(GONE_IDLE) {
                mate.record.activity = Activity::Resting;
            }
        }
    }

    fn read_roster(&mut self, attendance: Attendance) {
        let members = match rostered(&self.place.root, &self.place.lead) {
            Ok(members) => members,
            Err(RecordError::Missing) => {
                self.roster = Roster::Absent;
                return;
            }
            Err(RecordError::Unreadable) => {
                self.roster = Roster::Unreadable;
                return;
            }
        };
        self.roster = Roster::Present;
        for member in members {
            let mate = self.mates.entry(member.id).or_insert_with(|| Mate {
                name: member.name,
                role: member.role,
                model: None,
                start: 0,
                cursor: RecordCursor::default(),
                record: AgyTeammate::default(),
                reading: Reading::Good,
                attendance,
                shown: None,
            });
            mate.model = member.model.or(mate.model.take());
        }
    }
}

struct Rostered {
    id: String,
    name: String,
    role: String,
    model: Option<String>,
}

pub fn roster_has_no_teammates(brain: &Path, lead: &str) -> bool {
    match rostered(brain, lead) {
        Ok(members) => !members
            .iter()
            .any(|mate| TeammateKind::of_role(Some(&mate.role)) == TeammateKind::Member),
        Err(RecordError::Missing | RecordError::Unreadable) => true,
    }
}

fn rostered(root: &Path, lead: &str) -> Result<Vec<Rostered>, RecordError> {
    let path = root
        .join(lead)
        .join(RECORDS_DIR)
        .join("swarm")
        .join("members.json");
    let file = open_record(root, &path)?;
    let roster: Value = af_skill_bundle::fs_no_follow::read_bounded(file, MAX_ROSTER_BYTES, &path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or(RecordError::Unreadable)?;
    let members = roster["members"]
        .as_object()
        .ok_or(RecordError::Unreadable)?;
    Ok(members
        .iter()
        .filter_map(|(name, entry)| {
            let id = entry["conversation_id"]
                .as_str()
                .filter(|id| uuid::Uuid::parse_str(id).is_ok() && *id != lead)?;
            let role = entry["role"].as_str().unwrap_or("worker");
            let model = ["applied_model", "model"]
                .iter()
                .find_map(|key| entry[*key].as_str())
                .filter(|model| !model.is_empty());
            (role != LEADER_ROLE).then(|| Rostered {
                id: id.to_string(),
                name: name.clone(),
                role: role.to_string(),
                model: model.map(str::to_string),
            })
        })
        .collect())
}

impl Mate {
    fn show(&mut self, id: &str, state: SubagentState, text: Option<String>, place: &Place) {
        let ended = matches!(
            &self.shown,
            Some(NormalizedProgressEvent::Subagent { status, .. }) if status.is_terminal()
        );
        if ended || self.attendance == Attendance::EarlierTurn {
            return;
        }
        let stats = NormalizedSubagentStats {
            total_tokens: self.record.tokens(),
            tool_uses: self.record.tool_uses,
            duration_ms: None,
        };
        let turn = RecordRange {
            start: self.start,
            end: self.cursor.offset(),
        };
        let event = NormalizedProgressEvent::Subagent {
            child_id: id.to_string(),
            parent_child_id: None,
            status: state,
            child_started: true,
            agent_type: Some(self.role.clone()),
            description: Some(Arc::from(self.name.as_str())),
            summary: text.map(Arc::from),
            stats: (!stats.is_empty()).then_some(stats),
            stop_task_id: None,
            member: Box::new(SubagentMember {
                model: self.model.clone().or_else(|| self.record.model.clone()),
                lead: Some(place.lead.clone()),
                record_id: None,
                record: place.record_of(id, turn),
                usage: match self.reading {
                    Reading::Good => MemberUsage::Read(self.record.spent.unwrap_or_default()),
                    Reading::Lost => MemberUsage::Unread,
                },
            }),
        };
        if self.shown.as_ref() != Some(&event) {
            let _ = place.tx.send(event.clone());
            self.shown = Some(event);
        }
    }
}
