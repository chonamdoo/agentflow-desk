use std::borrow::Cow;
use std::collections::HashSet;

use af_desk_db_core::sha256_lower_hex;

pub const CLI_SYNC_MANAGED_START: &str = "<!-- agentflow-desk:managed:start -->";
pub const CLI_SYNC_MANAGED_END: &str = "<!-- agentflow-desk:managed:end -->";
pub const LEGACY_AGENT_FLOW_START: &str = "<!-- agent-flow:start -->";
pub const LEGACY_AGENT_FLOW_END: &str = "<!-- agent-flow:end -->";

const ALL_MANAGED_MARKERS: [&str; 4] = [
    CLI_SYNC_MANAGED_START,
    CLI_SYNC_MANAGED_END,
    LEGACY_AGENT_FLOW_START,
    LEGACY_AGENT_FLOW_END,
];

const MANAGED_MARKER_PAIRS: [(&str, &str); 2] = [
    (CLI_SYNC_MANAGED_START, CLI_SYNC_MANAGED_END),
    (LEGACY_AGENT_FLOW_START, LEGACY_AGENT_FLOW_END),
];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MemorySourceKind {
    ResponseStyle,
    GlobalInstructions,
    ProjectInstructions,
    ProjectAgentsMd,
    ProjectClaudeMd,
    ProjectGeminiMd,
    BotInstructions,
    ManagedBlock,
    ImportedRef(String),
    BotNote,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MemorySubject {
    Global,
    Project(String),
    Bot(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MemoryUnitKey {
    pub source: MemorySourceKind,
    pub subject: MemorySubject,
    pub scope: Option<String>,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorInstructionUnit {
    pub source: MemorySourceKind,
    pub subject: MemorySubject,
    pub scope: Option<String>,
    pub version: String,
}

impl PriorInstructionUnit {
    pub fn key(&self) -> MemoryUnitKey {
        MemoryUnitKey {
            source: self.source.clone(),
            subject: self.subject.clone(),
            scope: self.scope.clone(),
            version: self.version.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentSegment {
    Managed(String),
    Unmarked(String),
}

#[derive(Debug, Clone)]
pub struct MemoryNoteCandidate<'a> {
    pub bot_id: &'a str,
    pub note_id: &'a str,
    pub rev: i64,
    pub title: &'a str,
    pub body: &'a str,
    pub body_sha256: &'a str,
    pub provenance: &'a str,
    pub source_ref: Option<&'a str>,
    pub scope_ref: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedMemoryNote {
    pub title: String,
    pub body: String,
    pub unit_key: MemoryUnitKey,
    managed_keys: Vec<(Option<String>, String)>,
    unreferenced_key: Option<(String, Option<String>, String, String)>,
}

pub fn canonical_unit_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

pub fn canonical_unit_version(text: &str) -> String {
    let canonical = canonical_unit_text(text);
    sha256_lower_hex(canonical.as_bytes())
}

pub fn strip_managed_markers(text: &str) -> Cow<'_, str> {
    if !ALL_MANAGED_MARKERS
        .iter()
        .any(|marker| text.contains(marker))
    {
        return Cow::Borrowed(text);
    }
    let mut clean = String::with_capacity(text.len());
    for ch in text.chars() {
        clean.push(ch);
        if ch == '>' {
            while let Some(marker) = ALL_MANAGED_MARKERS
                .iter()
                .find(|marker| clean.ends_with(**marker))
            {
                clean.truncate(clean.len() - marker.len());
            }
        }
    }
    Cow::Owned(clean)
}

fn has_unclosed_html_comment(prefix: &str) -> bool {
    match prefix.rfind("<!--") {
        Some(open_idx) => prefix[open_idx + 4..].find("-->").is_none(),
        None => false,
    }
}

fn trim_edge_newlines(text: &str) -> &str {
    text.trim_matches(['\r', '\n'])
}

pub fn parse_document_segments(raw: &str) -> Vec<DocumentSegment> {
    if !ALL_MANAGED_MARKERS
        .iter()
        .any(|marker| raw.contains(marker))
    {
        let trimmed = trim_edge_newlines(raw);
        if trimmed.trim().is_empty() {
            return Vec::new();
        }
        return vec![DocumentSegment::Unmarked(trimmed.to_string())];
    }

    let mut segments = Vec::new();
    let mut cursor = 0usize;
    while cursor < raw.len() {
        let rest = &raw[cursor..];
        let next_start = MANAGED_MARKER_PAIRS
            .iter()
            .filter_map(|(start_tag, end_tag)| {
                rest.find(start_tag).map(|idx| (idx, *start_tag, *end_tag))
            })
            .min_by_key(|(idx, _, _)| *idx);

        let Some((rel_start, start_tag, end_tag)) = next_start else {
            let cleaned = strip_managed_markers(rest);
            let trimmed = trim_edge_newlines(&cleaned);
            if !trimmed.trim().is_empty() {
                segments.push(DocumentSegment::Unmarked(trimmed.to_string()));
            }
            break;
        };

        let start_idx = cursor + rel_start;
        let prefix = &raw[cursor..start_idx];
        if has_unclosed_html_comment(prefix) {
            let cleaned = strip_managed_markers(rest);
            let trimmed = trim_edge_newlines(&cleaned);
            if !trimmed.trim().is_empty() {
                segments.push(DocumentSegment::Unmarked(trimmed.to_string()));
            }
            break;
        }

        let after_start = start_idx + start_tag.len();
        let Some(rel_end) = raw[after_start..].find(end_tag) else {
            let cleaned = strip_managed_markers(rest);
            let trimmed = trim_edge_newlines(&cleaned);
            if !trimmed.trim().is_empty() {
                segments.push(DocumentSegment::Unmarked(trimmed.to_string()));
            }
            break;
        };

        let before_clean = strip_managed_markers(prefix);
        let before_trimmed = trim_edge_newlines(&before_clean);
        if !before_trimmed.trim().is_empty() {
            segments.push(DocumentSegment::Unmarked(before_trimmed.to_string()));
        }

        let inner_raw = &raw[after_start..after_start + rel_end];
        let inner_clean = strip_managed_markers(inner_raw);
        let inner_trimmed = trim_edge_newlines(&inner_clean);
        if !inner_trimmed.trim().is_empty() {
            segments.push(DocumentSegment::Managed(inner_trimmed.to_string()));
        }

        cursor = after_start + rel_end + end_tag.len();
    }

    segments
}

pub fn normalize_source_ref(raw: Option<&str>) -> MemorySourceKind {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return MemorySourceKind::BotNote;
    };
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "global:response_style" | "response_style" => MemorySourceKind::ResponseStyle,
        "global:instructions" | "instructions.md" | "global/instructions.md" => {
            MemorySourceKind::GlobalInstructions
        }
        "project:instructions" | ".agent-flow/instructions.md" => {
            MemorySourceKind::ProjectInstructions
        }
        "project:agents.md" | "agents.md" => MemorySourceKind::ProjectAgentsMd,
        "project:claude.md" | "claude.md" => MemorySourceKind::ProjectClaudeMd,
        "project:gemini.md" | "gemini.md" => MemorySourceKind::ProjectGeminiMd,
        "bot:instructions" => MemorySourceKind::BotInstructions,
        "managed:block" | "managed:global" => MemorySourceKind::ManagedBlock,
        _ => MemorySourceKind::ImportedRef(trimmed.to_string()),
    }
}

pub fn prior_unit(
    source: MemorySourceKind,
    subject: MemorySubject,
    scope: Option<String>,
    text: &str,
) -> Option<PriorInstructionUnit> {
    let canonical = canonical_unit_text(text);
    if canonical.is_empty() {
        return None;
    }
    Some(PriorInstructionUnit {
        source,
        subject,
        scope: scope
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        version: sha256_lower_hex(canonical.as_bytes()),
    })
}

fn scope_compatible(prior_scope: Option<&str>, note_scope: Option<&str>) -> bool {
    match (prior_scope, note_scope) {
        (None, None) => true,
        (None, Some(_)) => true,
        (Some(p), Some(n)) => p == n,
        (Some(_), None) => false,
    }
}

#[derive(Default)]
pub struct StructuredMemoryDeduper {
    prior_units: Vec<PriorInstructionUnit>,
    seen_unit_keys: HashSet<MemoryUnitKey>,
    seen_managed_versions: HashSet<(Option<String>, String)>,
    seen_unreferenced_notes: HashSet<(String, Option<String>, String, String)>,
}

impl StructuredMemoryDeduper {
    pub fn new(prior_units: &[PriorInstructionUnit]) -> Self {
        let mut deduper = Self::default();
        for unit in prior_units {
            deduper.register_prior_unit(unit.clone());
        }
        deduper
    }

    pub fn register_prior_unit(&mut self, unit: PriorInstructionUnit) {
        self.seen_unit_keys.insert(unit.key());
        if matches!(
            unit.source,
            MemorySourceKind::ResponseStyle
                | MemorySourceKind::GlobalInstructions
                | MemorySourceKind::ProjectInstructions
                | MemorySourceKind::BotInstructions
                | MemorySourceKind::ManagedBlock
        ) {
            self.seen_managed_versions
                .insert((unit.scope.clone(), unit.version.clone()));
        }
        self.prior_units.push(unit);
    }

    pub fn prior_units(&self) -> &[PriorInstructionUnit] {
        &self.prior_units
    }

    fn managed_segment_already_present(&self, scope: Option<&str>, version: &str) -> bool {
        self.seen_managed_versions
            .iter()
            .any(|(seen_scope, seen_ver)| {
                seen_ver == version && scope_compatible(seen_scope.as_deref(), scope)
            })
    }

    fn whole_prior_instruction_matches(&self, scope: Option<&str>, version: &str) -> bool {
        self.prior_units.iter().any(|unit| {
            matches!(
                unit.source,
                MemorySourceKind::ResponseStyle
                    | MemorySourceKind::GlobalInstructions
                    | MemorySourceKind::ProjectInstructions
                    | MemorySourceKind::ProjectAgentsMd
                    | MemorySourceKind::ProjectClaudeMd
                    | MemorySourceKind::ProjectGeminiMd
                    | MemorySourceKind::BotInstructions
                    | MemorySourceKind::ManagedBlock
            ) && unit.version == version
                && scope_compatible(unit.scope.as_deref(), scope)
        })
    }

    pub fn dedup_instruction_document(
        &mut self,
        raw: &str,
        source: MemorySourceKind,
        subject: MemorySubject,
        scope: Option<String>,
    ) -> Option<String> {
        let normalized_scope = scope
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let segments = parse_document_segments(raw);
        if segments.is_empty() {
            return None;
        }

        let mut kept = Vec::new();
        let mut new_managed = Vec::new();
        for segment in segments {
            match segment {
                DocumentSegment::Managed(text) => {
                    let version = canonical_unit_version(&text);
                    if self.managed_segment_already_present(normalized_scope.as_deref(), &version) {
                        continue;
                    }
                    new_managed.push((normalized_scope.clone(), version));
                    kept.push(text);
                }
                DocumentSegment::Unmarked(text) => {
                    kept.push(text);
                }
            }
        }

        if kept.is_empty() {
            return None;
        }

        let joined = strip_managed_markers(&kept.join("\n\n")).into_owned();
        let trimmed = trim_edge_newlines(&joined);
        if trimmed.trim().is_empty() {
            return None;
        }

        let version = canonical_unit_version(trimmed);
        let unit_key = MemoryUnitKey {
            source: source.clone(),
            subject: subject.clone(),
            scope: normalized_scope.clone(),
            version: version.clone(),
        };
        if self.seen_unit_keys.contains(&unit_key)
            || self.whole_prior_instruction_matches(normalized_scope.as_deref(), &version)
        {
            return None;
        }

        for (seg_scope, seg_ver) in new_managed {
            self.seen_managed_versions.insert((seg_scope, seg_ver));
        }
        self.register_prior_unit(PriorInstructionUnit {
            source,
            subject,
            scope: normalized_scope,
            version,
        });

        Some(trimmed.to_string())
    }

    pub fn prepare_note(&self, note: &MemoryNoteCandidate<'_>) -> Option<PreparedMemoryNote> {
        let clean_title = strip_managed_markers(note.title).trim().to_string();
        let normalized_scope = note
            .scope_ref
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let segments = parse_document_segments(note.body);
        if segments.is_empty() {
            return None;
        }

        let mut kept_segments = Vec::new();
        let mut pending_managed: Vec<(Option<String>, String)> = Vec::new();
        for segment in segments {
            match segment {
                DocumentSegment::Managed(text) => {
                    let version = canonical_unit_version(&text);
                    if self.managed_segment_already_present(normalized_scope.as_deref(), &version)
                        || pending_managed
                            .iter()
                            .any(|(_, prev_ver)| prev_ver == &version)
                    {
                        continue;
                    }
                    pending_managed.push((normalized_scope.clone(), version));
                    kept_segments.push(text);
                }
                DocumentSegment::Unmarked(text) => {
                    kept_segments.push(text);
                }
            }
        }

        if kept_segments.is_empty() {
            return None;
        }

        let joined = strip_managed_markers(&kept_segments.join("\n\n")).into_owned();
        let clean_body = trim_edge_newlines(&joined).to_string();
        if clean_body.trim().is_empty() {
            return None;
        }

        let clean_version = canonical_unit_version(&clean_body);
        let source = normalize_source_ref(note.source_ref);
        let subject = match &source {
            MemorySourceKind::ResponseStyle
            | MemorySourceKind::GlobalInstructions
            | MemorySourceKind::ManagedBlock => MemorySubject::Global,
            MemorySourceKind::ProjectInstructions
            | MemorySourceKind::ProjectAgentsMd
            | MemorySourceKind::ProjectClaudeMd
            | MemorySourceKind::ProjectGeminiMd => MemorySubject::Project(
                normalized_scope
                    .clone()
                    .unwrap_or_else(|| note.bot_id.to_string()),
            ),
            MemorySourceKind::BotInstructions
            | MemorySourceKind::ImportedRef(_)
            | MemorySourceKind::BotNote => MemorySubject::Bot(note.bot_id.to_string()),
        };
        let unit_key = MemoryUnitKey {
            source: source.clone(),
            subject,
            scope: normalized_scope.clone(),
            version: clean_version.clone(),
        };

        if self.seen_unit_keys.contains(&unit_key) {
            return None;
        }

        if !matches!(
            source,
            MemorySourceKind::BotNote | MemorySourceKind::ImportedRef(_)
        ) && self.whole_prior_instruction_matches(normalized_scope.as_deref(), &clean_version)
        {
            return None;
        }

        let unreferenced_key = if source == MemorySourceKind::BotNote {
            let key = (
                note.bot_id.to_string(),
                normalized_scope.clone(),
                clean_title.clone(),
                clean_version,
            );
            if self.seen_unreferenced_notes.contains(&key) {
                return None;
            }
            Some(key)
        } else {
            None
        };

        Some(PreparedMemoryNote {
            title: clean_title,
            body: clean_body,
            unit_key,
            managed_keys: pending_managed,
            unreferenced_key,
        })
    }

    pub fn accept_note(&mut self, prepared: &PreparedMemoryNote) {
        if prepared.unit_key.source != MemorySourceKind::BotNote {
            self.seen_unit_keys.insert(prepared.unit_key.clone());
        }
        for key in &prepared.managed_keys {
            self.seen_managed_versions.insert(key.clone());
        }
        if let Some(key) = &prepared.unreferenced_key {
            self.seen_unreferenced_notes.insert(key.clone());
        }
    }
}
