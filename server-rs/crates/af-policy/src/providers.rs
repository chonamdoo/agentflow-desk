#[cfg(all(feature = "synthetic-provider", not(debug_assertions)))]
compile_error!("synthetic-provider is test-only and must never be enabled in release builds");

pub use crate::prices::ModelPrice;

/// Bundled list prices one vendor publishes; `key` is the provider id a price override names.
#[derive(Debug, PartialEq)]
pub struct PriceCatalog {
    pub key: &'static str,
    pub vendor: &'static str,
    pub models: &'static [ModelPrice],
}

const ANTHROPIC_PRICES: PriceCatalog = PriceCatalog {
    key: "claude",
    vendor: "anthropic",
    models: crate::prices::anthropic::MODELS,
};

const OPENAI_PRICES: PriceCatalog = PriceCatalog {
    key: "codex",
    vendor: "openai",
    models: crate::prices::openai::MODELS,
};

const GOOGLE_PRICES: PriceCatalog = PriceCatalog {
    key: "gemini",
    vendor: "google",
    models: crate::prices::google::MODELS,
};

/// Every bundled price catalog, in the order the price list shows them.
pub const PRICE_CATALOGS: &[&PriceCatalog] = &[&ANTHROPIC_PRICES, &OPENAI_PRICES, &GOOGLE_PRICES];

/// Image engine id that runs through the provider of the same name.
pub const CODEX_IMAGE_ENGINE_ID: &str = "codex";

/// How a turn's usage report relates to the turns before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageMode {
    PerTurnDelta,
    CumulativeThread,
    DeduplicatedAcpSession,
}

impl UsageMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PerTurnDelta => "per_turn_delta",
            Self::CumulativeThread => "cumulative_thread",
            Self::DeduplicatedAcpSession => "deduplicated_acp_session",
        }
    }
}

/// How reported token counters overlap, so a total never counts a token twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageTokenOverlap {
    pub input_includes_cache_writes: bool,
    pub reasoning_outside_output: bool,
}

impl UsageTokenOverlap {
    pub const NONE: Self = Self {
        input_includes_cache_writes: false,
        reasoning_outside_output: false,
    };
}

/// A limit window that covers only some models of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelLimitWindow {
    pub window_ids: &'static [&'static str],
    pub model_scope: &'static str,
}

/// Which models a reported limit window can block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitScope {
    Account,
    AccountAndModel(&'static [ModelLimitWindow]),
}

impl LimitScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::AccountAndModel(_) => "account_and_model",
        }
    }

    /// Returns the model keyword a window is limited to, or `None` for an account-wide window.
    pub fn model_scope(self, window_id: &str) -> Option<&'static str> {
        match self {
            Self::Account => None,
            Self::AccountAndModel(windows) => {
                let id = window_id.trim();
                windows
                    .iter()
                    .find(|window| {
                        window
                            .window_ids
                            .iter()
                            .any(|known| known.eq_ignore_ascii_case(id))
                    })
                    .map(|window| window.model_scope)
            }
        }
    }
}

/// Whether installs that never stored a seed record already received this provider's allowlist entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllowlistEnrollment {
    PredatesSeedRecord,
    FillOnce,
}

/// Provider facts the policy core, the database and the server all read.
#[derive(Debug)]
pub struct ProviderRegistration {
    pub id: &'static str,
    pub aliases: &'static [&'static str],
    pub legacy_account_aliases: &'static [&'static str],
    pub bot_binding_harness: &'static str,
    pub display_name: &'static str,
    pub allowlist_enrollment: AllowlistEnrollment,
    pub managed_local_cli: bool,
    pub stores_account_failover: bool,
    pub supports_isolated_bot_resume: bool,
    pub usage_mode: UsageMode,
    pub usage_tokens: UsageTokenOverlap,
    pub limit_scope: LimitScope,
    pub price_catalogs: &'static [&'static PriceCatalog],
    pub effort_suffixes: &'static [&'static str],
    pub model_aliases: &'static [&'static str],
    pub unsplit_cache_writes_are_5m: bool,
    pub in_default_review_pool: bool,
    pub requires_review_opt_in: bool,
}

impl ProviderRegistration {
    /// Returns `true` when `raw` is the canonical id or an alias, ignoring case and outer spaces.
    pub fn matches(&self, raw: &str) -> bool {
        let key = raw.trim();
        self.id.eq_ignore_ascii_case(key) || self.is_alias(key)
    }

    fn is_alias(&self, key: &str) -> bool {
        self.aliases
            .iter()
            .any(|alias| alias.eq_ignore_ascii_case(key))
    }

    pub fn matches_legacy_account_alias(&self, raw: &str) -> bool {
        let key = raw.trim();
        self.legacy_account_aliases.contains(&key)
    }
}

macro_rules! provider_registry {
    ($($(#[$meta:meta])* $variant:ident => $registration:expr),+ $(,)?) => {
        /// Closed set of providers this build can run.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum ProviderId { $($(#[$meta])* $variant),+ }

        impl ProviderId {
            pub const ALL: &'static [ProviderId] = &[$($(#[$meta])* ProviderId::$variant),+];

            pub const fn registration(self) -> &'static ProviderRegistration {
                match self {
                    $($(#[$meta])* ProviderId::$variant => &$registration),+
                }
            }
        }
    };
}

provider_registry! {
    Claude => ProviderRegistration {
        id: "claude",
        aliases: &["claude-code"],
        legacy_account_aliases: &[],
        bot_binding_harness: "claude-code",
        display_name: "Claude",
        allowlist_enrollment: AllowlistEnrollment::PredatesSeedRecord,
        managed_local_cli: true,
        stores_account_failover: true,
        supports_isolated_bot_resume: false,
        usage_mode: UsageMode::PerTurnDelta,
        usage_tokens: UsageTokenOverlap {
            input_includes_cache_writes: false,
            reasoning_outside_output: false,
        },
        limit_scope: LimitScope::AccountAndModel(&[
            ModelLimitWindow {
                window_ids: &["weekly-opus", "seven_day_opus"],
                model_scope: "opus",
            },
            ModelLimitWindow {
                window_ids: &["5h-opus", "five_hour_opus"],
                model_scope: "opus",
            },
            ModelLimitWindow {
                window_ids: &["weekly-sonnet", "seven_day_sonnet"],
                model_scope: "sonnet",
            },
            ModelLimitWindow {
                window_ids: &["5h-sonnet", "five_hour_sonnet"],
                model_scope: "sonnet",
            },
            ModelLimitWindow {
                window_ids: &["weekly-haiku", "seven_day_haiku"],
                model_scope: "haiku",
            },
            ModelLimitWindow {
                window_ids: &["5h-haiku", "five_hour_haiku"],
                model_scope: "haiku",
            },
        ]),
        price_catalogs: &[&ANTHROPIC_PRICES],
        effort_suffixes: &[],
        model_aliases: &[
            "default", "best", "opusplan", "fable", "opus", "sonnet", "haiku",
        ],
        unsplit_cache_writes_are_5m: true,
        in_default_review_pool: true,
        requires_review_opt_in: false,
    },
    Codex => ProviderRegistration {
        id: "codex",
        aliases: &[],
        legacy_account_aliases: &[],
        bot_binding_harness: "codex",
        display_name: "Codex",
        allowlist_enrollment: AllowlistEnrollment::PredatesSeedRecord,
        managed_local_cli: true,
        stores_account_failover: true,
        supports_isolated_bot_resume: false,
        usage_mode: UsageMode::CumulativeThread,
        usage_tokens: UsageTokenOverlap {
            input_includes_cache_writes: true,
            reasoning_outside_output: false,
        },
        limit_scope: LimitScope::Account,
        price_catalogs: &[&OPENAI_PRICES],
        effort_suffixes: &[],
        model_aliases: &["default"],
        unsplit_cache_writes_are_5m: false,
        in_default_review_pool: true,
        requires_review_opt_in: false,
    },
    Agy => ProviderRegistration {
        id: "agy",
        aliases: &["antigravity"],
        legacy_account_aliases: &["default:agy", "legacy:agy"],
        bot_binding_harness: "agy",
        display_name: "Antigravity",
        allowlist_enrollment: AllowlistEnrollment::PredatesSeedRecord,
        managed_local_cli: true,
        stores_account_failover: true,
        supports_isolated_bot_resume: true,
        usage_mode: UsageMode::DeduplicatedAcpSession,
        usage_tokens: UsageTokenOverlap {
            input_includes_cache_writes: false,
            reasoning_outside_output: false,
        },
        limit_scope: LimitScope::Account,
        price_catalogs: &[&GOOGLE_PRICES, &ANTHROPIC_PRICES],
        effort_suffixes: &["low", "medium", "high", "xhigh"],
        model_aliases: &["default"],
        unsplit_cache_writes_are_5m: false,
        in_default_review_pool: false,
        requires_review_opt_in: true,
    },
    Grok => ProviderRegistration {
        id: "grok",
        aliases: &[],
        legacy_account_aliases: &[],
        bot_binding_harness: "grok",
        display_name: "Grok Build",
        allowlist_enrollment: AllowlistEnrollment::FillOnce,
        managed_local_cli: true,
        stores_account_failover: false,
        supports_isolated_bot_resume: false,
        usage_mode: UsageMode::PerTurnDelta,
        usage_tokens: UsageTokenOverlap {
            input_includes_cache_writes: false,
            reasoning_outside_output: false,
        },
        limit_scope: LimitScope::Account,
        price_catalogs: &[],
        effort_suffixes: &[],
        model_aliases: &["default"],
        unsplit_cache_writes_are_5m: false,
        in_default_review_pool: false,
        requires_review_opt_in: true,
    },
    #[cfg(feature = "synthetic-provider")]
    Synthetic => ProviderRegistration {
        id: "synthetic",
        aliases: &["synthetic-cli"],
        legacy_account_aliases: &[],
        bot_binding_harness: "synthetic",
        display_name: "Synthetic",
        allowlist_enrollment: AllowlistEnrollment::FillOnce,
        managed_local_cli: true,
        stores_account_failover: false,
        supports_isolated_bot_resume: false,
        usage_mode: UsageMode::PerTurnDelta,
        usage_tokens: UsageTokenOverlap {
            input_includes_cache_writes: false,
            reasoning_outside_output: false,
        },
        limit_scope: LimitScope::Account,
        price_catalogs: &[],
        effort_suffixes: &[],
        model_aliases: &["default"],
        unsplit_cache_writes_are_5m: false,
        in_default_review_pool: false,
        requires_review_opt_in: false,
    },
    #[cfg(feature = "synthetic-provider")]
    SyntheticLocal => ProviderRegistration {
        id: "synthetic-local",
        aliases: &[],
        legacy_account_aliases: &[],
        bot_binding_harness: "synthetic-local",
        display_name: "Synthetic Local",
        allowlist_enrollment: AllowlistEnrollment::FillOnce,
        managed_local_cli: false,
        stores_account_failover: false,
        supports_isolated_bot_resume: false,
        usage_mode: UsageMode::PerTurnDelta,
        usage_tokens: UsageTokenOverlap {
            input_includes_cache_writes: false,
            reasoning_outside_output: false,
        },
        limit_scope: LimitScope::Account,
        price_catalogs: &[],
        effort_suffixes: &[],
        model_aliases: &["default"],
        unsplit_cache_writes_are_5m: false,
        in_default_review_pool: false,
        requires_review_opt_in: false,
    },
}

pub const DEFAULT_SESSION_PROVIDER_ID: &str = ProviderId::Claude.id();
pub const DEFAULT_BOT_PROVIDER_ID: &str = ProviderId::Codex.id();
pub const DEFAULT_AUTOMATION_PROVIDER_ID: &str = ProviderId::Claude.id();
pub const DEFAULT_ACTIVE_ENV_PROVIDER_ID: &str = ProviderId::Agy.id();
pub const DEFAULT_MCP_PROVIDER_ID: &str = ProviderId::Claude.id();

pub const HOST_DEFAULT_ACCOUNT_ID: &str = "default";
pub const HOST_ALIAS_ACCOUNT_ID: &str = "host";
pub const HOST_ACCOUNT_ID_PREFIXES: &[&str] = &["default:", "host:"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountSource {
    Registered,
    HostLogin,
}

impl AccountSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Registered => "account",
            Self::HostLogin => "host",
        }
    }
}

pub fn is_host_login_account_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.eq_ignore_ascii_case(HOST_DEFAULT_ACCOUNT_ID)
        || trimmed.eq_ignore_ascii_case(HOST_ALIAS_ACCOUNT_ID)
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if HOST_ACCOUNT_ID_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return true;
    }
    ProviderId::ALL.iter().any(|provider| {
        provider
            .registration()
            .legacy_account_aliases
            .iter()
            .any(|alias| alias.eq_ignore_ascii_case(trimmed))
    })
}

pub fn account_source_is_host(source: Option<&str>) -> bool {
    source == Some(AccountSource::HostLogin.as_str())
}

impl ProviderId {
    pub const fn id(self) -> &'static str {
        self.registration().id
    }

    /// Resolves a canonical id or alias to a registered provider.
    pub fn resolve(raw: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|provider| provider.registration().matches(raw))
    }
}

pub fn provider_display_name(raw: &str) -> &str {
    let key = raw.trim();
    if let Some(provider) = ProviderId::resolve(key) {
        return provider.registration().display_name;
    }
    if let Some(api) = direct_api(key) {
        return api.display_name;
    }
    RETIRED_PROVIDERS
        .iter()
        .find(|retired| retired.id.eq_ignore_ascii_case(key))
        .map_or(key, |retired| retired.display_name)
}

/// Replaces a registered alias with its canonical id and leaves every other value trimmed but unchanged.
pub fn canonical_provider_id(raw: &str) -> &str {
    let key = raw.trim();
    ProviderId::ALL
        .iter()
        .map(|provider| provider.registration())
        .find(|registration| registration.is_alias(key))
        .map_or(key, |registration| registration.id)
}

/// Returns how a ledger provider's token counters overlap; an unknown provider reports no overlap.
pub fn usage_token_overlap(raw: &str) -> UsageTokenOverlap {
    if let Some(provider) = ProviderId::resolve(raw) {
        return provider.registration().usage_tokens;
    }
    let key = raw.trim();
    if let Some(api) = direct_api(key) {
        return UsageTokenOverlap {
            input_includes_cache_writes: false,
            reasoning_outside_output: api.reasoning_outside_output,
        };
    }
    RETIRED_PROVIDERS
        .iter()
        .find(|retired| retired.id.eq_ignore_ascii_case(key))
        .map_or(UsageTokenOverlap::NONE, |retired| retired.usage_tokens)
}

const EXPLICIT_MODEL_WINDOW_PREFIXES: &[&str] =
    &["model:", "weekly-model:", "5h-model:", "seven_day_model:"];

fn explicit_model_window(window_id: &str) -> Option<&str> {
    let id = window_id.trim();
    EXPLICIT_MODEL_WINDOW_PREFIXES.iter().find_map(|prefix| {
        let head = id.get(..prefix.len())?;
        let scope = id.get(prefix.len()..)?.trim();
        (head.eq_ignore_ascii_case(prefix) && !scope.is_empty()).then_some(scope)
    })
}

/// Returns the model a reported window id is limited to, or `None` for an account-wide window.
pub fn window_model_scope(window_id: &str) -> Option<&str> {
    explicit_model_window(window_id).or_else(|| {
        ProviderId::ALL
            .iter()
            .find_map(|provider| provider.registration().limit_scope.model_scope(window_id))
    })
}

/// Returns the model this provider limits `window_id` to, or `None` when it blocks the whole account.
pub fn provider_window_model_scope<'a>(provider: &str, window_id: &'a str) -> Option<&'a str> {
    let Some(registered) = ProviderId::resolve(provider) else {
        return explicit_model_window(window_id);
    };
    match registered.registration().limit_scope {
        LimitScope::Account => None,
        scope @ LimitScope::AccountAndModel(_) => {
            explicit_model_window(window_id).or_else(|| scope.model_scope(window_id))
        }
    }
}

fn is_model_family_keyword(scope: &str) -> bool {
    ProviderId::ALL.iter().any(|provider| {
        let LimitScope::AccountAndModel(windows) = provider.registration().limit_scope else {
            return false;
        };
        windows
            .iter()
            .any(|window| window.model_scope.eq_ignore_ascii_case(scope))
    })
}

/// Returns `true` when a limit on `window_id` blocks `model` on this provider.
pub fn window_covers_model(provider: &str, window_id: &str, model: &str) -> bool {
    let model = model.trim();
    provider_window_model_scope(provider, window_id).is_some_and(|scope| {
        model.eq_ignore_ascii_case(scope)
            || (is_model_family_keyword(scope)
                && model
                    .to_ascii_lowercase()
                    .contains(&scope.to_ascii_lowercase()))
    })
}

/// Returns the registered spelling of a model window, so two spellings of one window count once.
pub fn canonical_window_id(window_id: &str) -> Option<&'static str> {
    let id = window_id.trim();
    ProviderId::ALL.iter().find_map(|provider| {
        let LimitScope::AccountAndModel(windows) = provider.registration().limit_scope else {
            return None;
        };
        windows
            .iter()
            .filter(|window| {
                window
                    .window_ids
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(id))
            })
            .find_map(|window| window.window_ids.first().copied())
    })
}

struct RetiredProvider {
    id: &'static str,
    display_name: &'static str,
    transit: bool,
    usage_tokens: UsageTokenOverlap,
}

struct DirectApi {
    id: &'static str,
    display_name: &'static str,
    reasoning_outside_output: bool,
}

const DIRECT_APIS: &[DirectApi] = &[
    DirectApi {
        id: "anthropic-messages",
        display_name: "Anthropic API",
        reasoning_outside_output: false,
    },
    DirectApi {
        id: "openai-responses",
        display_name: "OpenAI API",
        reasoning_outside_output: true,
    },
    DirectApi {
        id: "google-generate-content",
        display_name: "Gemini API",
        reasoning_outside_output: true,
    },
];

fn direct_api(key: &str) -> Option<&'static DirectApi> {
    DIRECT_APIS
        .iter()
        .find(|api| api.id.eq_ignore_ascii_case(key))
}

const RETIRED_PROVIDERS: &[RetiredProvider] = &[
    RetiredProvider {
        id: "cursor",
        display_name: "Cursor",
        transit: true,
        usage_tokens: UsageTokenOverlap::NONE,
    },
    RetiredProvider {
        id: "gemini",
        display_name: "Gemini",
        transit: false,
        usage_tokens: UsageTokenOverlap {
            input_includes_cache_writes: false,
            reasoning_outside_output: true,
        },
    },
];

#[derive(Clone, Copy)]
enum IdList {
    Known,
    Transit,
    PredatesSeedRecord,
    ManagedLocalCli,
    StoresAccountFailover,
}

const fn lists_registered(list: IdList, registration: &ProviderRegistration) -> bool {
    match list {
        IdList::Known | IdList::Transit => true,
        IdList::PredatesSeedRecord => matches!(
            registration.allowlist_enrollment,
            AllowlistEnrollment::PredatesSeedRecord
        ),
        IdList::ManagedLocalCli => registration.managed_local_cli,
        IdList::StoresAccountFailover => registration.stores_account_failover,
    }
}

const fn lists_retired(list: IdList, retired: &RetiredProvider) -> bool {
    match list {
        IdList::Known => true,
        IdList::Transit | IdList::PredatesSeedRecord => retired.transit,
        IdList::ManagedLocalCli | IdList::StoresAccountFailover => false,
    }
}

const fn list_len(list: IdList) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < ProviderId::ALL.len() {
        if lists_registered(list, ProviderId::ALL[i].registration()) {
            count += 1;
        }
        i += 1;
    }
    let mut j = 0;
    while j < RETIRED_PROVIDERS.len() {
        if lists_retired(list, &RETIRED_PROVIDERS[j]) {
            count += 1;
        }
        j += 1;
    }
    count
}

const fn list_ids<const N: usize>(list: IdList) -> [&'static str; N] {
    let mut out = [""; N];
    let mut next = 0;
    let mut i = 0;
    while i < ProviderId::ALL.len() {
        let registration = ProviderId::ALL[i].registration();
        if lists_registered(list, registration) {
            out[next] = registration.id;
            next += 1;
        }
        i += 1;
    }
    let mut j = 0;
    while j < RETIRED_PROVIDERS.len() {
        if lists_retired(list, &RETIRED_PROVIDERS[j]) {
            out[next] = RETIRED_PROVIDERS[j].id;
            next += 1;
        }
        j += 1;
    }
    out
}

/// Every id stored settings may contain: registered providers first, then retired ids.
pub const KNOWN_PROVIDER_IDS: &[&str] = &list_ids::<{ list_len(IdList::Known) }>(IdList::Known);

/// Ids that own allowlist entries.
pub const TRANSIT_PROVIDER_IDS: &[&str] =
    &list_ids::<{ list_len(IdList::Transit) }>(IdList::Transit);

/// Ids an install without a stored seed record is assumed to have been offered already.
pub const ALLOWLIST_PREDATES_SEED_RECORD_IDS: &[&str] =
    &list_ids::<{ list_len(IdList::PredatesSeedRecord) }>(IdList::PredatesSeedRecord);

/// Ids whose locally installed CLI may carry the owner's auto-update opt-in.
pub const CLI_AUTO_UPDATE_PROVIDERS: &[&str] =
    &list_ids::<{ list_len(IdList::ManagedLocalCli) }>(IdList::ManagedLocalCli);

/// Ids `providers.accountFailover` stores a policy for.
pub const ACCOUNT_FAILOVER_PROVIDERS: &[&str] =
    &list_ids::<{ list_len(IdList::StoresAccountFailover) }>(IdList::StoresAccountFailover);

/// Facts about one model that do not depend on the provider serving it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelTraits {
    pub context_window: Option<i64>,
    pub family: Option<&'static str>,
    pub visual_decision: bool,
}

#[derive(Clone, Copy)]
enum ModelPattern {
    Exact(&'static str),
    Prefix(&'static str),
    Contains(&'static str),
}

impl ModelPattern {
    fn matches(self, lower: &str) -> bool {
        match self {
            Self::Exact(text) => lower == text,
            Self::Prefix(text) => lower.starts_with(text),
            Self::Contains(text) => lower.contains(text),
        }
    }
}

const MODEL_CONTEXT_WINDOWS: &[(ModelPattern, i64)] = &[
    (ModelPattern::Contains("[1m]"), 1_000_000),
    (ModelPattern::Contains("-1m"), 1_000_000),
    (ModelPattern::Contains("gemini"), 1_000_000),
    (ModelPattern::Prefix("claude-"), 200_000),
    (ModelPattern::Exact("fable"), 200_000),
    (ModelPattern::Exact("opus"), 200_000),
    (ModelPattern::Exact("sonnet"), 200_000),
    (ModelPattern::Exact("haiku"), 200_000),
    (ModelPattern::Prefix("gpt-6-astra-mini"), 272_000),
    (ModelPattern::Prefix("gpt-6-nova"), 272_000),
    (ModelPattern::Prefix("gpt-5.6-luna"), 272_000),
    (ModelPattern::Prefix("gpt-5.4-mini"), 272_000),
    (ModelPattern::Prefix("gpt-5.5-terra"), 200_000),
    (ModelPattern::Prefix("gpt-6"), 400_000),
    (ModelPattern::Prefix("gpt-5"), 400_000),
    (ModelPattern::Prefix("gpt-4o"), 128_000),
    (ModelPattern::Prefix("o1"), 128_000),
    (ModelPattern::Prefix("o3"), 128_000),
    (ModelPattern::Prefix("o4"), 128_000),
];

const MODEL_FAMILIES: &[(&str, &str, bool)] = &[
    ("claude", "claude", true),
    ("fable", "claude", true),
    ("opus", "claude", true),
    ("sonnet", "claude", true),
    ("haiku", "claude", true),
    ("gpt", "gpt", false),
    ("codex", "codex", false),
    ("gemini", "gemini", true),
    ("llama", "llama", true),
    ("qwen", "qwen", true),
    ("deepseek", "deepseek", true),
    ("grok", "grok", true),
    ("glm", "glm", true),
    ("mistral", "mistral", false),
    ("codestral", "mistral", false),
    ("mixtral", "mistral", false),
    ("kimi", "kimi", false),
    ("moonshot", "kimi", false),
    ("minimax", "minimax", false),
    ("nova", "nova", false),
    ("sonar", "perplexity", false),
];

fn has_digit_suffix(token: &str, prefix: &str) -> bool {
    token
        .strip_prefix(prefix)
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

fn token_family(token: &str) -> Option<&'static str> {
    if let Some((_, family, _)) = MODEL_FAMILIES
        .iter()
        .find(|(keyword, _, _)| *keyword == token)
    {
        return Some(*family);
    }
    if token
        .strip_prefix('o')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
    {
        return Some("openai-o");
    }
    if token.strip_prefix("gpt").is_some_and(|rest| {
        !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit() || b == b'o')
    }) {
        return Some("gpt");
    }
    MODEL_FAMILIES
        .iter()
        .find(|(keyword, _, numbered)| *numbered && has_digit_suffix(token, keyword))
        .map(|(_, family, _)| *family)
}

/// Returns the family a model name belongs to, looking only past any vendor path.
pub fn model_family(model: &str) -> Option<&'static str> {
    let lower = model.trim().to_ascii_lowercase();
    lower
        .rsplit('/')
        .find(|segment| !segment.trim().is_empty())?
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(token_family)
}

const VISUAL_DECISION_MODELS: &[&str] = &["gemini-4-neon"];

/// Looks a model up in the model tables; an unlisted fact stays unknown instead of being guessed.
pub fn model_traits(model: &str) -> ModelTraits {
    let lower = model.trim().to_ascii_lowercase();
    ModelTraits {
        context_window: MODEL_CONTEXT_WINDOWS
            .iter()
            .find(|(pattern, _)| pattern.matches(&lower))
            .map(|(_, tokens)| *tokens),
        family: model_family(&lower),
        visual_decision: VISUAL_DECISION_MODELS.contains(&lower.as_str()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_id_and_alias_resolves_to_exactly_one_registered_provider() {
        for provider in ProviderId::ALL.iter().copied() {
            let registration = provider.registration();
            for raw in core::iter::once(&registration.id).chain(registration.aliases) {
                let owners = ProviderId::ALL
                    .iter()
                    .filter(|other| other.registration().matches(raw))
                    .count();
                assert_eq!(owners, 1, "{raw}");
                assert_eq!(ProviderId::resolve(raw), Some(provider), "{raw}");
                assert_eq!(canonical_provider_id(raw), registration.id, "{raw}");
                assert_eq!(
                    provider_display_name(raw),
                    registration.display_name,
                    "{raw}"
                );
                assert_eq!(crate::normalize_provider_key(raw), registration.id, "{raw}");
            }
            let harness = registration.bot_binding_harness;
            assert!(registration.matches(harness), "{harness}");
            assert_eq!(ProviderId::resolve(harness), Some(provider), "{harness}");
            assert!(
                harness == registration.id || harness == "claude-code",
                "{harness}: clients send the id of a new provider as its binding name"
            );
        }
        for retired in RETIRED_PROVIDERS {
            assert_eq!(ProviderId::resolve(retired.id), None);
            assert_eq!(provider_display_name(retired.id), retired.display_name);
        }
        assert_eq!(ProviderId::resolve(""), None);
        for api in DIRECT_APIS {
            assert_eq!(ProviderId::resolve(api.id), None);
            assert_eq!(provider_display_name(api.id), api.display_name);
        }
        assert_eq!(provider_display_name(" newcli "), "newcli");
        assert_eq!(canonical_provider_id(" Unlisted "), "Unlisted");
    }

    #[test]
    fn derived_lists_contain_every_registered_provider_and_keep_retired_ids_apart() {
        for provider in ProviderId::ALL {
            let registration = provider.registration();
            assert!(KNOWN_PROVIDER_IDS.contains(&registration.id));
            assert!(TRANSIT_PROVIDER_IDS.contains(&registration.id));
            assert_eq!(
                CLI_AUTO_UPDATE_PROVIDERS.contains(&registration.id),
                registration.managed_local_cli
            );
            assert_eq!(
                ACCOUNT_FAILOVER_PROVIDERS.contains(&registration.id),
                registration.stores_account_failover
            );
        }
        assert_eq!(
            KNOWN_PROVIDER_IDS.len(),
            ProviderId::ALL.len() + RETIRED_PROVIDERS.len()
        );
        assert!(TRANSIT_PROVIDER_IDS.contains(&"cursor"));
        assert!(!TRANSIT_PROVIDER_IDS.contains(&"gemini"));
        assert!(!CLI_AUTO_UPDATE_PROVIDERS.contains(&"cursor"));
        assert_eq!(
            ALLOWLIST_PREDATES_SEED_RECORD_IDS,
            &["claude", "codex", "agy", "cursor"]
        );
    }

    #[test]
    fn limit_scope_names_the_model_of_a_model_window_only() {
        let claude = ProviderId::Claude.registration().limit_scope;
        assert_eq!(claude.model_scope("weekly-opus"), Some("opus"));
        assert_eq!(claude.model_scope("seven_day_sonnet"), Some("sonnet"));
        assert_eq!(claude.model_scope("weekly"), None);
        let codex = ProviderId::Codex.registration().limit_scope;
        assert_eq!(codex.model_scope("weekly-opus"), None);
    }

    #[test]
    fn model_traits_read_tables_and_leave_unlisted_facts_unknown() {
        let neon = model_traits("Gemini-4-Neon");
        assert_eq!(neon.context_window, Some(1_000_000));
        assert_eq!(neon.family, Some("gemini"));
        assert!(neon.visual_decision);
        assert!(!model_traits("gemini-4-other").visual_decision);
        assert_eq!(model_traits("fable").family, Some("claude"));
        assert_eq!(model_traits("claude-x[1m]").context_window, Some(1_000_000));
        assert_eq!(model_traits("gpt-5.6-luna").context_window, Some(272_000));
        assert_eq!(model_traits("gpt-5.6").context_window, Some(400_000));
        assert_eq!(
            model_traits("brand-new-1"),
            ModelTraits {
                context_window: None,
                family: None,
                visual_decision: false,
            }
        );
    }

    #[cfg(not(feature = "synthetic-provider"))]
    #[test]
    fn synthetic_provider_is_off_in_default_builds() {
        for id in ["synthetic", "synthetic-cli", "synthetic-local"] {
            assert!(ProviderId::resolve(id).is_none(), "{id}");
            assert!(!KNOWN_PROVIDER_IDS.contains(&id), "{id}");
            assert!(!TRANSIT_PROVIDER_IDS.contains(&id), "{id}");
            assert!(!CLI_AUTO_UPDATE_PROVIDERS.contains(&id), "{id}");
            assert!(!ACCOUNT_FAILOVER_PROVIDERS.contains(&id), "{id}");
        }
    }

    #[test]
    fn model_windows_and_token_overlap_come_from_the_registry() {
        for provider in ProviderId::ALL {
            let registration = provider.registration();
            assert_eq!(
                usage_token_overlap(registration.id),
                registration.usage_tokens
            );
            if let LimitScope::AccountAndModel(windows) = registration.limit_scope {
                for window in windows {
                    for id in window.window_ids {
                        assert_eq!(window_model_scope(id), Some(window.model_scope));
                        assert_eq!(canonical_window_id(id), window.window_ids.first().copied());
                        assert!(window_covers_model(registration.id, id, window.model_scope));
                        assert!(!window_covers_model(registration.id, id, "never-seen"));
                        assert!(!window_covers_model("newcli", id, window.model_scope));
                    }
                }
            }
        }
        assert_eq!(window_model_scope("Model: alpha "), Some("alpha"));
        assert_eq!(window_model_scope("model:"), None);
        assert_eq!(window_model_scope("seven_day_oauth_apps"), None);
        assert_eq!(window_model_scope("한도"), None);
        assert!(window_covers_model("newcli", "model:Alpha", "alpha"));
        assert!(!window_covers_model("newcli", "model:alpha", "alpha-large"));
        assert!(!window_covers_model("codex", "model:gpt-5", "gpt-5"));
        assert!(!window_covers_model(
            "claude",
            "model:gpt-5",
            "gpt-5.4-mini"
        ));
        assert!(window_covers_model(
            "newcli",
            "model:opus",
            "claude-opus-5-5"
        ));
        assert_eq!(provider_window_model_scope("newcli", "5h-opus"), None);
        assert_eq!(
            provider_window_model_scope("codex", "seven_day_haiku"),
            None
        );
        assert_eq!(
            provider_window_model_scope("claude", "seven_day_haiku"),
            Some("haiku")
        );
        for (id, reasoning_outside_output) in [
            ("newcli", false),
            ("gemini", true),
            ("anthropic-messages", false),
            ("google-generate-content", true),
            ("openai-responses", true),
        ] {
            assert_eq!(
                usage_token_overlap(id),
                UsageTokenOverlap {
                    input_includes_cache_writes: false,
                    reasoning_outside_output,
                },
                "{id}"
            );
        }
    }

    #[test]
    fn model_family_reads_aliases_and_numbered_names_without_the_vendor_path() {
        for claude in [
            "fable",
            "fable5",
            "claude-fable-5-2",
            "opus",
            "anthropic/sonnet",
        ] {
            assert_eq!(model_family(claude), Some("claude"), "{claude}");
        }
        assert_eq!(model_family("o3-mini"), Some("openai-o"));
        assert_eq!(model_family("gpt4o"), Some("gpt"));
        assert_eq!(model_family("meta/llama3-70b"), Some("llama"));
        assert_eq!(model_family("never-seen-model"), None);
    }

    #[test]
    fn reserved_host_login_ids_cover_registered_and_future_providers() {
        for reserved in [
            "default",
            "DEFAULT",
            "host",
            "HOST",
            " host ",
            "default:claude",
            "DEFAULT:CLAUDE",
            "default:codex",
            "default:agy",
            "legacy:agy",
            "host:claude",
            "host:codex",
            "host:agy",
            "default:future-provider",
            "host:future-provider",
        ] {
            assert!(is_host_login_account_id(reserved), "{reserved}");
        }
        for provider in ProviderId::ALL {
            assert!(is_host_login_account_id(&alloc::format!(
                "default:{}",
                provider.id()
            )));
            assert!(is_host_login_account_id(&alloc::format!(
                "host:{}",
                provider.id()
            )));
            for alias in provider.registration().legacy_account_aliases {
                assert!(is_host_login_account_id(alias), "{alias}");
            }
        }
        for normal in ["", "   ", "work-claude", "acc-1", "default-work", "host-1"] {
            assert!(!is_host_login_account_id(normal), "{normal}");
        }
        assert!(account_source_is_host(Some(
            AccountSource::HostLogin.as_str()
        )));
        assert!(!account_source_is_host(Some(
            AccountSource::Registered.as_str()
        )));
        assert!(!account_source_is_host(None));
    }
}
