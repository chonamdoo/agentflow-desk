use serde::{Deserialize, Serialize};

use super::{Capabilities, ReadOnlySupport, SupportedProvider};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentFormat {
    MarkdownFrontmatter,
    Toml,
    None,
}

impl SubagentFormat {
    pub const fn extension(self) -> Option<&'static str> {
        match self {
            Self::MarkdownFrontmatter => Some("md"),
            Self::Toml => Some("toml"),
            Self::None => None,
        }
    }
}

/// Native format of a provider's hook definition file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookFormat {
    SettingsHooksJson,
    NamedEventGroupsJson,
    ConfigToml,
}

/// Scope of a provider hook source relative to the user home or project root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookSourceScope {
    User,
    Project,
    Local,
}

impl HookSourceScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Project => "project",
            Self::Local => "local",
        }
    }
}

/// Relative path of a single hook definition file or a directory of `.json` hook files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookSourcePath {
    File(&'static str),
    JsonDir(&'static str),
}

impl HookSourcePath {
    pub const fn rel_path(self) -> &'static str {
        match self {
            Self::File(path) | Self::JsonDir(path) => path,
        }
    }
}

/// One hook source declared by a provider adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HookSourceSpec {
    pub scope: HookSourceScope,
    pub path: HookSourcePath,
    pub format: HookFormat,
}

/// Hook sources a provider reads from disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HookSpec {
    pub sources: &'static [HookSourceSpec],
}

impl HookSpec {
    pub const NONE: Self = Self { sources: &[] };
}

/// Where a provider records that the user switched one of its skills off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillOverrideStore {
    SettingsJson,
    ConfigToml,
}

/// The skill folder a provider reads inside a project and how it switches skills off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillSpec {
    pub user_dir: Option<&'static str>,
    pub extra_user_dirs: &'static [&'static str],
    pub project_dir: Option<&'static str>,
    pub user_command_dirs: &'static [&'static str],
    pub project_command_dirs: &'static [&'static str],
    pub subagent_dir: Option<&'static str>,
    pub subagent_format: SubagentFormat,
    pub override_store: Option<SkillOverrideStore>,
}

impl SkillSpec {
    pub fn user_skill_dirs(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.user_dir
            .into_iter()
            .chain(self.extra_user_dirs.iter().copied())
    }

    pub fn reads_user_skill_dir(&self, dir: &str) -> bool {
        self.user_skill_dirs().any(|known| known == dir)
    }

    pub fn reads_user_command_dir(&self, dir: &str) -> bool {
        self.user_command_dirs.contains(&dir)
    }

    pub fn reads_project_command_dir(&self, dir: &str) -> bool {
        self.project_command_dirs.contains(&dir)
    }
}

pub fn capabilities_of(raw: &str) -> Option<&'static Capabilities> {
    SupportedProvider::from_id(raw)
        .ok()
        .map(|provider| &provider.descriptor().capabilities)
}

pub fn asks_interactive_questions(raw: &str) -> bool {
    capabilities_of(raw).is_some_and(|capabilities| capabilities.interactive_question)
        && super::question_mcp::available(raw)
}

pub fn supports_subagent_stop(raw: &str) -> bool {
    capabilities_of(raw).is_some_and(|capabilities| capabilities.subagent_stop)
}

pub const UNSHIP_TRIGGER: &str = "Remove UNSHIP_TRIGGER, is_acp_visual_text_validation_disabled(), the AcpEvents branch inside supports_horizontal_visual_decision() (keeping the function itself), the wrapper functions in bot_chat_runner/visual_decision.rs (is_acp_text_validation_disabled, supports_horizontal), acp_class_b_off in DecisionFormat::for_output, acp_off in visual_decision_model_guidance_for, and the TurnOutput::AcpEvents branch in DecisionFormat::for_output/configure once every ACP provider enforces JSON Schema structured output natively on session/prompt (ADR-0002 §2.3). After removal, bind the native ACP schema parameter directly.";

pub fn is_acp_visual_text_validation_disabled() -> bool {
    crate::mcp_schema_compat::is_class_b_disabled()
}

pub fn supports_horizontal_visual_decision(provider: SupportedProvider, model: &str) -> bool {
    let desc = provider.descriptor();
    if !desc.capabilities.images || !desc.models.visual_decision.supports(model) {
        return false;
    }
    match desc.turn.output {
        super::TurnOutput::Stream(_) => true,
        super::TurnOutput::AcpEvents => !is_acp_visual_text_validation_disabled(),
    }
}

pub fn supports_boxing_visual_decision(provider: SupportedProvider, model: &str) -> bool {
    provider.supports_boxing_decision(model)
}

pub fn visual_decision_model_guidance_for(
    data_dir: Option<&std::path::Path>,
    boxing: bool,
    excluded: Option<SupportedProvider>,
) -> String {
    let acp_off = is_acp_visual_text_validation_disabled();
    let names: Vec<&str> = SupportedProvider::ALL
        .into_iter()
        .filter(|provider| Some(*provider) != excluded)
        .filter(|provider| super::read_only_supported(data_dir, *provider))
        .filter_map(|provider| {
            let desc = provider.descriptor();
            if !desc.capabilities.images {
                return None;
            }
            let supported = if boxing {
                desc.models.boxing_decision != super::VisualDecisionSupport::Unsupported
            } else {
                desc.models.visual_decision != super::VisualDecisionSupport::Unsupported
                    && (matches!(desc.turn.output, super::TurnOutput::Stream(_)) || !acp_off)
            };
            supported.then_some(desc.display_name)
        })
        .collect();
    if names.is_empty() {
        "그림을 볼 수 있는 다른 모델을 선택해 주세요.".to_string()
    } else {
        format!(
            "그림을 볼 수 있는 모델({})을 선택해 주세요.",
            names.join(", ")
        )
    }
}

pub const SHARED_PROJECT_SKILLS_DIR: &str = ".agent-flow/skills";

pub fn reads_project_skill_dir(raw: &str, dir: &str) -> bool {
    SupportedProvider::from_id(raw)
        .is_ok_and(|provider| provider.descriptor().skills.project_dir == Some(dir))
}

pub fn reads_user_skill_dir(raw: &str, dir: &str) -> bool {
    SupportedProvider::from_id(raw)
        .is_ok_and(|provider| provider.descriptor().skills.reads_user_skill_dir(dir))
}

pub fn project_skill_dirs() -> Vec<(&'static str, &'static str)> {
    let mut dirs: Vec<(&'static str, &'static str)> = Vec::new();
    for provider in SupportedProvider::ALL {
        if let Some(dir) = provider.descriptor().skills.project_dir
            && dirs.iter().all(|(known, _)| *known != dir)
        {
            dirs.push((dir, provider.id()));
        }
    }
    dirs
}

pub fn sole_reader_of_project_skill_dir(dir: &str) -> Option<&'static str> {
    let mut readers = SupportedProvider::ALL
        .into_iter()
        .filter(|provider| provider.descriptor().skills.project_dir == Some(dir));
    let first = readers.next()?;
    readers.next().is_none().then(|| first.id())
}

pub fn user_skill_dirs() -> Vec<(&'static str, &'static str)> {
    let mut dirs: Vec<(&'static str, &'static str)> = Vec::new();
    for provider in SupportedProvider::ALL {
        for dir in provider.descriptor().skills.user_skill_dirs() {
            if dirs.iter().all(|(known, _)| *known != dir) {
                dirs.push((dir, provider.id()));
            }
        }
    }
    dirs
}

pub fn sole_reader_of_user_skill_dir(dir: &str) -> Option<&'static str> {
    let mut readers = SupportedProvider::ALL
        .into_iter()
        .filter(|provider| provider.descriptor().skills.reads_user_skill_dir(dir));
    let first = readers.next()?;
    readers.next().is_none().then(|| first.id())
}

pub fn user_command_dirs() -> Vec<(&'static str, &'static str)> {
    let mut dirs: Vec<(&'static str, &'static str)> = Vec::new();
    for provider in SupportedProvider::ALL {
        for &dir in provider.descriptor().skills.user_command_dirs {
            if dirs.iter().all(|(known, _)| *known != dir) {
                dirs.push((dir, provider.id()));
            }
        }
    }
    dirs
}

pub fn sole_reader_of_user_command_dir(dir: &str) -> Option<&'static str> {
    let mut readers = SupportedProvider::ALL
        .into_iter()
        .filter(|provider| provider.descriptor().skills.reads_user_command_dir(dir));
    let first = readers.next()?;
    readers.next().is_none().then(|| first.id())
}

pub fn project_command_dirs() -> Vec<(&'static str, &'static str)> {
    let mut dirs: Vec<(&'static str, &'static str)> = Vec::new();
    for provider in SupportedProvider::ALL {
        for &dir in provider.descriptor().skills.project_command_dirs {
            if dirs.iter().all(|(known, _)| *known != dir) {
                dirs.push((dir, provider.id()));
            }
        }
    }
    dirs
}

pub fn sole_reader_of_project_command_dir(dir: &str) -> Option<&'static str> {
    let mut readers = SupportedProvider::ALL
        .into_iter()
        .filter(|provider| provider.descriptor().skills.reads_project_command_dir(dir));
    let first = readers.next()?;
    readers.next().is_none().then(|| first.id())
}

pub fn read_only_refusal(reason: &str) -> String {
    let names: Vec<&str> = SupportedProvider::ALL
        .into_iter()
        .map(SupportedProvider::descriptor)
        .filter(|descriptor| descriptor.capabilities.read_only == ReadOnlySupport::Native)
        .map(|descriptor| descriptor.display_name)
        .collect();
    format!("{reason} Select {} instead.", names.join(" or "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::StreamDialect;

    #[test]
    fn feature_checks_follow_the_declared_flags_for_every_provider_and_a_new_one() {
        for provider in SupportedProvider::ALL {
            let descriptor = provider.descriptor();
            let capabilities = descriptor.capabilities;
            assert_eq!(
                supports_subagent_stop(provider.id()),
                capabilities.subagent_stop,
                "{}",
                provider.id()
            );
            assert_eq!(
                descriptor.skills.override_store.is_some(),
                capabilities.skill_switches,
                "{}",
                provider.id()
            );
            assert_eq!(
                !descriptor.hooks.sources.is_empty(),
                capabilities.hooks,
                "{}",
                provider.id()
            );
            if capabilities.subagent_stop {
                assert!(
                    capabilities.subagents && descriptor.team.records.is_some(),
                    "{}",
                    provider.id()
                );
            }
            if capabilities.isolated_history {
                assert!(capabilities.history_hide && capabilities.supports_session_continuation);
            } else if capabilities.history_hide {
                assert_eq!(
                    provider.stream_dialect(),
                    Some(StreamDialect::CodexJsonl),
                    "{} needs its own history listing",
                    provider.id()
                );
            }
            if let Some(dir) = descriptor.skills.project_dir {
                assert!(reads_project_skill_dir(provider.id(), dir));
            }
            for dir in descriptor.skills.user_skill_dirs() {
                assert!(descriptor.skills.reads_user_skill_dir(dir));
                assert_eq!(
                    user_skill_dirs()
                        .iter()
                        .filter(|(known, _)| *known == dir)
                        .count(),
                    1,
                    "{dir}"
                );
            }
            for &dir in descriptor.skills.user_command_dirs {
                assert!(descriptor.skills.reads_user_command_dir(dir));
                assert_eq!(
                    user_command_dirs()
                        .iter()
                        .filter(|(known, _)| *known == dir)
                        .count(),
                    1,
                    "{dir}"
                );
            }
            for &dir in descriptor.skills.project_command_dirs {
                assert!(descriptor.skills.reads_project_command_dir(dir));
                assert_eq!(
                    project_command_dirs()
                        .iter()
                        .filter(|(known, _)| *known == dir)
                        .count(),
                    1,
                    "{dir}"
                );
            }
        }
        assert_eq!(sole_reader_of_user_skill_dir(".agents/skills"), None);
        assert_eq!(
            sole_reader_of_user_skill_dir(".claude/skills"),
            Some("claude")
        );
        assert_eq!(
            sole_reader_of_user_skill_dir(".codex/skills"),
            Some("codex")
        );
        assert_eq!(
            sole_reader_of_user_skill_dir(".gemini/antigravity-cli/skills"),
            Some("agy")
        );
        assert_eq!(
            sole_reader_of_user_skill_dir(".gemini/config/skills"),
            Some("agy")
        );
        assert_eq!(
            sole_reader_of_user_command_dir(".claude/commands"),
            Some("claude")
        );
        assert_eq!(
            sole_reader_of_project_command_dir(".claude/commands"),
            Some("claude")
        );
        for provider in SupportedProvider::ALL {
            let descriptor = provider.descriptor();
            assert_eq!(
                asks_interactive_questions(provider.id()),
                descriptor.capabilities.interactive_question
            );
            if let Some(dir) = descriptor.skills.project_dir {
                assert_eq!(
                    project_skill_dirs()
                        .iter()
                        .filter(|(known, _)| *known == dir)
                        .count(),
                    1,
                    "{dir}"
                );
            }
        }
        assert!(capabilities_of("newcli").is_none());
        assert!(!supports_subagent_stop("newcli"));
        assert!(!reads_project_skill_dir("newcli", ".agents/skills"));
        assert_eq!(sole_reader_of_project_skill_dir(".agents/skills"), None);
        assert_eq!(
            sole_reader_of_project_skill_dir(".claude/skills"),
            Some("claude")
        );
        assert!(reads_project_skill_dir("antigravity", ".agents/skills"));
    }

    #[test]
    fn a_read_only_refusal_names_the_providers_that_enforce_it() {
        let message = read_only_refusal("No lock.");
        assert!(
            message.starts_with("No lock. Select Claude or Codex"),
            "{message}"
        );
        assert!(message.ends_with(" instead."), "{message}");
        assert!(!message.contains("Antigravity"), "{message}");
    }
}
