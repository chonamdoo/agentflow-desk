use std::path::{Component, Path, PathBuf};

use af_desk_db::models::{ProjectMode, ProjectRecord, path_matches_any_code_scope_glob};
use af_desk_db::{DbError, DeskDb};
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cli_turn_types::{CliTurnError, ToolProfile};
use crate::providers::BotWriteMode;

pub const CODEBASE_GARDENER_SKILL_ID: &str = "codebase-gardener";
pub const CODEBASE_GARDENER_LEGACY_VERSION: &str = "1.0.0";
pub const CODEBASE_GARDENER_CURRENT_VERSION: &str = "2.0.0";

pub const GENERAL_PROJECT_SKIP_NOTICE: &str =
    "일반 프로젝트라 코드 점검은 건너뛰었어요. 기록과 문서는 점검할 수 있어요.";
pub const GIT_UNAVAILABLE_SKIP_NOTICE: &str =
    "Git 저장소를 확인할 수 없어 코드 점검은 건너뛰었어요.";
pub const PROJECTLESS_SELECT_NOTICE: &str = "대상 코드 프로젝트를 먼저 골라 주세요.";
pub const MIXED_SCOPE_UNENFORCEABLE_CODE: &str = "mixed_scope_unenforceable";
pub const GENERAL_PROJECT_SKILL_BLOCKED_CODE: &str = "general_project_skill_blocked";
pub const PROJECT_REQUIRED_CODE: &str = "project_required";
pub const GIT_UNAVAILABLE_CODE: &str = "git_unavailable";
pub const OUTSIDE_CODE_SCOPE_CODE: &str = "outside_code_scope";
pub const CONFLICTING_SKILL_PINS_CODE: &str = "conflicting_skill_pins";
pub const CONFLICTING_SKILL_PINS_MSG: &str =
    "Multiple conflicting versions of codebase-gardener are pinned or installed.";
pub const GENERAL_GUIDANCE_UNAVAILABLE_CODE: &str = "general_guidance_unavailable";
pub const MIXED_SCOPE_UNENFORCEABLE_MSG: &str =
    "Mixed project codeScopeGlobs is missing, invalid, or unenforceable for this skill release.";

pub const GENERAL_DOC_REFERENCES: &[&str] = &[
    "references/general.md",
    "references/measurements.md",
    "references/refutation.md",
    "references/report-template.md",
];

pub const CODING_REFERENCES: &[&str] = &[
    "references/coding.md",
    "references/theo-10.md",
    "references/measurements.md",
    "references/refutation.md",
    "references/report-template.md",
];

pub fn is_codebase_gardener_bot(slug: &str, origin_template_id: Option<&str>) -> bool {
    let template_match = origin_template_id
        .map(|s| s.trim().to_ascii_lowercase())
        .is_some_and(|tpl| matches!(tpl.as_str(), "codebase-gardener" | "codebase_gardener"));
    let normalized_slug = slug.trim().to_ascii_lowercase();
    template_match
        || normalized_slug == "codebase-gardener"
        || normalized_slug.starts_with("codebase-gardener-")
}

pub fn is_strict_codebase_gardener_bot(slug: &str, origin_template_id: Option<&str>) -> bool {
    let template = origin_template_id
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    if let Some(tpl) = template {
        return matches!(tpl.as_str(), "codebase-gardener" | "codebase_gardener");
    }
    matches!(
        slug.trim().to_ascii_lowercase().as_str(),
        "codebase-gardener" | "codebase_gardener"
    )
}

pub fn is_codebase_gardener_bot_value(bot: &Value) -> bool {
    let slug = bot.get("slug").and_then(Value::as_str).unwrap_or_default();
    let origin_template = bot
        .get("originTemplateId")
        .or_else(|| bot.get("origin_template_id"))
        .and_then(Value::as_str);
    is_codebase_gardener_bot(slug, origin_template)
}

pub fn is_strict_codebase_gardener_bot_value(bot: &Value) -> bool {
    let slug = bot.get("slug").and_then(Value::as_str).unwrap_or_default();
    let origin_template = bot
        .get("originTemplateId")
        .or_else(|| bot.get("origin_template_id"))
        .and_then(Value::as_str);
    is_strict_codebase_gardener_bot(slug, origin_template)
}

pub fn is_codebase_gardener_skill_id(skill_id: &str) -> bool {
    skill_id
        .trim()
        .eq_ignore_ascii_case(CODEBASE_GARDENER_SKILL_ID)
}

pub fn is_codebase_gardener_legacy_v1_version(version: &str) -> bool {
    version
        .trim()
        .eq_ignore_ascii_case(CODEBASE_GARDENER_LEGACY_VERSION)
}

pub fn is_codebase_gardener_skill_label(label: &str) -> bool {
    let normalized = label.trim().to_ascii_lowercase();
    normalized == CODEBASE_GARDENER_SKILL_ID
        || normalized
            .strip_prefix(CODEBASE_GARDENER_SKILL_ID)
            .is_some_and(|rest| rest.starts_with('@'))
}

pub fn is_codebase_gardener_legacy_v1_label(label: &str) -> bool {
    label.trim().eq_ignore_ascii_case("codebase-gardener@1.0.0")
}

pub struct IsolatedDocScratchDir {
    path: PathBuf,
}

impl IsolatedDocScratchDir {
    pub fn create() -> std::io::Result<Self> {
        let raw = std::env::temp_dir().join(format!("af-doc-scratch-{}", uuid::Uuid::new_v4()));
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&raw)?;
        let path = std::fs::canonicalize(&raw).unwrap_or(raw);
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for IsolatedDocScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub fn is_git_dot_path(path: &Path) -> bool {
    path.components()
        .any(|c| matches!(c, Component::Normal(part) if part == ".git"))
}

pub fn filter_non_git_dirs(dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    dirs.into_iter().filter(|d| !is_git_dot_path(d)).collect()
}

pub fn cap_to_readonly_explorer(profile: ToolProfile) -> ToolProfile {
    match profile {
        ToolProfile::ReadOnlyExplorer => ToolProfile::ReadOnlyExplorer,
        ToolProfile::NoTools | ToolProfile::WriteWorker => ToolProfile::NoTools,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImprovementScope {
    General,
    Mixed,
    Coding,
    Projectless,
}

impl ImprovementScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Mixed => "mixed",
            Self::Coding => "coding",
            Self::Projectless => "projectless",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImprovementPhase {
    Doc,
    Code,
    ProjectlessNotice,
}

impl ImprovementPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Doc => "doc",
            Self::Code => "code",
            Self::ProjectlessNotice => "projectless_notice",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "doc" | "general" => Some(Self::Doc),
            "code" | "coding" => Some(Self::Code),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GardenerSkillFilter {
    pub allowed_refs: &'static [&'static str],
    pub allow_legacy_v1: bool,
    pub block_skill: bool,
}

impl GardenerSkillFilter {
    pub const fn block_all() -> Self {
        Self {
            allowed_refs: &[],
            allow_legacy_v1: false,
            block_skill: true,
        }
    }

    pub fn allows_ref(&self, rel: &str) -> bool {
        !self.block_skill && self.allowed_refs.contains(&rel)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImprovementPhasePlan {
    pub phase: ImprovementPhase,
    pub tool_profile: ToolProfile,
    pub write_mode: BotWriteMode,
    pub strip_ci_env: bool,
    pub allow_repo_instructions: bool,
    pub allow_external_mcp: bool,
    pub allow_legacy_v1_skill: bool,
    pub allow_git_paths: bool,
    pub allowed_references: &'static [&'static str],
    pub code_scope_globs: Vec<String>,
    pub skip_reason: Option<&'static str>,
}

impl ImprovementPhasePlan {
    pub fn skill_filter(&self) -> GardenerSkillFilter {
        match self.phase {
            ImprovementPhase::Doc => GardenerSkillFilter {
                allowed_refs: self.allowed_references,
                allow_legacy_v1: false,
                block_skill: false,
            },
            ImprovementPhase::ProjectlessNotice => GardenerSkillFilter::block_all(),
            ImprovementPhase::Code => GardenerSkillFilter {
                allowed_refs: self.allowed_references,
                allow_legacy_v1: self.allow_legacy_v1_skill,
                block_skill: false,
            },
        }
    }

    pub fn allows_readonly_mcp(&self) -> bool {
        self.tool_profile != ToolProfile::NoTools
    }

    pub fn is_path_in_code_scope(&self, rel: &str) -> bool {
        if self.phase != ImprovementPhase::Code {
            return false;
        }
        if self.code_scope_globs.is_empty() {
            return true;
        }
        path_matches_any_code_scope_glob(rel, &self.code_scope_globs)
    }

    pub fn check_path_in_code_scope(&self, rel: &str) -> Result<(), CliTurnError> {
        let normalized = rel.trim().replace('\\', "/");
        if normalized.is_empty()
            || normalized.starts_with('/')
            || normalized.split('/').any(|part| part == "..")
            || !self.is_path_in_code_scope(&normalized)
        {
            return Err(CliTurnError::new(
                OUTSIDE_CODE_SCOPE_CODE,
                format!("Path '{normalized}' is outside allowed codeScopeGlobs"),
            ));
        }
        Ok(())
    }

    pub fn filter_readable_dirs_for_project(
        &self,
        project_root: &Path,
        dirs: Vec<PathBuf>,
    ) -> Vec<PathBuf> {
        let raw_root = project_root;
        let canonical_root =
            std::fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
        dirs.into_iter()
            .filter(|dir| {
                if !self.allow_git_paths && is_git_dot_path(dir) {
                    return false;
                }
                let need_canonical = !self.allow_git_paths
                    || (self.phase == ImprovementPhase::Code && !self.code_scope_globs.is_empty());
                let resolved = need_canonical
                    .then(|| std::fs::canonicalize(dir).ok())
                    .flatten();
                if !self.allow_git_paths && resolved.as_deref().is_some_and(is_git_dot_path) {
                    return false;
                }
                if self.phase != ImprovementPhase::Code || self.code_scope_globs.is_empty() {
                    return true;
                }
                let resolved = resolved.unwrap_or_else(|| dir.clone());
                let rel = match resolved.strip_prefix(&canonical_root) {
                    Ok(rel) => rel,
                    Err(_) => {
                        if dir.starts_with(raw_root) {
                            return false;
                        }
                        return true;
                    }
                };
                if rel.as_os_str().is_empty() {
                    return false;
                }
                let rel_posix = rel.to_string_lossy().replace('\\', "/");
                self.is_path_in_code_scope(&rel_posix)
            })
            .collect()
    }

    pub fn allows_reference(&self, rel: &str) -> bool {
        self.allowed_references.contains(&rel)
    }
}

pub fn should_attach_readonly_mcp(
    improvement_phase: Option<&ImprovementPhasePlan>,
    tool_profile: ToolProfile,
) -> bool {
    improvement_phase
        .is_none_or(|phase| phase.allows_readonly_mcp() && tool_profile != ToolProfile::NoTools)
}

pub fn check_material_rel_in_improvement_phase(
    phase: &ImprovementPhasePlan,
    rel_posix: &str,
) -> Result<(), CliTurnError> {
    if !phase.allow_git_paths && is_git_dot_path(Path::new(rel_posix)) {
        return Err(CliTurnError::new(
            OUTSIDE_CODE_SCOPE_CODE,
            "Git metadata paths are blocked in this improvement phase",
        ));
    }
    if phase.phase == ImprovementPhase::Code && !phase.code_scope_globs.is_empty() {
        return phase.check_path_in_code_scope(rel_posix);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImprovementPlan {
    pub scope: ImprovementScope,
    pub project_id: Option<String>,
    pub project_mode: Option<ProjectMode>,
    pub is_legacy_v1_pin: bool,
    pub has_conflicting_skill_pins: bool,
    pub is_git_repo: bool,
    pub code_scope_globs: Vec<String>,
    pub phases: Vec<ImprovementPhasePlan>,
    pub notice: Option<&'static str>,
    pub skip_reason: Option<&'static str>,
}

pub struct ImprovementPlanInput<'a> {
    pub project: Option<&'a ProjectRecord>,
    pub base_tool_profile: ToolProfile,
    pub is_legacy_v1_pin: bool,
}

fn doc_phase_plan(skip_reason: Option<&'static str>) -> ImprovementPhasePlan {
    ImprovementPhasePlan {
        phase: ImprovementPhase::Doc,
        tool_profile: ToolProfile::NoTools,
        write_mode: BotWriteMode::ReadOnly,
        strip_ci_env: true,
        allow_repo_instructions: false,
        allow_external_mcp: false,
        allow_legacy_v1_skill: false,
        allow_git_paths: false,
        allowed_references: GENERAL_DOC_REFERENCES,
        code_scope_globs: Vec::new(),
        skip_reason,
    }
}

fn projectless_phase_plan() -> ImprovementPhasePlan {
    ImprovementPhasePlan {
        phase: ImprovementPhase::ProjectlessNotice,
        tool_profile: ToolProfile::NoTools,
        write_mode: BotWriteMode::ReadOnly,
        strip_ci_env: true,
        allow_repo_instructions: false,
        allow_external_mcp: false,
        allow_legacy_v1_skill: false,
        allow_git_paths: false,
        allowed_references: &[],
        code_scope_globs: Vec::new(),
        skip_reason: Some(PROJECT_REQUIRED_CODE),
    }
}

pub fn resolve_improvement_plan(input: ImprovementPlanInput<'_>) -> ImprovementPlan {
    let Some(project) = input.project else {
        return ImprovementPlan {
            scope: ImprovementScope::Projectless,
            project_id: None,
            project_mode: None,
            is_legacy_v1_pin: input.is_legacy_v1_pin,
            has_conflicting_skill_pins: false,
            is_git_repo: false,
            code_scope_globs: Vec::new(),
            phases: vec![projectless_phase_plan()],
            notice: Some(PROJECTLESS_SELECT_NOTICE),
            skip_reason: Some("projectless"),
        };
    };

    match project.project_mode {
        ProjectMode::General => ImprovementPlan {
            scope: ImprovementScope::General,
            project_id: Some(project.id.clone()),
            project_mode: Some(ProjectMode::General),
            is_legacy_v1_pin: input.is_legacy_v1_pin,
            has_conflicting_skill_pins: false,
            is_git_repo: project.is_git_repo,
            code_scope_globs: Vec::new(),
            phases: vec![doc_phase_plan(Some("general_project"))],
            notice: Some(GENERAL_PROJECT_SKIP_NOTICE),
            skip_reason: Some("general_project"),
        },
        ProjectMode::Mixed => {
            let phases = vec![doc_phase_plan(None)];
            let validated_globs = match project.code_scope_globs.as_deref() {
                Some(raw) if !raw.is_empty() => af_desk_db::models::validate_code_scope_globs(
                    raw,
                    Some(Path::new(&project.path)),
                )
                .ok(),
                _ => None,
            };
            let code_scope_globs = if input.is_legacy_v1_pin {
                Vec::new()
            } else {
                validated_globs.unwrap_or_default()
            };
            ImprovementPlan {
                scope: ImprovementScope::Mixed,
                project_id: Some(project.id.clone()),
                project_mode: Some(ProjectMode::Mixed),
                is_legacy_v1_pin: input.is_legacy_v1_pin,
                has_conflicting_skill_pins: false,
                is_git_repo: project.is_git_repo,
                code_scope_globs,
                phases,
                notice: None,
                skip_reason: Some(MIXED_SCOPE_UNENFORCEABLE_CODE),
            }
        }
        ProjectMode::Coding => {
            if !project.is_git_repo {
                return ImprovementPlan {
                    scope: ImprovementScope::Coding,
                    project_id: Some(project.id.clone()),
                    project_mode: Some(ProjectMode::Coding),
                    is_legacy_v1_pin: input.is_legacy_v1_pin,
                    has_conflicting_skill_pins: false,
                    is_git_repo: false,
                    code_scope_globs: Vec::new(),
                    phases: vec![doc_phase_plan(Some(GIT_UNAVAILABLE_CODE))],
                    notice: Some(GIT_UNAVAILABLE_SKIP_NOTICE),
                    skip_reason: Some(GIT_UNAVAILABLE_CODE),
                };
            }
            ImprovementPlan {
                scope: ImprovementScope::Coding,
                project_id: Some(project.id.clone()),
                project_mode: Some(ProjectMode::Coding),
                is_legacy_v1_pin: input.is_legacy_v1_pin,
                has_conflicting_skill_pins: false,
                is_git_repo: true,
                code_scope_globs: Vec::new(),
                phases: vec![ImprovementPhasePlan {
                    phase: ImprovementPhase::Code,
                    tool_profile: cap_to_readonly_explorer(input.base_tool_profile),
                    write_mode: BotWriteMode::ReadOnly,
                    strip_ci_env: false,
                    allow_repo_instructions: true,
                    allow_external_mcp: true,
                    allow_legacy_v1_skill: input.is_legacy_v1_pin,
                    allow_git_paths: true,
                    allowed_references: CODING_REFERENCES,
                    code_scope_globs: Vec::new(),
                    skip_reason: None,
                }],
                notice: None,
                skip_reason: None,
            }
        }
    }
}

impl ImprovementPlan {
    pub fn doc_phase(&self) -> Option<&ImprovementPhasePlan> {
        self.phases
            .iter()
            .find(|p| p.phase == ImprovementPhase::Doc)
    }

    pub fn code_phase(&self) -> Option<&ImprovementPhasePlan> {
        self.phases
            .iter()
            .find(|p| p.phase == ImprovementPhase::Code)
    }

    pub fn allows_code_phase(&self) -> bool {
        self.code_phase().is_some()
    }

    pub fn active_phase(&self, requested: Option<ImprovementPhase>) -> &ImprovementPhasePlan {
        if requested == Some(ImprovementPhase::Code)
            && let Some(code) = self.code_phase()
        {
            return code;
        }
        if requested == Some(ImprovementPhase::Doc)
            && let Some(doc) = self.doc_phase()
        {
            return doc;
        }
        if self.scope == ImprovementScope::Coding
            && let Some(code) = self.code_phase()
        {
            return code;
        }
        if let Some(doc) = self.doc_phase() {
            return doc;
        }
        &self.phases[0]
    }

    pub fn blocked_error(
        &self,
        is_legacy_v1: bool,
        requested_phase: Option<ImprovementPhase>,
    ) -> Option<(StatusCode, &'static str, &'static str)> {
        if self.has_conflicting_skill_pins {
            return Some((
                StatusCode::CONFLICT,
                CONFLICTING_SKILL_PINS_CODE,
                CONFLICTING_SKILL_PINS_MSG,
            ));
        }
        match self.scope {
            ImprovementScope::Projectless => Some((
                StatusCode::CONFLICT,
                PROJECT_REQUIRED_CODE,
                PROJECTLESS_SELECT_NOTICE,
            )),
            ImprovementScope::General => {
                if is_legacy_v1 || requested_phase == Some(ImprovementPhase::Code) {
                    Some((
                        StatusCode::CONFLICT,
                        GENERAL_PROJECT_SKILL_BLOCKED_CODE,
                        GENERAL_PROJECT_SKIP_NOTICE,
                    ))
                } else {
                    None
                }
            }
            ImprovementScope::Mixed => {
                if !self.allows_code_phase()
                    && (is_legacy_v1 || requested_phase == Some(ImprovementPhase::Code))
                {
                    let code = self.skip_reason.unwrap_or(MIXED_SCOPE_UNENFORCEABLE_CODE);
                    let msg = if code == GIT_UNAVAILABLE_CODE {
                        GIT_UNAVAILABLE_SKIP_NOTICE
                    } else {
                        MIXED_SCOPE_UNENFORCEABLE_MSG
                    };
                    Some((StatusCode::FORBIDDEN, code, msg))
                } else {
                    None
                }
            }
            ImprovementScope::Coding => {
                if !self.is_git_repo {
                    Some((
                        StatusCode::CONFLICT,
                        GIT_UNAVAILABLE_CODE,
                        GIT_UNAVAILABLE_SKIP_NOTICE,
                    ))
                } else {
                    None
                }
            }
        }
    }

    pub fn render_phase_guidance(
        &self,
        phase: &ImprovementPhasePlan,
    ) -> Result<String, CliTurnError> {
        match phase.phase {
            ImprovementPhase::ProjectlessNotice => Ok(format!(
                "<improvement-scope scope=\"projectless\" phase=\"projectless_notice\" reason=\"projectless\">\n{PROJECTLESS_SELECT_NOTICE}\n</improvement-scope>"
            )),
            ImprovementPhase::Doc => {
                let mut header = format!(
                    "<improvement-scope scope=\"{}\" phase=\"doc\"",
                    self.scope.as_str()
                );
                if let Some(reason) = phase.skip_reason.or(self.skip_reason) {
                    header.push_str(&format!(" reason=\"{reason}\""));
                }
                header.push('>');
                let mut body = header;
                if let Some(notice) = self.notice {
                    body.push('\n');
                    body.push_str(notice);
                }
                body.push_str("\nDo not inspect .git, run builds/tests/git commands, use coding-only tools, or apply coding rules.");
                let general_md = load_general_guidance_markdown()?;
                body.push_str("\n\n<loaded-skill-reference name=\"codebase-gardener\" rel=\"references/general.md\">\n");
                body.push_str(general_md.trim());
                body.push_str("\n</loaded-skill-reference>");
                body.push_str("\n</improvement-scope>");
                Ok(body)
            }
            ImprovementPhase::Code => {
                if !phase.code_scope_globs.is_empty() {
                    let joined = phase.code_scope_globs.join(",");
                    Ok(format!(
                        "<improvement-scope scope=\"{}\" phase=\"code\" code_scope_globs=\"{joined}\">\nRestrict code inspection strictly to paths matching codeScopeGlobs: {joined}. Do not run repository-wide code checks outside these globs.\n</improvement-scope>",
                        self.scope.as_str()
                    ))
                } else {
                    Ok(format!(
                        "<improvement-scope scope=\"{}\" phase=\"code\">\n</improvement-scope>",
                        self.scope.as_str()
                    ))
                }
            }
        }
    }
}

pub fn load_general_guidance_markdown() -> Result<String, CliTurnError> {
    let release = af_skill_bundle::registry::find_reviewed_release(
        CODEBASE_GARDENER_SKILL_ID,
        CODEBASE_GARDENER_CURRENT_VERSION,
    )
    .map_err(|err| {
        CliTurnError::new(
            GENERAL_GUIDANCE_UNAVAILABLE_CODE,
            format!("Failed to load reviewed codebase-gardener@2.0.0 release: {err}"),
        )
    })?
    .ok_or_else(|| {
        CliTurnError::new(
            GENERAL_GUIDANCE_UNAVAILABLE_CODE,
            "Reviewed codebase-gardener@2.0.0 release is missing",
        )
    })?;
    let (_, bytes) = release
        .files
        .iter()
        .find(|(path, _)| *path == "references/general.md")
        .ok_or_else(|| {
            CliTurnError::new(
                GENERAL_GUIDANCE_UNAVAILABLE_CODE,
                "Mandatory references/general.md is missing from codebase-gardener@2.0.0",
            )
        })?;
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|err| {
            CliTurnError::new(
                GENERAL_GUIDANCE_UNAVAILABLE_CODE,
                format!("Mandatory references/general.md is invalid UTF-8: {err}"),
            )
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExplicitGardenerPinVersions {
    has_explicit_version: bool,
    saw_legacy_v1: bool,
    saw_unversioned_pin: bool,
    versions: std::collections::BTreeSet<String>,
}

fn evaluate_explicit_gardener_pins(pinned_skill_labels: &[String]) -> ExplicitGardenerPinVersions {
    let mut has_explicit_version = false;
    let mut saw_legacy_v1 = false;
    let mut saw_unversioned_pin = false;
    let mut versions = std::collections::BTreeSet::new();
    for label in pinned_skill_labels {
        if !is_codebase_gardener_skill_label(label) {
            continue;
        }
        match label.split_once('@') {
            Some((_, raw_ver)) => {
                let ver = raw_ver.trim();
                if ver.is_empty() {
                    saw_unversioned_pin = true;
                } else {
                    has_explicit_version = true;
                    let normalized = ver.to_ascii_lowercase();
                    if is_codebase_gardener_legacy_v1_version(&normalized) {
                        saw_legacy_v1 = true;
                    }
                    versions.insert(normalized);
                }
            }
            None => {
                saw_unversioned_pin = true;
            }
        }
    }
    ExplicitGardenerPinVersions {
        has_explicit_version,
        saw_legacy_v1,
        saw_unversioned_pin,
        versions,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InstalledGardenerPinVersions {
    saw_legacy_v1: bool,
    versions: std::collections::BTreeSet<String>,
}

fn evaluate_installed_gardener_pins(bot_skills: &[Value]) -> InstalledGardenerPinVersions {
    let mut saw_legacy_v1 = false;
    let mut versions = std::collections::BTreeSet::new();
    for item in bot_skills {
        let Some(skill_id) = item.get("skillId").and_then(Value::as_str) else {
            continue;
        };
        if !is_codebase_gardener_skill_id(skill_id) {
            continue;
        }
        let ver = item
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if is_codebase_gardener_legacy_v1_version(&ver) {
            saw_legacy_v1 = true;
        }
        if !ver.is_empty() {
            versions.insert(ver);
        }
    }
    InstalledGardenerPinVersions {
        saw_legacy_v1,
        versions,
    }
}

pub fn resolve_bot_improvement_plan(
    db: &DeskDb,
    bot: &Value,
    project_id: Option<&str>,
    pinned_skill_labels: &[String],
    requested_skill: Option<&str>,
    base_tool_profile: ToolProfile,
) -> Result<Option<ImprovementPlan>, DbError> {
    let bot_id = bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let explicitly_pinned_or_requested = pinned_skill_labels
        .iter()
        .any(|label| is_codebase_gardener_skill_label(label))
        || requested_skill.is_some_and(is_codebase_gardener_skill_label);
    let is_gardener = is_strict_codebase_gardener_bot_value(bot) || explicitly_pinned_or_requested;
    if !is_gardener {
        return Ok(None);
    }
    let bot_skills = if bot_id.is_empty() {
        Vec::new()
    } else {
        db.list_bot_skills(bot_id)?
    };
    let explicit = evaluate_explicit_gardener_pins(pinned_skill_labels);
    let installed = evaluate_installed_gardener_pins(&bot_skills);
    let (is_legacy_v1_pin, has_conflicting_skill_pins) = if explicit.has_explicit_version {
        let mut combined_versions = explicit.versions.clone();
        let mut saw_legacy_v1 = explicit.saw_legacy_v1;
        if explicit.saw_unversioned_pin {
            combined_versions.extend(installed.versions.iter().cloned());
            saw_legacy_v1 |= installed.saw_legacy_v1;
        }
        (saw_legacy_v1, combined_versions.len() > 1)
    } else {
        (installed.saw_legacy_v1, installed.versions.len() > 1)
    };
    let project = match project_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(pid) => match db.get_project(pid) {
            Ok(proj) => Some(proj),
            Err(DbError::NotFound { .. }) => None,
            Err(err) => return Err(err),
        },
        None => None,
    };
    let mut plan = resolve_improvement_plan(ImprovementPlanInput {
        project: project.as_ref(),
        base_tool_profile,
        is_legacy_v1_pin,
    });
    plan.has_conflicting_skill_pins = has_conflicting_skill_pins;
    Ok(Some(plan))
}

pub fn improvement_blocked_db_error(
    status: StatusCode,
    code: &'static str,
    message: &'static str,
) -> DbError {
    if status == StatusCode::FORBIDDEN {
        DbError::Forbidden {
            code,
            message: message.to_string(),
        }
    } else {
        DbError::Conflict {
            code,
            message: message.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_project(
        id: &str,
        path: &Path,
        mode: ProjectMode,
        is_git_repo: bool,
        globs: Option<Vec<&str>>,
    ) -> ProjectRecord {
        ProjectRecord {
            id: id.to_string(),
            kind: "local".to_string(),
            name: id.to_string(),
            slug: id.to_string(),
            path: path.display().to_string(),
            is_git_repo,
            project_mode: mode,
            code_scope_globs: globs.map(|items| items.into_iter().map(str::to_string).collect()),
            default_branch: None,
            default_provider: None,
            default_model: None,
            default_effort: None,
            default_accounts: std::collections::BTreeMap::new(),
            autonomy: None,
            autonomy_mode: "ask".to_string(),
            vision_path: String::new(),
            factory_limits: None,
            kill_switch: false,
            timezone: None,
            agent_ci_env: true,
            no_comment_policy: false,
            execution: af_desk_db::models::ProjectExecution {
                backend: "local".to_string(),
            },
            pinned: false,
            sort_order: 0,
            github: None,
            remote_warning: None,
            created_at: "2026-12-29T00:00:00Z".to_string(),
            updated_at: "2026-12-29T00:00:00Z".to_string(),
            archived_at: None,
        }
    }

    #[test]
    fn general_plan_forces_no_tools_readonly_ci_strip_and_injects_general_md() {
        let dir = std::env::temp_dir().join(format!("af-imp-general-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let project = sample_project("p-gen", &dir, ProjectMode::General, true, None);
        let plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&project),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        assert_eq!(plan.scope, ImprovementScope::General);
        assert!(plan.code_phase().is_none());
        let phase = plan.active_phase(Some(ImprovementPhase::Code));
        assert_eq!(phase.phase, ImprovementPhase::Doc);
        assert_eq!(phase.tool_profile, ToolProfile::NoTools);
        assert_eq!(phase.write_mode, BotWriteMode::ReadOnly);
        assert!(phase.strip_ci_env);
        assert!(!phase.allow_repo_instructions);
        assert!(!phase.allow_external_mcp);
        assert!(!phase.allow_git_paths);
        assert!(!phase.allow_legacy_v1_skill);
        assert!(!phase.allows_readonly_mcp());
        assert!(phase.allows_reference("references/general.md"));
        assert!(!phase.allows_reference("references/coding.md"));
        assert!(!phase.allows_reference("references/theo-10.md"));
        let guidance = plan.render_phase_guidance(phase).expect("guidance");
        assert!(guidance.contains(GENERAL_PROJECT_SKIP_NOTICE));
        assert!(guidance.contains("rel=\"references/general.md\""));
        assert!(!guidance.contains("references/coding.md"));
        assert!(!guidance.contains("references/theo-10.md"));
        let doc_filter = phase.skill_filter();
        assert!(!doc_filter.block_skill);
        assert!(!doc_filter.allow_legacy_v1);
        assert!(doc_filter.allows_ref("references/general.md"));
        assert!(doc_filter.allows_ref("references/report-template.md"));
        assert!(!doc_filter.allows_ref("references/coding.md"));
        assert!(!doc_filter.allows_ref("references/theo-10.md"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mixed_plan_allows_doc_phase_and_fails_closed_for_code_phase() {
        let dir = std::env::temp_dir().join(format!("af-imp-mixed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("src")).expect("src dir");
        let bounded = sample_project(
            "p-mix",
            &dir,
            ProjectMode::Mixed,
            true,
            Some(vec!["src/**"]),
        );
        let plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&bounded),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        assert_eq!(plan.scope, ImprovementScope::Mixed);
        assert_eq!(plan.phases.len(), 1);
        let doc = plan.doc_phase().expect("doc phase");
        assert_eq!(doc.tool_profile, ToolProfile::NoTools);
        assert_eq!(doc.write_mode, BotWriteMode::ReadOnly);
        assert!(doc.strip_ci_env);
        assert!(!doc.allow_git_paths);
        assert!(!doc.allows_readonly_mcp());
        assert!(plan.code_phase().is_none());
        assert_eq!(plan.skip_reason, Some(MIXED_SCOPE_UNENFORCEABLE_CODE));
        assert_eq!(
            plan.active_phase(Some(ImprovementPhase::Code)).phase,
            ImprovementPhase::Doc
        );
        let blocked_code = plan
            .blocked_error(false, Some(ImprovementPhase::Code))
            .expect("mixed code phase must fail closed");
        assert_eq!(blocked_code.0, StatusCode::FORBIDDEN);
        assert_eq!(blocked_code.1, MIXED_SCOPE_UNENFORCEABLE_CODE);

        let bounded_code_helper = ImprovementPhasePlan {
            phase: ImprovementPhase::Code,
            tool_profile: ToolProfile::ReadOnlyExplorer,
            write_mode: BotWriteMode::ReadOnly,
            strip_ci_env: false,
            allow_repo_instructions: true,
            allow_external_mcp: false,
            allow_legacy_v1_skill: false,
            allow_git_paths: true,
            allowed_references: CODING_REFERENCES,
            code_scope_globs: vec!["src/**".to_string()],
            skip_reason: None,
        };
        assert!(bounded_code_helper.is_path_in_code_scope("src/main.rs"));
        assert!(!bounded_code_helper.is_path_in_code_scope("docs/plan.md"));
        assert!(
            bounded_code_helper
                .check_path_in_code_scope("src/main.rs")
                .is_ok()
        );
        assert_eq!(
            bounded_code_helper
                .check_path_in_code_scope("docs/plan.md")
                .expect_err("out of scope rejected")
                .code,
            OUTSIDE_CODE_SCOPE_CODE
        );
        std::fs::create_dir_all(dir.join("docs")).expect("docs dir");
        let external_att =
            std::env::temp_dir().join(format!("af-imp-att-{}", uuid::Uuid::new_v4()));
        let filtered_dirs = bounded_code_helper.filter_readable_dirs_for_project(
            &dir,
            vec![
                dir.clone(),
                dir.join("src"),
                dir.join("docs"),
                external_att.clone(),
            ],
        );
        assert!(filtered_dirs.contains(&dir.join("src")));
        assert!(!filtered_dirs.contains(&dir));
        assert!(!filtered_dirs.contains(&dir.join("docs")));
        assert!(filtered_dirs.contains(&external_att));
        let code_guidance = plan
            .render_phase_guidance(&bounded_code_helper)
            .expect("code guidance");
        assert!(code_guidance.contains("code_scope_globs=\"src/**\""));

        for invalid in [None, Some(vec![]), Some(vec!["../escape/**"])] {
            let empty = sample_project("p-mix-empty", &dir, ProjectMode::Mixed, true, invalid);
            let blocked = resolve_improvement_plan(ImprovementPlanInput {
                project: Some(&empty),
                base_tool_profile: ToolProfile::ReadOnlyExplorer,
                is_legacy_v1_pin: false,
            });
            assert_eq!(blocked.scope, ImprovementScope::Mixed);
            assert!(blocked.code_phase().is_none());
            assert_eq!(blocked.skip_reason, Some(MIXED_SCOPE_UNENFORCEABLE_CODE));
            assert_eq!(
                blocked.active_phase(Some(ImprovementPhase::Code)).phase,
                ImprovementPhase::Doc
            );
        }

        let legacy_mixed = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&bounded),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        assert!(legacy_mixed.code_phase().is_none());
        assert_eq!(
            legacy_mixed.skip_reason,
            Some(MIXED_SCOPE_UNENFORCEABLE_CODE)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn coding_and_legacy_v1_keep_compatibility_while_general_blocks_legacy_v1() {
        let dir = std::env::temp_dir().join(format!("af-imp-coding-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let coding = sample_project("p-code", &dir, ProjectMode::Coding, true, None);
        let legacy_coding = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        assert_eq!(legacy_coding.scope, ImprovementScope::Coding);
        let code = legacy_coding.code_phase().expect("code phase");
        assert!(!code.strip_ci_env);
        assert!(code.allow_legacy_v1_skill);
        assert!(code.allow_git_paths);
        assert_eq!(code.tool_profile, ToolProfile::ReadOnlyExplorer);
        assert!(code.allows_readonly_mcp());

        let coding_notools = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding),
            base_tool_profile: ToolProfile::NoTools,
            is_legacy_v1_pin: false,
        });
        assert!(
            !coding_notools
                .code_phase()
                .expect("code phase")
                .allows_readonly_mcp()
        );

        let coding_no_git = sample_project("p-code-nogit", &dir, ProjectMode::Coding, false, None);
        let skipped = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding_no_git),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        assert!(skipped.code_phase().is_none());
        assert_eq!(skipped.skip_reason, Some(GIT_UNAVAILABLE_CODE));
        assert_eq!(skipped.notice, Some(GIT_UNAVAILABLE_SKIP_NOTICE));

        let general = sample_project("p-gen", &dir, ProjectMode::General, false, None);
        let legacy_general = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&general),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        let doc = legacy_general.active_phase(Some(ImprovementPhase::Code));
        assert_eq!(doc.phase, ImprovementPhase::Doc);
        assert!(!doc.allow_legacy_v1_skill);
        assert_eq!(doc.tool_profile, ToolProfile::NoTools);
        assert!(doc.strip_ci_env);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn projectless_plan_returns_safe_notice_without_coding_tools() {
        let plan = resolve_improvement_plan(ImprovementPlanInput {
            project: None,
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        assert_eq!(plan.scope, ImprovementScope::Projectless);
        assert!(plan.code_phase().is_none());
        assert_eq!(plan.notice, Some(PROJECTLESS_SELECT_NOTICE));
        let phase = plan.active_phase(Some(ImprovementPhase::Code));
        assert_eq!(phase.phase, ImprovementPhase::ProjectlessNotice);
        assert_eq!(phase.tool_profile, ToolProfile::NoTools);
        assert_eq!(phase.write_mode, BotWriteMode::ReadOnly);
        assert!(phase.strip_ci_env);
        assert!(!phase.allow_git_paths);
        assert!(!phase.allow_legacy_v1_skill);
        assert!(!phase.allows_readonly_mcp());
    }

    #[cfg(unix)]
    #[test]
    fn doc_phase_blocks_symlink_resolving_to_dot_git() {
        let dir = std::env::temp_dir().join(format!("af-imp-git-sym-{}", uuid::Uuid::new_v4()));
        let git_dir = dir.join(".git");
        let docs_dir = dir.join("docs");
        let link_path = dir.join("sneaky-link");
        std::fs::create_dir_all(&git_dir).expect("git dir");
        std::fs::create_dir_all(&docs_dir).expect("docs dir");
        std::os::unix::fs::symlink(&git_dir, &link_path).expect("symlink to .git");

        let doc_phase = doc_phase_plan(Some("general_project"));
        let filtered = doc_phase.filter_readable_dirs_for_project(
            &dir,
            vec![docs_dir.clone(), link_path.clone(), git_dir.clone()],
        );
        assert_eq!(filtered, vec![docs_dir]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filter_non_git_dirs_drops_dot_git_entries() {
        let filtered = filter_non_git_dirs(vec![
            PathBuf::from("/tmp/proj/.git"),
            PathBuf::from("/tmp/proj/.git/objects"),
            PathBuf::from("/tmp/proj/docs"),
        ]);
        assert_eq!(filtered, vec![PathBuf::from("/tmp/proj/docs")]);
    }

    #[test]
    fn case_insensitive_and_strict_gardener_matching() {
        assert!(is_codebase_gardener_bot("CODEBASE-GARDENER-Weekly", None));
        assert!(is_codebase_gardener_bot(
            "custom-slug",
            Some("CODEBASE_GARDENER")
        ));
        assert!(is_strict_codebase_gardener_bot("Codebase_Gardener", None));
        assert!(is_strict_codebase_gardener_bot(
            "custom-name",
            Some("Codebase-Gardener")
        ));
        assert!(!is_strict_codebase_gardener_bot(
            "codebase-gardener-helper",
            None
        ));
        assert!(!is_strict_codebase_gardener_bot(
            "codebase-gardener",
            Some("writing-editor")
        ));
        assert!(is_codebase_gardener_skill_id("CODEBASE-GARDENER"));
        assert!(is_codebase_gardener_skill_label("Codebase-Gardener@2.0.0"));
        assert!(is_codebase_gardener_legacy_v1_label(
            "CODEBASE-GARDENER@1.0.0"
        ));
        assert!(!is_codebase_gardener_legacy_v1_label(
            "codebase-gardener@2.0.0"
        ));
    }

    #[test]
    fn multi_pin_version_evaluation_is_order_independent_and_fails_closed() {
        let v1_first = vec![
            "codebase-gardener@1.0.0".to_string(),
            "codebase-gardener@2.0.0".to_string(),
        ];
        let v2_first = vec![
            "CODEBASE-GARDENER@2.0.0".to_string(),
            "codebase-gardener@1.0.0".to_string(),
        ];
        let conflicting_non_v1 = vec![
            "codebase-gardener@2.0.0".to_string(),
            "codebase-gardener@2.1.0".to_string(),
        ];
        let dup_v2 = vec![
            "CODEBASE-GARDENER@2.0.0".to_string(),
            "codebase-gardener@2.0.0".to_string(),
        ];
        let r1 = evaluate_explicit_gardener_pins(&v1_first);
        let r2 = evaluate_explicit_gardener_pins(&v2_first);
        assert_eq!(r1, r2);
        assert!(r1.has_explicit_version);
        assert!(r1.saw_legacy_v1);
        assert!(r1.versions.len() > 1);
        let r_non_v1 = evaluate_explicit_gardener_pins(&conflicting_non_v1);
        assert!(!r_non_v1.saw_legacy_v1);
        assert!(r_non_v1.versions.len() > 1);
        assert_eq!(evaluate_explicit_gardener_pins(&dup_v2).versions.len(), 1);

        let installed_v2_v1 = vec![
            serde_json::json!({ "skillId": "codebase-gardener", "version": "2.0.0" }),
            serde_json::json!({ "skillId": "CODEBASE-GARDENER", "version": "1.0.0" }),
        ];
        let installed_v1_v2 = vec![
            serde_json::json!({ "skillId": "codebase-gardener", "version": "1.0.0" }),
            serde_json::json!({ "skillId": "codebase-gardener", "version": "2.0.0" }),
        ];
        let i1 = evaluate_installed_gardener_pins(&installed_v2_v1);
        let i2 = evaluate_installed_gardener_pins(&installed_v1_v2);
        assert!(i1.saw_legacy_v1);
        assert!(i1.versions.len() > 1);
        assert_eq!(i1, i2);
        let installed_v2_only =
            vec![serde_json::json!({ "skillId": "codebase-gardener", "version": "2.0.0" })];
        let i_v2 = evaluate_installed_gardener_pins(&installed_v2_only);
        assert!(!i_v2.saw_legacy_v1);
        assert_eq!(i_v2.versions.len(), 1);

        let dir = std::env::temp_dir().join(format!("af-imp-conflict-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let coding = sample_project("p-code", &dir, ProjectMode::Coding, true, None);
        let mut plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: true,
        });
        assert!(
            plan.blocked_error(true, Some(ImprovementPhase::Code))
                .is_none()
        );
        plan.has_conflicting_skill_pins = true;
        let err = plan
            .blocked_error(true, Some(ImprovementPhase::Code))
            .expect("conflicting pins must fail closed in coding mode");
        assert_eq!(err.0, StatusCode::CONFLICT);
        assert_eq!(err.1, "conflicting_skill_pins");
        assert_eq!(err.1, CONFLICTING_SKILL_PINS_CODE);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn should_attach_readonly_mcp_blocks_notools_execution_even_for_readonly_code_phase() {
        let dir = std::env::temp_dir().join(format!("af-imp-ro-mcp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let coding = sample_project("p-code", &dir, ProjectMode::Coding, true, None);
        let plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding),
            base_tool_profile: ToolProfile::ReadOnlyExplorer,
            is_legacy_v1_pin: false,
        });
        let code_phase = plan.code_phase().expect("code phase");
        assert!(code_phase.allows_readonly_mcp());
        assert!(!should_attach_readonly_mcp(
            Some(code_phase),
            ToolProfile::NoTools
        ));
        assert!(should_attach_readonly_mcp(
            Some(code_phase),
            ToolProfile::ReadOnlyExplorer
        ));

        let notools_plan = resolve_improvement_plan(ImprovementPlanInput {
            project: Some(&coding),
            base_tool_profile: ToolProfile::NoTools,
            is_legacy_v1_pin: false,
        });
        let notools_code_phase = notools_plan.code_phase().expect("code phase");
        assert!(!notools_code_phase.allows_readonly_mcp());
        assert!(!should_attach_readonly_mcp(
            Some(notools_code_phase),
            ToolProfile::ReadOnlyExplorer
        ));

        let doc_phase = doc_phase_plan(Some("general_project"));
        assert!(!should_attach_readonly_mcp(
            Some(&doc_phase),
            ToolProfile::NoTools
        ));
        assert!(should_attach_readonly_mcp(None, ToolProfile::NoTools));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
