use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use af_protocol::policy::{path_equals_or_under_folded, resolve_path_for_policy_strict};

use super::{IsolationScope, SupportedProvider};
use crate::policy_shadow::{login_name_key, registered_provider_home_env_vars};

const VAULT_DIR: &str = "vault";
const PROFILES_DIR: &str = "profiles";
const SANDBOX_EXEC_BIN: &str = "/usr/bin/sandbox-exec";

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
    vault: PathBuf,
    account_roots: Vec<PathBuf>,
    own: Vec<PathBuf>,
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
        Self {
            vault: resolved(&data_dir.join(VAULT_DIR)),
            account_roots,
            own: Vec::new(),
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
        if is_account_dir && !self.own.contains(&dir) {
            self.own.push(dir);
        }
        self
    }

    pub fn roots(&self) -> impl Iterator<Item = &Path> {
        std::iter::once(&self.vault)
            .chain(&self.account_roots)
            .map(PathBuf::as_path)
    }

    pub fn own(&self) -> &[PathBuf] {
        &self.own
    }

    pub fn closed(&self) -> Vec<PathBuf> {
        let mut closed = vec![self.vault.clone()];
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
        let under =
            |dir: &Path| path_equals_or_under_folded(&login_name_key(path), &login_name_key(dir));
        self.roots().any(under) && !self.own.iter().any(|own| under(own))
    }

    pub fn wrapper_command(&self) -> Option<(&'static str, Vec<String>)> {
        if !cfg!(target_os = "macos") {
            return None;
        }
        let mut profile = String::from("(version 1)(allow default)");
        let mut params = Vec::new();
        let mut param = |prefix: &str, dir: &Path| {
            let name = format!("{prefix}{}", params.len() / 2);
            params.push("-D".to_string());
            params.push(format!("{name}={}", dir.display()));
            name
        };
        let mut reopened = String::new();
        for root in self.roots() {
            let name = param("DENY", root);
            profile.push_str(&format!(
                "(deny file-read* file-write* (subpath (param \"{name}\")))"
            ));
            if root != self.vault {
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
        params.push("-p".to_string());
        params.push(profile);
        Some((SANDBOX_EXEC_BIN, params))
    }
}

pub struct LoginDenyRun<'a> {
    pub dirs: &'a LoginDirs,
    pub env: &'a BTreeMap<String, String>,
    pub env_remove: &'a [String],
    pub inherits_env: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext;
    use crate::providers::drivers::ProviderCli;
    use crate::providers::{
        AccountRuntimeEnv, EffectiveInstructions, ProcessSpec, ResolvedPermission,
        TurnInstructions, TurnRequest,
    };
    use crate::session_runner::{ToolProfile, TurnPermissionPolicy};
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
            let profile_key = provider.descriptor().account_env.profile_dir.env_var_name();
            let account_env = AccountRuntimeEnv {
                env: BTreeMap::from([(
                    profile_key.to_string(),
                    self.at("data/profiles/acc-a").display().to_string(),
                )]),
                env_remove: Vec::new(),
            };
            let instructions =
                TurnInstructions::compose(None, EffectiveInstructions::empty_for_compat());
            let cwd = resolved(&self.at("project"));
            let transport = provider.launch(&TurnRequest {
                prompt: "check",
                resume_token: None,
                model: None,
                effort: None,
                instructions: &instructions,
                handoff_context: None,
                permission: ResolvedPermission::from_parts(ToolProfile::WriteWorker, policy, false),
                isolation,
                account_env: &account_env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                skill_mcp: None,
                external_mcp: None,
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: Some(&cwd),
            });
            transport.spawn_spec().clone()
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
            data.join("profiles"),
            data.join("profiles/acc-b/login"),
            data.join("profiles/acc-a/../acc-b/login"),
            resolved(&data).join("PROFILES/ACC-B/login"),
            resolved(&data.join("profiles/new-account")),
        ] {
            assert!(dirs.blocks(&blocked), "{}", blocked.display());
        }
        for open in [
            data.join("profiles/acc-a/login"),
            resolved(&data).join("Profiles/acc-a/login"),
            data.join("clones/repo/ok"),
            data.join("vault-notes"),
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
                crate::policy_shadow::is_protected_path_for_policy(&data.join(path), &data, None),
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

    #[test]
    fn codex_closes_other_logins_and_keeps_its_own_and_the_user_sandbox_choices() {
        let stage = Stage::new();
        std::fs::write(
            stage.at("data/profiles/acc-a/config.toml"),
            format!(
                "[sandbox_workspace_write]\nnetwork_access = true\nexclude_slash_tmp = true\nwritable_roots = [\"/opt/extra\", \"{}\"]\n",
                stage.at("data/vault").display()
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
            for root in ["data/vault", "data/profiles", "data/agy-gated"] {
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
        std::fs::write(
            stage.at("data/profiles/acc-a/config.toml"),
            "default_permissions = \"mine\"\n",
        )
        .expect("write named profile");
        let spec = stage.spec(
            SupportedProvider::Codex,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            IsolationScope::Session,
        );
        let profile = guard_profile(&stage.spawned(&spec).1);
        assert!(profile.contains("extends=\"mine\""), "{profile}");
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
            for root in ["data/vault", "data/profiles", "data/agy-gated"] {
                assert!(os_denied.contains(&json!(stage.real(root))), "{settings}");
            }
            assert!(
                filesystem["allowRead"]
                    .as_array()
                    .expect("allowRead")
                    .contains(&json!(stage.real("data/profiles/acc-a"))),
                "{settings}"
            );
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

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_provider_without_its_own_rule_is_closed_by_the_operating_system() {
        let stage = Stage::new();
        let data = stage.at("data");
        let read_blocked = [
            data.join("vault/key"),
            resolved(&data).join("vault/key"),
            data.join("VAULT/key"),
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
                let spec = ProcessSpec {
                    args,
                    env: BTreeMap::from([(
                        "SYNTHETIC_HOME".to_string(),
                        data.join("profiles/acc-a").display().to_string(),
                    )]),
                    env_remove: Vec::new(),
                    login_guard: guard,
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
}
