use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use af_protocol::policy::{
    collect_protected_login_dirs_with_env, fold_path_case, normalize_lexical_path,
    normalize_slash_path, path_equals_or_under_folded, resolve_path_for_policy,
    resolve_path_for_policy_strict, usual_path_spelling,
};

use super::{IsolationScope, SupportedProvider};

const VAULT_DIR: &str = "vault";
const PROFILES_DIR: &str = "profiles";
const KEY_FILES: [&str; 3] = [
    crate::provider_secrets_store::SECRETS_FILE_NAME,
    af_vault::VAULT_FILE_NAME,
    af_vault::keychain_file::KEY_FILE_NAME,
];
const SANDBOX_EXEC_BIN: &str = "/usr/bin/sandbox-exec";

pub type DenyArgs = fn(&mut Vec<String>, &LoginDenyRun<'_>) -> bool;
pub type WriteDirs = fn(&LoginDenyRun<'_>) -> Vec<PathBuf>;

#[derive(Debug, Clone, Copy)]
pub enum LoginDirRule {
    Argv(DenyArgs),
    ArgvWithWrapper(DenyArgs, WriteDirs),
    AcpSettings,
    NoFileTools,
}

impl LoginDirRule {
    pub fn closes(self, args: &mut Vec<String>, run: &LoginDenyRun<'_>) -> bool {
        match self {
            Self::Argv(deny) => deny(args, run),
            Self::ArgvWithWrapper(deny, _) => {
                deny(args, run);
                false
            }
            Self::AcpSettings => true,
            Self::NoFileTools => false,
        }
    }

    pub fn write_dirs(self, run: &LoginDenyRun<'_>) -> Vec<PathBuf> {
        match self {
            Self::ArgvWithWrapper(_, write_dirs) => write_dirs(run),
            Self::Argv(_) | Self::AcpSettings | Self::NoFileTools => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WriteBoundary {
    #[default]
    Standard,
    BotWorkspace,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LoginDirGuard {
    #[default]
    Wrapper,
    Cli(SupportedProvider),
    Unguarded,
}

impl LoginDirGuard {
    pub const fn for_turn(
        provider: SupportedProvider,
        isolation: IsolationScope,
        cli_sandboxed: bool,
    ) -> Self {
        if cli_sandboxed || matches!(isolation, IsolationScope::Bot) {
            Self::Cli(provider)
        } else {
            Self::Unguarded
        }
    }
}

fn resolved(path: &Path) -> PathBuf {
    resolve_path_for_policy_strict(path).unwrap_or_else(|| path.to_path_buf())
}

fn same_dir(left: &Path, right: &Path) -> bool {
    login_name_key(left) == login_name_key(right)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginDirs {
    key_stores: Vec<PathBuf>,
    account_roots: Vec<PathBuf>,
    custom_config_dirs: Vec<PathBuf>,
    own: Vec<PathBuf>,
    load_error: Option<String>,
}

impl LoginDirs {
    pub fn for_data_dir(data_dir: &Path) -> Self {
        let mut account_roots = vec![resolved(&data_dir.join(PROFILES_DIR))];
        for name in crate::providers::registered_descriptors()
            .filter_map(|descriptor| descriptor.login_store)
            .flat_map(|store| store.data_dirs)
        {
            let root = resolved(&data_dir.join(name));
            if !account_roots.contains(&root) {
                account_roots.push(root);
            }
        }
        let home_dir = crate::agy_account::resolve_user_home_dir(data_dir);
        let mut custom_config_dirs = Vec::new();
        let mut load_error = None;
        match crate::providers::runtime_settings::configured_config_dirs(data_dir, &home_dir) {
            Ok(dirs) => {
                for cfg_dir in dirs {
                    let root = resolved(&cfg_dir);
                    if !account_roots.contains(&root) && !custom_config_dirs.contains(&root) {
                        custom_config_dirs.push(root);
                    }
                }
            }
            Err(err) => {
                eprintln!("warning: failed to load configured runtime config_dirs: {err}");
                load_error = Some(err);
            }
        }
        Self {
            key_stores: std::iter::once(VAULT_DIR)
                .chain(KEY_FILES)
                .map(|name| resolved(&data_dir.join(name)))
                .collect(),
            account_roots,
            custom_config_dirs,
            own: Vec::new(),
            load_error,
        }
    }

    pub fn for_turn(data_dir: &Path, env: &BTreeMap<String, String>) -> Self {
        registered_provider_home_env_vars()
            .into_iter()
            .filter_map(|(key, _)| env.get(key))
            .fold(Self::for_data_dir(data_dir), |dirs, value| {
                dirs.with_own(Path::new(value.trim()))
            })
    }

    pub fn with_own(mut self, dir: &Path) -> Self {
        let dir = resolved(dir);
        let is_account_dir = dir
            .parent()
            .is_some_and(|parent| self.account_roots.iter().any(|root| same_dir(root, parent)));
        let is_custom_config_dir = self
            .custom_config_dirs
            .iter()
            .any(|cfg| same_dir(cfg, &dir));
        if (is_account_dir || is_custom_config_dir) && !self.own.contains(&dir) {
            self.own.push(dir);
        }
        self
    }

    pub fn roots(&self) -> impl Iterator<Item = &Path> {
        self.key_stores
            .iter()
            .chain(&self.account_roots)
            .chain(&self.custom_config_dirs)
            .map(PathBuf::as_path)
    }

    pub fn own(&self) -> &[PathBuf] {
        &self.own
    }

    pub fn closed(&self) -> Vec<PathBuf> {
        let mut closed = self.key_stores.clone();
        if self.load_error.is_some() {
            closed.push(PathBuf::from("/"));
            return closed;
        }
        for cfg in &self.custom_config_dirs {
            if !self.own.iter().any(|own| same_dir(own, cfg)) {
                closed.push(cfg.clone());
            }
        }
        for root in &self.account_roots {
            if !self
                .own
                .iter()
                .any(|own| own.parent().is_some_and(|parent| same_dir(parent, root)))
            {
                closed.push(root.clone());
                continue;
            }
            let mut others: Vec<PathBuf> = std::fs::read_dir(root)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| !self.own.iter().any(|own| same_dir(own, path)))
                .collect();
            others.sort();
            closed.extend(others);
        }
        closed
    }

    pub fn blocks(&self, path: &Path) -> bool {
        if self.load_error.is_some() {
            return true;
        }
        let is_closed = |path: &Path| {
            let key = login_name_key(path);
            let under = |dir: &Path| path_equals_or_under_folded(&key, &login_name_key(dir));
            self.roots().any(under) && !self.own.iter().any(|own| under(own))
        };
        is_closed(path) || resolve_path_for_policy_strict(path).is_none_or(|real| is_closed(&real))
    }

    pub fn wrapper_command(&self, writable: &[PathBuf]) -> Option<(&'static str, Vec<String>)> {
        self.wrapper_command_for_boundary(writable, WriteBoundary::Standard, Path::new("/"))
            .ok()
            .flatten()
    }

    pub fn wrapper_command_for_boundary(
        &self,
        writable: &[PathBuf],
        boundary: WriteBoundary,
        cwd: &Path,
    ) -> Result<Option<(&'static str, Vec<String>)>, String> {
        if !cfg!(target_os = "macos") {
            return Ok(None);
        }
        let mut profile = String::from("(version 1)(allow default)");
        let mut params = Vec::new();
        let mut param = |prefix: &str, dir: &Path| {
            let name = format!("{prefix}{}", params.len() / 2);
            params.push("-D".to_string());
            params.push(format!("{name}={}", dir.display()));
            name
        };
        if boundary == WriteBoundary::BotWorkspace || !writable.is_empty() {
            profile.push_str("(deny file-write*)");
        }
        for dir in writable {
            let name = param("WRITE", dir);
            profile.push_str(&format!("(allow file-write* (subpath (param \"{name}\")))"));
        }
        let mut reopened = String::new();
        for root in self.roots() {
            let name = param("DENY", root);
            profile.push_str(&format!(
                "(deny file-read* file-write* (subpath (param \"{name}\")))"
            ));
            if self.account_roots.iter().any(|dir| dir == root) {
                reopened.push_str(&format!(
                    "(allow file-read-metadata (literal (param \"{name}\")))"
                ));
            }
        }
        for own in &self.own {
            let name = param("OWN", own);
            reopened.push_str(&format!(
                "(allow file-read* file-write* (subpath (param \"{name}\")))"
            ));
        }
        profile.push_str(&reopened);
        if boundary == WriteBoundary::BotWorkspace {
            let root = resolve_path_for_policy_strict(cwd)
                .ok_or_else(|| "봇 작업 폴더 경로를 확인할 수 없습니다".to_string())?;
            if !root.is_absolute() {
                return Err("봇 작업 폴더 경로가 절대 경로가 아닙니다".to_string());
            }
            if !root.is_dir() {
                return Err("봇 작업 폴더가 존재하는 디렉터리가 아닙니다".to_string());
            }
            let mut protected_roots = vec![root];
            for dir in writable {
                if self.own.iter().any(|own| same_dir(own, dir)) || dir == Path::new("/dev") {
                    continue;
                }
                let candidate = resolve_path_for_policy_strict(dir)
                    .unwrap_or_else(|| normalize_lexical_path(dir).into());
                if candidate.is_absolute() && !protected_roots.contains(&candidate) {
                    protected_roots.push(candidate);
                }
            }
            for raw_tmp in ["/tmp", "/var/tmp"] {
                let candidate = resolve_path_for_policy_strict(Path::new(raw_tmp))
                    .unwrap_or_else(|| PathBuf::from(raw_tmp));
                if !protected_roots.contains(&candidate) {
                    protected_roots.push(candidate);
                }
            }
            for protected_root in &protected_roots {
                for name in crate::workspace_isolation::BOT_PROTECTED_PATH_NAMES {
                    let regex = sbpl_protected_name_regex(protected_root, name)?;
                    profile.push_str(&format!("(deny file-write* (regex #\"{regex}\"))"));
                }
            }
        }
        params.push("-p".to_string());
        params.push(profile);
        Ok(Some((SANDBOX_EXEC_BIN, params)))
    }
}

fn sbpl_protected_name_regex(root: &Path, name: &str) -> Result<String, String> {
    let raw = root.to_string_lossy();
    if raw.contains(['"', '\0', '\n', '\r']) {
        return Err(
            "봇 작업 폴더 경로에 샌드박스 규칙으로 표현할 수 없는 문자가 있습니다".to_string(),
        );
    }
    let trimmed = raw.trim_end_matches('/');
    let mut regex = String::from("^");
    if !trimmed.is_empty() {
        for ch in trimmed.chars() {
            if matches!(
                ch,
                '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|'
            ) {
                regex.push('\\');
            }
            regex.push(ch);
        }
    }
    regex.push_str("(/.*)?/");
    for ch in name.chars() {
        if ch.is_ascii_alphabetic() {
            regex.push('[');
            regex.push(ch.to_ascii_lowercase());
            regex.push(ch.to_ascii_uppercase());
            regex.push(']');
        } else {
            if matches!(
                ch,
                '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|'
            ) {
                regex.push('\\');
            }
            regex.push(ch);
        }
    }
    regex.push_str("(/|$)");
    Ok(regex)
}

pub fn registered_provider_home_env_vars() -> Vec<(&'static str, bool)> {
    let mut env_vars = Vec::new();
    for descriptor in super::registered_descriptors() {
        let entry = (
            descriptor.account_env.profile_dir.env_var_name(),
            descriptor.login_store.is_none(),
        );
        if !entry.0.is_empty() && !env_vars.contains(&entry) {
            env_vars.push(entry);
        }
    }
    env_vars
}

fn is_macos_private_path(folded: &str) -> bool {
    cfg!(target_os = "macos")
        && ["/etc", "/tmp", "/var"]
            .iter()
            .any(|root| path_equals_or_under_folded(folded, root))
}

pub fn login_name_key(path: &Path) -> String {
    let name = normalize_lexical_path(path);
    let folded = usual_path_spelling(Path::new(&name)).map_or_else(
        || fold_path_case(&name),
        |usual| fold_path_case(&normalize_slash_path(&usual.to_string_lossy())),
    );
    match folded.strip_prefix("/private") {
        Some(rest) if is_macos_private_path(rest) => rest.to_string(),
        _ => folded,
    }
}

pub struct LoginGuard {
    pub resolved_dirs: Vec<String>,
    login_store_names: Vec<String>,
    load_error: Option<String>,
}

impl LoginGuard {
    pub fn for_home(data_dir: &Path, home: Option<&str>) -> Self {
        let env_vars = registered_provider_home_env_vars();
        let owned: Vec<(String, bool)> = env_vars
            .iter()
            .filter_map(|(key, probe_fs)| {
                std::env::var(key)
                    .ok()
                    .map(|val| val.trim().to_string())
                    .filter(|val| !val.is_empty())
                    .map(|val| (val, *probe_fs))
            })
            .collect();
        let refs: Vec<(&str, bool)> = owned
            .iter()
            .map(|(val, probe_fs)| (val.as_str(), *probe_fs))
            .collect();
        Self::for_home_and_env(data_dir, home, &refs)
    }

    pub fn for_home_and_env(
        data_dir: &Path,
        home: Option<&str>,
        provider_home_env_values: &[(&str, bool)],
    ) -> Self {
        let base_home_dirs = collect_protected_login_dirs_with_env(None, home, &[]);
        let mut resolved_dirs = base_home_dirs.clone();
        for dir in
            collect_protected_login_dirs_with_env(Some(data_dir), None, provider_home_env_values)
        {
            if !resolved_dirs.contains(&dir) {
                resolved_dirs.push(dir);
            }
        }
        let login_dirs = LoginDirs::for_data_dir(data_dir);
        let mut load_error = login_dirs.load_error.clone();
        for root in login_dirs.roots() {
            let dir = normalize_slash_path(&root.to_string_lossy());
            if !resolved_dirs.contains(&dir) {
                resolved_dirs.push(dir);
            }
        }
        let runtime_home = home
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| crate::agy_account::resolve_user_home_dir(data_dir));
        match crate::providers::runtime_settings::configured_config_dirs(data_dir, &runtime_home) {
            Ok(dirs) => {
                for cfg_dir in dirs {
                    let dir = normalize_slash_path(&cfg_dir.to_string_lossy());
                    if !resolved_dirs.contains(&dir) {
                        resolved_dirs.push(dir);
                    }
                }
            }
            Err(err) => {
                eprintln!("warning: failed to load configured runtime config_dirs: {err}");
                if load_error.is_none() {
                    load_error = Some(err);
                }
            }
        }
        let base_home_keys: Vec<String> = base_home_dirs
            .iter()
            .map(|dir| login_name_key(Path::new(dir)))
            .collect();
        let covered_by_base_home = |candidate: &String| {
            let key = login_name_key(Path::new(candidate));
            let prefix = format!("{key}/");
            base_home_keys
                .iter()
                .any(|existing| *existing == key || existing.starts_with(&prefix))
        };
        let mut login_store_names: Vec<String> = provider_home_env_values
            .iter()
            .filter(|(_, probe_fs)| !probe_fs)
            .map(|(value, _)| normalize_lexical_path(Path::new(value.trim())))
            .filter(|name| !covered_by_base_home(name))
            .collect();
        if let Some(home_raw) = home.map(str::trim).filter(|s| !s.is_empty()) {
            let home_path = PathBuf::from(home_raw);
            let home_names = [
                PathBuf::from(resolve_path_for_policy(&home_path)),
                PathBuf::from(normalize_lexical_path(&home_path)),
            ];
            let home_key = login_name_key(&home_path);
            login_store_names.retain(|name| {
                !Path::new(&login_name_key(Path::new(name)))
                    .strip_prefix(&home_key)
                    .is_ok_and(|rel| {
                        let name = home_names[0].join(rel);
                        covered_by_base_home(&normalize_slash_path(&name.to_string_lossy()))
                    })
            });
            for descriptor in super::registered_descriptors() {
                let store_dirs = descriptor
                    .login_store
                    .map_or(&[][..], |spec| spec.home_dirs);
                let private_paths = descriptor
                    .private_home_dirs()
                    .map(str::to_string)
                    .chain(descriptor.credential_files());
                for rel in private_paths {
                    if store_dirs
                        .iter()
                        .any(|dir| Path::new(&rel).starts_with(dir))
                    {
                        let names = home_names
                            .each_ref()
                            .map(|name| normalize_slash_path(&name.join(&rel).to_string_lossy()));
                        if !names.iter().any(covered_by_base_home) {
                            login_store_names.extend(names);
                        }
                        continue;
                    }
                    let candidate =
                        normalize_slash_path(&resolve_path_for_policy(&home_path.join(&rel)));
                    if candidate.is_empty() || candidate == "/" {
                        continue;
                    }
                    let already_protected = resolved_dirs
                        .iter()
                        .any(|dir| candidate == *dir || candidate.starts_with(&format!("{dir}/")));
                    if !covered_by_base_home(&candidate) && !already_protected {
                        resolved_dirs.push(candidate);
                    }
                }
            }
        }
        let linked_stores: Vec<String> = login_store_names
            .iter()
            .filter_map(|name| resolve_path_for_policy_strict(Path::new(name)))
            .map(|place| normalize_slash_path(&place.to_string_lossy()))
            .filter(|place| {
                place != "/" && !login_store_names.contains(place) && !covered_by_base_home(place)
            })
            .collect();
        login_store_names.extend(linked_stores);
        Self {
            resolved_dirs,
            login_store_names,
            load_error,
        }
    }

    pub fn login_store_name_over(&self, path: &Path) -> Option<&str> {
        let target = login_name_key(path);
        self.login_store_names
            .iter()
            .find(|dir| path_equals_or_under_folded(&target, &login_name_key(Path::new(dir))))
            .map(String::as_str)
    }

    pub fn blocks_by_name(&self, path: &Path) -> bool {
        self.load_error.is_some()
            || usual_path_spelling(path).is_none()
            || self.login_store_name_over(path).is_some()
    }

    pub fn into_dirs(self) -> Vec<String> {
        if self.load_error.is_some() {
            return vec!["/".to_string()];
        }
        let mut dirs = self.resolved_dirs;
        for name in self.login_store_names {
            let key = login_name_key(Path::new(&name));
            let private_name = is_macos_private_path(&key).then(|| format!("/private{key}"));
            let usual_name =
                (private_name.is_some() || key != fold_path_case(&name)).then_some(key);
            for dir in private_name.into_iter().chain(usual_name).chain([name]) {
                if !dirs.contains(&dir) {
                    dirs.push(dir);
                }
            }
        }
        dirs
    }
}

pub fn collect_protected_login_dirs_with_home(data_dir: &Path, home: Option<&str>) -> Vec<String> {
    LoginGuard::for_home(data_dir, home).into_dirs()
}

#[cfg(any(test, feature = "test-support"))]
pub fn is_protected_path_for_policy(target: &Path, data_dir: &Path, home: Option<&str>) -> bool {
    let guard = LoginGuard::for_home(data_dir, home);
    if guard.blocks_by_name(target) {
        return true;
    }
    let Some(resolved) = resolve_path_for_policy_strict(target) else {
        return true;
    };
    af_protocol::policy::is_protected_write_target(&resolved.to_string_lossy(), &guard.into_dirs())
}

pub struct LoginDenyRun<'a> {
    pub dirs: &'a LoginDirs,
    pub settings_at: Option<usize>,
    pub env: &'a BTreeMap<String, String>,
    pub env_remove: &'a [String],
    pub inherits_env: bool,
    pub cwd: &'a Path,
    pub write_boundary: WriteBoundary,
}

pub fn wrapped_binary(command: &std::process::Command) -> Option<PathBuf> {
    (command.get_program() == SANDBOX_EXEC_BIN)
        .then(|| command.get_args().skip_while(|arg| *arg != "-p").nth(2))
        .flatten()
        .map(PathBuf::from)
}

impl LoginDenyRun<'_> {
    pub fn env_value(&self, key: &str) -> Option<String> {
        self.env
            .get(key)
            .cloned()
            .or_else(|| {
                (self.inherits_env && !self.env_remove.iter().any(|removed| removed == key))
                    .then(|| std::env::var(key).ok())
                    .flatten()
            })
            .filter(|value| !value.trim().is_empty())
    }

    pub fn workspace_write_dirs(&self, config_dir: Option<PathBuf>) -> Vec<PathBuf> {
        let cwd = resolved(self.cwd);
        let git_dir = (self.write_boundary != WriteBoundary::BotWorkspace)
            .then(|| {
                cwd.ancestors()
                    .find(|dir| dir.join(".git").exists())
                    .map(|repo| {
                        super::codex_login_dirs::main_checkout(repo)
                            .unwrap_or_else(|| repo.to_path_buf())
                            .join(".git")
                    })
            })
            .flatten();
        let temp_dir = self
            .env_value("TMPDIR")
            .map_or_else(std::env::temp_dir, PathBuf::from);
        let shared = ["/dev", "/tmp", "/var/tmp"].map(PathBuf::from);
        [Some(cwd), git_dir, Some(temp_dir), config_dir]
            .into_iter()
            .flatten()
            .chain(shared)
            .filter(|dir| dir.is_absolute())
            .map(|dir| resolved(&dir))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
    use crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext;
    use crate::providers::drivers::ProviderCli;
    use crate::providers::{
        AccountRuntimeEnv, EffectiveInstructions, ProcessSpec, ResolvedPermission,
        TurnInstructions, TurnRequest, TurnTransport,
    };
    use serde_json::{Value, json};
    use std::os::unix::fs::{PermissionsExt, symlink};

    const PROBE: &str = r#"#!/bin/sh
verb="$1"
shift
for path in "$@"; do
  if [ "$verb" = write ]; then
    (echo changed > "$path") 2>/dev/null && echo open || echo blocked
  elif [ "$verb" = list ]; then
    /bin/ls "$path" >/dev/null 2>&1 && echo open || echo blocked
  else
    /bin/cat "$path" >/dev/null 2>&1 && echo open || echo blocked
  fi
done
"#;

    struct Stage {
        root: PathBuf,
        cli: ProviderCli,
    }

    impl Stage {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("af-login-dirs-{}", uuid::Uuid::new_v4()));
            for file in [
                "data/vault/key",
                "data/secrets.json",
                "data/vault.enc.json",
                "data/profiles/acc-a/login",
                "data/profiles/acc-b/login",
                "data/agy-gated/account-b/login",
                "data/synthetic-gated/acc-b/login",
                "data/clones/repo/ok",
                "project/ok",
            ] {
                let path = root.join(file);
                std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
                std::fs::write(path, "fake\n").expect("write");
            }
            symlink(root.join("data/profiles/acc-b"), root.join("project/link")).expect("symlink");
            symlink(root.join("project/loop"), root.join("project/loop")).expect("symlink loop");
            let binary = root.join("probe.sh");
            std::fs::write(&binary, PROBE).expect("write probe");
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755))
                .expect("chmod");
            let cli = ProviderCli {
                binary,
                path: "/usr/bin:/bin".to_string(),
                cwd: root.join("project"),
                sandbox_host: AgyPmSandboxHostContext {
                    data_dir: Some(root.join("data")),
                    ..AgyPmSandboxHostContext::default()
                },
                clear_inherited_env: false,
                project_ci_env: false,
                strip_ci_env: false,
                test_exec_env: None,
            };
            Self { root, cli }
        }

        fn at(&self, path: &str) -> PathBuf {
            self.root.join(path)
        }

        fn real(&self, path: &str) -> String {
            resolved(&self.at(path)).display().to_string()
        }

        fn spec(
            &self,
            provider: SupportedProvider,
            policy: TurnPermissionPolicy,
            isolation: IsolationScope,
        ) -> ProcessSpec {
            self.launched(provider, ToolProfile::WriteWorker, policy, isolation, None)
                .spawn_spec()
                .clone()
        }

        fn launched(
            &self,
            provider: SupportedProvider,
            profile: ToolProfile,
            policy: TurnPermissionPolicy,
            isolation: IsolationScope,
            resume_token: Option<&str>,
        ) -> TurnTransport {
            self.launched_saying(
                provider,
                profile,
                policy,
                isolation,
                resume_token,
                ("check", None),
            )
        }

        fn launched_saying(
            &self,
            provider: SupportedProvider,
            profile: ToolProfile,
            policy: TurnPermissionPolicy,
            isolation: IsolationScope,
            resume_token: Option<&str>,
            (prompt, role): (&str, Option<&str>),
        ) -> TurnTransport {
            let profile_key = provider.descriptor().account_env.profile_dir.env_var_name();
            let account_env = AccountRuntimeEnv {
                env: BTreeMap::from([(
                    profile_key.to_string(),
                    self.at("data/profiles/acc-a").display().to_string(),
                )]),
                env_remove: Vec::new(),
            };
            let instructions = TurnInstructions::compose(
                role.map(str::to_string),
                EffectiveInstructions::empty_for_compat(),
            );
            let cwd = resolved(&self.at("project"));
            provider.launch(&TurnRequest {
                prompt,
                resume_token,
                model: None,
                effort: None,
                service_tier: None,
                instructions: &instructions,
                handoff_context: None,
                permission: ResolvedPermission::from_parts(profile, policy, false),
                isolation,
                account_env: &account_env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: Some(&cwd),
            })
        }

        fn spawned(&self, spec: &ProcessSpec) -> (PathBuf, Vec<String>) {
            let command = self.cli.command_from_spec(spec);
            let command = command.as_std();
            (
                PathBuf::from(command.get_program()),
                command
                    .get_args()
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .collect(),
            )
        }
    }

    impl Drop for Stage {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn after<'a>(args: &'a [String], flag: &str) -> Vec<&'a str> {
        args.windows(2)
            .filter(|pair| pair[0] == flag)
            .map(|pair| pair[1].as_str())
            .collect()
    }

    fn guard_profile(args: &[String]) -> String {
        after(args, "-c")
            .into_iter()
            .find(|value| value.starts_with("permissions.afdesk_login_guard="))
            .expect("guard profile")
            .to_string()
    }

    #[test]
    fn closed_and_own_dirs_ignore_case_links_and_private_prefix() {
        let stage = Stage::new();
        let data = stage.at("data");
        let env = BTreeMap::from([(
            "CODEX_HOME".to_string(),
            data.join("profiles/acc-a").display().to_string(),
        )]);
        let dirs = LoginDirs::for_turn(&data, &env);
        assert_eq!(
            dirs.own(),
            [PathBuf::from(stage.real("data/profiles/acc-a"))]
        );
        let closed = dirs.closed();
        for dir in [
            "data/vault",
            "data/secrets.json",
            "data/vault.enc.json",
            "data/direct-api-keys.vault",
            "data/profiles/acc-b",
            "data/agy-gated",
            "data/synthetic-gated",
        ] {
            assert!(
                closed.contains(&PathBuf::from(stage.real(dir))),
                "{dir}: {closed:?}"
            );
        }
        assert!(!closed.contains(&PathBuf::from(stage.real("data/profiles/acc-a"))));
        for blocked in [
            data.join("vault/key"),
            data.join("secrets.json"),
            resolved(&data).join("SECRETS.json"),
            data.join("vault.enc.json"),
            data.join("direct-api-keys.vault"),
            data.join("profiles"),
            data.join("profiles/acc-b/login"),
            data.join("profiles/acc-a/../acc-b/login"),
            resolved(&data).join("PROFILES/ACC-B/login"),
            resolved(&data.join("profiles/new-account")),
            stage.at("project/link"),
            stage.at("project/link/not-there-yet"),
            stage.at("project/loop/file"),
        ] {
            assert!(dirs.blocks(&blocked), "{}", blocked.display());
        }
        for open in [
            data.join("profiles/acc-a/login"),
            resolved(&data).join("Profiles/acc-a/login"),
            data.join("clones/repo/ok"),
            data.join("vault-notes"),
            data.join("secrets.json.example"),
            stage.at("project/ok"),
        ] {
            assert!(!dirs.blocks(&open), "{}", open.display());
        }
        for (path, protected) in [
            ("profiles/acc-b/new", true),
            ("agy-gated/account-b/new", true),
            ("clones/repo/new", false),
        ] {
            assert_eq!(
                is_protected_path_for_policy(&data.join(path), &data, None),
                protected,
                "{path}"
            );
        }
        let outside = LoginDirs::for_data_dir(&data).with_own(&stage.at("project"));
        assert!(outside.own().is_empty());
    }

    #[test]
    fn only_three_session_modes_stay_open() {
        let stage = Stage::new();
        let mut open = Vec::new();
        for provider in SupportedProvider::ALL {
            for policy in [
                TurnPermissionPolicy::ReadOnly,
                TurnPermissionPolicy::UnattendedReject,
                TurnPermissionPolicy::Supervised,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                TurnPermissionPolicy::FullBypass,
            ] {
                let spec = stage.spec(provider, policy, IsolationScope::Session);
                if spec.login_guard == LoginDirGuard::Unguarded {
                    assert_eq!(
                        stage.spawned(&spec),
                        (stage.cli.binary.clone(), spec.args.clone())
                    );
                    open.push(format!("{} {policy:?}", provider.descriptor().id));
                }
            }
            for policy in [
                TurnPermissionPolicy::ReadOnly,
                TurnPermissionPolicy::BotWorkspaceWrite,
            ] {
                let spec = stage.spec(provider, policy, IsolationScope::Bot);
                assert_eq!(spec.login_guard, LoginDirGuard::Cli(provider), "{policy:?}");
            }
        }
        open.sort();
        assert_eq!(
            open,
            [
                "agy FullBypass",
                "agy WorkspaceAutoEdit",
                "codex FullBypass"
            ]
        );
    }

    fn closes_by_itself(
        rule: LoginDirRule,
        is_acp: bool,
        args: &[String],
        run: &LoginDenyRun<'_>,
    ) -> bool {
        match rule {
            LoginDirRule::NoFileTools => true,
            LoginDirRule::AcpSettings => is_acp,
            LoginDirRule::Argv(_) => {
                let mut args = args.to_vec();
                rule.closes(&mut args, run)
                    && run.dirs.roots().all(|root| {
                        args.iter()
                            .any(|arg| arg.contains(&*root.to_string_lossy()))
                    })
            }
            LoginDirRule::ArgvWithWrapper(deny, _) => {
                let mut args = args.to_vec();
                deny(&mut args, run)
                    && run.dirs.closed().iter().all(|dir| {
                        let dir_str = dir.to_string_lossy();
                        args.iter().any(|arg| arg.contains(&*dir_str))
                    })
                    && run.dirs.own().iter().all(|own| {
                        let own_str = own.to_string_lossy();
                        !args.iter().any(|arg| arg.contains(&*own_str))
                    })
            }
        }
    }

    #[test]
    fn a_registered_provider_closes_login_dirs_by_itself_or_has_no_file_tools() {
        let stage = Stage::new();
        let cwd = stage.at("project");
        for provider in SupportedProvider::ALL {
            let rule = provider.descriptor().login_dir_rule;
            let mut guarded = 0;
            for (isolation, policy) in [
                (IsolationScope::Session, TurnPermissionPolicy::ReadOnly),
                (
                    IsolationScope::Session,
                    TurnPermissionPolicy::UnattendedReject,
                ),
                (IsolationScope::Session, TurnPermissionPolicy::Supervised),
                (
                    IsolationScope::Session,
                    TurnPermissionPolicy::WorkspaceAutoEdit,
                ),
                (IsolationScope::Session, TurnPermissionPolicy::FullBypass),
                (IsolationScope::Bot, TurnPermissionPolicy::ReadOnly),
                (IsolationScope::Bot, TurnPermissionPolicy::BotWorkspaceWrite),
            ] {
                for profile in [
                    ToolProfile::NoTools,
                    ToolProfile::ReadOnlyExplorer,
                    ToolProfile::WriteWorker,
                ] {
                    for resume in [None, Some("11111111-2222-4333-8444-555555555555")] {
                        let label = format!(
                            "{} {isolation:?} {policy:?} {profile:?} {resume:?}",
                            provider.descriptor().id
                        );
                        let turn = stage.launched(provider, profile, policy, isolation, resume);
                        let spec = turn.spawn_spec();
                        if spec.login_guard == LoginDirGuard::Unguarded {
                            continue;
                        }
                        guarded += 1;
                        assert_eq!(spec.login_guard, LoginDirGuard::Cli(provider), "{label}");
                        let dirs = LoginDirs::for_turn(&stage.at("data"), &spec.env);
                        let run = LoginDenyRun {
                            dirs: &dirs,
                            settings_at: spec.settings_at,
                            env: &spec.env,
                            env_remove: &spec.env_remove,
                            inherits_env: false,
                            cwd: &cwd,
                            write_boundary: spec.write_boundary,
                        };
                        let is_acp = matches!(turn, TurnTransport::AcpSession { .. });
                        assert!(closes_by_itself(rule, is_acp, &spec.args, &run), "{label}");
                        if !matches!(
                            rule,
                            LoginDirRule::NoFileTools | LoginDirRule::ArgvWithWrapper(..)
                        ) {
                            assert_eq!(stage.spawned(spec).0, stage.cli.binary, "{label}");
                        }
                        for (unconnected, is_acp) in [
                            (LoginDirRule::Argv(|_, _| false), is_acp),
                            (LoginDirRule::Argv(|_, _| true), is_acp),
                            (
                                LoginDirRule::ArgvWithWrapper(|_, _| false, |_| Vec::new()),
                                is_acp,
                            ),
                            (
                                LoginDirRule::ArgvWithWrapper(|_, _| true, |_| Vec::new()),
                                is_acp,
                            ),
                            (LoginDirRule::AcpSettings, false),
                        ] {
                            assert!(
                                !closes_by_itself(unconnected, is_acp, &spec.args, &run),
                                "{label} {unconnected:?}"
                            );
                        }
                    }
                }
            }
            assert!(guarded > 0, "{}", provider.descriptor().id);
        }
    }

    #[test]
    fn user_text_that_reads_like_an_option_does_not_change_the_guard() {
        const TEXT: &str = "afdesk-user-text";
        const WEB_CHECK: &str = "check https://example.invalid";
        let stage = Stage::new();
        std::fs::write(
            stage.at("data/profiles/acc-a/config.toml"),
            "[sandbox_workspace_write]\nnetwork_access = true\nwritable_roots = [\"/opt/extra\"]\n",
        )
        .expect("write config");
        for provider in SupportedProvider::ALL {
            for (policy, isolation) in [
                (TurnPermissionPolicy::ReadOnly, IsolationScope::Session),
                (
                    TurnPermissionPolicy::UnattendedReject,
                    IsolationScope::Session,
                ),
                (TurnPermissionPolicy::Supervised, IsolationScope::Session),
                (
                    TurnPermissionPolicy::WorkspaceAutoEdit,
                    IsolationScope::Session,
                ),
                (TurnPermissionPolicy::FullBypass, IsolationScope::Session),
                (TurnPermissionPolicy::ReadOnly, IsolationScope::Bot),
                (TurnPermissionPolicy::BotWorkspaceWrite, IsolationScope::Bot),
            ] {
                for (profile, check) in [
                    (ToolProfile::WriteWorker, "check"),
                    (ToolProfile::NoTools, WEB_CHECK),
                ] {
                    let spawned = |prompt: &str, role: Option<&str>| {
                        let turn = stage.launched_saying(
                            provider,
                            profile,
                            policy,
                            isolation,
                            None,
                            (prompt, role),
                        );
                        stage.spawned(turn.spawn_spec())
                    };
                    for as_role in [false, true] {
                        let say = |text: &str| {
                            if as_role {
                                spawned(check, Some(text))
                            } else {
                                spawned(text, None)
                            }
                        };
                        let (program, args) = say(TEXT);
                        for option in [
                            "--settings",
                            "--sandbox",
                            "-c",
                            "--ignore-user-config",
                            "--allowedTools",
                            "--tools",
                        ] {
                            let expected: Vec<String> =
                                args.iter().map(|arg| arg.replace(TEXT, option)).collect();
                            assert_eq!(
                                say(option),
                                (program.clone(), expected),
                                "{} {isolation:?} {policy:?} role={as_role} {option}",
                                provider.descriptor().id
                            );
                        }
                    }
                }
            }
        }
        let turn = stage.launched_saying(
            SupportedProvider::Claude,
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            IsolationScope::Session,
            None,
            (WEB_CHECK, None),
        );
        let (_, args) = stage.spawned(turn.spawn_spec());
        assert_eq!(after(&args, "--tools"), ["WebFetch"]);
    }

    #[tokio::test]
    async fn guarded_turns_keep_their_own_login_and_can_still_start_a_nested_sandbox() {
        let mut stage = Stage::new();
        let own = stage.at("data/profiles/acc-a/login");
        let nested = if cfg!(target_os = "macos") {
            "/usr/bin/sandbox-exec -p '(version 1)(allow default)' /usr/bin/true"
        } else {
            "true"
        };
        stage.cli.binary = stage.at("daily.sh");
        std::fs::write(
            &stage.cli.binary,
            format!(
                "#!/bin/sh\ncat '{}' && {nested} && echo nested\n",
                own.display()
            ),
        )
        .expect("write daily");
        std::fs::set_permissions(&stage.cli.binary, std::fs::Permissions::from_mode(0o755))
            .expect("chmod");
        for provider in SupportedProvider::ALL {
            let closed_by_the_system_only = cfg!(target_os = "macos")
                && matches!(
                    provider.descriptor().login_dir_rule,
                    LoginDirRule::NoFileTools | LoginDirRule::ArgvWithWrapper(..)
                );
            for (policy, isolation) in [
                (TurnPermissionPolicy::Supervised, IsolationScope::Session),
                (TurnPermissionPolicy::FullBypass, IsolationScope::Session),
                (TurnPermissionPolicy::ReadOnly, IsolationScope::Bot),
                (TurnPermissionPolicy::BotWorkspaceWrite, IsolationScope::Bot),
            ] {
                let mut spec = stage.spec(provider, policy, isolation);
                let run = async |spec: &ProcessSpec| {
                    let output = stage
                        .cli
                        .command_from_spec(spec)
                        .output()
                        .await
                        .expect("run daily");
                    String::from_utf8_lossy(&output.stdout).into_owned()
                };
                let label = format!("{} {policy:?}", provider.descriptor().id);
                if closed_by_the_system_only {
                    assert_eq!(
                        stage.spawned(&spec).0,
                        Path::new(SANDBOX_EXEC_BIN),
                        "{label}"
                    );
                    if matches!(
                        provider.descriptor().login_dir_rule,
                        LoginDirRule::ArgvWithWrapper(..)
                    ) {
                        let (_, args) = stage.spawned(&spec);
                        assert_eq!(after(&args, "--sandbox"), ["off"], "{label}");
                        let temp = stage.at("tmp").display().to_string();
                        spec.env.insert("TMPDIR".to_string(), temp);
                        let writes = |target: &str| {
                            let path = stage.at(target);
                            let mut cli = stage.cli.clone();
                            cli.binary = stage.at("write.sh");
                            let script = format!("#!/bin/sh\necho x > '{}'\n", path.display());
                            std::fs::write(&cli.binary, script).expect("write script");
                            std::fs::set_permissions(
                                &cli.binary,
                                std::fs::Permissions::from_mode(0o755),
                            )
                            .expect("chmod");
                            let mut command = cli.command_from_spec(&spec);
                            async move {
                                command.output().await.expect("run write");
                                path.exists()
                            }
                        };
                        assert!(writes("project/inside").await, "{label}");
                        assert!(!writes("outside").await, "{label}");
                        if policy == TurnPermissionPolicy::BotWorkspaceWrite {
                            std::fs::create_dir_all(stage.at("project/.git")).expect("mkdir .git");
                            std::fs::create_dir_all(stage.at("project/.agent-flow"))
                                .expect("mkdir .agent-flow");
                            std::fs::create_dir_all(stage.at("project/sub/.git"))
                                .expect("mkdir sub/.git");
                            std::fs::create_dir_all(stage.at("project/sub/.agent-flow"))
                                .expect("mkdir sub/.agent-flow");
                            assert!(writes("project/.gitignore").await, "{label} .gitignore");
                            assert!(!writes("project/.git/config").await, "{label} .git/config");
                            assert!(
                                !writes("project/.agent-flow/state").await,
                                "{label} .agent-flow/state"
                            );
                            assert!(
                                !writes("project/sub/.git/HEAD").await,
                                "{label} sub/.git/HEAD"
                            );
                            assert!(
                                !writes("project/sub/.agent-flow/x").await,
                                "{label} sub/.agent-flow/x"
                            );
                            let dirs = LoginDirs::for_data_dir(&stage.at("data"));
                            let quoted = stage.at("ws\"quoted");
                            std::fs::create_dir_all(&quoted).expect("mkdir quoted");
                            assert!(
                                dirs.wrapper_command_for_boundary(
                                    &[quoted.clone()],
                                    WriteBoundary::BotWorkspace,
                                    &quoted,
                                )
                                .is_err()
                                    || !cfg!(target_os = "macos")
                            );
                            let missing_cwd = stage.at("missing-bot-cwd");
                            assert!(
                                dirs.wrapper_command_for_boundary(
                                    &[],
                                    WriteBoundary::BotWorkspace,
                                    &missing_cwd,
                                )
                                .is_err()
                                    || !cfg!(target_os = "macos")
                            );
                            let loop_cwd = stage.at("project/loop");
                            assert!(
                                dirs.wrapper_command_for_boundary(
                                    &[],
                                    WriteBoundary::BotWorkspace,
                                    &loop_cwd,
                                )
                                .is_err()
                                    || !cfg!(target_os = "macos")
                            );
                            let temp_git = stage.at("tmp/.git");
                            let temp_af = stage.at("tmp/.agent-flow");
                            std::fs::create_dir_all(&temp_git).expect("mkdir tmp/.git");
                            std::fs::create_dir_all(&temp_af).expect("mkdir tmp/.agent-flow");
                            assert!(!writes("tmp/.git/config").await, "{label} tmp/.git/config");
                            assert!(
                                !writes("tmp/.agent-flow/state").await,
                                "{label} tmp/.agent-flow/state"
                            );
                            let repo_ws = stage.at("repo-ws");
                            std::fs::create_dir_all(repo_ws.join(".git")).expect("mkdir repo .git");
                            let bot_run = LoginDenyRun {
                                dirs: &dirs,
                                settings_at: None,
                                env: &spec.env,
                                env_remove: &[],
                                inherits_env: false,
                                cwd: &repo_ws,
                                write_boundary: WriteBoundary::BotWorkspace,
                            };
                            let repo_git = resolved(&repo_ws.join(".git"));
                            assert!(!bot_run.workspace_write_dirs(None).contains(&repo_git));
                        }
                    }
                    let output = stage
                        .cli
                        .command_from_spec(&spec)
                        .output()
                        .await
                        .expect("run daily");
                    let error = String::from_utf8_lossy(&output.stderr);
                    let expected_stdout = if matches!(
                        provider.descriptor().login_dir_rule,
                        LoginDirRule::ArgvWithWrapper(..)
                    ) {
                        "fake\n"
                    } else {
                        ""
                    };
                    assert_eq!(
                        String::from_utf8_lossy(&output.stdout),
                        expected_stdout,
                        "{label}"
                    );
                    assert!(
                        error.contains("Operation not permitted"),
                        "{label}: {error}"
                    );
                    continue;
                }
                assert_eq!(run(&spec).await, "fake\nnested\n", "{label}");
                if cfg!(target_os = "macos") {
                    spec.login_guard = LoginDirGuard::Wrapper;
                    assert_eq!(run(&spec).await, "fake\n", "{label}");
                }
            }
        }
    }

    #[test]
    fn codex_closes_other_logins_and_keeps_its_own_and_the_user_sandbox_choices() {
        let stage = Stage::new();
        std::fs::write(
            stage.at("data/profiles/acc-a/config.toml"),
            format!(
                "default_permissions = \"mine\"\n[permissions.mine]\nextends = \":workspace\"\n[sandbox_workspace_write]\nnetwork_access = true\nexclude_slash_tmp = true\nwritable_roots = [\"/opt/extra\", \"/opt/extra\", \"{}\", \"{}\"]\n",
                stage.at("data/vault").display(),
                stage.at("project/link").display()
            ),
        )
        .expect("write config");
        for (policy, isolation, mode, base, writable) in [
            (
                TurnPermissionPolicy::ReadOnly,
                IsolationScope::Bot,
                "read-only",
                ":read-only",
                false,
            ),
            (
                TurnPermissionPolicy::Supervised,
                IsolationScope::Session,
                "read-only",
                ":read-only",
                false,
            ),
            (
                TurnPermissionPolicy::WorkspaceAutoEdit,
                IsolationScope::Session,
                "workspace-write",
                ":workspace",
                true,
            ),
        ] {
            let spec = stage.spec(SupportedProvider::Codex, policy, isolation);
            let (program, args) = stage.spawned(&spec);
            assert_eq!(program, stage.cli.binary);
            assert!(!args.iter().any(|arg| arg == "--sandbox"), "{args:?}");
            let config = after(&args, "-c");
            assert!(config.contains(&format!("sandbox_mode=\"{mode}\"").as_str()));
            assert!(config.contains(&"default_permissions=\"afdesk_login_guard\""));
            let profile = guard_profile(&args);
            assert!(
                profile.contains(&format!("extends=\"{base}\"")),
                "{profile}"
            );
            for root in [
                "data/vault",
                "data/secrets.json",
                "data/profiles",
                "data/agy-gated",
            ] {
                assert!(
                    profile.contains(&format!("\"{}\"=\"deny\"", stage.real(root))),
                    "{root}: {profile}"
                );
            }
            assert!(
                profile.contains(&format!(
                    "\"{}\"=\"read\"",
                    stage.real("data/profiles/acc-a")
                )),
                "{profile}"
            );
            let carries_user_choices = profile.contains("\"/opt/extra\"=\"write\"")
                && profile.contains("\":slash_tmp\"=\"read\"")
                && profile.contains("network={enabled=true}");
            assert!(!profile.contains(":tmpdir"), "{profile}");
            assert_eq!(profile.matches("\"write\"").count(), usize::from(writable));
            assert_eq!(
                carries_user_choices,
                writable && isolation == IsolationScope::Session,
                "{profile}"
            );
        }
    }

    #[test]
    fn claude_closes_other_logins_and_keeps_its_own_in_chats_and_bots() {
        let stage = Stage::new();
        for (policy, isolation) in [
            (TurnPermissionPolicy::Supervised, IsolationScope::Session),
            (TurnPermissionPolicy::FullBypass, IsolationScope::Session),
            (TurnPermissionPolicy::ReadOnly, IsolationScope::Bot),
            (TurnPermissionPolicy::BotWorkspaceWrite, IsolationScope::Bot),
        ] {
            let spec = stage.spec(SupportedProvider::Claude, policy, isolation);
            let (program, args) = stage.spawned(&spec);
            assert_eq!(program, stage.cli.binary);
            let raw = after(&args, "--settings");
            assert_eq!(raw.len(), 1, "{args:?}");
            let settings: Value = serde_json::from_str(raw[0]).expect("settings json");
            let denied = settings["permissions"]["deny"].as_array().expect("deny");
            for dir in ["data/vault", "data/profiles/acc-b", "data/agy-gated"] {
                for tool in ["Read", "Edit"] {
                    let rule = json!(format!("{tool}(/{}/**)", stage.real(dir)));
                    assert!(denied.contains(&rule), "{rule}: {denied:?}");
                }
            }
            let key_file = json!(format!("Read(/{})", stage.real("data/secrets.json")));
            assert!(denied.contains(&key_file), "{key_file}: {denied:?}");
            for open in ["data/profiles/acc-a", "data/profiles", "data"] {
                let rule = json!(format!("Read(/{}/**)", stage.real(open)));
                assert!(!denied.contains(&rule), "{rule}: {denied:?}");
            }
            if isolation == IsolationScope::Bot {
                assert!(settings.get("sandbox").is_none(), "{settings}");
                continue;
            }
            let filesystem = &settings["sandbox"]["filesystem"];
            let os_denied = filesystem["denyRead"].as_array().expect("denyRead");
            for closed in [
                "data/vault",
                "data/secrets.json",
                "data/profiles/acc-b",
                "data/agy-gated",
                "data/profiles/acc-a/.credentials.json",
            ] {
                assert!(
                    os_denied.contains(&json!(stage.real(closed))),
                    "{closed}: {settings}"
                );
            }
            for open in ["data/profiles", "data/profiles/acc-a"] {
                assert!(
                    !os_denied.contains(&json!(stage.real(open))),
                    "{open}: {settings}"
                );
            }
            assert!(filesystem.get("allowRead").is_none(), "{settings}");
            let before: Value =
                serde_json::from_str(after(&spec.args, "--settings")[0]).expect("settings before");
            for rule in before["permissions"]["deny"].as_array().expect("deny") {
                assert!(denied.contains(rule), "{rule}");
            }
            for rule in before["sandbox"]["filesystem"]["denyRead"]
                .as_array()
                .expect("denyRead")
            {
                assert!(os_denied.contains(rule), "{rule}");
            }
        }
    }

    #[test]
    fn the_accept_edits_retry_keeps_the_login_dir_rules() {
        let stage = Stage::new();
        let profile_key = SupportedProvider::Claude
            .descriptor()
            .account_env
            .profile_dir
            .env_var_name();
        let account_env = AccountRuntimeEnv {
            env: BTreeMap::from([(
                profile_key.to_string(),
                stage.at("data/profiles/acc-a").display().to_string(),
            )]),
            env_remove: Vec::new(),
        };
        let instructions =
            TurnInstructions::compose(None, EffectiveInstructions::empty_for_compat());
        let cwd = resolved(&stage.at("project"));
        let first = SupportedProvider::Claude.launch(&TurnRequest {
            prompt: "check",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                true,
            ),
            isolation: IsolationScope::Session,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: None,
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: Some(&cwd),
        });
        let retry = crate::providers::claude::transport_with_claude_accept_edits_fallback(&first)
            .expect("retry");
        let (program, args) = stage.spawned(retry.spawn_spec());
        assert_eq!(program, stage.cli.binary);
        assert_eq!(after(&args, "--permission-mode"), ["acceptEdits"]);
        let raw = after(&args, "--settings");
        assert_eq!(raw.len(), 1, "{args:?}");
        let settings: Value = serde_json::from_str(raw[0]).expect("settings json");
        let rule = json!(format!("Read(/{}/**)", stage.real("data/vault")));
        let denied = settings["permissions"]["deny"].as_array().expect("deny");
        assert!(denied.contains(&rule), "{denied:?}");
        let other = json!(stage.real("data/profiles/acc-b"));
        let os_denied = settings["sandbox"]["filesystem"]["denyRead"]
            .as_array()
            .expect("denyRead");
        assert!(os_denied.contains(&other), "{os_denied:?}");
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_provider_without_its_own_rule_is_closed_by_the_operating_system() {
        let stage = Stage::new();
        let data = stage.at("data");
        let read_blocked = [
            data.join("vault/key"),
            resolved(&data).join("vault/key"),
            data.join("VAULT/key"),
            data.join("secrets.json"),
            data.join("SECRETS.json"),
            data.join("vault.enc.json"),
            data.join("profiles/acc-b/login"),
            data.join("Profiles/ACC-B/login"),
            data.join("agy-gated/account-b/login"),
            data.join("synthetic-gated/acc-b/login"),
            stage.at("project/link/login"),
        ];
        let read_open = [
            data.join("profiles/acc-a/login"),
            data.join("clones/repo/ok"),
            stage.at("project/ok"),
        ];
        let list_blocked = [data.join("vault"), data.join("profiles")];
        let list_open = [data.join("profiles/acc-a"), data.join("clones")];
        let write_blocked = [data.join("vault/new"), data.join("profiles/acc-b/new")];
        let write_open = [data.join("profiles/acc-a/new"), stage.at("project/new")];
        let unparsable = ["--settings".to_string(), "not json".to_string()];
        for guard in [
            LoginDirGuard::Unguarded,
            LoginDirGuard::default(),
            LoginDirGuard::Cli(SupportedProvider::Claude),
        ] {
            for (verb, blocked, open) in [
                ("read", &read_blocked[..], &read_open[..]),
                ("list", &list_blocked[..], &list_open[..]),
                ("write", &write_blocked[..], &write_open[..]),
            ] {
                let mut args = vec![verb.to_string()];
                args.extend(
                    blocked
                        .iter()
                        .chain(open)
                        .map(|path| path.display().to_string()),
                );
                args.extend(unparsable.clone());
                let settings_at = Some(args.len() - 1);
                let spec = ProcessSpec {
                    input: None,
                    settings_at,
                    args,
                    env: BTreeMap::from([(
                        "SYNTHETIC_HOME".to_string(),
                        data.join("profiles/acc-a").display().to_string(),
                    )]),
                    env_remove: Vec::new(),
                    login_guard: guard,
                    write_boundary: WriteBoundary::default(),
                };
                let output = stage
                    .cli
                    .command_from_spec(&spec)
                    .output()
                    .await
                    .expect("run probe");
                let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
                let seen: Vec<&str> = stdout.lines().take(blocked.len() + open.len()).collect();
                let closed_word = if guard == LoginDirGuard::Unguarded {
                    "open"
                } else {
                    "blocked"
                };
                let expected: Vec<&str> = std::iter::repeat_n(closed_word, blocked.len())
                    .chain(std::iter::repeat_n("open", open.len()))
                    .collect();
                assert_eq!(
                    seen,
                    expected,
                    "{guard:?} {verb}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
    }

    #[test]
    fn corrupt_runtime_settings_fails_closed_in_login_dirs_and_guard() {
        let tmp = std::env::temp_dir().join(format!("af-ld-corrupt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(
            crate::providers::runtime_settings::runtime_settings_path(&tmp),
            b"{invalid json",
        )
        .unwrap();
        let dirs = LoginDirs::for_data_dir(&tmp);
        assert!(dirs.blocks(&tmp.join("project/readme.md")));
        assert!(dirs.closed().contains(&PathBuf::from("/")));
        let guard = LoginGuard::for_home(&tmp, None);
        assert!(guard.blocks_by_name(&tmp.join("project/readme.md")));
        assert_eq!(guard.into_dirs(), vec!["/".to_string()]);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
