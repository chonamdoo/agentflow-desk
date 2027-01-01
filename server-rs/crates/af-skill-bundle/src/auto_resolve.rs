use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::SkillBundleError;
use crate::lock::is_lower_hex;
use crate::registry::{ReviewedRelease, reviewed_releases};
use crate::skill_md::is_valid_skill_name;
use crate::store::SKILL_MD;
use crate::tree::sha256_lower_hex;

/// Default maximum number of auto-resolved skills returned per query.
pub const DEFAULT_MAX_AUTO_SKILLS: usize = 6;
/// Hard upper bound for `max_skills` to keep prompts and responses bounded.
pub const MAX_AUTO_SKILLS_LIMIT: usize = 20;
/// Default byte budget for combined `instructions_md` bodies in auto-resolution.
pub const DEFAULT_AUTO_SKILLS_BYTE_BUDGET: usize = 64 * 1024;
/// Embedded read-only baseline skill unconditionally injected for coding and code-review turns.
pub const MANDATORY_CODING_PRINCIPLES_SKILL_ID: &str = "coding-and-review-principles";

/// Returns true when `skill_id` is mandatory for `task_kind` and must occupy priority slot 0.
pub fn is_mandatory_skill_for_task(skill_id: &str, task_kind: AutoSkillTaskKind) -> bool {
    skill_id == MANDATORY_CODING_PRINCIPLES_SKILL_ID
        && matches!(
            task_kind,
            AutoSkillTaskKind::Coding | AutoSkillTaskKind::CodeReview
        )
}

const MAX_SCAN_DEPTH: usize = 4;
const MAX_DIRS_VISITED: usize = 256;
const MAX_ENTRIES_PER_DIR: usize = 256;
const MAX_MANIFEST_READ_BYTES: u64 = 64 * 1024;
const MAX_QUERY_SCORE_BONUS: u32 = 140;
const EXACT_ID_QUERY_SCORE_BONUS: u32 = 160;

const QUERY_STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "from", "this", "that", "into", "onto", "over", "under", "about",
    "after", "before", "when", "where", "what", "which", "how", "why", "who", "all", "any", "are",
    "was", "were", "has", "have", "had", "not", "but", "can", "will", "should", "must", "use",
    "using", "used", "add", "fix", "make", "run", "get", "set", "new", "update", "change", "edit",
    "code", "file", "files", "project", "please", "help",
];

const SHORT_DOMAIN_TOKENS: &[&str] = &[
    "go", "py", "ts", "js", "rn", "kt", "qa", "ui", "di", "ci", "pr", "io", "db",
];

const SKIPPED_DIR_NAMES: &[&str] = &[
    "node_modules",
    "target",
    "build",
    "dist",
    "out",
    "venv",
    "__pycache__",
    "Pods",
    "DerivedData",
    "vendor",
    "coverage",
    "tmp",
    "temp",
];

/// Concrete technology stack detected from workspace manifests or supplied by a caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceStack {
    Rust,
    Kotlin,
    Android,
    Compose,
    Gradle,
    SpringBoot,
    Ktor,
    ReactNative,
    Expo,
    ReactWeb,
    NextJs,
    TypeScript,
    Swift,
    Ios,
    Python,
    Flutter,
    Dart,
    Aws,
    Tailwind,
    TanstackQuery,
    Zod,
    Storybook,
}

impl WorkspaceStack {
    /// Canonical lowercase snake_case identifier for this stack.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Kotlin => "kotlin",
            Self::Android => "android",
            Self::Compose => "compose",
            Self::Gradle => "gradle",
            Self::SpringBoot => "spring_boot",
            Self::Ktor => "ktor",
            Self::ReactNative => "react_native",
            Self::Expo => "expo",
            Self::ReactWeb => "react_web",
            Self::NextJs => "next_js",
            Self::TypeScript => "typescript",
            Self::Swift => "swift",
            Self::Ios => "ios",
            Self::Python => "python",
            Self::Flutter => "flutter",
            Self::Dart => "dart",
            Self::Aws => "aws",
            Self::Tailwind => "tailwind",
            Self::TanstackQuery => "tanstack_query",
            Self::Zod => "zod",
            Self::Storybook => "storybook",
        }
    }

    /// Parses a stack identifier or common alias (case-insensitive).
    pub fn parse_loose(raw: &str) -> Option<Self> {
        let normalized = raw.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        match normalized.as_str() {
            "rust" | "cargo" => Some(Self::Rust),
            "kotlin" | "kt" | "jvm" => Some(Self::Kotlin),
            "android" => Some(Self::Android),
            "compose" | "jetpack_compose" => Some(Self::Compose),
            "gradle" => Some(Self::Gradle),
            "spring_boot" | "springboot" | "spring" => Some(Self::SpringBoot),
            "ktor" => Some(Self::Ktor),
            "react_native" | "reactnative" | "rn" => Some(Self::ReactNative),
            "expo" => Some(Self::Expo),
            "react_web" | "reactweb" | "react" => Some(Self::ReactWeb),
            "next_js" | "nextjs" | "next" => Some(Self::NextJs),
            "typescript" | "ts" => Some(Self::TypeScript),
            "swift" | "swiftui" => Some(Self::Swift),
            "ios" | "uikit" => Some(Self::Ios),
            "python" | "py" | "fastapi" | "django" | "flask" => Some(Self::Python),
            "flutter" => Some(Self::Flutter),
            "dart" => Some(Self::Dart),
            "aws" | "terraform" | "cdk" | "iam" => Some(Self::Aws),
            "tailwind" | "tailwindcss" => Some(Self::Tailwind),
            "tanstack_query" | "react_query" => Some(Self::TanstackQuery),
            "zod" => Some(Self::Zod),
            "storybook" => Some(Self::Storybook),
            _ => None,
        }
    }
}

/// Workflow task kind governing automatic skill selection priorities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoSkillTaskKind {
    #[default]
    Coding,
    CodeReview,
    General,
}

impl AutoSkillTaskKind {
    /// Canonical lowercase snake_case identifier for this task kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Coding => "coding",
            Self::CodeReview => "code_review",
            Self::General => "general",
        }
    }

    /// Parses `"coding"`, `"code_review"` (or `"code-review"` / `"review"`), or `"general"`.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "coding" | "code" | "implement" => Some(Self::Coding),
            "code_review" | "code-review" | "review" => Some(Self::CodeReview),
            "general" => Some(Self::General),
            _ => None,
        }
    }
}

/// Input skill descriptor scored by the shared auto-resolution engine.
#[derive(Debug, Clone)]
pub struct SkillCandidate<'a> {
    pub id: &'a str,
    pub version: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    pub sha256: &'a str,
    pub instructions_md: &'a str,
    pub body_bytes: usize,
}

/// One ranked skill returned by automatic stack-aware resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedAutoSkill {
    pub id: String,
    pub version: String,
    pub name: String,
    pub description: String,
    pub sha256: String,
    pub score: u32,
    pub reasons: Vec<String>,
    pub matched_stacks: Vec<WorkspaceStack>,
    pub body_bytes: usize,
    pub instructions_md: String,
}

impl ResolvedAutoSkill {
    /// Returns the immutable pin identifier formatted as `<slug>@sha256:<hex>`.
    pub fn pinned_ref(&self) -> String {
        if self.sha256.starts_with("sha256:") {
            format!("{}@{}", self.id, self.sha256)
        } else {
            format!("{}@sha256:{}", self.id, self.sha256)
        }
    }
}

/// Complete offline resolution output including detected stacks, ranked skills, and budget usage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSkillResolution {
    pub task_kind: AutoSkillTaskKind,
    pub detected_stacks: Vec<WorkspaceStack>,
    pub skills: Vec<ResolvedAutoSkill>,
    pub total_body_bytes: usize,
    pub byte_budget: usize,
    pub truncated_by_budget: bool,
}

struct SkillAffinity {
    id: &'static str,
    stacks: &'static [WorkspaceStack],
    primary_for: &'static [WorkspaceStack],
    coding_core: bool,
    review_core: bool,
    review_boost: bool,
    niche: bool,
    skip_slug_segment_matching: bool,
    query_primary: bool,
    keywords: &'static [&'static str],
}

const AFFINITIES: &[SkillAffinity] = &[
    SkillAffinity {
        id: MANDATORY_CODING_PRINCIPLES_SKILL_ID,
        stacks: &[],
        primary_for: &[],
        coding_core: true,
        review_core: true,
        review_boost: true,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &[
            "principles",
            "checklist",
            "srp",
            "dry",
            "slap",
            "fail-fast",
            "guard-clauses",
            "no-comments",
            "layout-verification",
        ],
    },
    SkillAffinity {
        id: "code-review",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: true,
        review_boost: true,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["review", "pr", "diff", "audit", "branch", "standards"],
    },
    SkillAffinity {
        id: "clean-architecture-core",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: true,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &[
            "clean",
            "architecture",
            "layer",
            "usecase",
            "repository",
            "di",
        ],
    },
    SkillAffinity {
        id: "codebase-design",
        stacks: &[WorkspaceStack::Rust],
        primary_for: &[WorkspaceStack::Rust],
        coding_core: false,
        review_core: false,
        review_boost: true,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["design", "module", "interface", "boundary", "seam", "rust"],
    },
    SkillAffinity {
        id: "security-audit",
        stacks: &[WorkspaceStack::Aws, WorkspaceStack::Rust],
        primary_for: &[WorkspaceStack::Aws],
        coding_core: false,
        review_core: false,
        review_boost: true,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &[
            "security",
            "vulnerability",
            "auth",
            "iam",
            "secret",
            "token",
            "audit",
            "aws",
            "terraform",
            "cdk",
        ],
    },
    SkillAffinity {
        id: "backend-api-contract",
        stacks: &[
            WorkspaceStack::Rust,
            WorkspaceStack::Python,
            WorkspaceStack::SpringBoot,
            WorkspaceStack::Ktor,
            WorkspaceStack::Aws,
        ],
        primary_for: &[WorkspaceStack::Aws],
        coding_core: false,
        review_core: false,
        review_boost: true,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &[
            "api", "http", "rest", "backend", "contract", "endpoint", "server",
        ],
    },
    SkillAffinity {
        id: "diagnosing-bugs",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &[
            "bug",
            "debug",
            "crash",
            "hang",
            "flaky",
            "regression",
            "performance",
        ],
    },
    SkillAffinity {
        id: "android-clean-architecture",
        stacks: &[
            WorkspaceStack::Android,
            WorkspaceStack::Kotlin,
            WorkspaceStack::Compose,
            WorkspaceStack::Gradle,
        ],
        primary_for: &[WorkspaceStack::Android, WorkspaceStack::Compose],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["android", "kotlin", "gradle", "hilt", "retrofit", "compose"],
    },
    SkillAffinity {
        id: "android-code-review",
        stacks: &[
            WorkspaceStack::Android,
            WorkspaceStack::Kotlin,
            WorkspaceStack::Compose,
            WorkspaceStack::Gradle,
        ],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: true,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["android", "kotlin", "compose", "review", "mvi", "state"],
    },
    SkillAffinity {
        id: "android-guides",
        stacks: &[
            WorkspaceStack::Android,
            WorkspaceStack::Kotlin,
            WorkspaceStack::Compose,
            WorkspaceStack::Gradle,
        ],
        primary_for: &[
            WorkspaceStack::Android,
            WorkspaceStack::Compose,
            WorkspaceStack::Gradle,
        ],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &[
            "android",
            "compose",
            "gradle",
            "coroutine",
            "flow",
            "mvi",
            "hilt",
        ],
    },
    SkillAffinity {
        id: "android-appshell-error-handling",
        stacks: &[
            WorkspaceStack::Android,
            WorkspaceStack::Kotlin,
            WorkspaceStack::Compose,
        ],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["android", "appshell", "error", "session", "compose"],
    },
    SkillAffinity {
        id: "android-clean-presentation-architecture",
        stacks: &[
            WorkspaceStack::Android,
            WorkspaceStack::Compose,
            WorkspaceStack::Kotlin,
        ],
        primary_for: &[WorkspaceStack::Compose],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &[
            "android",
            "compose",
            "viewmodel",
            "mvi",
            "presentation",
            "ui",
        ],
    },
    SkillAffinity {
        id: "android-debugging",
        stacks: &[WorkspaceStack::Android, WorkspaceStack::Kotlin],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["android", "crash", "anr", "debug", "flow", "coroutine"],
    },
    SkillAffinity {
        id: "android-module-creator",
        stacks: &[
            WorkspaceStack::Android,
            WorkspaceStack::Gradle,
            WorkspaceStack::Kotlin,
        ],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["android", "module", "gradle", "scaffold", "feature"],
    },
    SkillAffinity {
        id: "android-sdui-architecture",
        stacks: &[WorkspaceStack::Android, WorkspaceStack::Compose],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["sdui", "server-driven", "uinode", "android"],
    },
    SkillAffinity {
        id: "kotlin-backend-development-guide",
        stacks: &[
            WorkspaceStack::Kotlin,
            WorkspaceStack::SpringBoot,
            WorkspaceStack::Ktor,
            WorkspaceStack::Gradle,
        ],
        primary_for: &[
            WorkspaceStack::Kotlin,
            WorkspaceStack::SpringBoot,
            WorkspaceStack::Ktor,
        ],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["kotlin", "jvm", "backend", "coroutine", "server", "gradle"],
    },
    SkillAffinity {
        id: "kotlin-backend-hexagonal-architecture",
        stacks: &[
            WorkspaceStack::Kotlin,
            WorkspaceStack::SpringBoot,
            WorkspaceStack::Ktor,
        ],
        primary_for: &[WorkspaceStack::SpringBoot, WorkspaceStack::Ktor],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["kotlin", "hexagonal", "ports", "adapters", "spring", "ktor"],
    },
    SkillAffinity {
        id: "spring-boot-development-guide",
        stacks: &[
            WorkspaceStack::SpringBoot,
            WorkspaceStack::Kotlin,
            WorkspaceStack::Gradle,
        ],
        primary_for: &[WorkspaceStack::SpringBoot],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["spring", "springboot", "webflux", "mvc", "jpa", "kotlin"],
    },
    SkillAffinity {
        id: "ktor-development-guide",
        stacks: &[
            WorkspaceStack::Ktor,
            WorkspaceStack::Kotlin,
            WorkspaceStack::Gradle,
        ],
        primary_for: &[WorkspaceStack::Ktor],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["ktor", "kotlin", "routing", "plugin", "server"],
    },
    SkillAffinity {
        id: "react-native-development-guide",
        stacks: &[WorkspaceStack::ReactNative, WorkspaceStack::Expo],
        primary_for: &[WorkspaceStack::ReactNative, WorkspaceStack::Expo],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &[
            "react-native",
            "expo",
            "mobile",
            "navigation",
            "tsx",
            "native",
        ],
    },
    SkillAffinity {
        id: "react-native-clean-architecture",
        stacks: &[WorkspaceStack::ReactNative, WorkspaceStack::Expo],
        primary_for: &[WorkspaceStack::ReactNative, WorkspaceStack::Expo],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["react-native", "expo", "clean", "architecture"],
    },
    SkillAffinity {
        id: "react-native-feature-architecture",
        stacks: &[WorkspaceStack::ReactNative, WorkspaceStack::Expo],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["react-native", "expo", "feature", "route", "state"],
    },
    SkillAffinity {
        id: "react-native-clean-presentation-architecture",
        stacks: &[WorkspaceStack::ReactNative, WorkspaceStack::Expo],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["react-native", "presentation", "context", "di", "viewmodel"],
    },
    SkillAffinity {
        id: "react-native-app-shell-error-handling",
        stacks: &[WorkspaceStack::ReactNative, WorkspaceStack::Expo],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["react-native", "expo", "appshell", "error"],
    },
    SkillAffinity {
        id: "react-native-operational-adoption",
        stacks: &[WorkspaceStack::ReactNative, WorkspaceStack::Expo],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &[
            "hermes",
            "new-architecture",
            "fabric",
            "turbomodule",
            "upgrade",
            "rn",
        ],
    },
    SkillAffinity {
        id: "react-development-guide",
        stacks: &[WorkspaceStack::ReactWeb, WorkspaceStack::NextJs],
        primary_for: &[WorkspaceStack::ReactWeb, WorkspaceStack::NextJs],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["react", "nextjs", "tsx", "hooks", "component", "web"],
    },
    SkillAffinity {
        id: "typescript-development-guide",
        stacks: &[
            WorkspaceStack::TypeScript,
            WorkspaceStack::ReactWeb,
            WorkspaceStack::NextJs,
            WorkspaceStack::ReactNative,
        ],
        primary_for: &[WorkspaceStack::TypeScript],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["typescript", "ts", "tsx", "strict", "types", "narrowing"],
    },
    SkillAffinity {
        id: "react-clean-architecture",
        stacks: &[WorkspaceStack::ReactWeb, WorkspaceStack::NextJs],
        primary_for: &[WorkspaceStack::ReactWeb],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["react", "nextjs", "clean", "architecture", "monorepo"],
    },
    SkillAffinity {
        id: "react-clean-presentation-architecture",
        stacks: &[WorkspaceStack::ReactWeb, WorkspaceStack::NextJs],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["react", "presentation", "hooks", "context"],
    },
    SkillAffinity {
        id: "react-fsd-architecture",
        stacks: &[WorkspaceStack::ReactWeb, WorkspaceStack::NextJs],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["fsd", "feature-sliced", "widget", "entity", "react"],
    },
    SkillAffinity {
        id: "react-app-shell-error-handling",
        stacks: &[WorkspaceStack::ReactWeb, WorkspaceStack::NextJs],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["react", "appshell", "error", "boundary"],
    },
    SkillAffinity {
        id: "nextjs-api-routing",
        stacks: &[WorkspaceStack::NextJs],
        primary_for: &[WorkspaceStack::NextJs],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["nextjs", "api", "bff", "proxy", "rsc", "route"],
    },
    SkillAffinity {
        id: "nextjs-auth-session",
        stacks: &[WorkspaceStack::NextJs],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["nextjs", "auth", "session", "cookie", "login"],
    },
    SkillAffinity {
        id: "react-tailwind-v4",
        stacks: &[WorkspaceStack::Tailwind, WorkspaceStack::ReactWeb],
        primary_for: &[WorkspaceStack::Tailwind],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["tailwind", "css", "theme", "styling", "tokens"],
    },
    SkillAffinity {
        id: "react-tanstack-query",
        stacks: &[WorkspaceStack::TanstackQuery, WorkspaceStack::ReactWeb],
        primary_for: &[WorkspaceStack::TanstackQuery],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &[
            "tanstack",
            "react-query",
            "queryclient",
            "cache",
            "mutation",
        ],
    },
    SkillAffinity {
        id: "react-zod-validation",
        stacks: &[WorkspaceStack::Zod, WorkspaceStack::ReactWeb],
        primary_for: &[WorkspaceStack::Zod],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["zod", "schema", "validation", "form"],
    },
    SkillAffinity {
        id: "react-hook-form-zod",
        stacks: &[WorkspaceStack::Zod, WorkspaceStack::ReactWeb],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["react-hook-form", "rhf", "form", "zod"],
    },
    SkillAffinity {
        id: "react-tanstack-form",
        stacks: &[WorkspaceStack::ReactWeb],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["tanstack-form", "form", "validation"],
    },
    SkillAffinity {
        id: "react-storybook",
        stacks: &[WorkspaceStack::Storybook, WorkspaceStack::ReactWeb],
        primary_for: &[WorkspaceStack::Storybook],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["storybook", "stories", "visual"],
    },
    SkillAffinity {
        id: "react-runtime-i18n",
        stacks: &[WorkspaceStack::ReactWeb],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["i18n", "translation", "locale", "intl"],
    },
    SkillAffinity {
        id: "react-scroll-restoration",
        stacks: &[WorkspaceStack::ReactWeb],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["scroll", "virtualized", "infinite", "history"],
    },
    SkillAffinity {
        id: "react-web-seo",
        stacks: &[WorkspaceStack::ReactWeb, WorkspaceStack::NextJs],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["seo", "metadata", "canonical", "json-ld", "sitemap"],
    },
    SkillAffinity {
        id: "datadog-rum-sourcemaps",
        stacks: &[WorkspaceStack::ReactWeb],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["datadog", "rum", "sourcemap", "telemetry"],
    },
    SkillAffinity {
        id: "ga4-ecommerce-events",
        stacks: &[WorkspaceStack::ReactWeb],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["ga4", "gtag", "gtm", "analytics", "ecommerce"],
    },
    SkillAffinity {
        id: "ios-clean-architecture",
        stacks: &[WorkspaceStack::Swift, WorkspaceStack::Ios],
        primary_for: &[WorkspaceStack::Swift, WorkspaceStack::Ios],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["ios", "swift", "swiftui", "uikit", "swinject", "xcode"],
    },
    SkillAffinity {
        id: "ios-clean-presentation-architecture",
        stacks: &[WorkspaceStack::Swift, WorkspaceStack::Ios],
        primary_for: &[WorkspaceStack::Swift, WorkspaceStack::Ios],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &[
            "ios",
            "swift",
            "swiftui",
            "uikit",
            "viewmodel",
            "observable",
        ],
    },
    SkillAffinity {
        id: "ios-app-shell-error-handling",
        stacks: &[WorkspaceStack::Swift, WorkspaceStack::Ios],
        primary_for: &[WorkspaceStack::Ios],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["ios", "swift", "appshell", "error", "session"],
    },
    SkillAffinity {
        id: "python-development-guide",
        stacks: &[WorkspaceStack::Python],
        primary_for: &[WorkspaceStack::Python],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["python", "py", "asyncio", "pyproject", "typing"],
    },
    SkillAffinity {
        id: "python-api-clean-architecture",
        stacks: &[WorkspaceStack::Python],
        primary_for: &[WorkspaceStack::Python],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["python", "fastapi", "django", "flask", "api", "clean"],
    },
    SkillAffinity {
        id: "flutter-development-guide",
        stacks: &[WorkspaceStack::Flutter],
        primary_for: &[WorkspaceStack::Flutter],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["flutter", "widget", "layout", "dart", "routing"],
    },
    SkillAffinity {
        id: "dart-development-guide",
        stacks: &[WorkspaceStack::Dart, WorkspaceStack::Flutter],
        primary_for: &[WorkspaceStack::Dart, WorkspaceStack::Flutter],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["dart", "pubspec", "null-safety", "stream", "async"],
    },
    SkillAffinity {
        id: "flutter-clean-architecture",
        stacks: &[WorkspaceStack::Flutter],
        primary_for: &[WorkspaceStack::Flutter],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["flutter", "riverpod", "clean", "architecture"],
    },
    SkillAffinity {
        id: "flutter-clean-presentation-architecture",
        stacks: &[WorkspaceStack::Flutter],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: false,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["flutter", "presentation", "riverpod", "bloc", "state"],
    },
    SkillAffinity {
        id: "app-shell-error-contract",
        stacks: &[
            WorkspaceStack::Android,
            WorkspaceStack::Ios,
            WorkspaceStack::Flutter,
            WorkspaceStack::ReactNative,
            WorkspaceStack::ReactWeb,
        ],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["appshell", "error", "contract", "maintenance", "session"],
    },
    SkillAffinity {
        id: "webview-json-rpc-bridge",
        stacks: &[
            WorkspaceStack::Android,
            WorkspaceStack::Ios,
            WorkspaceStack::ReactWeb,
            WorkspaceStack::ReactNative,
        ],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["webview", "json-rpc", "bridge", "hybrid"],
    },
    SkillAffinity {
        id: "ddd-architecture",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["ddd", "aggregate", "entity", "bounded-context", "domain"],
    },
    SkillAffinity {
        id: "domain-modeling",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["glossary", "ubiquitous", "domain", "terminology"],
    },
    SkillAffinity {
        id: "llm-tool-development",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["llm", "mcp", "tool", "schema", "dispatcher"],
    },
    SkillAffinity {
        id: "qa",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["qa", "e2e", "smoke", "bug-bash"],
    },
    SkillAffinity {
        id: "a2ui-express",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: true,
        query_primary: true,
        keywords: &["a2ui"],
    },
    SkillAffinity {
        id: "project-review",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: true,
        query_primary: true,
        keywords: &["review_outcomes", "review_candidates"],
    },
    SkillAffinity {
        id: "qa-summary",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["qa-summary", "verdict", "qa_request"],
    },
    SkillAffinity {
        id: "plan-reviewer",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["plan", "spec", "milestone", "review"],
    },
    SkillAffinity {
        id: "grilling",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["grill", "interview", "stress-test", "design-tree"],
    },
    SkillAffinity {
        id: "to-prd",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["prd", "requirements", "product"],
    },
    SkillAffinity {
        id: "product-brief",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["brief", "product", "pitch"],
    },
    SkillAffinity {
        id: "push-watch",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["push", "pr", "ci", "merge", "watch"],
    },
    SkillAffinity {
        id: "resolving-merge-conflicts",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["merge", "rebase", "conflict", "git"],
    },
    SkillAffinity {
        id: "agents-md-improver",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["agents.md", "memory", "instructions"],
    },
    SkillAffinity {
        id: "agent-flow-concise-output",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["concise", "summary", "commit", "korean"],
    },
    SkillAffinity {
        id: "edit-manuscript",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: true,
        query_primary: true,
        keywords: &["manuscript", "memoir", "essay", "fiction", "essays"],
    },
    SkillAffinity {
        id: "write-for-work",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: false,
        query_primary: false,
        keywords: &["prose", "writing", "docs", "memo", "copy"],
    },
    SkillAffinity {
        id: "database-design",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: true,
        query_primary: true,
        keywords: &[
            "database",
            "db",
            "db-schema",
            "schema-design",
            "sql",
            "nosql",
            "postgres",
            "postgresql",
            "mysql",
            "innodb",
            "sqlite",
            "mongodb",
            "redis",
            "valkey",
            "dynamodb",
            "cassandra",
            "scylladb",
            "mvcc",
            "vacuum",
            "deadlock",
            "normalization",
            "denormalization",
            "erd",
            "rls",
            "sharding",
            "outbox",
            "cdc",
            "keyset",
            "ddl",
            "oltp",
            "olap",
            "pitr",
            "acid",
            "db-index",
            "db-cache",
            "db-migration",
            "db-lock",
            "db-transaction",
            "query-plan",
            "isolation-level",
            "cursor-pagination",
        ],
    },
    SkillAffinity {
        id: "multi-platform-ui-design",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: true,
        query_primary: false,
        keywords: &[
            "ui-design",
            "design-system",
            "design-tokens",
            "jetpack-compose",
            "swiftui",
            "material3",
            "dtcg",
            "mockup",
            "wireframe",
            "wcag",
            "a11y",
            "hig",
            "dark-mode",
            "typography",
        ],
    },
    SkillAffinity {
        id: "app-qa",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: true,
        query_primary: true,
        keywords: &[
            "app-qa",
            "qa",
            "browser",
            "emulator",
            "simulator",
            "avd",
            "udid",
            "hierarchy",
            "element-action",
            "framestats",
            "viewport",
            "diagnostics",
            "occlusion",
            "screenshot",
        ],
    },
    SkillAffinity {
        id: "control-desk",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: true,
        query_primary: true,
        keywords: &[
            "control-desk",
            "desk-doctor",
            "feature-map",
            "af-feature-map-check",
            "user-pov",
            "gpui-id",
            "ios-id",
            "android-tag",
            "boot-hold",
            "drivable",
            "desk-gpui",
            "agentflow-desk",
            "estop",
        ],
    },
    SkillAffinity {
        id: "deep-research",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: true,
        query_primary: true,
        keywords: &[
            "deep-research",
            "research",
            "survey",
            "synthesis",
            "synthesize",
            "subagents",
            "multi-agent",
            "comparison",
            "investigate",
            "investigation",
            "citations",
        ],
    },
    SkillAffinity {
        id: "oncall-repro",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: true,
        query_primary: true,
        keywords: &[
            "oncall-repro",
            "oncall",
            "repro",
            "repro-plan",
            "reproduce",
            "reproduction",
            "incident",
            "outage",
            "regression",
            "sandbox-repro",
            "verifiedscope",
        ],
    },
    SkillAffinity {
        id: "codebase-gardener",
        stacks: &[],
        primary_for: &[],
        coding_core: false,
        review_core: false,
        review_boost: false,
        niche: true,
        skip_slug_segment_matching: true,
        query_primary: true,
        keywords: &[
            "codebase-gardener",
            "gardener",
            "gardening",
            "project-improvement",
            "improvement-scope",
            "theo-10",
        ],
    },
];

/// Returns all skill IDs registered in the static stack-affinity table.
pub fn affinity_skill_ids() -> Vec<&'static str> {
    AFFINITIES.iter().map(|entry| entry.id).collect()
}

fn find_affinity(id: &str) -> Option<&'static SkillAffinity> {
    AFFINITIES.iter().find(|entry| entry.id == id)
}

fn should_skip_dir_name(name: &str) -> bool {
    name.starts_with('.') || SKIPPED_DIR_NAMES.contains(&name)
}

fn read_bounded_utf8_file(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_MANIFEST_READ_BYTES {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_MANIFEST_READ_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_MANIFEST_READ_BYTES {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn inspect_package_json(path: &Path, stacks: &mut BTreeSet<WorkspaceStack>) {
    let Some(raw) = read_bounded_utf8_file(path) else {
        return;
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
        return;
    };
    let mut dep_names = BTreeSet::new();
    for section in ["dependencies", "devDependencies", "peerDependencies"] {
        if let Some(obj) = parsed.get(section).and_then(Value::as_object) {
            for key in obj.keys() {
                dep_names.insert(key.as_str());
            }
        }
    }
    let has_rn = dep_names.contains("react-native")
        || dep_names.contains("react-native-tvos")
        || dep_names.iter().any(|k| k.starts_with("expo"));
    let has_expo = dep_names.contains("expo") || dep_names.iter().any(|k| k.starts_with("expo-"));
    let has_next = dep_names.contains("next");
    let has_web_react = dep_names.contains("react-dom")
        || has_next
        || dep_names.contains("vite")
        || (dep_names.contains("react") && !has_rn);

    if has_rn {
        stacks.insert(WorkspaceStack::ReactNative);
    }
    if has_expo {
        stacks.insert(WorkspaceStack::Expo);
    }
    if has_next {
        stacks.insert(WorkspaceStack::NextJs);
        stacks.insert(WorkspaceStack::ReactWeb);
    } else if has_web_react {
        stacks.insert(WorkspaceStack::ReactWeb);
    }
    if dep_names.contains("typescript") || dep_names.contains("@types/node") {
        stacks.insert(WorkspaceStack::TypeScript);
    }
    if dep_names.contains("tailwindcss") || dep_names.contains("@tailwindcss/vite") {
        stacks.insert(WorkspaceStack::Tailwind);
    }
    if dep_names.contains("@tanstack/react-query") {
        stacks.insert(WorkspaceStack::TanstackQuery);
    }
    if dep_names.contains("zod") {
        stacks.insert(WorkspaceStack::Zod);
    }
    if dep_names.contains("storybook") || dep_names.iter().any(|k| k.starts_with("@storybook/")) {
        stacks.insert(WorkspaceStack::Storybook);
    }
}

fn inspect_gradle_manifest(path: &Path, is_kts: bool, stacks: &mut BTreeSet<WorkspaceStack>) {
    stacks.insert(WorkspaceStack::Gradle);
    if is_kts {
        stacks.insert(WorkspaceStack::Kotlin);
    }
    let Some(raw) = read_bounded_utf8_file(path) else {
        return;
    };
    let lower = raw.to_ascii_lowercase();
    if lower.contains("com.android.application")
        || lower.contains("com.android.library")
        || lower.contains("androidx.")
        || lower.contains("android {")
        || lower.contains("android{")
    {
        stacks.insert(WorkspaceStack::Android);
    }
    if lower.contains("androidx.compose")
        || lower.contains("kotlin.plugin.compose")
        || lower.contains("compose = true")
        || lower.contains("compose=true")
        || lower.contains("jetpack.compose")
    {
        stacks.insert(WorkspaceStack::Compose);
        stacks.insert(WorkspaceStack::Android);
    }
    if lower.contains("org.jetbrains.kotlin")
        || lower.contains("kotlin-android")
        || lower.contains("kotlin(\"")
        || lower.contains("kotlin.jvm")
    {
        stacks.insert(WorkspaceStack::Kotlin);
    }
    if lower.contains("org.springframework.boot") || lower.contains("spring-boot") {
        stacks.insert(WorkspaceStack::SpringBoot);
    }
    if lower.contains("io.ktor") {
        stacks.insert(WorkspaceStack::Ktor);
    }
}

fn inspect_pom_xml(path: &Path, stacks: &mut BTreeSet<WorkspaceStack>) {
    let Some(raw) = read_bounded_utf8_file(path) else {
        return;
    };
    let lower = raw.to_ascii_lowercase();
    if lower.contains("spring-boot") {
        stacks.insert(WorkspaceStack::SpringBoot);
    }
    if lower.contains("kotlin") {
        stacks.insert(WorkspaceStack::Kotlin);
    }
    if lower.contains("ktor") {
        stacks.insert(WorkspaceStack::Ktor);
    }
}

fn inspect_pubspec_yaml(path: &Path, stacks: &mut BTreeSet<WorkspaceStack>) {
    stacks.insert(WorkspaceStack::Dart);
    let Some(raw) = read_bounded_utf8_file(path) else {
        return;
    };
    let lower = raw.to_ascii_lowercase();
    if lower.contains("sdk: flutter") || lower.lines().any(|l| l.trim() == "flutter:") {
        stacks.insert(WorkspaceStack::Flutter);
    }
}

fn inspect_file_entry(path: &Path, file_name: &str, stacks: &mut BTreeSet<WorkspaceStack>) {
    match file_name {
        "Cargo.toml" => {
            stacks.insert(WorkspaceStack::Rust);
        }
        "package.json" => inspect_package_json(path, stacks),
        "tsconfig.json" => {
            stacks.insert(WorkspaceStack::TypeScript);
        }
        "next.config.js" | "next.config.mjs" | "next.config.ts" => {
            stacks.insert(WorkspaceStack::NextJs);
            stacks.insert(WorkspaceStack::ReactWeb);
        }
        "eas.json" => {
            stacks.insert(WorkspaceStack::Expo);
            stacks.insert(WorkspaceStack::ReactNative);
        }
        "build.gradle.kts" | "settings.gradle.kts" => inspect_gradle_manifest(path, true, stacks),
        "build.gradle" | "settings.gradle" => inspect_gradle_manifest(path, false, stacks),
        "gradle.properties" | "gradlew" => {
            stacks.insert(WorkspaceStack::Gradle);
        }
        "AndroidManifest.xml" => {
            stacks.insert(WorkspaceStack::Android);
        }
        "pom.xml" => inspect_pom_xml(path, stacks),
        "Package.swift" => {
            stacks.insert(WorkspaceStack::Swift);
        }
        "Podfile" | "Info.plist" => {
            stacks.insert(WorkspaceStack::Ios);
            stacks.insert(WorkspaceStack::Swift);
        }
        "pyproject.toml" | "requirements.txt" | "Pipfile" | "setup.py" => {
            stacks.insert(WorkspaceStack::Python);
        }
        "pubspec.yaml" => inspect_pubspec_yaml(path, stacks),
        "cdk.json" | "samconfig.toml" => {
            stacks.insert(WorkspaceStack::Aws);
        }
        other => {
            if other.ends_with(".kt") {
                stacks.insert(WorkspaceStack::Kotlin);
            } else if other.ends_with(".swift") {
                stacks.insert(WorkspaceStack::Swift);
            } else if other.ends_with(".py") {
                stacks.insert(WorkspaceStack::Python);
            } else if other.ends_with(".dart") {
                stacks.insert(WorkspaceStack::Dart);
            } else if other.ends_with(".tf") {
                stacks.insert(WorkspaceStack::Aws);
            }
        }
    }
}

/// Detects concrete technology stacks under `workspace_root` using bounded, symlink-safe manifest inspection without reading secrets or build/vendor trees.
pub fn detect_workspace_stacks(workspace_root: &Path) -> Vec<WorkspaceStack> {
    let Ok(root_meta) = fs::symlink_metadata(workspace_root) else {
        return Vec::new();
    };
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Vec::new();
    }

    let mut stacks = BTreeSet::new();
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((workspace_root.to_path_buf(), 0));
    let mut dirs_visited = 0usize;

    while let Some((dir, depth)) = queue.pop_front() {
        if dirs_visited >= MAX_DIRS_VISITED {
            break;
        }
        dirs_visited += 1;

        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = read_dir.flatten().map(|entry| entry.path()).collect();
        entries.sort();

        for path in entries.into_iter().take(MAX_ENTRIES_PER_DIR) {
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if meta.is_dir() {
                if name.ends_with(".xcodeproj") || name.ends_with(".xcworkspace") {
                    stacks.insert(WorkspaceStack::Ios);
                    stacks.insert(WorkspaceStack::Swift);
                    continue;
                }
                if depth < MAX_SCAN_DEPTH && !should_skip_dir_name(name) {
                    queue.push_back((path, depth + 1));
                }
            } else if meta.is_file() {
                inspect_file_entry(&path, name, &mut stacks);
            }
        }
    }

    stacks.into_iter().collect()
}

fn is_meaningful_query_token(token: &str) -> bool {
    if QUERY_STOPWORDS.contains(&token) {
        return false;
    }
    token.len() >= 3 || SHORT_DOMAIN_TOKENS.contains(&token)
}

fn is_qa_request_ending(rest: &str) -> bool {
    let mut ending = rest.strip_prefix(['을', '를', '도', '만']).unwrap_or(rest);
    while let Some(next) = ["좀", "한번", "다시"]
        .iter()
        .find_map(|adverb| ending.strip_prefix(adverb))
    {
        ending = next;
    }
    let imperative = ending.split(',').next().unwrap_or_default();
    let command = imperative
        .strip_prefix("진행")
        .or_else(|| imperative.strip_prefix("실행"))
        .unwrap_or(imperative);
    if matches!(imperative, "진행" | "실행")
        || [
            "해",
            "해줘",
            "해주세요",
            "해줄래",
            "해줄래요",
            "해봐",
            "해봐줘",
            "해보자",
            "해보세요",
            "해볼래",
            "해볼까",
            "해볼까요",
            "해줘요",
            "하자",
            "하세요",
            "부탁",
            "부탁해",
            "부탁해요",
            "부탁드립니다",
            "부탁드려요",
            "부탁합니다",
            "돌려",
            "돌려줘",
            "돌려주세요",
            "돌려봐",
        ]
        .contains(&command)
    {
        return true;
    }
    let Some(report) = ending
        .strip_suffix("줘")
        .or_else(|| ending.strip_suffix("주세요"))
    else {
        return false;
    };
    let Some(result) = ["하고", "해주고", "해보고", "해서"]
        .iter()
        .find_map(|prefix| report.strip_prefix(prefix))
    else {
        return false;
    };
    let result = result.trim_start_matches(',');
    let verb = ["결과를", "결과만", "결과"]
        .iter()
        .find_map(|prefix| result.strip_prefix(prefix));
    matches!(
        verb.unwrap_or(result),
        "알려" | "보고해" | "보여" | "정리해"
    ) || verb == Some("설명해")
}

fn korean_qa_request(sentence: &str) -> bool {
    if [
        "단위테스트로",
        "단위테스트만",
        "유닛테스트로",
        "유닛테스트만",
        "코드리뷰로",
        "코드리뷰만",
        "검증하지마",
        "검증하지말",
        "검증은제외",
        "테스트하지마",
        "테스트하지말",
        "테스트는제외",
        "검증법이뭐",
        "unit테스트로",
        "unit테스트만",
    ]
    .iter()
    .any(|phrase| sentence.contains(phrase))
    {
        return false;
    }
    ["검증", "테스트"].into_iter().any(|action| {
        sentence.match_indices(action).any(|(start, verb)| {
            let target = &sentence[..start];
            let rest = &sentence[start + verb.len()..];
            let target = ["으로만", "으로", "만", "을", "를"]
                .iter()
                .find_map(|suffix| target.strip_suffix(suffix))
                .unwrap_or(target);
            let non_behavior = match action {
                "테스트" => &["단위", "유닛", "unit"][..],
                _ => &["입력값", "입력", "스키마", "유효성"][..],
            };
            !non_behavior.iter().any(|prefix| target.ends_with(prefix))
                && !target.ends_with("왜")
                && !target.ends_with("어떻게")
                && is_qa_request_ending(rest)
        })
    })
}

pub fn requests_behavior_qa(query: &str) -> bool {
    let normalized = query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let text = normalized.trim_end_matches(['.', '!', '?']);
    let compact = text.replace(' ', "");
    if text.contains("do not verify")
        || compact.contains("번역해:")
        || compact.contains("번역해줘:")
    {
        return false;
    }
    matches!(compact.as_str(), "검증" | "행동검증" | "동작검증")
        || text.starts_with("verify behavior ")
        || text == "verify behavior"
        || text.contains("osmani-style verification")
        || compact.split(['.', '!', '?']).any(korean_qa_request)
}

fn tokenize_query(query: &str) -> Vec<String> {
    let mut tokens = BTreeSet::new();
    if requests_behavior_qa(query) {
        tokens.insert("qa".to_string());
    }
    for part in query.split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_' && c != '.') {
        let lower = part.trim().to_ascii_lowercase();
        if is_meaningful_query_token(&lower) {
            tokens.insert(lower.clone());
        }
        for sub in lower.split(['-', '_', '.']) {
            if is_meaningful_query_token(sub) {
                tokens.insert(sub.to_string());
            }
        }
        if !lower.is_ascii() {
            for ascii_sub in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
                if is_meaningful_query_token(ascii_sub) {
                    tokens.insert(ascii_sub.to_string());
                }
            }
        }
    }
    let lowered_full = query.to_ascii_lowercase();
    for (needle, mapped) in [
        ("리뷰", "review"),
        ("보안", "security"),
        ("버그", "debug"),
        ("오류", "error"),
        ("에러", "error"),
        ("문서", "prose"),
        ("에세이", "essay"),
        ("소설", "fiction"),
        ("회고록", "memoir"),
        ("퇴고", "manuscript"),
        ("원고를 다듬", "manuscript"),
        ("보고서 작성", "prose"),
        ("메일 초안", "prose"),
        ("아키텍처", "architecture"),
        ("컴포즈", "compose"),
        ("코틀린", "kotlin"),
        ("안드로이드", "android"),
        ("플러터", "flutter"),
        ("파이썬", "python"),
        ("러스트", "rust"),
        ("디자인 시스템", "design-system"),
        ("디자인 토큰", "design-tokens"),
        ("ui 디자인", "ui-design"),
        ("ux 디자인", "ui-design"),
        ("화면 디자인", "ui-design"),
        ("화면 설계", "ui-design"),
        ("목업", "mockup"),
        ("시안", "mockup"),
        ("와이어프레임", "wireframe"),
        ("스위프트ui", "swiftui"),
        ("다크모드", "dark-mode"),
        ("다크 모드", "dark-mode"),
        ("접근성", "wcag"),
        ("design system", "design-system"),
        ("design token", "design-tokens"),
        ("ui design", "ui-design"),
        ("ux design", "ui-design"),
        ("jetpack compose", "jetpack-compose"),
        ("material 3", "material3"),
        ("material3", "material3"),
        ("데이터베이스", "database"),
        ("디비", "db"),
        ("db 스키마", "db-schema"),
        ("디비 스키마", "db-schema"),
        ("데이터베이스 스키마", "db-schema"),
        ("테이블 스키마", "db-schema"),
        ("스키마 설계", "schema-design"),
        ("데이터 모델링", "schema-design"),
        ("테이블 설계", "schema-design"),
        ("db schema", "db-schema"),
        ("database schema", "db-schema"),
        ("schema design", "schema-design"),
        ("데드락", "deadlock"),
        ("교착", "deadlock"),
        ("정규화", "normalization"),
        ("반정규화", "denormalization"),
        ("샤딩", "sharding"),
        ("레디스", "redis"),
        ("몽고", "mongodb"),
        ("포스트그레스", "postgresql"),
        ("explain analyze", "query-plan"),
        ("query plan", "query-plan"),
        ("실행 계획", "query-plan"),
        ("실행계획", "query-plan"),
        ("db index", "db-index"),
        ("database index", "db-index"),
        ("디비 인덱스", "db-index"),
        ("db cache", "db-cache"),
        ("redis cache", "db-cache"),
        ("디비 캐시", "db-cache"),
        ("db migration", "db-migration"),
        ("schema migration", "db-migration"),
        ("디비 마이그레이션", "db-migration"),
        ("db lock", "db-lock"),
        ("row lock", "db-lock"),
        ("db transaction", "db-transaction"),
        ("isolation level", "isolation-level"),
        ("트랜잭션 격리", "isolation-level"),
        ("커서 페이징", "cursor-pagination"),
        ("에뮬레이터", "emulator"),
        ("시뮬레이터", "simulator"),
        ("로컬 브라우저", "app-qa"),
        ("요소 조작", "element-action"),
        ("ui 계층", "hierarchy"),
        ("feature map", "feature-map"),
        ("desk doctor", "desk-doctor"),
        ("user pov", "user-pov"),
        ("사전 진단", "desk-doctor"),
        ("피처 맵", "feature-map"),
        ("deep research", "deep-research"),
        ("심층 조사", "deep-research"),
        ("시장 조사", "research"),
        ("리서치", "research"),
        ("oncall repro", "oncall-repro"),
        ("온콜", "oncall"),
        ("장애 재현", "oncall-repro"),
        ("회귀 재현", "repro"),
        ("코드 정원사", "codebase-gardener"),
        ("정원사", "gardener"),
        ("codebase gardener", "codebase-gardener"),
        ("프로젝트 개선", "project-improvement"),
        ("project improvement", "project-improvement"),
        ("ci 시간 줄", "project-improvement"),
        ("ci 시간을 줄", "project-improvement"),
        ("ci 속도 개선", "project-improvement"),
        ("ci 속도를 높", "project-improvement"),
        ("reduce ci time", "project-improvement"),
        ("speed up ci", "project-improvement"),
        ("오래된 pr", "project-improvement"),
        ("쌓인 pr", "project-improvement"),
        ("오래된 이슈", "project-improvement"),
        ("쌓인 이슈", "project-improvement"),
        ("stale prs", "project-improvement"),
        ("stale pull request", "project-improvement"),
        ("쓸모없는 테스트", "project-improvement"),
        ("쓸모없는 시험", "project-improvement"),
        ("불필요한 코드 정리", "project-improvement"),
        ("불필요한 코드 삭제", "project-improvement"),
        ("안 쓰는 코드 정리", "project-improvement"),
        ("안 쓰는 코드 삭제", "project-improvement"),
        ("remove unused code", "project-improvement"),
        ("서버 비용 줄", "project-improvement"),
        ("서버 비용을 줄", "project-improvement"),
        ("작업 기록 보관", "project-improvement"),
    ] {
        if lowered_full.contains(needle) {
            tokens.insert(mapped.to_string());
        }
    }
    tokens.into_iter().collect()
}

fn text_has_whole_token(text: &str, token: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .any(|word| word == token || word.split('-').any(|seg| seg == token))
}

fn score_candidate(
    candidate: &SkillCandidate<'_>,
    stacks: &[WorkspaceStack],
    task_kind: AutoSkillTaskKind,
    query_tokens: &[String],
) -> Option<(u32, Vec<String>, Vec<WorkspaceStack>)> {
    if candidate.id == MANDATORY_CODING_PRINCIPLES_SKILL_ID {
        return match task_kind {
            AutoSkillTaskKind::Coding => {
                Some((u32::MAX, vec!["mandatory:coding".to_string()], Vec::new()))
            }
            AutoSkillTaskKind::CodeReview => Some((
                u32::MAX,
                vec!["mandatory:code_review".to_string()],
                Vec::new(),
            )),
            AutoSkillTaskKind::General => None,
        };
    }

    let affinity = find_affinity(candidate.id);
    let mut score = 0u32;
    let mut reasons = Vec::new();
    let mut matched_stacks = Vec::new();

    let has_android = stacks.contains(&WorkspaceStack::Android);
    let is_kotlin_backend_only = matches!(
        candidate.id,
        "kotlin-backend-development-guide" | "kotlin-backend-hexagonal-architecture"
    );

    if let Some(aff) = affinity {
        let skip_kotlin_backend_for_android = is_kotlin_backend_only
            && has_android
            && !stacks.contains(&WorkspaceStack::SpringBoot)
            && !stacks.contains(&WorkspaceStack::Ktor);

        if !skip_kotlin_backend_for_android {
            let mut primary_hits = 0u32;
            let mut secondary_hits = 0u32;
            for &stack in stacks {
                if aff.primary_for.contains(&stack) {
                    primary_hits += 1;
                    reasons.push(format!("primary_stack:{}", stack.as_str()));
                    if !matched_stacks.contains(&stack) {
                        matched_stacks.push(stack);
                    }
                } else if aff.stacks.contains(&stack) {
                    secondary_hits += 1;
                    reasons.push(format!("stack:{}", stack.as_str()));
                    if !matched_stacks.contains(&stack) {
                        matched_stacks.push(stack);
                    }
                }
            }
            if primary_hits > 0 {
                let extra = primary_hits.saturating_sub(1).min(2) * 15 + secondary_hits.min(2) * 10;
                score = score.saturating_add(95 + extra);
            } else if secondary_hits > 0 {
                let base = if aff.niche { 12 } else { 50 };
                let extra = secondary_hits.saturating_sub(1).min(2) * 10;
                score = score.saturating_add(base + extra);
            }
        }

        match task_kind {
            AutoSkillTaskKind::Coding => {
                if aff.coding_core {
                    score = score.saturating_add(125);
                    reasons.push("core:coding".to_string());
                } else if aff.id == "clean-architecture-core" && !stacks.is_empty() {
                    score = score.saturating_add(30);
                    reasons.push("task:coding".to_string());
                }
                if aff.id == "android-code-review" && query_tokens.is_empty() {
                    score = score.saturating_sub(50);
                }
            }
            AutoSkillTaskKind::CodeReview => {
                if aff.review_core {
                    score = score.saturating_add(136);
                    reasons.push("core:code_review".to_string());
                } else if aff.review_boost && (aff.stacks.is_empty() || !matched_stacks.is_empty())
                {
                    let boost = if !matched_stacks.is_empty() { 80 } else { 45 };
                    score = score.saturating_add(boost);
                    reasons.push("task:code_review".to_string());
                }
            }
            AutoSkillTaskKind::General => {}
        }
    }

    let mut explicit_query_hit = false;
    if !query_tokens.is_empty() {
        let id_lower = candidate.id.to_ascii_lowercase();
        let id_segments: Vec<&str> = id_lower.split('-').collect();
        let skip_id_segment_match = affinity.is_some_and(|a| a.skip_slug_segment_matching);
        let desc_lower = candidate.description.to_ascii_lowercase();
        let mut query_hits = 0u32;
        let mut query_bonus = 0u32;
        let mut exact_id_match = false;
        let stack_compatible = affinity
            .is_none_or(|a| a.stacks.is_empty() || stacks.is_empty() || !matched_stacks.is_empty());

        for token in query_tokens {
            if id_lower == *token {
                query_bonus = query_bonus.saturating_add(EXACT_ID_QUERY_SCORE_BONUS);
                query_hits += 1;
                explicit_query_hit = true;
                exact_id_match = true;
            } else if !skip_id_segment_match && id_segments.contains(&token.as_str()) {
                query_bonus = query_bonus.saturating_add(45);
                query_hits += 1;
                explicit_query_hit = true;
            } else if affinity.is_some_and(|a| a.keywords.contains(&token.as_str())) {
                query_bonus = query_bonus.saturating_add(35);
                query_hits += 1;
                explicit_query_hit = true;
            } else if text_has_whole_token(&desc_lower, token) {
                query_bonus = query_bonus.saturating_add(12);
                query_hits += 1;
            }
        }
        let cap = if exact_id_match {
            EXACT_ID_QUERY_SCORE_BONUS
        } else if stack_compatible {
            MAX_QUERY_SCORE_BONUS
        } else {
            40
        };
        let bounded_bonus = query_bonus.min(cap);
        if query_hits > 0 && bounded_bonus > 0 {
            score = score.saturating_add(bounded_bonus);
            if explicit_query_hit && affinity.is_some_and(|a| a.niche) {
                if !matched_stacks.is_empty() {
                    score = score.saturating_add(25);
                } else if affinity.is_some_and(|a| a.query_primary) {
                    score = score.saturating_add(95);
                }
            }
            reasons.push(format!("query_matches:{query_hits}"));
        }
    }

    if let Some(aff) = affinity
        && aff.niche
        && !explicit_query_hit
        && !aff.primary_for.iter().any(|s| stacks.contains(s))
    {
        return None;
    }

    if score == 0 {
        return None;
    }

    matched_stacks.sort();
    matched_stacks.dedup();
    Some((score, reasons, matched_stacks))
}

/// Ranks caller-supplied skill candidates against explicit stacks, task kind, optional query hint, count cap, and byte budget.
pub fn resolve_auto_skills_from_candidates(
    candidates: &[SkillCandidate<'_>],
    stacks: &[WorkspaceStack],
    task_kind: AutoSkillTaskKind,
    query_hint: Option<&str>,
    max_skills: usize,
    byte_budget: usize,
) -> AutoSkillResolution {
    let clamped_max = max_skills.clamp(1, MAX_AUTO_SKILLS_LIMIT);
    let mut normalized_stacks: Vec<WorkspaceStack> = stacks.to_vec();
    normalized_stacks.sort();
    normalized_stacks.dedup();

    let query_tokens = query_hint
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(tokenize_query)
        .unwrap_or_default();

    let mut scored: Vec<(u32, &SkillCandidate<'_>, Vec<String>, Vec<WorkspaceStack>)> = candidates
        .iter()
        .filter_map(|candidate| {
            let (score, reasons, matched_stacks) =
                score_candidate(candidate, &normalized_stacks, task_kind, &query_tokens)?;
            Some((score, candidate, reasons, matched_stacks))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(b.1.id)));

    let mut skills = Vec::new();
    let mut total_body_bytes = 0usize;
    let mut truncated_by_budget = false;

    for (score, candidate, reasons, matched_stacks) in scored {
        if skills.len() >= clamped_max {
            break;
        }
        let is_mandatory_slot0 =
            skills.is_empty() && is_mandatory_skill_for_task(candidate.id, task_kind);
        if byte_budget > 0 && total_body_bytes.saturating_add(candidate.body_bytes) > byte_budget {
            truncated_by_budget = true;
            if !is_mandatory_slot0 {
                continue;
            }
        }
        total_body_bytes = total_body_bytes.saturating_add(candidate.body_bytes);
        skills.push(ResolvedAutoSkill {
            id: candidate.id.to_string(),
            version: candidate.version.to_string(),
            name: candidate.name.to_string(),
            description: candidate.description.to_string(),
            sha256: candidate.sha256.to_string(),
            score,
            reasons,
            matched_stacks,
            body_bytes: candidate.body_bytes,
            instructions_md: candidate.instructions_md.to_string(),
        });
    }

    AutoSkillResolution {
        task_kind,
        detected_stacks: normalized_stacks,
        skills,
        total_body_bytes,
        byte_budget,
        truncated_by_budget,
    }
}

fn candidates_from_releases(releases: &[ReviewedRelease]) -> Vec<SkillCandidate<'_>> {
    let mut latest_by_id: std::collections::BTreeMap<&str, &ReviewedRelease> =
        std::collections::BTreeMap::new();
    for r in releases {
        if !r.release.revoked {
            latest_by_id.insert(r.id.as_str(), r);
        }
    }
    latest_by_id
        .into_values()
        .map(|r| SkillCandidate {
            id: r.id.as_str(),
            version: r.release.version.as_str(),
            name: r.parsed.name.as_str(),
            description: r.parsed.description.as_str(),
            sha256: r.release.tree.sha256.as_str(),
            instructions_md: r.parsed.instructions_md.as_str(),
            body_bytes: r.parsed.body_bytes,
        })
        .collect()
}

/// Resolves stack-matched skills from the compile-time embedded reviewed skills for explicit stacks with a caller-specified byte budget.
pub fn resolve_auto_skills_for_stacks(
    stacks: &[WorkspaceStack],
    task_kind: AutoSkillTaskKind,
    query_hint: Option<&str>,
    max_skills: usize,
    byte_budget: usize,
) -> Result<AutoSkillResolution, SkillBundleError> {
    let releases = reviewed_releases()?;
    let candidates = candidates_from_releases(releases);
    Ok(resolve_auto_skills_from_candidates(
        &candidates,
        stacks,
        task_kind,
        query_hint,
        max_skills,
        byte_budget,
    ))
}

/// Detects workspace stacks offline and resolves top-K matching skills from the compile-time embedded reviewed skills with an explicit byte budget.
pub fn resolve_auto_skills_with_budget(
    workspace_root: &Path,
    task_kind: AutoSkillTaskKind,
    query_hint: Option<&str>,
    max_skills: usize,
    byte_budget: usize,
) -> Result<AutoSkillResolution, SkillBundleError> {
    let stacks = detect_workspace_stacks(workspace_root);
    resolve_auto_skills_for_stacks(&stacks, task_kind, query_hint, max_skills, byte_budget)
}

/// Detects workspace stacks offline and resolves top-K matching skills from the compile-time embedded reviewed skills using the default byte budget.
pub fn resolve_auto_skills(
    workspace_root: &Path,
    task_kind: AutoSkillTaskKind,
    query_hint: Option<&str>,
    max_skills: usize,
) -> Result<AutoSkillResolution, SkillBundleError> {
    resolve_auto_skills_with_budget(
        workspace_root,
        task_kind,
        query_hint,
        max_skills,
        DEFAULT_AUTO_SKILLS_BYTE_BUDGET,
    )
}

pub const EMBEDDED_REVIEWED_CATALOG_SOURCE: &str = "embedded_reviewed";
pub const CATALOG_DESCRIPTION_MAX_BYTES: usize = 512;

const CATALOG_SOURCE_MAX_BYTES: usize = 64;
const CATALOG_NAME_MAX_BYTES: usize = 128;
const CATALOG_VERSION_MAX_BYTES: usize = 64;
const CATALOG_ORIGIN_MAX_BYTES: usize = 128;
const REDACTED_CATALOG_DESCRIPTION: &str = "[redacted description]";
const CATALOG_SNAPSHOT_DOMAIN: &[u8] = b"af-skill-catalog-v1\0";

static EMBEDDED_SKILL_CATALOG: OnceLock<Result<RegisteredSkillCatalog, String>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SkillCatalogEntry {
    pub source: String,
    pub id: String,
    pub version: String,
    pub name: String,
    pub description: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_count: Option<usize>,
}

impl SkillCatalogEntry {
    pub fn pinned_ref(&self) -> String {
        format!("{}@sha256:{}", self.id, self.sha256)
    }

    pub fn source_key(&self) -> (&str, &str) {
        (self.source.as_str(), self.id.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredSkillCatalog {
    entries: Vec<SkillCatalogEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillCatalogPage {
    pub scope_key: String,
    pub snapshot_sha256: String,
    pub total_count: usize,
    pub offset: usize,
    pub entries: Vec<SkillCatalogEntry>,
    pub next_cursor: Option<String>,
}

fn is_disallowed_catalog_char(ch: char) -> bool {
    ch.is_control() || af_redact::is_bidi_or_invisible_control(ch) || matches!(ch, '<' | '>')
}

fn validate_catalog_source(raw: &str) -> Result<String, SkillBundleError> {
    let bytes = raw.as_bytes();
    let valid = !bytes.is_empty()
        && bytes.len() <= CATALOG_SOURCE_MAX_BYTES
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes.iter().all(|&b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b':' | b'-')
        })
        && !raw.contains("..");
    if !valid {
        return Err(SkillBundleError::rejected(
            "invalid_catalog_source",
            format!("Invalid catalog source identifier '{raw}'"),
        ));
    }
    Ok(raw.to_string())
}

fn validate_catalog_version(raw: &str) -> Result<String, SkillBundleError> {
    let valid = !raw.is_empty()
        && raw.len() <= CATALOG_VERSION_MAX_BYTES
        && raw != "."
        && !raw.contains("..")
        && !raw.contains('/')
        && !raw.contains('\\')
        && !raw
            .chars()
            .any(|c| c.is_whitespace() || is_disallowed_catalog_char(c));
    if !valid {
        return Err(SkillBundleError::rejected(
            "invalid_catalog_version",
            format!("Invalid catalog version '{raw}'"),
        ));
    }
    Ok(raw.to_string())
}

fn validate_catalog_name(raw: &str) -> Result<String, SkillBundleError> {
    let valid = !raw.is_empty()
        && raw == raw.trim()
        && raw.len() <= CATALOG_NAME_MAX_BYTES
        && !raw.contains('/')
        && !raw.contains('\\')
        && !raw.chars().any(is_disallowed_catalog_char)
        && af_redact::redact_sensitive_text_untruncated(raw) == raw;
    if !valid {
        return Err(SkillBundleError::rejected(
            "invalid_catalog_name",
            "Catalog entry name is missing or contains disallowed characters",
        ));
    }
    Ok(raw.to_string())
}

fn sanitize_catalog_description(raw: &str) -> Result<String, SkillBundleError> {
    if af_redact::redact_sensitive_text_untruncated(raw) != raw {
        return Ok(REDACTED_CATALOG_DESCRIPTION.to_string());
    }
    let one_line: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.is_empty() {
        return Err(SkillBundleError::rejected(
            "invalid_catalog_description",
            "Catalog entry description is required",
        ));
    }
    if af_redact::redact_sensitive_text_untruncated(&one_line) != one_line {
        return Ok(REDACTED_CATALOG_DESCRIPTION.to_string());
    }
    let cleaned: String = one_line
        .chars()
        .map(|c| {
            if is_disallowed_catalog_char(c) {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() {
        return Err(SkillBundleError::rejected(
            "invalid_catalog_description",
            "Catalog entry description is empty after sanitization",
        ));
    }
    if af_redact::redact_sensitive_text_untruncated(&cleaned) != cleaned {
        return Ok(REDACTED_CATALOG_DESCRIPTION.to_string());
    }
    if cleaned.len() <= CATALOG_DESCRIPTION_MAX_BYTES {
        return Ok(cleaned);
    }
    let ellipsis = '…';
    let budget = CATALOG_DESCRIPTION_MAX_BYTES.saturating_sub(ellipsis.len_utf8());
    let mut out = String::new();
    for ch in cleaned.chars() {
        if out.len() + ch.len_utf8() > budget {
            break;
        }
        out.push(ch);
    }
    out.push(ellipsis);
    Ok(out)
}

fn normalize_catalog_pin(raw: &str) -> Result<String, SkillBundleError> {
    let hex = raw.strip_prefix("sha256:").unwrap_or(raw);
    if !is_lower_hex(hex, 64) {
        return Err(SkillBundleError::rejected(
            "invalid_catalog_pin",
            "Catalog entry pin must be a 64-character lowercase sha256 hex digest",
        ));
    }
    Ok(hex.to_string())
}

fn validate_catalog_origin(raw: Option<&str>) -> Result<Option<String>, SkillBundleError> {
    let Some(val) = raw else {
        return Ok(None);
    };
    let valid = !val.is_empty()
        && val == val.trim()
        && val.len() <= CATALOG_ORIGIN_MAX_BYTES
        && !val.contains('/')
        && !val.contains('\\')
        && !val.chars().any(is_disallowed_catalog_char)
        && af_redact::redact_sensitive_text_untruncated(val) == val;
    if !valid {
        return Err(SkillBundleError::rejected(
            "invalid_catalog_origin",
            "Catalog entry origin is empty or contains disallowed characters",
        ));
    }
    Ok(Some(val.to_string()))
}

fn validate_catalog_entry(entry: SkillCatalogEntry) -> Result<SkillCatalogEntry, SkillBundleError> {
    let source = validate_catalog_source(&entry.source)?;
    if !is_valid_skill_name(&entry.id) {
        return Err(SkillBundleError::rejected(
            "invalid_catalog_id",
            format!("Invalid catalog skill id '{}'", entry.id),
        ));
    }
    let version = validate_catalog_version(&entry.version)?;
    let name = validate_catalog_name(&entry.name)?;
    let description = sanitize_catalog_description(&entry.description)?;
    let sha256 = normalize_catalog_pin(&entry.sha256)?;
    let origin = validate_catalog_origin(entry.origin.as_deref())?;
    Ok(SkillCatalogEntry {
        source,
        id: entry.id,
        version,
        name,
        description,
        sha256,
        origin,
        body_bytes: entry.body_bytes,
        reference_count: entry.reference_count,
    })
}

fn validate_catalog_scope_key(scope_key: &str) -> Result<(), SkillBundleError> {
    if scope_key.is_empty()
        || scope_key != scope_key.trim()
        || scope_key.chars().any(is_disallowed_catalog_char)
    {
        return Err(SkillBundleError::rejected(
            "invalid_catalog_scope",
            "Catalog scope key must be non-empty without surrounding whitespace or control characters",
        ));
    }
    Ok(())
}

fn push_len_prefixed(buf: &mut Vec<u8>, bytes: &[u8]) {
    buf.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
    buf.extend_from_slice(bytes);
}

fn push_opt_str(buf: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(text) => {
            buf.push(1);
            push_len_prefixed(buf, text.as_bytes());
        }
        None => buf.push(0),
    }
}

fn push_opt_u64(buf: &mut Vec<u8>, value: Option<u64>) {
    match value {
        Some(num) => {
            buf.push(1);
            buf.extend_from_slice(&num.to_be_bytes());
        }
        None => buf.push(0),
    }
}

fn parse_catalog_cursor(raw: &str) -> Result<(usize, &str), SkillBundleError> {
    let Some((offset_str, digest)) = raw.split_once(':') else {
        return Err(SkillBundleError::rejected(
            "invalid_catalog_cursor",
            "Catalog cursor must be formatted as '<offset>:<sha256>'",
        ));
    };
    if offset_str.is_empty() || !offset_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SkillBundleError::rejected(
            "invalid_catalog_cursor",
            "Catalog cursor offset must be an unsigned decimal integer",
        ));
    }
    let offset = offset_str.parse::<usize>().map_err(|_| {
        SkillBundleError::rejected("invalid_catalog_cursor", "Catalog cursor offset overflow")
    })?;
    if !is_lower_hex(digest, 64) {
        return Err(SkillBundleError::rejected(
            "invalid_catalog_cursor",
            "Catalog cursor digest must be 64 lowercase hex characters",
        ));
    }
    Ok((offset, digest))
}

impl RegisteredSkillCatalog {
    pub fn from_entries(entries: Vec<SkillCatalogEntry>) -> Result<Self, SkillBundleError> {
        let mut validated = Vec::with_capacity(entries.len());
        for entry in entries {
            validated.push(validate_catalog_entry(entry)?);
        }
        validated.sort_by(|a, b| {
            a.source
                .cmp(&b.source)
                .then_with(|| a.id.cmp(&b.id))
                .then_with(|| a.version.cmp(&b.version))
                .then_with(|| a.sha256.cmp(&b.sha256))
        });
        let mut seen = BTreeSet::new();
        for entry in &validated {
            if !seen.insert((entry.source.as_str(), entry.id.as_str())) {
                return Err(SkillBundleError::rejected(
                    "duplicate_catalog_entry",
                    format!(
                        "Duplicate catalog entry for source '{}' and id '{}'",
                        entry.source, entry.id
                    ),
                ));
            }
        }
        Ok(Self { entries: validated })
    }

    pub fn from_reviewed_releases(releases: &[ReviewedRelease]) -> Result<Self, SkillBundleError> {
        let mut latest_by_id: BTreeMap<&str, &ReviewedRelease> = BTreeMap::new();
        for release in releases {
            if !release.release.revoked
                && !release.release.purged
                && release.id != MANDATORY_CODING_PRINCIPLES_SKILL_ID
            {
                latest_by_id.insert(release.id.as_str(), release);
            }
        }
        let mut entries = Vec::with_capacity(latest_by_id.len());
        for release in latest_by_id.into_values() {
            if release.release.provenance.origin.trim().is_empty() {
                return Err(SkillBundleError::rejected(
                    "missing_catalog_origin",
                    format!(
                        "Reviewed release {}@{} is missing provenance origin",
                        release.id, release.release.version
                    ),
                ));
            }
            let reference_count = release
                .release
                .files
                .iter()
                .filter(|file| file.rel_path != SKILL_MD)
                .count();
            entries.push(SkillCatalogEntry {
                source: EMBEDDED_REVIEWED_CATALOG_SOURCE.to_string(),
                id: release.id.clone(),
                version: release.release.version.clone(),
                name: release.parsed.name.clone(),
                description: release.parsed.description.clone(),
                sha256: release.release.tree.sha256.clone(),
                origin: Some(release.release.provenance.origin.clone()),
                body_bytes: Some(release.release.body.bytes),
                reference_count: Some(reference_count),
            });
        }
        Self::from_entries(entries)
    }

    pub fn merge(&self, other: &Self) -> Result<Self, SkillBundleError> {
        let mut combined = Vec::with_capacity(self.entries.len() + other.entries.len());
        combined.extend(self.entries.iter().cloned());
        combined.extend(other.entries.iter().cloned());
        Self::from_entries(combined)
    }

    pub fn entries(&self) -> &[SkillCatalogEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn find(&self, source: &str, id: &str) -> Option<&SkillCatalogEntry> {
        self.entries
            .iter()
            .find(|entry| entry.source == source && entry.id == id)
    }

    pub fn snapshot_sha256(&self, scope_key: &str) -> Result<String, SkillBundleError> {
        validate_catalog_scope_key(scope_key)?;
        let mut buf = Vec::new();
        buf.extend_from_slice(CATALOG_SNAPSHOT_DOMAIN);
        push_len_prefixed(&mut buf, scope_key.as_bytes());
        buf.extend_from_slice(&(self.entries.len() as u64).to_be_bytes());
        for entry in &self.entries {
            push_len_prefixed(&mut buf, entry.source.as_bytes());
            push_len_prefixed(&mut buf, entry.id.as_bytes());
            push_len_prefixed(&mut buf, entry.version.as_bytes());
            push_len_prefixed(&mut buf, entry.name.as_bytes());
            push_len_prefixed(&mut buf, entry.description.as_bytes());
            push_len_prefixed(&mut buf, entry.sha256.as_bytes());
            push_opt_str(&mut buf, entry.origin.as_deref());
            push_opt_u64(&mut buf, entry.body_bytes);
            push_opt_u64(&mut buf, entry.reference_count.map(|n| n as u64));
        }
        Ok(sha256_lower_hex(&buf))
    }

    pub fn list_page(
        &self,
        scope_key: &str,
        page_size: usize,
        cursor: Option<&str>,
    ) -> Result<SkillCatalogPage, SkillBundleError> {
        if page_size == 0 {
            return Err(SkillBundleError::rejected(
                "invalid_page_size",
                "Catalog page size must be greater than 0",
            ));
        }
        let snapshot_sha256 = self.snapshot_sha256(scope_key)?;
        let offset = match cursor {
            None => 0usize,
            Some(raw) => {
                let (parsed_offset, digest) = parse_catalog_cursor(raw)?;
                if digest != snapshot_sha256 {
                    return Err(SkillBundleError::rejected(
                        "catalog_cursor_scope_mismatch",
                        "Catalog cursor does not match the current scope or snapshot",
                    ));
                }
                if parsed_offset > self.entries.len() {
                    return Err(SkillBundleError::rejected(
                        "invalid_catalog_cursor",
                        "Catalog cursor offset is out of range",
                    ));
                }
                parsed_offset
            }
        };
        let end = offset.saturating_add(page_size).min(self.entries.len());
        let next_cursor = (end < self.entries.len()).then(|| format!("{end}:{snapshot_sha256}"));
        Ok(SkillCatalogPage {
            scope_key: scope_key.to_string(),
            snapshot_sha256,
            total_count: self.entries.len(),
            offset,
            entries: self.entries[offset..end].to_vec(),
            next_cursor,
        })
    }

    pub fn list_all(&self, scope_key: &str) -> Result<SkillCatalogPage, SkillBundleError> {
        self.list_page(scope_key, self.entries.len().max(1), None)
    }
}

pub fn registered_embedded_skill_catalog()
-> Result<&'static RegisteredSkillCatalog, SkillBundleError> {
    let cached = EMBEDDED_SKILL_CATALOG.get_or_init(|| {
        let releases = reviewed_releases().map_err(|e| e.to_string())?;
        RegisteredSkillCatalog::from_reviewed_releases(releases).map_err(|e| e.to_string())
    });
    match cached {
        Ok(catalog) => Ok(catalog),
        Err(msg) => Err(SkillBundleError::rejected(
            "catalog_registration_failed",
            msg.clone(),
        )),
    }
}

pub fn list_embedded_skill_catalog_page(
    scope_key: &str,
    page_size: usize,
    cursor: Option<&str>,
) -> Result<SkillCatalogPage, SkillBundleError> {
    registered_embedded_skill_catalog()?.list_page(scope_key, page_size, cursor)
}
