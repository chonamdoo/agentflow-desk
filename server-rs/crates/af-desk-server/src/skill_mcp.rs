use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_skill_bundle::auto_resolve::{
    AutoSkillResolution, ResolvedAutoSkill, is_mandatory_skill_for_task,
};
use af_skill_bundle::registry::{ReviewedRelease, find_reviewed_release};
use af_skill_bundle::tree::sha256_lower_hex;
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use crate::af_exec::resolve_af_executable;
use crate::providers::{
    ProviderDescriptor, SkillMcpAttachment, SkillTransport, SupportedProvider,
    registered_descriptors,
};
mod bot_skill_host;
pub mod wire_contract;
use crate::http_primitives::run_db;
pub use bot_skill_host::BotSkillContext;

pub const SKILL_MCP_SERVER_NAME: &str = "af_skills";

pub const SKILL_MCP_TOOLS: [&str; 2] = ["skills_list", "skills_get"];

pub const SKILL_MCP_INDEX_RULE: &str = "Attached skills (pinned on-demand MCP catalog for `<<<skill-mcp …>>>` entries; mandatory skills remain inline below). Use standard MCP `tools/call` with `skills_get` and `{\"id\":\"<skill-id>\"}` (use native `skills/get` + `resources/read` only if the session negotiated the `io.modelcontextprotocol/skills` extension) only when the task matches a `<<<skill-mcp …>>>` skill's description.\n";

pub const SKILL_MCP_DESCRIPTION_MAX_BYTES: usize = 512;

pub const SKILL_MCP_PIN_MANIFEST_SCHEMA: u64 = 1;

pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";

pub const AF_CLASS_B_OFF_ENV: &str = "AF_B_OFF";

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const PROBE_CACHE_MAX_ENTRIES: usize = 32;
const REDACTED_DESCRIPTION: &str = "[withheld: secret-shaped content]";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ProbeCacheKey {
    path: PathBuf,
    len: u64,
    mtime_nanos: u128,
}

static PROBE_CACHE: OnceLock<Mutex<BTreeMap<ProbeCacheKey, bool>>> = OnceLock::new();

#[derive(Debug, Clone, Serialize)]
struct PinManifest {
    schema: u64,
    skills: Vec<PinManifestSkill>,
}

#[derive(Debug, Clone, Serialize)]
struct PinManifestSkill {
    name: String,
    description: String,
    sha256: String,
    path: String,
    mandatory: bool,
    bytes: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    files: Vec<PinManifestFile>,
}

#[derive(Debug, Clone, Serialize)]
struct PinManifestFile {
    rel: String,
    path: String,
    sha256: String,
    bytes: u64,
}

#[derive(Debug, Clone)]
struct MaterializedSkillInput {
    reviewed: bool,
    name: String,
    version: Option<String>,
    description: String,
    mandatory: bool,
    skill_md_bytes: Vec<u8>,
    companion_files: Vec<(String, Vec<u8>)>,
}

/// Active per-turn `af skill mcp --pin-manifest` attachment with RAII cleanup of materialized files.
#[derive(Debug)]
pub struct ActiveSkillMcpSession {
    pub attachment: SkillMcpAttachment,
    pub manifest_path: PathBuf,
    pub compact_index_section: String,
    pub skill_count: usize,
    pub mandatory_count: usize,
    temp_dir: PathBuf,
    transport: SkillTransport,
    pins: Vec<bot_skill_host::Pin>,
    reviewed: Vec<String>,
}

impl Drop for ActiveSkillMcpSession {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.temp_dir);
    }
}

pub fn is_skill_mcp_class_b_off_values(afdesk: Option<&str>, af: Option<&str>) -> bool {
    afdesk.is_some_and(|v| v.trim() == "1") || af.is_some_and(|v| v.trim() == "1")
}

pub fn is_skill_mcp_class_b_off() -> bool {
    is_skill_mcp_class_b_off_values(
        std::env::var(CLASS_B_OFF_ENV).ok().as_deref(),
        std::env::var(AF_CLASS_B_OFF_ENV).ok().as_deref(),
    )
}

pub fn is_valid_skill_mcp_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn is_safe_skill_rel_path(rel: &str) -> bool {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.ends_with('/')
        || rel.contains('\\')
        || rel.contains('\0')
        || rel.chars().any(is_disallowed_mcp_char)
    {
        return false;
    }
    rel.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn is_disallowed_mcp_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '<' | '>' | '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

pub fn sanitize_mcp_description(raw: &str) -> String {
    let redacted = af_redact::redact_sensitive_text_untruncated(raw);
    if redacted != raw {
        return REDACTED_DESCRIPTION.to_string();
    }
    let one_line: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if af_redact::redact_sensitive_text_untruncated(&one_line) != one_line {
        return REDACTED_DESCRIPTION.to_string();
    }
    let cleaned: String = one_line
        .chars()
        .map(|c| if is_disallowed_mcp_char(c) { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.len() <= SKILL_MCP_DESCRIPTION_MAX_BYTES {
        return cleaned;
    }
    let ellipsis = '…';
    let budget = SKILL_MCP_DESCRIPTION_MAX_BYTES.saturating_sub(ellipsis.len_utf8());
    let mut out = String::new();
    for ch in cleaned.chars() {
        if out.len() + ch.len_utf8() > budget {
            break;
        }
        out.push(ch);
    }
    out.push(ellipsis);
    out
}

pub fn has_non_mandatory_auto_skill(resolution: &AutoSkillResolution) -> bool {
    resolution
        .skills
        .iter()
        .any(|skill| !is_mandatory_skill_for_task(&skill.id, resolution.task_kind))
}

pub fn format_skill_mcp_index_entry(
    name: &str,
    sha256: &str,
    bytes: usize,
    description: &str,
    companion_files: &[(&str, usize)],
) -> String {
    let short_sha = sha256.strip_prefix("sha256:").unwrap_or(sha256);
    let prefix12 = short_sha.get(..12).unwrap_or(short_sha);
    let desc = sanitize_mcp_description(description);
    let mut out = format!("<<<skill-mcp {name} {prefix12} {bytes}>>>\n");
    if !desc.is_empty() {
        out.push_str(&format!("description: {desc}\n"));
    }
    for (rel, fbytes) in companion_files {
        if is_safe_skill_rel_path(rel) {
            out.push_str(&format!("file {rel} {fbytes}\n"));
        }
    }
    out
}

pub fn probe_af_supports_skill_mcp(af_bin: &Path) -> bool {
    let Ok(canonical) = fs::canonicalize(af_bin) else {
        return false;
    };
    let Ok(meta) = fs::metadata(&canonical) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let key = ProbeCacheKey {
        path: canonical.clone(),
        len: meta.len(),
        mtime_nanos,
    };
    let cache = PROBE_CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(&cached) = guard.get(&key)
    {
        return cached;
    }
    let supported = run_af_skill_mcp_probe(&canonical);
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= PROBE_CACHE_MAX_ENTRIES {
            guard.clear();
        }
        guard.insert(key, supported);
    }
    supported
}

fn run_af_skill_mcp_probe(af_bin: &Path) -> bool {
    let mut cmd = Command::new(af_bin);
    cmd.args(["skill", "mcp", "--help"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for sensitive in ["AFDESK_TOKEN", "AFDESK_VAULT_KEY"]
        .into_iter()
        .chain(registered_descriptors().flat_map(ProviderDescriptor::credential_env_vars))
    {
        cmd.env_remove(sensitive);
    }
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let deadline = Instant::now() + PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let Ok(output) = child.wait_with_output() else {
                    return false;
                };
                if !output.status.success() {
                    return false;
                }
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                return stdout.contains("--pin-manifest") || stderr.contains("--pin-manifest");
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        create_private_dir(parent)?;
    }
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn write_claude_stdio_mcp_config(
    dir: &Path,
    server_name: &str,
    command: &Path,
    args: &[String],
) -> std::io::Result<PathBuf> {
    let path = dir.join("claude-skill-mcp.json");
    let payload = json!({
        "mcpServers": {
            server_name: {
                "type": "stdio",
                "command": command.display().to_string(),
                "args": args,
            }
        }
    });
    let bytes = serde_json::to_vec(&payload)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    write_private_file(&path, &bytes)?;
    fs::canonicalize(&path)
}

fn catalog_dir(data_dir: &Path, transport: SkillTransport) -> std::io::Result<PathBuf> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    let root = match transport {
        #[cfg(target_os = "macos")]
        SkillTransport::SandboxedStdio => {
            use std::os::unix::fs::MetadataExt;
            let root = crate::providers::agy_sandbox_profile::sandbox_catalog_root()?;
            let temp = fs::metadata(root.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
            if temp.mode() & 0o077 != 0 {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            match builder.create(&root) {
                Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
            let meta = fs::symlink_metadata(&root)?;
            if !meta.is_dir() || meta.uid() != temp.uid() || meta.mode() & 0o077 != 0 {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            root
        }
        _ => {
            let tmp = data_dir.join("tmp");
            create_private_dir(&tmp)?;
            tmp
        }
    };
    let path = root.join(format!("af-skill-mcp-{}", Uuid::new_v4()));
    builder.create(&path)?;
    Ok(path)
}

fn materialize_manifest_session(
    data_dir: &Path,
    af_bin: &Path,
    transport: SkillTransport,
    skills: &[MaterializedSkillInput],
    compact_index_section: String,
) -> Option<ActiveSkillMcpSession> {
    if skills.is_empty() {
        return None;
    }
    let canonical_af = fs::canonicalize(af_bin).ok()?;
    let raw_dir = catalog_dir(data_dir, transport).ok()?;
    let session_dir = match fs::canonicalize(&raw_dir) {
        Ok(dir) => dir,
        Err(_) => {
            let _ = fs::remove_dir_all(&raw_dir);
            return None;
        }
    };

    let build_result: Result<ActiveSkillMcpSession, String> = (|| {
        let mut manifest_skills = Vec::with_capacity(skills.len());
        let mut mandatory_count = 0usize;
        for skill in skills {
            if !is_valid_skill_mcp_name(&skill.name) {
                return Err(format!("invalid skill name {:?}", skill.name));
            }
            if skill.mandatory {
                mandatory_count += 1;
            }
            let skill_dir = session_dir.join("skills").join(&skill.name);
            let skill_md_path = skill_dir.join("SKILL.md");
            write_private_file(&skill_md_path, &skill.skill_md_bytes)
                .map_err(|e| format!("write SKILL.md: {e}"))?;
            let canonical_skill_md = fs::canonicalize(&skill_md_path)
                .map_err(|e| format!("canonicalize SKILL.md: {e}"))?;
            let skill_md_sha = sha256_lower_hex(&skill.skill_md_bytes);

            let mut manifest_files = Vec::new();
            for (rel, bytes) in &skill.companion_files {
                if rel == "SKILL.md" || !is_safe_skill_rel_path(rel) {
                    continue;
                }
                let target = skill_dir.join(rel);
                write_private_file(&target, bytes)
                    .map_err(|e| format!("write companion {rel}: {e}"))?;
                let canonical_target = fs::canonicalize(&target)
                    .map_err(|e| format!("canonicalize companion {rel}: {e}"))?;
                manifest_files.push(PinManifestFile {
                    rel: rel.clone(),
                    path: canonical_target.display().to_string(),
                    sha256: sha256_lower_hex(bytes),
                    bytes: bytes.len() as u64,
                });
            }

            manifest_skills.push(PinManifestSkill {
                name: skill.name.clone(),
                description: sanitize_mcp_description(&skill.description),
                sha256: skill_md_sha,
                path: canonical_skill_md.display().to_string(),
                mandatory: skill.mandatory,
                bytes: skill.skill_md_bytes.len() as u64,
                files: manifest_files,
            });
        }

        let manifest = PinManifest {
            schema: SKILL_MCP_PIN_MANIFEST_SCHEMA,
            skills: manifest_skills,
        };
        let manifest_bytes =
            serde_json::to_vec(&manifest).map_err(|e| format!("serialize manifest: {e}"))?;
        let manifest_path_raw = session_dir.join("pin-manifest.json");
        write_private_file(&manifest_path_raw, &manifest_bytes)
            .map_err(|e| format!("write pin-manifest.json: {e}"))?;
        let manifest_path = fs::canonicalize(&manifest_path_raw)
            .map_err(|e| format!("canonicalize pin-manifest.json: {e}"))?;

        let args = vec![
            "skill".to_string(),
            "mcp".to_string(),
            "--pin-manifest".to_string(),
            manifest_path.display().to_string(),
        ];
        let mcp_config_path = match transport {
            SkillTransport::StdioConfig => Some(
                write_claude_stdio_mcp_config(
                    &session_dir,
                    SKILL_MCP_SERVER_NAME,
                    &canonical_af,
                    &args,
                )
                .map_err(|e| format!("write claude mcp config: {e}"))?,
            ),
            _ => None,
        };

        let attachment = SkillMcpAttachment {
            server_name: SKILL_MCP_SERVER_NAME.to_string(),
            command: canonical_af,
            args,
            allowed_tool_names: SKILL_MCP_TOOLS.iter().map(|s| (*s).to_string()).collect(),
            mcp_config_path,
        };
        Ok(ActiveSkillMcpSession {
            attachment,
            manifest_path,
            compact_index_section,
            skill_count: skills.len(),
            mandatory_count,
            temp_dir: session_dir.clone(),
            transport,
            reviewed: skills
                .iter()
                .filter(|s| s.reviewed)
                .map(|s| s.name.clone())
                .collect(),
            pins: manifest
                .skills
                .into_iter()
                .zip(skills.iter().map(|s| (s.reviewed, s.version.clone())))
                .map(|(skill, (reviewed, version))| {
                    let source = if reviewed { "reviewed" } else { "bot_pin" };
                    bot_skill_host::Pin::from_manifest(skill, source, version)
                })
                .collect(),
        })
    })();

    match build_result {
        Ok(session) => Some(session),
        Err(_) => {
            let _ = fs::remove_dir_all(&session_dir);
            None
        }
    }
}

pub fn companion_files_for_embedded_release(id: &str, version: &str) -> Vec<(String, Vec<u8>)> {
    let Ok(Some(release)) = find_reviewed_release(id, version) else {
        return Vec::new();
    };
    release
        .files
        .iter()
        .filter(|(rel, _)| *rel != "SKILL.md" && is_safe_skill_rel_path(rel))
        .map(|(rel, bytes)| ((*rel).to_string(), bytes.to_vec()))
        .collect()
}

pub(crate) fn reviewed_session_skill(
    skill: &ResolvedAutoSkill,
) -> Option<&'static ReviewedRelease> {
    let release = find_reviewed_release(&skill.id, &skill.version).ok()??;
    let tree = skill
        .sha256
        .strip_prefix("sha256:")
        .unwrap_or(&skill.sha256);
    (!release.raw_skill_md.is_empty() && release.release.tree.sha256 == tree).then_some(release)
}

pub const BEHAVIOR_QA_REFERENCE_PATH: &str = "references/behavior-verification.md";

pub const BEHAVIOR_QA_INLINE_RESERVE_BYTES: usize = 4_608;

pub const BEHAVIOR_QA_GUIDANCE: &str = "Use attached QA and behavior reference only for this request; do not re-read. Use project acceptance and existing evidence first; risk-based extras only. Report requested before/after from actual exit codes (expected non-zero fails); never invent missing results; no canned answers.";

fn reviewed_behavior_qa_parts(skill: &ResolvedAutoSkill) -> Option<(&'static str, &'static str)> {
    if skill.id != "qa" {
        return None;
    }
    let release = reviewed_session_skill(skill)?;
    let (_, reference) = release
        .files
        .iter()
        .find(|(rel, _)| *rel == BEHAVIOR_QA_REFERENCE_PATH)?;
    let body = std::str::from_utf8(release.raw_skill_md).ok()?;
    let guide = std::str::from_utf8(reference).ok()?;
    Some((body, guide))
}

pub fn behavior_qa_procedure(skill: &ResolvedAutoSkill) -> Option<String> {
    let (body, guide) = reviewed_behavior_qa_parts(skill)?;
    Some(format!(
        "\n\n{BEHAVIOR_QA_GUIDANCE}\n\nqa/SKILL.md\n{body}\n\nqa/{BEHAVIOR_QA_REFERENCE_PATH}\n{guide}"
    ))
}

fn trim_redundant_qa_index_lines(section: &str, skill: &ResolvedAutoSkill) -> String {
    let pinned = skill.pinned_ref();
    let staged_prefix = format!("- qa ({pinned}): ");
    let behavior_file_prefix = format!("file {BEHAVIOR_QA_REFERENCE_PATH} ");
    let mut out = String::with_capacity(section.len());
    let mut in_qa_mcp = false;
    let mut first = true;
    for line in section.lines() {
        if line.starts_with("<<<skill-mcp ") {
            in_qa_mcp = line.starts_with("<<<skill-mcp qa ");
        } else if in_qa_mcp {
            if line.is_empty() || line.starts_with("### ") {
                in_qa_mcp = false;
            } else if line.starts_with("description: ") || line.starts_with(&behavior_file_prefix) {
                continue;
            }
        }
        if !first {
            out.push('\n');
        }
        first = false;
        if line.starts_with(&staged_prefix)
            && let Some((_, path)) = line.rsplit_once(" -> ")
        {
            out.push_str("- qa (");
            out.push_str(&pinned);
            out.push_str(") -> ");
            out.push_str(path);
        } else {
            out.push_str(line);
        }
    }
    out
}

fn strip_inline_skill_block(section: &str, inline_header: &str) -> String {
    let Some(header_pos) = section.find(inline_header) else {
        return section.to_string();
    };
    let start = section[..header_pos]
        .strip_suffix("\n\n")
        .map(str::len)
        .or_else(|| section[..header_pos].strip_suffix('\n').map(str::len))
        .unwrap_or(header_pos);
    let after_header = header_pos + inline_header.len();
    let tail = &section[after_header..];
    let end = tail
        .find("\n\n### Skill: ")
        .into_iter()
        .chain(tail.find("\n\n<<<skill-mcp "))
        .min()
        .map_or(section.len(), |rel| after_header + rel);
    let mut out = String::with_capacity(section.len().saturating_sub(end - start));
    out.push_str(&section[..start]);
    out.push_str(&section[end..]);
    out
}

fn behavior_qa_attachment(section: &str, skill: &ResolvedAutoSkill) -> Option<String> {
    let (body, guide) = reviewed_behavior_qa_parts(skill)?;
    let qa_ref_marker = format!("qa/{BEHAVIOR_QA_REFERENCE_PATH}\n");
    if section.contains(guide) || section.contains(&qa_ref_marker) {
        return Some(section.to_string());
    }
    let trimmed = trim_redundant_qa_index_lines(section, skill);
    let inline_header = format!("### Skill: {}\n", skill.pinned_ref());
    let has_full_inline_qa = trimmed.contains(body)
        || (!skill.instructions_md.is_empty() && trimmed.contains(&skill.instructions_md));
    let cleaned = if !has_full_inline_qa && trimmed.contains(&inline_header) {
        strip_inline_skill_block(&trimmed, &inline_header)
    } else {
        trimmed
    };
    let base = cleaned.trim_end_matches('\n');
    let addon = if has_full_inline_qa {
        format!("\n\n{BEHAVIOR_QA_GUIDANCE}\n\nqa/{BEHAVIOR_QA_REFERENCE_PATH}\n{guide}")
    } else {
        format!(
            "\n\n{BEHAVIOR_QA_GUIDANCE}\n\nqa/SKILL.md\n{body}\n\nqa/{BEHAVIOR_QA_REFERENCE_PATH}\n{guide}"
        )
    };
    Some(format!("{base}{addon}"))
}

fn inline_skill_body_slice<'a>(section: &'a str, pinned_ref: &str) -> Option<&'a str> {
    let header = format!("### Skill: {pinned_ref}\n");
    let start = section.find(&header)? + header.len();
    let tail = &section[start..];
    let end = tail.find("\n\n### Skill: ").unwrap_or(tail.len());
    Some(&tail[..end])
}

pub fn inline_section_preserves_mandatory(
    before: &AutoSkillResolution,
    before_section: &str,
    after: &AutoSkillResolution,
    after_section: &str,
) -> bool {
    for skill in &before.skills {
        if !is_mandatory_skill_for_task(&skill.id, before.task_kind) {
            continue;
        }
        let Some(before_body) = inline_skill_body_slice(before_section, &skill.pinned_ref()) else {
            continue;
        };
        let Some(after_body) = inline_skill_body_slice(after_section, &skill.pinned_ref()) else {
            return false;
        };
        if after_body.len() < before_body.len()
            || !after
                .skills
                .iter()
                .any(|s| s.id == skill.id && s.sha256 == skill.sha256)
        {
            return false;
        }
    }
    true
}

pub fn behavior_qa_inline_budgets(
    resolution: &AutoSkillResolution,
    section: &str,
    max_skills: usize,
    policy_budget: usize,
) -> Vec<usize> {
    let Some(qa_skill) = resolution.skills.iter().find(|skill| skill.id == "qa") else {
        return Vec::new();
    };
    let Some((body, guide)) = reviewed_behavior_qa_parts(qa_skill) else {
        return Vec::new();
    };
    if behavior_qa_attachment(section, qa_skill)
        .is_some_and(|attached| attached.len() <= policy_budget)
    {
        return Vec::new();
    }
    let mandatory_bodies: usize = resolution
        .skills
        .iter()
        .filter(|skill| is_mandatory_skill_for_task(&skill.id, resolution.task_kind))
        .map(|skill| {
            "\n\n### Skill: ".len()
                + skill.pinned_ref().len()
                + 1
                + skill.instructions_md.len().min(6_144)
        })
        .sum();
    let mandatory_floor = if mandatory_bodies == 0 {
        0
    } else {
        let framing = section.find("\n\n### Skill: ").unwrap_or(section.len());
        let extra_receipt_slots = max_skills.saturating_sub(resolution.skills.len());
        framing
            .saturating_add(mandatory_bodies)
            .saturating_add(extra_receipt_slots.saturating_mul(160))
    };
    let remaining_after_mandatory = policy_budget.saturating_sub(mandatory_floor);
    if remaining_after_mandatory == 0 {
        return Vec::new();
    }
    let guide_addon_len = "\n\n".len()
        + BEHAVIOR_QA_GUIDANCE.len()
        + "\n\nqa/".len()
        + BEHAVIOR_QA_REFERENCE_PATH.len()
        + 1
        + guide.len();
    let full_addon_len = "\n\n".len()
        + BEHAVIOR_QA_GUIDANCE.len()
        + "\n\nqa/SKILL.md\n".len()
        + body.len()
        + "\n\nqa/".len()
        + BEHAVIOR_QA_REFERENCE_PATH.len()
        + 1
        + guide.len();
    let reserve_guide = BEHAVIOR_QA_INLINE_RESERVE_BYTES
        .max(guide_addon_len)
        .min(remaining_after_mandatory);
    let reserve_full = full_addon_len.min(remaining_after_mandatory);
    let mut budgets = Vec::with_capacity(2);
    if reserve_guide > 0 {
        let budget = policy_budget.saturating_sub(reserve_guide);
        if budget > 0 {
            budgets.push(budget);
        }
    }
    if reserve_full > reserve_guide {
        let budget = policy_budget.saturating_sub(reserve_full);
        if budget > 0 && !budgets.contains(&budget) {
            budgets.push(budget);
        }
    }
    budgets
}

pub fn attach_behavior_qa_procedure(
    section: &mut String,
    skill: &ResolvedAutoSkill,
    max_bytes: usize,
) -> bool {
    let Some(attached) = behavior_qa_attachment(section, skill) else {
        return false;
    };
    if attached.len() > max_bytes {
        return false;
    }
    *section = attached;
    true
}

pub fn maybe_prepare_session_skill_mcp_with_af_bin(
    data_dir: &Path,
    af_bin: &Path,
    provider: SupportedProvider,
    resolution: &AutoSkillResolution,
    class_b_off: bool,
) -> Option<ActiveSkillMcpSession> {
    if class_b_off || !has_non_mandatory_auto_skill(resolution) {
        return None;
    }
    if !probe_af_supports_skill_mcp(af_bin) {
        return None;
    }
    let mut inputs = Vec::with_capacity(resolution.skills.len());
    for skill in &resolution.skills {
        let release = reviewed_session_skill(skill)?;
        let mandatory = is_mandatory_skill_for_task(&skill.id, resolution.task_kind);
        let companion_files = release
            .files
            .iter()
            .filter(|(rel, _)| *rel != "SKILL.md" && is_safe_skill_rel_path(rel))
            .map(|(rel, bytes)| ((*rel).to_string(), bytes.to_vec()))
            .collect();
        inputs.push(MaterializedSkillInput {
            reviewed: true,
            name: skill.id.clone(),
            version: Some(skill.version.clone()),
            description: skill.description.clone(),
            mandatory,
            skill_md_bytes: release.raw_skill_md.to_vec(),
            companion_files,
        });
    }
    materialize_manifest_session(
        data_dir,
        af_bin,
        provider.skill_transport(),
        &inputs,
        String::new(),
    )
}

pub fn maybe_prepare_session_skill_mcp(
    data_dir: &Path,
    provider: SupportedProvider,
    resolution: &AutoSkillResolution,
) -> Option<ActiveSkillMcpSession> {
    if is_skill_mcp_class_b_off() || !has_non_mandatory_auto_skill(resolution) {
        return None;
    }
    let af_bin = resolve_af_executable(data_dir, None).ok()?;
    maybe_prepare_session_skill_mcp_with_af_bin(data_dir, &af_bin, provider, resolution, false)
}

fn format_bot_pinned_skills_index(skills: &[MaterializedSkillInput]) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let mut out = String::from("## Pinned Bot Skills (On-Demand MCP Catalog)\n");
    out.push_str(SKILL_MCP_INDEX_RULE);
    out.push_str("Skip skills already supplied by the host on this turn. Do not use local skill files. Do not fetch skills for unrelated messages or when the user opts out.\n");
    for skill in skills {
        let sha = sha256_lower_hex(&skill.skill_md_bytes);
        let companions: Vec<(&str, usize)> = skill
            .companion_files
            .iter()
            .map(|(rel, bytes)| (rel.as_str(), bytes.len()))
            .collect();
        out.push_str(&format_skill_mcp_index_entry(
            &skill.name,
            &sha,
            skill.skill_md_bytes.len(),
            &skill.description,
            &companions,
        ));
    }
    out
}

#[cfg(any(test, feature = "test-support"))]
pub async fn maybe_prepare_bot_skill_mcp_with_af_bin(
    db: Arc<DeskDb>,
    data_dir: PathBuf,
    bot_id: &str,
    af_bin: PathBuf,
    provider: SupportedProvider,
    class_b_off: bool,
) -> Option<ActiveSkillMcpSession> {
    if class_b_off {
        return None;
    }
    prepare_pins(
        db,
        data_dir,
        bot_id,
        af_bin,
        provider.skill_transport(),
        "",
        None,
    )
    .await
}

fn is_revoked_reviewed_pin(
    skill_id: &str,
    version: Option<&str>,
    tree_sha256: &str,
    skill_dir: &Path,
) -> bool {
    let Ok(raw_skill_md) = af_skill_bundle::fs_no_follow::read_regular_file_no_follow(
        skill_dir,
        af_skill_bundle::store::SKILL_MD,
        af_skill_bundle::fs_no_follow::MAX_DESK_SKILL_MD_BYTES,
    ) else {
        return true;
    };
    let skill_md_sha256 = sha256_lower_hex(&raw_skill_md);
    let body_sha256 = af_skill_bundle::skill_md::parse_desk_skill_md(&raw_skill_md)
        .ok()
        .map(|parsed| parsed.body_sha256);

    af_skill_bundle::registry::reviewed_releases().map_or(true, |releases| {
        let matches_active_skill_md = releases.iter().any(|rel| {
            !rel.release.revoked
                && rel.release.files.iter().any(|f| {
                    f.rel_path == af_skill_bundle::store::SKILL_MD && f.sha256 == skill_md_sha256
                })
        });
        releases.iter().any(|rel| {
            if !rel.release.revoked {
                return false;
            }
            let same_tree = rel.id == skill_id && rel.release.tree.sha256 == tree_sha256;
            let same_id_version =
                rel.id == skill_id && version.is_some_and(|ver| rel.release.version == ver);
            let same_skill_md = rel.release.files.iter().any(|f| {
                f.rel_path == af_skill_bundle::store::SKILL_MD && f.sha256 == skill_md_sha256
            });
            let same_body = !matches_active_skill_md
                && body_sha256
                    .as_deref()
                    .is_some_and(|sha| rel.release.body.sha256 == sha);
            same_tree || same_id_version || same_skill_md || same_body
        })
    })
}

async fn prepare_pins(
    db: Arc<DeskDb>,
    data_dir: PathBuf,
    bot_id: &str,
    af_bin: PathBuf,
    transport: SkillTransport,
    query: &str,
    gardener_filter: Option<crate::providers::improvement_scope::GardenerSkillFilter>,
) -> Option<ActiveSkillMcpSession> {
    let query = query.to_owned();
    let bid = bot_id.trim().to_string();
    if bid.is_empty() {
        return None;
    }
    let bots_root = data_dir.join("bots");
    let resolved_inputs = run_db(&db, move |conn_db| {
        let listed = conn_db.list_bot_skills(&bid)?;
        let mut out = Vec::new();
        let entries: Vec<(&str, Option<&str>)> = listed
            .iter()
            .filter_map(|item| {
                let name = item
                    .get("name")
                    .and_then(|v| v.as_str())
                    .or_else(|| item.get("skillId").and_then(|v| v.as_str()))
                    .map(str::trim)
                    .filter(|s| is_valid_skill_mcp_name(s))?;
                let skill_id = item.get("skillId").and_then(|v| v.as_str()).map(str::trim);
                Some((name, skill_id))
            })
            .collect();
        let names: Vec<&str> = entries.iter().map(|(name, _)| *name).collect();
        if bot_skill_host::opted_out(&query, &names) {
            return Ok(out);
        }
        for (name, listed_skill_id) in entries {
            if bot_skill_host::declines_named_skill(&query, name) {
                continue;
            }
            let mut is_gardener =
                crate::providers::improvement_scope::is_codebase_gardener_skill_id(name)
                    || listed_skill_id.is_some_and(
                        crate::providers::improvement_scope::is_codebase_gardener_skill_id,
                    );
            if is_gardener && gardener_filter.is_some_and(|filter| filter.block_skill) {
                continue;
            }
            let Ok(resolved) = conn_db.resolve_pinned_bot_skill_for_turn(&bid, &bots_root, name)
            else {
                return Ok(Vec::new());
            };
            let skill_dir = bots_root.join(&bid).join("skills").join(&resolved.skill_id);
            if is_revoked_reviewed_pin(
                &resolved.skill_id,
                resolved.version.as_deref(),
                &resolved.tree_sha256,
                &skill_dir,
            ) {
                continue;
            }
            is_gardener = is_gardener
                || resolved.release_binding.as_ref().is_some_and(|b| {
                    crate::providers::improvement_scope::is_codebase_gardener_skill_id(&b.skill_id)
                });
            if is_gardener && gardener_filter.is_some_and(|filter| filter.block_skill) {
                continue;
            }
            if is_gardener
                && let Some(filter) = gardener_filter
                && !filter.allow_legacy_v1
            {
                let is_legacy_or_unpinned = resolved.release_binding.as_ref().is_none_or(|b| {
                    crate::providers::improvement_scope::is_codebase_gardener_legacy_v1_version(
                        &b.version,
                    )
                });
                if is_legacy_or_unpinned {
                    continue;
                }
            }
            let (skill_md_bytes, description, companion_files, reviewed, version) =
                if let Some(binding) = resolved.release_binding.as_ref()
                    && let Ok(Some(rel)) =
                        find_reviewed_release(&binding.skill_id, &binding.version)
                    && !rel.release.revoked
                {
                    let companions = rel
                        .files
                        .iter()
                        .filter(|(p, _)| *p != "SKILL.md" && is_safe_skill_rel_path(p))
                        .filter(|(p, _)| {
                            if is_gardener && let Some(filter) = gardener_filter {
                                filter.allows_ref(p)
                            } else {
                                true
                            }
                        })
                        .map(|(p, b)| ((*p).to_string(), b.to_vec()))
                        .collect();
                    (
                        rel.raw_skill_md.to_vec(),
                        rel.parsed.description.clone(),
                        companions,
                        binding.skill_id == resolved.name,
                        Some(binding.version.clone()),
                    )
                } else {
                    let raw = format!(
                        "---\nname: {}\ndescription: \"Pinned bot skill {}\"\n---\n\n{}\n",
                        resolved.name, resolved.name, resolved.instructions_md
                    );
                    (
                        raw.into_bytes(),
                        format!("Pinned bot skill {}", resolved.name),
                        Vec::new(),
                        false,
                        None,
                    )
                };
            out.push(MaterializedSkillInput {
                reviewed,
                name: resolved.name,
                version,
                description,
                mandatory: false,
                skill_md_bytes,
                companion_files,
            });
        }
        Ok(out)
    })
    .await
    .ok()?;

    if resolved_inputs.is_empty() {
        return None;
    }
    tokio::task::spawn_blocking(move || {
        if !probe_af_supports_skill_mcp(&af_bin) {
            return None;
        }
        let compact = format_bot_pinned_skills_index(&resolved_inputs);
        materialize_manifest_session(&data_dir, &af_bin, transport, &resolved_inputs, compact)
    })
    .await
    .ok()
    .flatten()
}

async fn prepare_bot_catalog(
    db: Arc<DeskDb>,
    data_dir: PathBuf,
    bot_id: &str,
    transport: SkillTransport,
    query: &str,
    gardener_filter: Option<crate::providers::improvement_scope::GardenerSkillFilter>,
) -> Option<ActiveSkillMcpSession> {
    if is_skill_mcp_class_b_off() {
        return None;
    }
    let af_bin = resolve_af_executable(&data_dir, None).ok()?;
    prepare_pins(
        db,
        data_dir,
        bot_id,
        af_bin,
        transport,
        query,
        gardener_filter,
    )
    .await
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const CHILD_AF_BIN_ENV: &str = "SKILL_PROBE_CHILD_AF_BIN";
    const KEPT_ENV: &str = "SKILL_PROBE_KEPT";

    #[test]
    fn skill_probe_child_keeps_plain_env_and_drops_every_provider_credential() {
        if let Some(af_bin) = std::env::var_os(CHILD_AF_BIN_ENV) {
            assert!(run_af_skill_mcp_probe(Path::new(&af_bin)));
            return;
        }
        let root = std::env::temp_dir().join(format!("af-skill-probe-env-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).expect("create probe dir");
        let af_bin = root.join("af");
        let env_dump = root.join("env.txt");
        fs::write(
            &af_bin,
            format!(
                "#!/bin/sh\n/usr/bin/env >> '{}'\necho '--pin-manifest'\n",
                env_dump.display()
            ),
        )
        .expect("write fake af");
        fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");

        let secrets: Vec<&str> = ["AFDESK_TOKEN", "AFDESK_VAULT_KEY"]
            .into_iter()
            .chain(registered_descriptors().flat_map(ProviderDescriptor::credential_env_vars))
            .collect();
        let output = Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "skill_mcp::tests::skill_probe_child_keeps_plain_env_and_drops_every_provider_credential",
                "--nocapture",
            ])
            .env(CHILD_AF_BIN_ENV, &af_bin)
            .env(KEPT_ENV, "kept")
            .envs(secrets.iter().map(|key| (*key, "canary-secret")))
            .output()
            .expect("run probe child");
        let dump = fs::read_to_string(&env_dump).unwrap_or_default();
        let _ = fs::remove_dir_all(&root);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let keys: Vec<&str> = dump
            .lines()
            .filter_map(|line| line.split_once('=').map(|(key, _)| key))
            .collect();
        assert_eq!(keys.iter().filter(|key| **key == KEPT_ENV).count(), 1);
        for secret in secrets {
            assert!(!keys.contains(&secret), "{secret} reached the probe child");
        }
        assert!(!dump.contains("canary-secret"));
    }
}

#[cfg(test)]
mod behavior_qa_tests {
    use super::*;

    fn reviewed_qa_skill() -> (ResolvedAutoSkill, &'static str, &'static str) {
        let release = find_reviewed_release("qa", "1.1.0")
            .expect("registry")
            .expect("qa@1.1.0");
        let body = std::str::from_utf8(release.raw_skill_md).expect("qa skill utf8");
        let (_, reference) = release
            .files
            .iter()
            .find(|(rel, _)| *rel == BEHAVIOR_QA_REFERENCE_PATH)
            .expect("behavior verification reference");
        let guide = std::str::from_utf8(reference).expect("reference utf8");
        let skill = ResolvedAutoSkill {
            id: release.id.clone(),
            version: release.release.version.clone(),
            name: release.parsed.name.clone(),
            description: release.parsed.description.clone(),
            sha256: release.release.tree.sha256.clone(),
            score: 100,
            reasons: vec!["query:qa".to_string()],
            matched_stacks: Vec::new(),
            body_bytes: release.parsed.body_bytes,
            instructions_md: release.parsed.instructions_md.clone(),
        };
        (skill, body, guide)
    }

    #[test]
    fn attach_behavior_qa_procedure_trims_redundant_index_and_avoids_double_injection() {
        let (qa_skill, body, guide) = reviewed_qa_skill();
        let mut mcp_section = format!(
            "[Auto-Loaded Stack Skills]\nLoaded receipt:\n- {} (host_pre_turn_injection)\n\n<<<skill-mcp qa abcdef123456 3000>>>\ndescription: {}\nfile {BEHAVIOR_QA_REFERENCE_PATH} 2912\nfile references/web.md 1200\n\n<<<skill-mcp rust-best-practices 112233445566 2000>>>\ndescription: Rust idioms\n",
            qa_skill.pinned_ref(),
            qa_skill.description,
        );
        assert!(attach_behavior_qa_procedure(
            &mut mcp_section,
            &qa_skill,
            24_576,
        ));
        assert_eq!(mcp_section.matches(body).count(), 1);
        assert_eq!(mcp_section.matches(guide).count(), 1);
        assert_eq!(mcp_section.matches(BEHAVIOR_QA_GUIDANCE).count(), 1);
        assert!(mcp_section.contains("<<<skill-mcp qa abcdef123456 3000>>>"));
        assert!(mcp_section.contains("file references/web.md 1200"));
        assert!(!mcp_section.contains(&format!("file {BEHAVIOR_QA_REFERENCE_PATH} 2912")));
        assert!(!mcp_section.contains(&format!("description: {}", qa_skill.description)));
        assert!(mcp_section.contains("<<<skill-mcp rust-best-practices 112233445566 2000>>>"));
        assert!(mcp_section.contains("description: Rust idioms"));

        let after_first = mcp_section.clone();
        assert!(attach_behavior_qa_procedure(
            &mut mcp_section,
            &qa_skill,
            24_576,
        ));
        assert_eq!(mcp_section, after_first);

        let mut inline_section = format!(
            "[Auto-Loaded Stack Skills]\n\n### Skill: {}\n{}\n",
            qa_skill.pinned_ref(),
            qa_skill.instructions_md,
        );
        assert!(attach_behavior_qa_procedure(
            &mut inline_section,
            &qa_skill,
            24_576,
        ));
        assert!(!inline_section.contains("qa/SKILL.md\n"));
        assert_eq!(inline_section.matches(&qa_skill.instructions_md).count(), 1);
        assert_eq!(inline_section.matches(guide).count(), 1);
        assert_eq!(inline_section.matches(BEHAVIOR_QA_GUIDANCE).count(), 1);

        let mut staged_section = format!(
            "[Auto-Loaded Stack Skills]\n- qa ({}): {} -> /tmp/skills-readonly/qa@1.1.0/SKILL.md\n",
            qa_skill.pinned_ref(),
            qa_skill.description,
        );
        assert!(attach_behavior_qa_procedure(
            &mut staged_section,
            &qa_skill,
            24_576,
        ));
        assert!(staged_section.contains(&format!(
            "- qa ({}) -> /tmp/skills-readonly/qa@1.1.0/SKILL.md",
            qa_skill.pinned_ref()
        )));
        assert_eq!(staged_section.matches(body).count(), 1);
        assert_eq!(staged_section.matches(guide).count(), 1);

        let mandatory_pin = "coding-and-review-principles@sha256:111111111111";
        let mut truncated_inline = format!(
            "[Auto-Loaded Stack Skills]\nLoaded receipt:\n- {mandatory_pin} (owner_pin)\n- {} (owner_pin)\n\n### Skill: {mandatory_pin}\nMandatory principles\n\n### Skill: {}\n# QA\n[truncated to prompt budget]\n",
            qa_skill.pinned_ref(),
            qa_skill.pinned_ref(),
        );
        let short_budget = body.len() + guide.len() + BEHAVIOR_QA_GUIDANCE.len() + 360;
        assert!(attach_behavior_qa_procedure(
            &mut truncated_inline,
            &qa_skill,
            short_budget,
        ));
        assert!(truncated_inline.contains(&format!("- {mandatory_pin} (owner_pin)")));
        assert!(
            truncated_inline.contains(&format!("### Skill: {mandatory_pin}\nMandatory principles"))
        );
        assert!(truncated_inline.contains(&format!("- {} (owner_pin)", qa_skill.pinned_ref())));
        assert!(!truncated_inline.contains("[truncated to prompt budget]"));
        assert_eq!(truncated_inline.matches(body).count(), 1);
        assert_eq!(truncated_inline.matches(guide).count(), 1);
        assert_eq!(truncated_inline.matches(BEHAVIOR_QA_GUIDANCE).count(), 1);
    }

    #[test]
    fn attach_behavior_qa_procedure_rejects_tampered_non_qa_and_over_budget_sections() {
        let (mut qa_skill, _, _) = reviewed_qa_skill();
        let original = String::from("[Auto-Loaded Stack Skills]\n- qa");
        let mut tight = original.clone();
        assert!(!attach_behavior_qa_procedure(&mut tight, &qa_skill, 64));
        assert_eq!(tight, original);

        qa_skill.sha256 = "0".repeat(64);
        let mut tampered = original.clone();
        assert!(!attach_behavior_qa_procedure(
            &mut tampered,
            &qa_skill,
            24_576,
        ));
        assert_eq!(tampered, original);

        qa_skill.id = "other".to_string();
        assert!(behavior_qa_procedure(&qa_skill).is_none());
    }

    #[test]
    fn behavior_qa_inline_budgets_preserves_mandatory_and_skips_when_qa_not_selected() {
        use af_skill_bundle::auto_resolve::AutoSkillTaskKind;
        use af_skill_bundle::registry::reviewed_releases;

        let (qa_skill, _, _) = reviewed_qa_skill();
        let mandatory_release = reviewed_releases()
            .expect("releases")
            .iter()
            .rev()
            .find(|r| r.id == "coding-and-review-principles")
            .expect("coding-and-review-principles release");
        let mandatory_skill = ResolvedAutoSkill {
            id: mandatory_release.id.clone(),
            version: mandatory_release.release.version.clone(),
            name: mandatory_release.parsed.name.clone(),
            description: mandatory_release.parsed.description.clone(),
            sha256: mandatory_release.release.tree.sha256.clone(),
            score: u32::MAX,
            reasons: vec!["owner_pin".to_string()],
            matched_stacks: Vec::new(),
            body_bytes: mandatory_release.parsed.body_bytes,
            instructions_md: mandatory_release.parsed.instructions_md.clone(),
        };

        let mandatory_only_resolution = AutoSkillResolution {
            task_kind: AutoSkillTaskKind::Coding,
            detected_stacks: Vec::new(),
            skills: vec![mandatory_skill.clone()],
            total_body_bytes: mandatory_skill.body_bytes,
            byte_budget: 24_576,
            truncated_by_budget: false,
        };
        let mandatory_section = format!(
            "[Auto-Loaded Stack Skills]\nLoaded receipt:\n- {} (owner_pin)\n\n### Skill: {}\n{}",
            mandatory_skill.pinned_ref(),
            mandatory_skill.pinned_ref(),
            mandatory_skill.instructions_md,
        );
        assert!(
            behavior_qa_inline_budgets(&mandatory_only_resolution, &mandatory_section, 6, 24_576)
                .is_empty()
        );

        let with_qa_resolution = AutoSkillResolution {
            task_kind: AutoSkillTaskKind::Coding,
            detected_stacks: Vec::new(),
            skills: vec![mandatory_skill.clone(), qa_skill.clone()],
            total_body_bytes: mandatory_skill.body_bytes + qa_skill.body_bytes,
            byte_budget: 5_000,
            truncated_by_budget: true,
        };
        assert!(
            behavior_qa_inline_budgets(&with_qa_resolution, &mandatory_section, 6, 5_000)
                .is_empty()
        );

        let room_section = format!(
            "{mandatory_section}\n\n### Skill: {}\n{}",
            qa_skill.pinned_ref(),
            qa_skill.instructions_md,
        );
        assert!(
            behavior_qa_inline_budgets(&with_qa_resolution, &room_section, 6, 24_576).is_empty()
        );

        let crowded_section = format!(
            "{room_section}\n\n### Skill: extra@sha256:222222222222\n{}",
            "x".repeat(13_000),
        );
        let budgets = behavior_qa_inline_budgets(&with_qa_resolution, &crowded_section, 6, 24_576);
        assert!(!budgets.is_empty());
        assert!(
            budgets
                .iter()
                .all(|&b| b > mandatory_section.len() && b < 24_576)
        );

        let truncated_mandatory_section = format!(
            "[Auto-Loaded Stack Skills]\nLoaded receipt:\n- {} (owner_pin)\n\n### Skill: {}\nshort",
            mandatory_skill.pinned_ref(),
            mandatory_skill.pinned_ref(),
        );
        assert!(inline_section_preserves_mandatory(
            &with_qa_resolution,
            &room_section,
            &with_qa_resolution,
            &mandatory_section,
        ));
        assert!(!inline_section_preserves_mandatory(
            &with_qa_resolution,
            &room_section,
            &with_qa_resolution,
            &truncated_mandatory_section,
        ));
    }
}
