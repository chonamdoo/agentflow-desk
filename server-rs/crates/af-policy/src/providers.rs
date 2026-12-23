#[cfg(all(feature = "synthetic-provider", not(debug_assertions)))]
compile_error!("synthetic-provider is test-only and must never be enabled in release builds");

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
    pub bot_binding_harness: &'static str,
    pub display_name: &'static str,
    pub allowlist_enrollment: AllowlistEnrollment,
    pub managed_local_cli: bool,
    pub stores_account_failover: bool,
    pub usage_mode: UsageMode,
    pub usage_tokens: UsageTokenOverlap,
    pub limit_scope: LimitScope,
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
        bot_binding_harness: "claude-code",
        display_name: "Claude",
        allowlist_enrollment: AllowlistEnrollment::PredatesSeedRecord,
        managed_local_cli: true,
        stores_account_failover: true,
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
                window_ids: &["weekly-sonnet", "seven_day_sonnet"],
                model_scope: "sonnet",
            },
        ]),
    },
    Codex => ProviderRegistration {
        id: "codex",
        aliases: &[],
        bot_binding_harness: "codex",
        display_name: "Codex",
        allowlist_enrollment: AllowlistEnrollment::PredatesSeedRecord,
        managed_local_cli: true,
        stores_account_failover: true,
        usage_mode: UsageMode::CumulativeThread,
        usage_tokens: UsageTokenOverlap {
            input_includes_cache_writes: true,
            reasoning_outside_output: false,
        },
        limit_scope: LimitScope::Account,
    },
    Agy => ProviderRegistration {
        id: "agy",
        aliases: &["antigravity"],
        bot_binding_harness: "agy",
        display_name: "Antigravity",
        allowlist_enrollment: AllowlistEnrollment::PredatesSeedRecord,
        managed_local_cli: true,
        stores_account_failover: true,
        usage_mode: UsageMode::DeduplicatedAcpSession,
        usage_tokens: UsageTokenOverlap {
            input_includes_cache_writes: false,
            reasoning_outside_output: true,
        },
        limit_scope: LimitScope::Account,
    },
    #[cfg(feature = "synthetic-provider")]
    Synthetic => ProviderRegistration {
        id: "synthetic",
        aliases: &["synthetic-cli"],
        bot_binding_harness: "synthetic",
        display_name: "Synthetic",
        allowlist_enrollment: AllowlistEnrollment::FillOnce,
        managed_local_cli: true,
        stores_account_failover: false,
        usage_mode: UsageMode::PerTurnDelta,
        usage_tokens: UsageTokenOverlap {
            input_includes_cache_writes: false,
            reasoning_outside_output: false,
        },
        limit_scope: LimitScope::Account,
    },
    #[cfg(feature = "synthetic-provider")]
    SyntheticLocal => ProviderRegistration {
        id: "synthetic-local",
        aliases: &[],
        bot_binding_harness: "synthetic-local",
        display_name: "Synthetic Local",
        allowlist_enrollment: AllowlistEnrollment::FillOnce,
        managed_local_cli: false,
        stores_account_failover: false,
        usage_mode: UsageMode::PerTurnDelta,
        usage_tokens: UsageTokenOverlap {
            input_includes_cache_writes: false,
            reasoning_outside_output: false,
        },
        limit_scope: LimitScope::Account,
    },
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

/// Replaces a registered alias with its canonical id and leaves every other value trimmed but unchanged.
pub fn canonical_provider_id(raw: &str) -> &str {
    let key = raw.trim();
    ProviderId::ALL
        .iter()
        .map(|provider| provider.registration())
        .find(|registration| registration.is_alias(key))
        .map_or(key, |registration| registration.id)
}

struct RetiredProvider {
    id: &'static str,
    transit: bool,
}

const RETIRED_PROVIDERS: &[RetiredProvider] = &[
    RetiredProvider {
        id: "cursor",
        transit: true,
    },
    RetiredProvider {
        id: "gemini",
        transit: false,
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

const MODEL_FAMILIES: &[(&str, &str)] = &[
    ("claude", "claude"),
    ("fable", "claude"),
    ("opus", "claude"),
    ("sonnet", "claude"),
    ("haiku", "claude"),
    ("gpt", "gpt"),
    ("codex", "codex"),
    ("gemini", "gemini"),
];

const VISUAL_DECISION_MODELS: &[&str] = &["gemini-4-neon"];

/// Looks a model up in the model tables; an unlisted fact stays unknown instead of being guessed.
pub fn model_traits(model: &str) -> ModelTraits {
    let lower = model.trim().to_ascii_lowercase();
    ModelTraits {
        context_window: MODEL_CONTEXT_WINDOWS
            .iter()
            .find(|(pattern, _)| pattern.matches(&lower))
            .map(|(_, tokens)| *tokens),
        family: lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .find_map(|token| {
                MODEL_FAMILIES
                    .iter()
                    .find(|(keyword, _)| *keyword == token)
                    .map(|(_, family)| *family)
            }),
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
        }
        assert_eq!(ProviderId::resolve(""), None);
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
}
