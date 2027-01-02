use serde_json::{Map, Value};

use crate::settings::{
    BOTS_OPT_IN_BOOL_KEYS, LSP_OPT_IN_BOOL_KEYS, LimitResumeMode, PROVIDERS_OPT_IN_BOOL_KEYS,
    SESSIONS_BOOL_KEYS, default_settings_json, normalize_provider_id,
};
use crate::settings_contract::{
    invalid_patch, is_disable_target, is_valid_provider_account_id, is_valid_reasoning_effort,
};
use af_desk_db_core::DbError;
use af_desk_db_core::is_map_delete_container;

type Check = fn(&Value, &str) -> Result<(), String>;

#[derive(Clone, Copy)]
enum Rule {
    Known,
    Value(Check),
    Each(Check),
}

const ANY_NAME: &str = "*";
const PROVIDER_NAME: &str = "{provider}";

const ROLE_NAMES: &[&str] = &[
    "orchestrator",
    "pm",
    "agent",
    "worker",
    "reviewer",
    "proposer",
    "explorer",
    "researcher",
    "task",
    "readonly",
    "read-only",
];

const IMAGE_SIZES: &[&str] = &["1024x1024", "1536x1024", "1024x1536"];

const SETTINGS: &[(&str, Rule)] = &[
    ("schemaVersion", Rule::Known),
    ("autoCompactThresholdPercent", Rule::Known),
    ("appearance.theme", Rule::Known),
    ("appearance.language", Rule::Known),
    ("compaction.autoCompactThresholdPercent", Rule::Known),
    (
        "compaction.idleCompactEnabled",
        Rule::Value(boolean_or_null),
    ),
    (
        "compaction.idleCompactMinUsedPercent",
        Rule::Value(idle_percent_or_null),
    ),
    ("followups.enabled", Rule::Known),
    ("followups.sendOnClick", Rule::Known),
    ("automations.enabled", Rule::Known),
    ("worktrees.cleanup", Rule::Known),
    ("worktrees.afterDays", Rule::Known),
    ("sessions.limitResumeMode", Rule::Value(limit_resume_mode)),
    ("sessions.teamTurnLimit", Rule::Known),
    ("updates.mode", Rule::Known),
    ("factory.lessonsAutoInject", Rule::Known),
    ("autonomy.ownerCap", Rule::Known),
    ("autonomy.unattendedCap", Rule::Known),
    ("skills.autoLoad", Rule::Value(boolean_or_null)),
    ("mcp.remoteRegistryHosts", Rule::Known),
    ("desktop.launchAtLogin", Rule::Known),
    ("desktop.closeToTray", Rule::Known),
    ("desktop.keepAwake", Rule::Known),
    ("desktop.nativeBrowser", Rule::Known),
    ("notifications.toasts", Rule::Known),
    ("notifications.browser", Rule::Known),
    ("notifications.sound", Rule::Known),
    ("notifications.categories.needs_you", Rule::Known),
    ("notifications.categories.failure", Rule::Known),
    ("notifications.categories.factory", Rule::Known),
    ("notifications.categories.automation", Rule::Known),
    ("notifications.categories.turn_completed", Rule::Known),
    ("voice.dictation.engine", Rule::Known),
    ("voice.dictation.language", Rule::Known),
    ("voice.dictation.pushToTalkShortcut", Rule::Known),
    ("voice.dictation.local.model", Rule::Known),
    ("voice.readAloud.enabled", Rule::Known),
    ("voice.readAloud.engine", Rule::Known),
    ("voice.readAloud.voice", Rule::Known),
    ("voice.readAloud.content", Rule::Known),
    ("voice.readAloud.announceSpeaker", Rule::Known),
    ("voice.readAloud.onlyWhenUnfocused", Rule::Known),
    ("voice.readAloud.quietHours.start", Rule::Known),
    ("voice.readAloud.quietHours.end", Rule::Known),
    ("voice.readAloud.quietHours.timezone", Rule::Known),
    ("imageGeneration.engine", Rule::Known),
    ("imageGeneration.quality", Rule::Known),
    ("imageGeneration.dailyCap", Rule::Known),
    ("imageGeneration.defaultSize", Rule::Value(image_size)),
    ("imageGeneration.projects.*.engine", Rule::Known),
    ("imageGeneration.projects.*.quality", Rule::Known),
    ("imageGeneration.projects.*.dailyCap", Rule::Known),
    (
        "imageGeneration.projects.*.defaultSize",
        Rule::Value(image_size),
    ),
    ("tokenSaver.default", Rule::Known),
    ("tokenSaver.projects.*.level", Rule::Known),
    ("models.favorites", Rule::Each(model_reference)),
    ("models.hidden.{provider}", Rule::Known),
    ("models.custom.{provider}", Rule::Each(custom_model)),
    ("utilityModel.provider", Rule::Value(utility_provider)),
    ("utilityModel.model", Rule::Known),
    ("utilityModel.jobs.followups", Rule::Known),
    ("utilityModel.jobs.readAloudSummary", Rule::Known),
    ("utilityModel.jobs.sessionTitles", Rule::Known),
    ("utilityModel.jobs.noticeSummaries", Rule::Known),
    ("utilityModel.jobs.handoffSummaries", Rule::Known),
    ("usage.budgets", Rule::Each(usage_budget)),
    ("usage.prices", Rule::Each(usage_price)),
    ("af.progress.providerBackoffDeadlineMs", Rule::Known),
    ("af.progress.ciDeadlineMs", Rule::Known),
    ("af.progress.workerTurnDeadlineMs", Rule::Known),
    ("af.progress.maxRetries", Rule::Known),
    ("af.workflowDefaults.*.provider", Rule::Known),
    ("af.workflowDefaults.*.model", Rule::Known),
    ("af.workflowDefaults.*.effort", Rule::Known),
    (
        "af.workflowDefaults.*.steps.*.provider",
        Rule::Value(provider_or_null),
    ),
    (
        "af.workflowDefaults.*.steps.*.model",
        Rule::Value(text_or_null),
    ),
    (
        "af.workflowDefaults.*.steps.*.effort",
        Rule::Value(effort_or_null),
    ),
    ("projects.*.approvedSkills", Rule::Known),
    ("projects.*.approvedSkillsVersion", Rule::Known),
    ("projects.*.skillSourceChoices.*", Rule::Known),
    ("skillSourceChoices.*", Rule::Known),
    ("projects.*.autonomy", Rule::Known),
    ("projects.*.provider", Rule::Known),
    ("projects.*.defaultProvider", Rule::Known),
    ("projects.*.accountId", Rule::Value(account_or_null)),
    (
        "projects.*.defaultAccounts.{provider}",
        Rule::Value(account_or_null),
    ),
    (
        "projects.defaultAccounts.*.{provider}",
        Rule::Value(account_or_null),
    ),
    ("projects.*.model", Rule::Known),
    ("projects.*.effort", Rule::Value(effort_or_null)),
    ("providers.default", Rule::Value(provider_choice)),
    ("providers.disabled", Rule::Known),
    ("providers.allowlist", Rule::Known),
    ("providers.defaultModels", Rule::Known),
    ("providers.blackboxModels", Rule::Known),
    ("providers.httpEndpointHosts", Rule::Known),
    ("providers.agyReadOnlySandbox", Rule::Known),
    ("providers.autoSwitchOnLimit", Rule::Known),
    ("providers.autoFailoverScopes.bots", Rule::Known),
    ("providers.autoFailoverScopes.sessions", Rule::Known),
    ("providers.failoverCooldownMs", Rule::Known),
    ("providers.accountFailover", Rule::Known),
    ("providers.cliAutoUpdate", Rule::Known),
    ("providers.fallbacks.*", Rule::Each(model_reference)),
    (
        "providers.projects.*.*.provider",
        Rule::Value(provider_choice),
    ),
    ("providers.projects.*.*.accountId", Rule::Known),
    ("providers.projects.*.*.model", Rule::Known),
    ("providers.projects.*.*.effort", Rule::Known),
    (
        "providers.projects.*.*.fallback",
        Rule::Each(model_reference),
    ),
    ("providers.projects.*.*.timeoutMs", Rule::Known),
];

const NAME_GROUPS: &[(&str, &[&str])] = &[
    ("lsp", LSP_OPT_IN_BOOL_KEYS),
    ("sessions", SESSIONS_BOOL_KEYS),
    ("bots", BOTS_OPT_IN_BOOL_KEYS),
    ("providers", PROVIDERS_OPT_IN_BOOL_KEYS),
    ("tokenSaver.roles", ROLE_NAMES),
];

fn is_registered_provider(id: &str) -> bool {
    is_disable_target(normalize_provider_id(id))
}

fn boolean_or_null(value: &Value, label: &str) -> Result<(), String> {
    if value.is_boolean() || value.is_null() {
        return Ok(());
    }
    Err(format!("{label} must be a boolean or null"))
}

fn limit_resume_mode(value: &Value, label: &str) -> Result<(), String> {
    if value.as_str().and_then(LimitResumeMode::parse).is_some() {
        return Ok(());
    }
    Err(format!("{label} must be manual, notify, or auto_resume"))
}

fn idle_percent_or_null(value: &Value, label: &str) -> Result<(), String> {
    match value.as_i64() {
        Some(percent) if (40..=90).contains(&percent) => Ok(()),
        None if value.is_null() => Ok(()),
        _ => Err(format!(
            "{label} must be an integer between 40 and 90, or null"
        )),
    }
}

fn text_or_null(value: &Value, label: &str) -> Result<(), String> {
    if value.is_null() || value.as_str().is_some_and(|text| !text.trim().is_empty()) {
        return Ok(());
    }
    Err(format!("{label} must be a non-empty string or null"))
}

fn effort_or_null(value: &Value, label: &str) -> Result<(), String> {
    if value.is_null() || value.as_str().is_some_and(is_valid_reasoning_effort) {
        return Ok(());
    }
    Err(format!(
        "{label} must be minimal, low, medium, high, xhigh, max, or null"
    ))
}

fn account_or_null(value: &Value, label: &str) -> Result<(), String> {
    if value.is_null() || value.as_str().is_some_and(is_valid_provider_account_id) {
        return Ok(());
    }
    Err(format!("{label} must be a provider account id or null"))
}

fn image_size(value: &Value, label: &str) -> Result<(), String> {
    if value
        .as_str()
        .is_some_and(|size| IMAGE_SIZES.contains(&size))
    {
        return Ok(());
    }
    Err(format!("{label} must be one of {}", IMAGE_SIZES.join(", ")))
}

fn provider_or_null(value: &Value, label: &str) -> Result<(), String> {
    if value.is_null() || value.as_str().is_some_and(is_registered_provider) {
        return Ok(());
    }
    Err(format!("{label} has unknown provider {value}"))
}

fn provider_choice(value: &Value, label: &str) -> Result<(), String> {
    if value.as_str().is_some_and(|id| id.trim() == "auto") {
        return Ok(());
    }
    provider_or_null(value, label)
}

fn utility_provider(value: &Value, label: &str) -> Result<(), String> {
    if value
        .as_str()
        .is_some_and(|id| matches!(id, "none" | "off" | "disabled"))
    {
        return Ok(());
    }
    provider_choice(value, label)
}

fn entry_fields<'a>(
    value: &'a Value,
    label: &str,
    known: &[&str],
) -> Result<&'a Map<String, Value>, String> {
    let fields = value
        .as_object()
        .ok_or_else(|| format!("{label} must be an object"))?;
    match fields.keys().find(|name| !known.contains(&name.as_str())) {
        Some(name) => Err(format!("Unknown setting '{label}.{name}'")),
        None => Ok(fields),
    }
}

fn entry_provider(fields: &Map<String, Value>, label: &str) -> Result<(), String> {
    match fields.get("provider") {
        Some(id) if !id.is_null() => provider_or_null(id, &format!("{label}.provider")),
        _ => Err(format!("{label}.provider is required")),
    }
}

fn model_reference(value: &Value, label: &str) -> Result<(), String> {
    let fields = entry_fields(value, label, &["provider", "model", "effort", "accountId"])?;
    entry_provider(fields, label)
}

fn custom_model(value: &Value, label: &str) -> Result<(), String> {
    entry_fields(value, label, &["id", "label"]).map(|_| ())
}

fn usage_budget(value: &Value, label: &str) -> Result<(), String> {
    entry_fields(
        value,
        label,
        &[
            "id",
            "projectId",
            "period",
            "limitUsd",
            "warnAtPercent",
            "enabled",
        ],
    )?;
    validate_usage_budget(value, label)
}

fn usage_price(value: &Value, label: &str) -> Result<(), String> {
    let fields = entry_fields(
        value,
        label,
        &[
            "provider",
            "model",
            "label",
            "inputPerMTok",
            "outputPerMTok",
            "cacheReadPerMTok",
            "cacheWritePerMTok",
            "asOf",
            "sourceUrl",
        ],
    )?;
    entry_provider(fields, label)?;
    validate_usage_price(value, label)
}

fn require_text(fields: &Map<String, Value>, name: &str, label: &str) -> Result<(), String> {
    if fields
        .get(name)
        .and_then(Value::as_str)
        .is_some_and(|text| !text.trim().is_empty())
    {
        return Ok(());
    }
    Err(format!("{label}.{name} must be a non-empty string"))
}

pub fn validate_usage_percent(value: &Value, label: &str) -> Result<(), String> {
    match value.as_i64() {
        Some(percent) if (1..=100).contains(&percent) => Ok(()),
        _ => Err(format!("{label} must be an integer between 1 and 100")),
    }
}

pub fn validate_usage_budget(value: &Value, label: &str) -> Result<(), String> {
    let budget = value
        .as_object()
        .ok_or_else(|| format!("{label} must be an object"))?;
    require_text(budget, "id", label)?;
    if budget.get("projectId").is_some_and(|id| !id.is_null())
        && require_text(budget, "projectId", label).is_err()
    {
        return Err(format!(
            "{label}.projectId must be a non-empty string or null"
        ));
    }
    if !matches!(
        budget.get("period").and_then(Value::as_str),
        Some("daily" | "monthly")
    ) {
        return Err(format!("{label}.period must be daily or monthly"));
    }
    if !budget
        .get("limitUsd")
        .and_then(Value::as_f64)
        .is_some_and(|limit| limit.is_finite() && limit > 0.0)
    {
        return Err(format!("{label}.limitUsd must be greater than 0"));
    }
    if let Some(warn) = budget.get("warnAtPercent").filter(|warn| !warn.is_null()) {
        validate_usage_percent(warn, &format!("{label}.warnAtPercent"))?;
    }
    if budget
        .get("enabled")
        .is_some_and(|enabled| !enabled.is_null() && !enabled.is_boolean())
    {
        return Err(format!("{label}.enabled must be a boolean"));
    }
    Ok(())
}

pub fn validate_usage_price(value: &Value, label: &str) -> Result<(), String> {
    let price = value
        .as_object()
        .ok_or_else(|| format!("{label} must be an object"))?;
    require_text(price, "provider", label)?;
    require_text(price, "model", label)?;
    for name in [
        "inputPerMTok",
        "outputPerMTok",
        "cacheReadPerMTok",
        "cacheWritePerMTok",
    ] {
        if price.get(name).is_some_and(|rate| {
            !rate.is_null()
                && !rate
                    .as_f64()
                    .is_some_and(|rate| rate.is_finite() && rate >= 0.0)
        }) {
            return Err(format!("{label}.{name} must be non-negative"));
        }
    }
    Ok(())
}

fn collect_default_names(value: &Value, prefix: &str, names: &mut Vec<(String, Rule)>) {
    let Some(fields) = value.as_object() else {
        return;
    };
    for (name, value) in fields {
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        if value.is_object() {
            collect_default_names(value, &path, names);
        } else if !value.is_array() {
            names.push((path, Rule::Known));
        }
    }
}

fn known_settings() -> Vec<(String, Rule)> {
    let mut names: Vec<_> = SETTINGS
        .iter()
        .map(|(path, rule)| ((*path).to_string(), *rule))
        .collect();
    for (section, keys) in NAME_GROUPS {
        names.extend(
            keys.iter()
                .map(|key| (format!("{section}.{key}"), Rule::Known)),
        );
    }
    let role_paths = crate::settings_contract::ROLE_DEFAULT_KEYS
        .iter()
        .map(|role| format!("providers.{role}"))
        .chain(
            ROLE_NAMES
                .iter()
                .map(|role| format!("providers.roles.{role}")),
        );
    for role in role_paths {
        names.push((format!("{role}.provider"), Rule::Value(provider_choice)));
        names.push((format!("{role}.accountId"), Rule::Value(account_or_null)));
        names.push((format!("{role}.model"), Rule::Value(role_model)));
        names.push((format!("{role}.effort"), Rule::Value(effort_or_null)));
    }
    collect_default_names(&default_settings_json(), "", &mut names);
    names
}

fn role_model(value: &Value, label: &str) -> Result<(), String> {
    if value.is_null() || value.is_string() {
        return Ok(());
    }
    Err(format!("{label} must be a string or null"))
}

fn names_below<'n>(names: &[(&'n str, Rule)], name: &str) -> Vec<(&'n str, Rule)> {
    names
        .iter()
        .filter_map(|(path, rule)| {
            let (head, rest) = path.split_once('.').unwrap_or((*path, ""));
            let matches = match head {
                ANY_NAME => true,
                PROVIDER_NAME => is_registered_provider(name),
                _ => head == name,
            };
            matches.then_some((rest, *rule))
        })
        .collect()
}

fn check_leaf(rule: Rule, value: &Value, saved: &[&Value], label: &str) -> Result<(), String> {
    match rule {
        Rule::Known => Ok(()),
        Rule::Value(check) => check(value, label),
        Rule::Each(check) => {
            let entries = value
                .as_array()
                .ok_or_else(|| format!("{label} must be an array"))?;
            for (index, entry) in entries.iter().enumerate() {
                if !is_saved_entry(entry, saved) {
                    check(entry, &format!("{label}[{index}]"))?;
                }
            }
            Ok(())
        }
    }
}

fn is_saved_entry(entry: &Value, saved: &[&Value]) -> bool {
    saved
        .iter()
        .filter_map(|value| value.as_array())
        .any(|entries| entries.contains(entry))
}

fn only_keeps_saved_entries(value: &Value, saved: &[&Value]) -> bool {
    saved.iter().any(|saved| saved.is_array())
        && value
            .as_array()
            .is_some_and(|entries| entries.iter().all(|entry| is_saved_entry(entry, saved)))
}

fn check_fields<'a>(
    fields: &'a Map<String, Value>,
    saved: &[&Value],
    names: &[(&str, Rule)],
    path: &mut Vec<&'a str>,
) -> Result<(), String> {
    let deletes_on_null = is_map_delete_container(path);
    for (name, value) in fields {
        let saved: Vec<&Value> = saved.iter().filter_map(|value| value.get(name)).collect();
        if saved.contains(&value)
            || (deletes_on_null && value.is_null())
            || only_keeps_saved_entries(value, &saved)
        {
            continue;
        }
        let below = names_below(names, name);
        if below.is_empty() {
            let parent = path.join(".");
            if names
                .iter()
                .any(|(path, _)| path.starts_with(PROVIDER_NAME))
            {
                return Err(format!("Unknown provider '{name}' in {parent}"));
            }
            path.push(name);
            return Err(format!("Unknown setting '{}'", path.join(".")));
        }
        path.push(name);
        let label = path.join(".");
        let rules: Vec<Rule> = below
            .iter()
            .filter(|(rest, _)| rest.is_empty())
            .map(|(_, rule)| *rule)
            .collect();
        if rules.is_empty() {
            match value {
                Value::Object(fields) => check_fields(fields, &saved, &below, path)?,
                Value::Null => {}
                _ => return Err(format!("{label} must be an object")),
            }
        }
        for rule in rules {
            check_leaf(rule, value, &saved, &label)?;
        }
        path.pop();
    }
    Ok(())
}

fn count_budget_id(budgets: &Value, id: &str) -> usize {
    budgets
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry.get("id").and_then(Value::as_str).map(str::trim) == Some(id))
        .count()
}

fn check_new_budget_ids(patch: &Value, saved: &[&Value]) -> Result<(), String> {
    let Some(budgets) = patch.pointer("/usage/budgets") else {
        return Ok(());
    };
    let ids = budgets
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("id")?.as_str().map(str::trim));
    for id in ids {
        let already_saved = saved
            .iter()
            .filter_map(|value| value.pointer("/usage/budgets"))
            .map(|budgets| count_budget_id(budgets, id))
            .max()
            .unwrap_or_default();
        if count_budget_id(budgets, id) > already_saved.max(1) {
            return Err(format!("duplicate usage.budgets id '{id}'"));
        }
    }
    Ok(())
}

pub fn validate_changed_settings(
    patch: &Value,
    saved: &Value,
    saved_usage: &Value,
) -> Result<(), DbError> {
    let Some(fields) = patch.as_object() else {
        return Err(invalid_patch("settings must be an object"));
    };
    let names = known_settings();
    let names: Vec<(&str, Rule)> = names
        .iter()
        .map(|(path, rule)| (path.as_str(), *rule))
        .collect();
    let usage = serde_json::json!({ "usage": saved_usage });
    let saved = [saved, &usage];
    check_fields(fields, &saved, &names, &mut Vec::new())
        .and_then(|()| check_new_budget_ids(patch, &saved))
        .map_err(invalid_patch)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS_SOURCE: &str =
        include_str!("../../../../app/packages/contracts/src/settings.ts");
    const TOKEN_SAVER_SOURCE: &str =
        include_str!("../../../../app/packages/contracts/src/token-saver.ts");

    fn without_block_comments(source: &str) -> String {
        let mut parts = source.split("/*");
        let mut code = parts.next().unwrap_or_default().to_string();
        for part in parts {
            code.push_str(part.split_once("*/").expect("closed comment").1);
        }
        code
    }

    fn declaration<'a>(sources: &'a [String], name: &str) -> Option<&'a str> {
        let start = format!("const {name} = ");
        sources
            .iter()
            .find_map(|source| source.split_once(&start).map(|(_, rest)| rest))
    }

    fn is_object(expression: &str) -> bool {
        let compact: String = expression.split_whitespace().take(2).collect();
        compact.starts_with("z.object(") || compact.starts_with("z.preprocess(")
    }

    fn entries(expression: &str) -> Vec<&str> {
        let body = expression.split_once(".object(").expect("object schema").1;
        let body = body.trim_start().strip_prefix('{').expect("object literal");
        let mut depth = 0usize;
        let mut start = 0;
        let mut found = Vec::new();
        for (index, character) in body.char_indices() {
            match character {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth == 0 => {
                    found.push(&body[start..index]);
                    break;
                }
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    found.push(&body[start..index]);
                    start = index + 1;
                }
                _ => {}
            }
        }
        found
            .into_iter()
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .collect()
    }

    fn contract_names(sources: &[String], expression: &str, prefix: &str, names: &mut Vec<String>) {
        for entry in entries(expression) {
            let (key, value) = entry.split_once(':').expect("keyed entry");
            let path = format!("{prefix}{}", key.trim());
            let value = value.trim();
            let head = value
                .split(|c: char| !c.is_ascii_alphanumeric())
                .next()
                .unwrap_or_default();
            let nested = if is_object(value) {
                Some(value)
            } else {
                declaration(sources, head).filter(|schema| is_object(schema))
            };
            match nested {
                Some(schema) => contract_names(sources, schema, &format!("{path}."), names),
                None => names.push(path),
            }
        }
    }

    #[test]
    fn every_contract_setting_name_is_registered() {
        let sources = [SETTINGS_SOURCE, TOKEN_SAVER_SOURCE].map(without_block_comments);
        let schema = declaration(&sources, "SettingsObject").expect("settings schema");
        let mut contract = Vec::new();
        contract_names(&sources, schema, "", &mut contract);
        for expected in [
            "providers.orchestrator.model",
            "af.progress.maxRetries",
            "tokenSaver.roles.pm",
            "compaction.idleCompactEnabled",
            "skills.autoLoad",
        ] {
            assert!(contract.iter().any(|name| name == expected), "{expected}");
        }

        let registered = known_settings();
        let registered: Vec<(&str, Rule)> = registered
            .iter()
            .map(|(path, rule)| (path.as_str(), *rule))
            .collect();
        let missing: Vec<&String> = contract
            .iter()
            .filter(|name| {
                name.split('.')
                    .fold(registered.clone(), |names, part| names_below(&names, part))
                    .is_empty()
            })
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }
}
