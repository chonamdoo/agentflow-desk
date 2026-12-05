use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use af_skill_bundle::lock::read_skill_lock_file;
use af_skill_bundle::store::frontmatter::parse_skill_frontmatter;
use af_skill_bundle::tree::compute_desk_body_v1;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::mcp_standard::handle_tools_list;
use crate::wire::SERVER_NAME;

pub const DEFAULT_OVERLAP_THRESHOLD: f64 = 0.55;
pub const ALLOWLIST_SCHEMA_VERSION: u32 = 1;

const CHECK_OVERLAP_USAGE: &str = "Usage:
  desk-skills check-overlap --skills-root <dir> [--mcp-catalog <json>]... [--threshold <0..1>] [--allowlist <json>] [--skills-lock <json>] [--format <human|json>] [--no-builtin-mcp]";

const ENGLISH_STOPWORDS: &[&str] = &[
    "a", "about", "all", "an", "and", "any", "are", "as", "at", "be", "by", "can", "for", "from",
    "in", "into", "is", "it", "its", "not", "of", "on", "only", "or", "over", "that", "the",
    "their", "this", "to", "use", "used", "using", "via", "when", "will", "with", "you", "your",
];

const KOREAN_STOPWORDS: &[&str] = &["및", "또는", "위한", "사용", "합니다", "하세요", "때"];

/// Error returned by the `desk-skills check-overlap` CLI subcommand.
#[derive(Debug, PartialEq, Eq)]
pub enum OverlapCliError {
    Usage(String),
    Failed(String),
}

/// Output and pass/fail status returned by `run_overlap_cli`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlapCliOutcome {
    pub passed: bool,
    pub output: String,
}

/// Output format for `desk-skills check-overlap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFormat {
    Human,
    Json,
}

/// Normalized representation of a single skill entry inspected for catalog overlap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillRecord {
    pub id: String,
    pub version: String,
    pub name: String,
    pub description: String,
    pub body_sha256: String,
    pub source_path: String,
}

/// Normalized representation of a single MCP tool inspected for catalog overlap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolRecord {
    pub server: String,
    pub name: String,
    pub description: String,
}

/// Classification of an overlap or collision detected across skills and MCP tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlapKind {
    DuplicateSkillId,
    DuplicateSkillName,
    NormalizedNameCollision,
    DuplicateBodyHash,
    HighDescriptionOverlap,
    DuplicateMcpToolName,
    NormalizedMcpToolNameCollision,
    HighMcpToolDescriptionOverlap,
    McpSkillNameCollision,
    McpSkillDescriptionOverlap,
}

impl OverlapKind {
    /// Returns true when this overlap kind can be waived by an explicit documented allowlist entry.
    pub fn is_allowlistable(self) -> bool {
        !matches!(self, Self::DuplicateSkillId | Self::DuplicateMcpToolName)
    }

    /// Returns the canonical snake_case identifier for this overlap kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DuplicateSkillId => "duplicate_skill_id",
            Self::DuplicateSkillName => "duplicate_skill_name",
            Self::NormalizedNameCollision => "normalized_name_collision",
            Self::DuplicateBodyHash => "duplicate_body_hash",
            Self::HighDescriptionOverlap => "high_description_overlap",
            Self::DuplicateMcpToolName => "duplicate_mcp_tool_name",
            Self::NormalizedMcpToolNameCollision => "normalized_mcp_tool_name_collision",
            Self::HighMcpToolDescriptionOverlap => "high_mcp_tool_description_overlap",
            Self::McpSkillNameCollision => "mcp_skill_name_collision",
            Self::McpSkillDescriptionOverlap => "mcp_skill_description_overlap",
        }
    }
}

/// Lexical token and character 4-gram Jaccard similarity score between two texts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextSimilarity {
    pub score: f64,
    pub token_jaccard: f64,
    pub char4_jaccard: f64,
    pub shared_triggers: Vec<String>,
}

/// One detected collision or similarity overlap between two catalog entries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlapFinding {
    pub kind: OverlapKind,
    pub left: String,
    pub right: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_jaccard: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub char4_jaccard: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_triggers: Vec<String>,
}

/// One allowlisted finding paired with its audited rationale.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowlistedFinding {
    pub finding: OverlapFinding,
    pub rationale: String,
}

/// Schema-validated allowlist file (`skills/overlap-allowlist.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct OverlapAllowlist {
    pub schema: u32,
    pub entries: Vec<AllowlistEntry>,
}

/// One explicit sibling pair entry inside `OverlapAllowlist`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AllowlistEntry {
    pub kind: OverlapKind,
    pub left: String,
    pub right: String,
    pub rationale: String,
}

/// Configuration parameters for `check_overlap`.
#[derive(Debug, Clone)]
pub struct OverlapConfig {
    pub threshold: f64,
    pub allowlist: Option<OverlapAllowlist>,
    pub revoked: BTreeSet<(String, String)>,
}

impl Default for OverlapConfig {
    fn default() -> Self {
        Self {
            threshold: DEFAULT_OVERLAP_THRESHOLD,
            allowlist: None,
            revoked: BTreeSet::new(),
        }
    }
}

/// Release metadata emitted by `check_overlap` for downstream CI stages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillReleaseRef {
    pub id: String,
    pub version: String,
    pub name: String,
    pub source_path: String,
}

/// Full deterministic report produced by `check_overlap`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlapReport {
    pub passed: bool,
    pub threshold: f64,
    pub skills_checked: usize,
    pub mcp_tools_checked: usize,
    pub all_releases: Vec<SkillReleaseRef>,
    pub latest_releases: Vec<SkillReleaseRef>,
    pub violations: Vec<OverlapFinding>,
    pub allowlisted: Vec<AllowlistedFinding>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct McpCatalogEnvelope {
    servers: Vec<McpServerEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct McpServerEntry {
    server: String,
    tools: Vec<McpToolInput>,
}

#[derive(Debug, Deserialize)]
struct McpFlatCatalog {
    server: Option<String>,
    tools: Vec<McpToolInput>,
}

#[derive(Debug, Deserialize)]
struct McpToolInput {
    name: String,
    #[serde(default)]
    description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreIdent {
    Numeric(u64),
    Alpha(String),
}

impl Ord for PreIdent {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => a.cmp(b),
            (Self::Numeric(_), Self::Alpha(_)) => Ordering::Less,
            (Self::Alpha(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::Alpha(a), Self::Alpha(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreIdent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedSemVer {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<PreIdent>,
}

impl Ord for ParsedSemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(
                || match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater,
                    (false, true) => Ordering::Less,
                    (false, false) => self.prerelease.cmp(&other.prerelease),
                },
            )
    }
}

impl PartialOrd for ParsedSemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Compares two version strings using SemVer 2.0.0 precedence, preferring valid SemVer over non-SemVer.
pub fn compare_semver(left: &str, right: &str) -> Ordering {
    match (parse_semver(left), parse_semver(right)) {
        (Some(a), Some(b)) => a.cmp(&b).then_with(|| left.cmp(right)),
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => left.cmp(right),
    }
}

fn parse_semver(raw: &str) -> Option<ParsedSemVer> {
    let without_build = raw.split_once('+').map_or(raw, |(core, _)| core);
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (without_build, None),
    };
    let mut nums = core.split('.');
    let major = parse_semver_num(nums.next()?)?;
    let minor = parse_semver_num(nums.next()?)?;
    let patch = parse_semver_num(nums.next()?)?;
    if nums.next().is_some() {
        return None;
    }
    let mut prerelease = Vec::new();
    if let Some(pre_str) = pre {
        if pre_str.is_empty() {
            return None;
        }
        for part in pre_str.split('.') {
            if part.is_empty() {
                return None;
            }
            if part.bytes().all(|b| b.is_ascii_digit()) {
                prerelease.push(PreIdent::Numeric(parse_semver_num(part)?));
            } else if part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                prerelease.push(PreIdent::Alpha(part.to_string()));
            } else {
                return None;
            }
        }
    }
    Some(ParsedSemVer {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn parse_semver_num(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if part.len() > 1 && part.starts_with('0') {
        return None;
    }
    part.parse::<u64>().ok()
}

/// Returns true when the first CLI argument selects `check-overlap`.
pub fn is_overlap_command(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("check-overlap")
}

/// Executes the `desk-skills check-overlap` CLI command.
pub fn run_overlap_cli(args: &[String]) -> Result<OverlapCliOutcome, OverlapCliError> {
    if args.first().map(String::as_str) != Some("check-overlap") {
        return Err(OverlapCliError::Usage(CHECK_OVERLAP_USAGE.to_string()));
    }
    let parsed = match parse_overlap_cli_args(&args[1..])? {
        ParsedCliAction::Help => {
            return Ok(OverlapCliOutcome {
                passed: true,
                output: CHECK_OVERLAP_USAGE.to_string(),
            });
        }
        ParsedCliAction::Run(run) => run,
    };
    let skills = load_skills_from_dir(&parsed.skills_root).map_err(OverlapCliError::Failed)?;

    let mut mcp_tools = if parsed.include_builtin_mcp {
        desk_skills_mcp_tools().map_err(OverlapCliError::Failed)?
    } else {
        Vec::new()
    };
    for catalog_path in &parsed.mcp_catalogs {
        let mut loaded = load_mcp_catalog_file(catalog_path).map_err(OverlapCliError::Failed)?;
        mcp_tools.append(&mut loaded);
    }

    let allowlist = match parsed.allowlist_path.as_deref() {
        Some(path) => Some(load_allowlist_file(path).map_err(OverlapCliError::Failed)?),
        None => None,
    };
    let revoked = match parsed.skills_lock_path.as_deref() {
        Some(path) => read_skill_lock_file(path)
            .map_err(|e| OverlapCliError::Failed(format!("{}: {e}", path.display())))?
            .skills
            .iter()
            .flat_map(|entry| {
                entry
                    .releases
                    .iter()
                    .filter(|rel| rel.revoked)
                    .map(|rel| (entry.id.clone(), rel.version.clone()))
            })
            .collect(),
        None => BTreeSet::new(),
    };
    let config = OverlapConfig {
        threshold: parsed.threshold,
        allowlist,
        revoked,
    };
    let report = check_overlap(&skills, &mcp_tools, &config).map_err(OverlapCliError::Failed)?;
    let output = match parsed.format {
        ReportFormat::Json => serde_json::to_string_pretty(&report)
            .map_err(|e| OverlapCliError::Failed(e.to_string()))?,
        ReportFormat::Human => format_human_report(&report),
    };
    Ok(OverlapCliOutcome {
        passed: report.passed,
        output,
    })
}

/// Normalizes an identifier for case-insensitive and separator-agnostic collision detection.
pub fn normalize_identifier(raw: &str) -> String {
    let mut normalized = String::with_capacity(raw.len());
    let mut prev_sep = true;
    for ch in raw.chars().flat_map(char::to_lowercase) {
        if matches!(ch, '-' | '_' | '.' | '/' | ':') || ch.is_whitespace() {
            if !prev_sep {
                normalized.push('-');
                prev_sep = true;
            }
        } else {
            normalized.push(ch);
            prev_sep = false;
        }
    }
    if normalized.ends_with('-') {
        normalized.pop();
    }
    normalized
}

/// Computes combined non-stopword token Jaccard and character 4-gram Jaccard similarity.
pub fn compute_text_similarity(left: &str, right: &str) -> TextSimilarity {
    let left_tokens = extract_tokens(left);
    let right_tokens = extract_tokens(right);
    let shared_triggers: Vec<String> = left_tokens.intersection(&right_tokens).cloned().collect();
    let token_jaccard = jaccard_ratio(&left_tokens, &right_tokens);

    let left_ngrams = extract_char_ngrams(left, 4);
    let right_ngrams = extract_char_ngrams(right, 4);
    let char4_jaccard = jaccard_ratio(&left_ngrams, &right_ngrams);

    let score = if left_ngrams.is_empty() || right_ngrams.is_empty() {
        token_jaccard
    } else {
        0.5 * token_jaccard + 0.5 * char4_jaccard
    };

    TextSimilarity {
        score,
        token_jaccard,
        char4_jaccard,
        shared_triggers,
    }
}

/// Returns the live MCP tool definitions exposed by `desk-skills`.
pub fn desk_skills_mcp_tools() -> Result<Vec<McpToolRecord>, String> {
    let payload = handle_tools_list();
    let tools = payload
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| "Built-in tools/list payload is missing 'tools' array".to_string())?;
    let mut records = Vec::with_capacity(tools.len());
    for tool in tools {
        let name = tool
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "Built-in MCP tool is missing 'name'".to_string())?;
        let description = tool
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default();
        records.push(McpToolRecord {
            server: SERVER_NAME.to_string(),
            name: name.to_string(),
            description: description.to_string(),
        });
    }
    Ok(records)
}

/// Loads and parses an MCP server tool catalog JSON file.
pub fn load_mcp_catalog_file(path: &Path) -> Result<Vec<McpToolRecord>, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read MCP catalog '{}': {e}", path.display()))?;
    let default_server = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("mcp-catalog");
    parse_mcp_catalog_str(&raw, default_server)
}

/// Parses an MCP tool catalog JSON string in multi-server or single-server `tools/list` format.
pub fn parse_mcp_catalog_str(
    raw: &str,
    default_server: &str,
) -> Result<Vec<McpToolRecord>, String> {
    let value: Value =
        serde_json::from_str(raw).map_err(|e| format!("Invalid MCP catalog JSON: {e}"))?;
    if value.get("servers").is_some() {
        let envelope: McpCatalogEnvelope = serde_json::from_value(value)
            .map_err(|e| format!("Invalid multi-server MCP catalog schema: {e}"))?;
        let mut records = Vec::new();
        for server in envelope.servers {
            let server_name = server.server.trim();
            if server_name.is_empty() {
                return Err("MCP catalog server name must be non-empty".to_string());
            }
            for tool in server.tools {
                records.push(build_mcp_tool_record(server_name, tool)?);
            }
        }
        return Ok(records);
    }

    let flat: McpFlatCatalog = serde_json::from_value(value)
        .map_err(|e| format!("Invalid MCP tools/list catalog schema: {e}"))?;
    let server_name = flat
        .server
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_server);
    let mut records = Vec::with_capacity(flat.tools.len());
    for tool in flat.tools {
        records.push(build_mcp_tool_record(server_name, tool)?);
    }
    Ok(records)
}

/// Loads and schema-validates an overlap allowlist JSON file.
pub fn load_allowlist_file(path: &Path) -> Result<OverlapAllowlist, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read allowlist '{}': {e}", path.display()))?;
    parse_allowlist_str(&raw)
}

/// Parses and schema-validates an overlap allowlist JSON string.
pub fn parse_allowlist_str(raw: &str) -> Result<OverlapAllowlist, String> {
    let allowlist: OverlapAllowlist =
        serde_json::from_str(raw).map_err(|e| format!("Invalid overlap allowlist JSON: {e}"))?;
    validate_allowlist(&allowlist)?;
    Ok(allowlist)
}

/// Recursively loads every `SKILL.md` under `root` in deterministic sorted order.
pub fn load_skills_from_dir(root: &Path) -> Result<Vec<SkillRecord>, String> {
    if !root.exists() {
        return Err(format!("Skills root does not exist: {}", root.display()));
    }
    if !root.is_dir() {
        return Err(format!(
            "Skills root is not a directory: {}",
            root.display()
        ));
    }
    let mut skill_files = Vec::new();
    collect_skill_md_files(root, &mut skill_files)?;
    skill_files.sort();

    let mut records = Vec::with_capacity(skill_files.len());
    for path in skill_files {
        let bytes =
            fs::read(&path).map_err(|e| format!("Failed to read '{}': {e}", path.display()))?;
        let parsed = parse_skill_markdown_for_overlap(&bytes, &path)?;
        let (id, version) = derive_skill_coords(root, &path, &parsed.name, &parsed.version);
        let rel_path = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .into_owned();
        records.push(SkillRecord {
            id,
            version,
            name: parsed.name,
            description: parsed.description,
            body_sha256: parsed.body_sha256,
            source_path: rel_path,
        });
    }
    Ok(records)
}

/// Evaluates all skill-to-skill, MCP-to-MCP, and MCP-to-skill collisions and overlaps.
pub fn check_overlap(
    skills: &[SkillRecord],
    mcp_tools: &[McpToolRecord],
    config: &OverlapConfig,
) -> Result<OverlapReport, String> {
    if !config.threshold.is_finite() || config.threshold <= 0.0 || config.threshold > 1.0 {
        return Err(format!(
            "Overlap threshold must be in (0.0, 1.0], got {}",
            config.threshold
        ));
    }
    if let Some(ref allowlist) = config.allowlist {
        validate_allowlist(allowlist)?;
    }

    let mut raw_findings = Vec::new();
    detect_duplicate_skill_releases(skills, &mut raw_findings);
    let active_skills = select_highest_semver_per_skill(skills, &config.revoked);

    check_skill_pairs(&active_skills, config.threshold, &mut raw_findings);
    check_mcp_tool_pairs(mcp_tools, config.threshold, &mut raw_findings);
    check_mcp_vs_skill_pairs(
        mcp_tools,
        &active_skills,
        config.threshold,
        &mut raw_findings,
    );

    let mut violations = Vec::new();
    let mut allowlisted = Vec::new();
    for finding in raw_findings {
        if let Some(rationale) = config
            .allowlist
            .as_ref()
            .and_then(|list| find_allowlist_rationale(list, &finding))
        {
            allowlisted.push(AllowlistedFinding {
                finding,
                rationale: rationale.to_string(),
            });
        } else {
            violations.push(finding);
        }
    }

    let mut all_sorted: Vec<&SkillRecord> = skills.iter().collect();
    all_sorted.sort_by(|a, b| {
        a.id.cmp(&b.id)
            .then_with(|| compare_semver(&a.version, &b.version))
            .then_with(|| a.source_path.cmp(&b.source_path))
    });
    let all_releases: Vec<SkillReleaseRef> = all_sorted.into_iter().map(to_release_ref).collect();
    let latest_releases: Vec<SkillReleaseRef> =
        active_skills.iter().copied().map(to_release_ref).collect();

    Ok(OverlapReport {
        passed: violations.is_empty(),
        threshold: config.threshold,
        skills_checked: active_skills.len(),
        mcp_tools_checked: mcp_tools.len(),
        all_releases,
        latest_releases,
        violations,
        allowlisted,
    })
}

fn to_release_ref(skill: &SkillRecord) -> SkillReleaseRef {
    SkillReleaseRef {
        id: skill.id.clone(),
        version: skill.version.clone(),
        name: skill.name.clone(),
        source_path: skill.source_path.clone(),
    }
}

/// Formats an `OverlapReport` as a concise human-readable report.
pub fn format_human_report(report: &OverlapReport) -> String {
    let mut out = String::new();
    let status = if report.passed { "PASS" } else { "FAIL" };
    let _ = writeln!(
        out,
        "[{status}] Catalog overlap check (skills={}, mcp_tools={}, threshold={:.2}, violations={}, allowlisted={})",
        report.skills_checked,
        report.mcp_tools_checked,
        report.threshold,
        report.violations.len(),
        report.allowlisted.len()
    );

    if !report.violations.is_empty() {
        let _ = writeln!(out, "\nViolations:");
        for (idx, item) in report.violations.iter().enumerate() {
            let _ = write!(
                out,
                "  {}. [{}] {} <-> {}: {}",
                idx + 1,
                item.kind.as_str(),
                item.left,
                item.right,
                item.detail
            );
            if let Some(score) = item.score {
                let _ = write!(out, " (score={score:.4}");
                if let Some(tok) = item.token_jaccard {
                    let _ = write!(out, ", token={tok:.4}");
                }
                if let Some(c4) = item.char4_jaccard {
                    let _ = write!(out, ", char4={c4:.4}");
                }
                out.push(')');
            }
            if !item.shared_triggers.is_empty() {
                let _ = write!(out, " [shared: {}]", item.shared_triggers.join(", "));
            }
            out.push('\n');
        }
    }

    if !report.allowlisted.is_empty() {
        let _ = writeln!(out, "\nAllowlisted sibling pairs:");
        for (idx, item) in report.allowlisted.iter().enumerate() {
            let _ = writeln!(
                out,
                "  {}. [{}] {} <-> {} — rationale: {}",
                idx + 1,
                item.finding.kind.as_str(),
                item.finding.left,
                item.finding.right,
                item.rationale
            );
        }
    }

    out.trim_end().to_string()
}

enum ParsedCliAction {
    Help,
    Run(ParsedOverlapCliArgs),
}

struct ParsedOverlapCliArgs {
    skills_root: PathBuf,
    mcp_catalogs: Vec<PathBuf>,
    threshold: f64,
    allowlist_path: Option<PathBuf>,
    skills_lock_path: Option<PathBuf>,
    format: ReportFormat,
    include_builtin_mcp: bool,
}

fn parse_overlap_cli_args(args: &[String]) -> Result<ParsedCliAction, OverlapCliError> {
    let usage =
        |message: String| OverlapCliError::Usage(format!("{message}\n{CHECK_OVERLAP_USAGE}"));
    let mut skills_root: Option<PathBuf> = None;
    let mut mcp_catalogs = Vec::new();
    let mut threshold = DEFAULT_OVERLAP_THRESHOLD;
    let mut threshold_seen = false;
    let mut allowlist_path: Option<PathBuf> = None;
    let mut skills_lock_path: Option<PathBuf> = None;
    let mut format = ReportFormat::Human;
    let mut format_seen = false;
    let mut include_builtin_mcp = true;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => return Ok(ParsedCliAction::Help),
            "--skills-root" => {
                if skills_root.is_some() {
                    return Err(usage("Duplicate '--skills-root' flag".to_string()));
                }
                skills_root = Some(PathBuf::from(next_cli_value(
                    args,
                    &mut i,
                    "--skills-root",
                )?));
            }
            "--mcp-catalog" => {
                mcp_catalogs.push(PathBuf::from(next_cli_value(
                    args,
                    &mut i,
                    "--mcp-catalog",
                )?));
            }
            "--threshold" => {
                if threshold_seen {
                    return Err(usage("Duplicate '--threshold' flag".to_string()));
                }
                let raw = next_cli_value(args, &mut i, "--threshold")?;
                threshold = raw.parse::<f64>().map_err(|_| {
                    usage(format!(
                        "--threshold must be a number in (0.0, 1.0], got '{raw}'"
                    ))
                })?;
                if !threshold.is_finite() || threshold <= 0.0 || threshold > 1.0 {
                    return Err(usage(format!(
                        "--threshold must be in (0.0, 1.0], got '{raw}'"
                    )));
                }
                threshold_seen = true;
            }
            "--allowlist" => {
                if allowlist_path.is_some() {
                    return Err(usage("Duplicate '--allowlist' flag".to_string()));
                }
                allowlist_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--allowlist")?));
            }
            "--skills-lock" => {
                if skills_lock_path.is_some() {
                    return Err(usage("Duplicate '--skills-lock' flag".to_string()));
                }
                skills_lock_path = Some(PathBuf::from(next_cli_value(
                    args,
                    &mut i,
                    "--skills-lock",
                )?));
            }
            "--format" => {
                if format_seen {
                    return Err(usage("Duplicate '--format' flag".to_string()));
                }
                let raw = next_cli_value(args, &mut i, "--format")?;
                format = match raw.as_str() {
                    "human" => ReportFormat::Human,
                    "json" => ReportFormat::Json,
                    other => {
                        return Err(usage(format!(
                            "Unsupported --format '{other}': expected human or json"
                        )));
                    }
                };
                format_seen = true;
            }
            "--no-builtin-mcp" => {
                include_builtin_mcp = false;
            }
            other => {
                return Err(usage(format!("Unsupported argument '{other}'")));
            }
        }
        i += 1;
    }

    let Some(skills_root) = skills_root else {
        return Err(usage("Missing required flag '--skills-root'".to_string()));
    };

    Ok(ParsedCliAction::Run(ParsedOverlapCliArgs {
        skills_root,
        mcp_catalogs,
        threshold,
        allowlist_path,
        skills_lock_path,
        format,
        include_builtin_mcp,
    }))
}

fn next_cli_value(
    args: &[String],
    index: &mut usize,
    flag: &str,
) -> Result<String, OverlapCliError> {
    let Some(val) = args.get(*index + 1) else {
        return Err(OverlapCliError::Usage(format!(
            "Flag '{flag}' requires a value\n{CHECK_OVERLAP_USAGE}"
        )));
    };
    if val.is_empty() {
        return Err(OverlapCliError::Usage(format!(
            "Flag '{flag}' requires a non-empty value\n{CHECK_OVERLAP_USAGE}"
        )));
    }
    *index += 1;
    Ok(val.clone())
}

fn build_mcp_tool_record(server: &str, input: McpToolInput) -> Result<McpToolRecord, String> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(format!(
            "MCP server '{server}' contains a tool with an empty name"
        ));
    }
    Ok(McpToolRecord {
        server: server.to_string(),
        name: name.to_string(),
        description: input.description.trim().to_string(),
    })
}

fn validate_allowlist(allowlist: &OverlapAllowlist) -> Result<(), String> {
    if allowlist.schema != ALLOWLIST_SCHEMA_VERSION {
        return Err(format!(
            "Unsupported overlap allowlist schema {}, expected {ALLOWLIST_SCHEMA_VERSION}",
            allowlist.schema
        ));
    }
    for (idx, entry) in allowlist.entries.iter().enumerate() {
        if !entry.kind.is_allowlistable() {
            return Err(format!(
                "Allowlist entry {idx} cannot waive hard collision kind '{}'",
                entry.kind.as_str()
            ));
        }
        if entry.left.trim().is_empty() || entry.right.trim().is_empty() {
            return Err(format!(
                "Allowlist entry {idx} must specify non-empty 'left' and 'right' identifiers"
            ));
        }
        if entry.left.trim() == entry.right.trim() {
            return Err(format!(
                "Allowlist entry {idx} cannot pair an identifier with itself ('{}')",
                entry.left
            ));
        }
        if entry.rationale.trim().is_empty() {
            return Err(format!(
                "Allowlist entry {idx} ({} <-> {}) requires a non-empty rationale",
                entry.left, entry.right
            ));
        }
    }
    Ok(())
}

fn endpoint_matches(entry_ref: &str, finding_ref: &str) -> bool {
    if entry_ref == finding_ref {
        return true;
    }
    finding_ref
        .split_once('@')
        .is_some_and(|(id, _)| id == entry_ref)
}

fn find_allowlist_rationale<'a>(
    allowlist: &'a OverlapAllowlist,
    finding: &OverlapFinding,
) -> Option<&'a str> {
    if !finding.kind.is_allowlistable() {
        return None;
    }
    allowlist
        .entries
        .iter()
        .find(|entry| {
            entry.kind == finding.kind
                && ((endpoint_matches(&entry.left, &finding.left)
                    && endpoint_matches(&entry.right, &finding.right))
                    || (endpoint_matches(&entry.left, &finding.right)
                        && endpoint_matches(&entry.right, &finding.left)))
        })
        .map(|entry| entry.rationale.as_str())
}

fn collect_skill_md_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read directory '{}': {e}", dir.display()))?;
    let mut children = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|e| format!("Directory entry error in '{}': {e}", dir.display()))?;
        children.push(entry.path());
    }
    children.sort();
    for path in children {
        let metadata = fs::symlink_metadata(&path)
            .map_err(|e| format!("Failed to inspect '{}': {e}", path.display()))?;
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "Symlink is not allowed inside skills root: {}",
                path.display()
            ));
        }
        if metadata.is_dir() {
            collect_skill_md_files(&path, out)?;
        } else if metadata.is_file()
            && path.file_name().and_then(|n| n.to_str()) == Some("SKILL.md")
        {
            out.push(path);
        }
    }
    Ok(())
}

struct ParsedSkillForOverlap {
    name: String,
    description: String,
    version: String,
    body_sha256: String,
}

fn parse_skill_markdown_for_overlap(
    raw_bytes: &[u8],
    path: &Path,
) -> Result<ParsedSkillForOverlap, String> {
    if raw_bytes.starts_with(&[0xEF, 0xBB, 0xBF]) || raw_bytes.contains(&0) {
        return Err(format!(
            "'{}' must be plain UTF-8 without BOM or NUL bytes",
            path.display()
        ));
    }
    let text = std::str::from_utf8(raw_bytes)
        .map_err(|e| format!("'{}' is not valid UTF-8: {e}", path.display()))?;
    let fm = parse_skill_frontmatter(text)
        .map_err(|e| format!("'{}' frontmatter error: {e}", path.display()))?;
    let body = extract_markdown_body(text, path)?;
    let (body_sha256, _) = compute_desk_body_v1(body);
    let version = fm
        .fields
        .get("metadata")
        .and_then(Value::as_object)
        .and_then(|meta| meta.get("version"))
        .and_then(Value::as_str)
        .or_else(|| fm.fields.get("version").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string();

    Ok(ParsedSkillForOverlap {
        name: fm.name,
        description: fm.description,
        version,
        body_sha256,
    })
}

fn strip_line_ending(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

fn extract_markdown_body<'a>(text: &'a str, path: &Path) -> Result<&'a str, String> {
    let mut lines = text.split_inclusive('\n');
    if lines.next().map(strip_line_ending) != Some("---") {
        return Err(format!(
            "'{}' must start with YAML frontmatter '---'",
            path.display()
        ));
    }
    let mut consumed = text.find('\n').map_or(text.len(), |idx| idx + 1);
    for line in lines {
        consumed += line.len();
        if strip_line_ending(line) == "---" {
            let body = text[consumed..].trim();
            if body.is_empty() {
                return Err(format!("'{}' body must be non-empty", path.display()));
            }
            return Ok(body);
        }
    }
    Err(format!(
        "'{}' frontmatter is missing closing '---'",
        path.display()
    ))
}

fn derive_skill_coords(
    root: &Path,
    skill_md_path: &Path,
    frontmatter_name: &str,
    frontmatter_version: &str,
) -> (String, String) {
    let rel = skill_md_path.strip_prefix(root).unwrap_or(skill_md_path);
    let components: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    match components.as_slice() {
        [skill_id, version, file] if file == "SKILL.md" => (skill_id.clone(), version.clone()),
        [skill_id, file] if file == "SKILL.md" => (
            skill_id.clone(),
            if frontmatter_version.is_empty() {
                "0.0.0".to_string()
            } else {
                frontmatter_version.to_string()
            },
        ),
        _ => (
            frontmatter_name.to_string(),
            if frontmatter_version.is_empty() {
                "0.0.0".to_string()
            } else {
                frontmatter_version.to_string()
            },
        ),
    }
}

fn skill_label(skill: &SkillRecord) -> String {
    format!("{}@{}", skill.id, skill.version)
}

fn detect_duplicate_skill_releases(skills: &[SkillRecord], findings: &mut Vec<OverlapFinding>) {
    for i in 0..skills.len() {
        for j in (i + 1)..skills.len() {
            let left = &skills[i];
            let right = &skills[j];
            if left.id == right.id && left.version == right.version {
                let label = skill_label(left);
                findings.push(OverlapFinding {
                    kind: OverlapKind::DuplicateSkillId,
                    left: label.clone(),
                    right: label,
                    detail: format!(
                        "Duplicate skill release '{}@{}' ({} vs {})",
                        left.id, left.version, left.source_path, right.source_path
                    ),
                    score: Some(1.0),
                    token_jaccard: None,
                    char4_jaccard: None,
                    shared_triggers: Vec::new(),
                });
            }
        }
    }
}

fn select_highest_semver_per_skill<'a>(
    skills: &'a [SkillRecord],
    revoked: &BTreeSet<(String, String)>,
) -> Vec<&'a SkillRecord> {
    let mut best_by_id: BTreeMap<&str, &SkillRecord> = BTreeMap::new();
    for skill in skills
        .iter()
        .filter(|s| !revoked.contains(&(s.id.clone(), s.version.clone())))
    {
        best_by_id
            .entry(skill.id.as_str())
            .and_modify(|current| {
                if compare_semver(&skill.version, &current.version) == Ordering::Greater {
                    *current = skill;
                }
            })
            .or_insert(skill);
    }
    best_by_id.into_values().collect()
}

fn check_skill_pairs(skills: &[&SkillRecord], threshold: f64, findings: &mut Vec<OverlapFinding>) {
    for i in 0..skills.len() {
        for j in (i + 1)..skills.len() {
            let left = skills[i];
            let right = skills[j];

            let left_label = skill_label(left);
            let right_label = skill_label(right);
            let left_norm_id = normalize_identifier(&left.id);
            let right_norm_id = normalize_identifier(&right.id);
            let left_norm_name = normalize_identifier(&left.name);
            let right_norm_name = normalize_identifier(&right.name);

            if left.name == right.name {
                findings.push(OverlapFinding {
                    kind: OverlapKind::DuplicateSkillName,
                    left: left_label.clone(),
                    right: right_label.clone(),
                    detail: format!(
                        "Duplicate frontmatter skill name '{}' across '{}' and '{}'",
                        left.name, left.source_path, right.source_path
                    ),
                    score: Some(1.0),
                    token_jaccard: None,
                    char4_jaccard: None,
                    shared_triggers: Vec::new(),
                });
            } else if left_norm_id == right_norm_id || left_norm_name == right_norm_name {
                findings.push(OverlapFinding {
                    kind: OverlapKind::NormalizedNameCollision,
                    left: left_label.clone(),
                    right: right_label.clone(),
                    detail: format!(
                        "Normalized skill identifier collision: ({}/{}) vs ({}/{})",
                        left.id, left.name, right.id, right.name
                    ),
                    score: Some(1.0),
                    token_jaccard: None,
                    char4_jaccard: None,
                    shared_triggers: Vec::new(),
                });
            }

            if !left.body_sha256.is_empty() && left.body_sha256 == right.body_sha256 {
                findings.push(OverlapFinding {
                    kind: OverlapKind::DuplicateBodyHash,
                    left: left_label.clone(),
                    right: right_label.clone(),
                    detail: format!("Identical desk-body-v1 sha256 ({})", left.body_sha256),
                    score: Some(1.0),
                    token_jaccard: None,
                    char4_jaccard: None,
                    shared_triggers: Vec::new(),
                });
            }

            let similarity = compute_text_similarity(&left.description, &right.description);
            if similarity.score >= threshold {
                findings.push(OverlapFinding {
                    kind: OverlapKind::HighDescriptionOverlap,
                    left: left_label,
                    right: right_label,
                    detail: format!("Skill descriptions overlap above threshold {threshold:.2}"),
                    score: Some(similarity.score),
                    token_jaccard: Some(similarity.token_jaccard),
                    char4_jaccard: Some(similarity.char4_jaccard),
                    shared_triggers: similarity.shared_triggers,
                });
            }
        }
    }
}

fn check_mcp_tool_pairs(
    tools: &[McpToolRecord],
    threshold: f64,
    findings: &mut Vec<OverlapFinding>,
) {
    for i in 0..tools.len() {
        for j in (i + 1)..tools.len() {
            let left = &tools[i];
            let right = &tools[j];
            let left_label = format!("{}:{}", left.server, left.name);
            let right_label = format!("{}:{}", right.server, right.name);

            if left.name == right.name {
                findings.push(OverlapFinding {
                    kind: OverlapKind::DuplicateMcpToolName,
                    left: left_label.clone(),
                    right: right_label.clone(),
                    detail: format!("Duplicate MCP tool name '{}'", left.name),
                    score: Some(1.0),
                    token_jaccard: None,
                    char4_jaccard: None,
                    shared_triggers: Vec::new(),
                });
            } else if normalize_identifier(&left.name) == normalize_identifier(&right.name) {
                findings.push(OverlapFinding {
                    kind: OverlapKind::NormalizedMcpToolNameCollision,
                    left: left_label.clone(),
                    right: right_label.clone(),
                    detail: format!(
                        "Normalized MCP tool name collision: '{}' vs '{}'",
                        left.name, right.name
                    ),
                    score: Some(1.0),
                    token_jaccard: None,
                    char4_jaccard: None,
                    shared_triggers: Vec::new(),
                });
            }

            if !left.description.is_empty() && !right.description.is_empty() {
                let similarity = compute_text_similarity(&left.description, &right.description);
                if similarity.score >= threshold {
                    findings.push(OverlapFinding {
                        kind: OverlapKind::HighMcpToolDescriptionOverlap,
                        left: left_label,
                        right: right_label,
                        detail: format!(
                            "MCP tool descriptions overlap above threshold {threshold:.2}"
                        ),
                        score: Some(similarity.score),
                        token_jaccard: Some(similarity.token_jaccard),
                        char4_jaccard: Some(similarity.char4_jaccard),
                        shared_triggers: similarity.shared_triggers,
                    });
                }
            }
        }
    }
}

fn check_mcp_vs_skill_pairs(
    tools: &[McpToolRecord],
    skills: &[&SkillRecord],
    threshold: f64,
    findings: &mut Vec<OverlapFinding>,
) {
    for skill in skills {
        let skill_ref = skill_label(skill);
        let skill_norm_id = normalize_identifier(&skill.id);
        let skill_norm_name = normalize_identifier(&skill.name);
        for tool in tools {
            let tool_label = format!("{}:{}", tool.server, tool.name);
            let tool_norm = normalize_identifier(&tool.name);
            if tool_norm == skill_norm_id || tool_norm == skill_norm_name {
                findings.push(OverlapFinding {
                    kind: OverlapKind::McpSkillNameCollision,
                    left: tool_label.clone(),
                    right: skill_ref.clone(),
                    detail: format!(
                        "MCP tool '{}' collides with skill '{}' ({})",
                        tool.name, skill_ref, skill.name
                    ),
                    score: Some(1.0),
                    token_jaccard: None,
                    char4_jaccard: None,
                    shared_triggers: Vec::new(),
                });
            }
            if !tool.description.is_empty() && !skill.description.is_empty() {
                let similarity = compute_text_similarity(&tool.description, &skill.description);
                if similarity.score >= threshold {
                    findings.push(OverlapFinding {
                        kind: OverlapKind::McpSkillDescriptionOverlap,
                        left: tool_label,
                        right: skill_ref.clone(),
                        detail: format!(
                            "MCP tool '{}' overlaps skill '{}' description above threshold {threshold:.2}",
                            tool.name, skill_ref
                        ),
                        score: Some(similarity.score),
                        token_jaccard: Some(similarity.token_jaccard),
                        char4_jaccard: Some(similarity.char4_jaccard),
                        shared_triggers: similarity.shared_triggers,
                    });
                }
            }
        }
    }
}

fn extract_tokens(text: &str) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    let mut current = String::new();
    for ch in text.chars().flat_map(char::to_lowercase) {
        if ch.is_alphanumeric() {
            current.push(ch);
        } else if !current.is_empty() {
            push_filtered_token(&mut tokens, &current);
            current.clear();
        }
    }
    if !current.is_empty() {
        push_filtered_token(&mut tokens, &current);
    }
    tokens
}

fn push_filtered_token(tokens: &mut BTreeSet<String>, token: &str) {
    if token.chars().count() < 2 {
        return;
    }
    if ENGLISH_STOPWORDS.contains(&token) || KOREAN_STOPWORDS.contains(&token) {
        return;
    }
    tokens.insert(token.to_string());
}

fn extract_char_ngrams(text: &str, width: usize) -> BTreeSet<String> {
    let mut cleaned = Vec::new();
    let mut prev_space = true;
    for ch in text.chars().flat_map(char::to_lowercase) {
        if ch.is_alphanumeric() {
            cleaned.push(ch);
            prev_space = false;
        } else if !prev_space {
            cleaned.push(' ');
            prev_space = true;
        }
    }
    if cleaned.last() == Some(&' ') {
        cleaned.pop();
    }
    let mut grams = BTreeSet::new();
    if cleaned.len() < width {
        return grams;
    }
    for window in cleaned.windows(width) {
        grams.insert(window.iter().collect());
    }
    grams
}

fn jaccard_ratio(left: &BTreeSet<String>, right: &BTreeSet<String>) -> f64 {
    if left.is_empty() && right.is_empty() {
        return 0.0;
    }
    let intersection = left.intersection(right).count();
    let union = left.union(right).count();
    if union == 0 {
        0.0
    } else {
        intersection as f64 / union as f64
    }
}
