use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV: &str = "AGY_CLI_FORCE_FILE_TOKEN_STORAGE";

/// Resolved `AGY_HOME` environment details without reading or copying credential files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgyResolvedEnv {
    pub agy_home: String,
    pub env: BTreeMap<String, String>,
    pub legacy_fallback_used: bool,
}

/// Returns `true` when `id` is a legacy `agy` alias such as `default:agy` or `legacy:agy`.
pub fn is_legacy_agy_alias(id: &str) -> bool {
    matches!(id.trim(), "default:agy" | "legacy:agy")
}

/// Returns `true` when `dir` is an initialized `agy` home containing `settings.json` or `installation_id`.
pub fn is_agy_dir_initialized(dir: &Path) -> bool {
    dir.is_dir() && (dir.join("settings.json").exists() || dir.join("installation_id").exists())
}

/// Resolves the user's home directory from `HOME`, falling back to `data_dir`.
pub fn resolve_user_home_dir(data_dir: &Path) -> PathBuf {
    std::env::var("HOME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir.to_path_buf())
}

fn resolve_isolated_profile_path(data_dir: &Path, account: &Value) -> PathBuf {
    if let Some(raw_dir) = account
        .get("profileDir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let p = PathBuf::from(raw_dir);
        return if p.is_absolute() { p } else { data_dir.join(p) };
    }
    let id = account
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default");
    data_dir.join("profiles").join(id)
}

fn legacy_candidates(home_dir: &Path, env_agy_home: Option<&str>) -> Vec<(PathBuf, bool)> {
    let mut out = Vec::new();
    if let Some(raw_env) = env_agy_home.map(str::trim).filter(|s| !s.is_empty()) {
        out.push((PathBuf::from(raw_env), false));
    }
    out.push((home_dir.join(".gemini").join("antigravity-cli"), false));
    out.push((home_dir.join(".config").join("agy"), true));
    out.push((home_dir.join(".agy"), true));
    out
}

fn build_resolved(
    path: PathBuf,
    legacy_fallback_used: bool,
    force_file_token_storage: bool,
) -> AgyResolvedEnv {
    let agy_home = path.display().to_string();
    let mut env = BTreeMap::new();
    env.insert("AGY_HOME".to_string(), agy_home.clone());
    if force_file_token_storage {
        env.insert(
            AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV.to_string(),
            "1".to_string(),
        );
    }
    AgyResolvedEnv {
        agy_home,
        env,
        legacy_fallback_used,
    }
}

/// Resolves `AGY_HOME` for an `agy` account or host/legacy fallback using path existence checks only.
pub fn resolve_agy_account_env(
    data_dir: &Path,
    home_dir: &Path,
    env_agy_home: Option<&str>,
    account: Option<&Value>,
) -> AgyResolvedEnv {
    let is_legacy_alias = account
        .and_then(|acc| acc.get("id").and_then(Value::as_str))
        .is_some_and(is_legacy_agy_alias);
    let is_isolated = account.and_then(|acc| acc.get("profileIsolation").and_then(Value::as_str))
        == Some("isolated_dir");

    if is_isolated && !is_legacy_alias {
        let isolated_path =
            resolve_isolated_profile_path(data_dir, account.unwrap_or(&Value::Null));
        return build_resolved(isolated_path, false, true);
    }

    let candidates = legacy_candidates(home_dir, env_agy_home);
    if let Some((initialized, is_legacy)) = candidates
        .iter()
        .find(|(cand, _)| is_agy_dir_initialized(cand))
    {
        return build_resolved(initialized.clone(), *is_legacy, false);
    }
    if let Some((existing_dir, is_legacy)) = candidates.iter().find(|(cand, _)| cand.is_dir()) {
        return build_resolved(existing_dir.clone(), *is_legacy, false);
    }
    let default_path = env_agy_home
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir.join(".gemini").join("antigravity-cli"));
    build_resolved(default_path, false, false)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;

    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("af-agy-{label}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn isolated_dir_fails_closed_without_host_fallback_and_forces_file_token_storage() {
        let root = temp_root("isolated");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let legacy_dir = home_dir.join(".config").join("agy");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&legacy_dir).expect("legacy dir");
        fs::write(legacy_dir.join("installation_id"), "legacy-id").expect("write marker");

        let account = json!({
            "id": "acc-agy-1",
            "providerKind": "agy",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/acc-agy-1"
        });
        let isolated = data_dir.join("profiles/acc-agy-1");

        let uninitialized = resolve_agy_account_env(&data_dir, &home_dir, None, Some(&account));
        assert_eq!(uninitialized.agy_home, isolated.display().to_string());
        assert_eq!(
            uninitialized.env.get("AGY_HOME"),
            Some(&uninitialized.agy_home)
        );
        assert_eq!(
            uninitialized
                .env
                .get(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV)
                .map(String::as_str),
            Some("1")
        );
        assert!(!uninitialized.legacy_fallback_used);

        fs::create_dir_all(&isolated).expect("isolated dir");
        fs::write(isolated.join("settings.json"), "{}").expect("write settings");

        let direct = resolve_agy_account_env(&data_dir, &home_dir, None, Some(&account));
        assert_eq!(direct.agy_home, isolated.display().to_string());
        assert_eq!(
            direct
                .env
                .get(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV)
                .map(String::as_str),
            Some("1")
        );
        assert!(!direct.legacy_fallback_used);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn host_default_and_legacy_aliases_check_priority_order_without_reading_secrets() {
        let root = temp_root("host-order");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let dot_agy = home_dir.join(".agy");
        let cfg_agy = home_dir.join(".config").join("agy");
        let gemini_agy = home_dir.join(".gemini").join("antigravity-cli");
        let env_agy = root.join("custom-agy");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&dot_agy).expect("dot agy");
        fs::write(dot_agy.join("settings.json"), "{}").expect("dot agy marker");

        let r1 = resolve_agy_account_env(
            &data_dir,
            &home_dir,
            None,
            Some(&json!({ "id": "default:agy", "profileIsolation": "host_default" })),
        );
        assert_eq!(r1.agy_home, dot_agy.display().to_string());
        assert!(r1.legacy_fallback_used);
        assert!(!r1.env.contains_key(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV));

        fs::create_dir_all(&cfg_agy).expect("cfg agy");
        fs::write(cfg_agy.join("installation_id"), "cfg-id").expect("cfg marker");
        let r2 = resolve_agy_account_env(
            &data_dir,
            &home_dir,
            None,
            Some(&json!({ "id": "legacy:agy" })),
        );
        assert_eq!(r2.agy_home, cfg_agy.display().to_string());
        assert!(r2.legacy_fallback_used);

        fs::create_dir_all(&gemini_agy).expect("gemini agy");
        fs::write(gemini_agy.join("settings.json"), "{}").expect("gemini marker");
        let r3 = resolve_agy_account_env(&data_dir, &home_dir, None, None);
        assert_eq!(r3.agy_home, gemini_agy.display().to_string());
        assert!(!r3.legacy_fallback_used);

        fs::create_dir_all(&env_agy).expect("env agy");
        fs::write(env_agy.join("settings.json"), "{}").expect("env marker");
        let r4 = resolve_agy_account_env(
            &data_dir,
            &home_dir,
            Some(env_agy.to_str().expect("utf8")),
            None,
        );
        assert_eq!(r4.agy_home, env_agy.display().to_string());
        assert!(!r4.legacy_fallback_used);

        let _ = fs::remove_dir_all(&root);
    }
}
