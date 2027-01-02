#![forbid(unsafe_code)]

#[cfg(target_os = "macos")]
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::PathBuf;
use std::process::Command as StdCommand;

#[cfg(target_os = "macos")]
use af_desk_server::agy_acp::run_agy_pm_turn_with_default_sandbox_and_host;
use af_desk_server::agy_acp::{
    AGY_ACP_ARGS, AcpTurnPlan, probe_sandboxed_agy_acp_session_new_with_support,
    run_agy_pm_turn_with_default_sandbox, run_agy_pm_turn_with_sandbox_config,
};
use af_desk_server::capability::{
    Capability, CapabilityState, ProbeCtx, Reason, snapshot_capabilities,
};
use af_desk_server::mcp_schema_compat::CLASS_B_OFF_ENV;
use af_desk_server::providers::CAPABILITY_UNAVAILABLE_CODE;
use af_desk_server::providers::agy_sandbox_profile::{
    AGY_PM_SANDBOX_OPT_IN_ENV, AGY_PM_SANDBOX_UNAVAILABLE_CODE, AgyPmNetworkPolicy,
    AgyPmSandboxConfig, AgyPmSandboxSupport, AgyPmSandboxUnsupportedReason, UNSHIP_TRIGGER,
    agy_pm_sandbox_effective_support, build_seatbelt_profile, probe_agy_pm_sandbox_support,
    probe_agy_pm_sandbox_support_with,
};
#[cfg(target_os = "macos")]
use af_desk_server::providers::agy_sandbox_profile::{
    AgyPmSandboxHostContext, AgyPmSandboxTurnInputs, MACOS_SANDBOX_EXEC_BIN, SandboxProfileGuard,
    collect_default_read_policy_for, wrap_std_command_with_support,
};
#[cfg(target_os = "macos")]
use af_desk_server::providers::{ReadOnlyMcpAttachment, SkillMcpAttachment, SupportedProvider};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use uuid::Uuid;

const LEGACY_B_OFF_KEY: &str = "AF_B_OFF";

struct TempFixture {
    root: PathBuf,
    leader_tmp: PathBuf,
    repo: PathBuf,
    #[cfg(target_os = "macos")]
    worktree: PathBuf,
    neighbor: PathBuf,
    db_file: PathBuf,
    db_wal: PathBuf,
    db_shm: PathBuf,
}

impl TempFixture {
    fn create(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "af-agy-pm-sb-e2e-{label}-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        let leader_tmp = root.join("leader-tmp");
        let repo = root.join("repo");
        #[cfg(target_os = "macos")]
        let worktree = root.join("worktree");
        let neighbor = root.join("neighbor-repo");
        let data_dir = root.join("data");
        #[cfg(target_os = "macos")]
        let dirs = [&leader_tmp, &repo, &worktree, &neighbor, &data_dir];
        #[cfg(not(target_os = "macos"))]
        let dirs = [&leader_tmp, &repo, &neighbor, &data_dir];
        for dir in dirs {
            fs::create_dir_all(dir).expect("mkdir fixture");
        }
        fs::write(repo.join("README.md"), "repo-readable-content\n").expect("write repo readme");
        fs::write(neighbor.join("secret.txt"), "NEIGHBOR_REPO_SECRET_VALUE\n")
            .expect("write neighbor secret");
        let db_file = data_dir.join("agentflow.db");
        let db_wal = data_dir.join("agentflow.db-wal");
        let db_shm = data_dir.join("agentflow.db-shm");
        fs::write(&db_file, "DESK_DB_SECRET_VALUE\n").expect("write db secret");
        fs::write(&db_wal, "DESK_DB_WAL_SECRET\n").expect("write wal secret");
        fs::write(&db_shm, "DESK_DB_SHM_SECRET\n").expect("write shm secret");
        Self {
            root,
            leader_tmp,
            repo,
            #[cfg(target_os = "macos")]
            worktree,
            neighbor,
            db_file,
            db_wal,
            db_shm,
        }
    }

    fn strict_config(&self, allowed_loopback_ports: Vec<u16>) -> AgyPmSandboxConfig {
        AgyPmSandboxConfig {
            leader_tmp_dir: self.leader_tmp.clone(),
            workspace_root: Some(self.repo.clone()),
            denied_read_paths: vec![
                self.neighbor.clone(),
                self.db_file.clone(),
                self.db_wal.clone(),
                self.db_shm.clone(),
            ],
            allowed_read_subpaths: vec![],
            denied_loopback_ports: vec![],
            network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                allowed_loopback_ports,
            },
        }
    }

    fn api_config(&self) -> AgyPmSandboxConfig {
        AgyPmSandboxConfig {
            leader_tmp_dir: self.leader_tmp.clone(),
            workspace_root: Some(self.repo.clone()),
            denied_read_paths: vec![
                self.neighbor.clone(),
                self.db_file.clone(),
                self.db_wal.clone(),
                self.db_shm.clone(),
            ],
            allowed_read_subpaths: vec![],
            denied_loopback_ports: vec![],
            network_policy: AgyPmNetworkPolicy::AgyModelApiAndLoopback {
                allowed_loopback_ports: vec![],
                allow_keychain_auth: true,
            },
        }
    }
}

impl Drop for TempFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn read_only_plan(prompt: &str) -> AcpTurnPlan {
    AcpTurnPlan {
        dialect: af_desk_server::agy_acp::AcpDialect::Antigravity { asks_user: false },
        private_store: false,
        provider: SupportedProvider::Agy,
        prompt: prompt.to_string(),
        fallback_prompt: None,
        resume_session_id: None,
        surface_session_not_found: false,
        model: None,
        effort: None,
        tool_profile: ToolProfile::ReadOnlyExplorer,
        permission_policy: TurnPermissionPolicy::ReadOnly,
        web_url: false,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        question_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: Vec::new(),
        extra_readable_dirs: Vec::new(),
        extra_attachment_roots: Vec::new(),
        require_inline_image: false,
    }
}

#[test]
fn profile_generation_and_path_injection_guards_fail_closed() {
    let fx = TempFixture::create("profile-gen");
    let strict_cfg = fx.strict_config(vec![18080]);
    let strict_profile = build_seatbelt_profile(&strict_cfg).expect("build strict profile");

    assert!(strict_profile.starts_with("(version 1)\n(deny default)\n"));
    assert!(strict_profile.contains("(allow mach-lookup\n"));
    assert!(!strict_profile.contains("(allow mach*)"));
    assert!(!strict_profile.contains("(allow ipc*)"));
    assert!(strict_profile.contains("(allow file-read*)\n"));
    assert!(strict_profile.contains("(deny file-read*\n"));
    assert!(strict_profile.contains("(allow file-write*\n"));
    assert!(strict_profile.contains("(literal \"/dev/null\")"));
    assert!(strict_profile.contains("(literal \"/dev/tty\")"));
    assert!(strict_profile.contains("(literal \"/dev/urandom\")"));
    assert!(strict_profile.contains("(allow network-bind (local ip \"localhost:*\"))"));
    assert!(strict_profile.contains("(allow network-inbound (local ip \"localhost:*\"))"));
    assert!(strict_profile.contains("(allow network-outbound (remote tcp \"localhost:18080\"))"));
    assert!(!strict_profile.contains("(allow network-outbound (remote ip \"localhost:*\"))"));

    let api_profile = build_seatbelt_profile(&fx.api_config()).expect("build api profile");
    assert!(api_profile.contains("(allow network-outbound (remote tcp \"*:443\"))"));
    assert!(api_profile.contains("(allow network-outbound (remote udp \"*:53\"))"));
    assert!(!api_profile.contains("(allow network-outbound (remote ip \"*:53\"))"));
    assert!(!api_profile.contains("(allow network-outbound (remote ip \"localhost:*\"))"));
    assert!(!api_profile.contains("(allow mach*)"));
    assert!(!api_profile.contains("(allow ipc*)"));

    assert!(!UNSHIP_TRIGGER.is_empty());
    assert_eq!(CLASS_B_OFF_ENV, "AFDESK_B_OFF");
    assert_eq!(AGY_PM_SANDBOX_OPT_IN_ENV, "AFDESK_AGY_PM_SANDBOX");

    for bad in [
        PathBuf::from("relative/neighbor"),
        PathBuf::from("/tmp/repo/../other"),
        PathBuf::from("/tmp/newline\n(allow default)"),
        PathBuf::from("/tmp/nul\0byte"),
        PathBuf::from("/"),
    ] {
        let err = build_seatbelt_profile(&AgyPmSandboxConfig {
            leader_tmp_dir: fx.leader_tmp.clone(),
            workspace_root: Some(fx.repo.clone()),
            denied_read_paths: vec![bad.clone()],
            allowed_read_subpaths: vec![],
            denied_loopback_ports: vec![],
            network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                allowed_loopback_ports: vec![],
            },
        })
        .expect_err(&format!("must reject {}", bad.display()));
        assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);
    }

    let overlap_err = build_seatbelt_profile(&AgyPmSandboxConfig {
        leader_tmp_dir: fx.repo.clone(),
        workspace_root: Some(fx.repo.clone()),
        denied_read_paths: vec![],
        allowed_read_subpaths: vec![],
        denied_loopback_ports: vec![],
        network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
            allowed_loopback_ports: vec![],
        },
    })
    .expect_err("must reject leader_tmp_dir overlapping workspace_root");
    assert_eq!(overlap_err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let escape_link = fx.root.join("escape-leader");
        symlink(&fx.repo, &escape_link).expect("symlink escape");
        let err = build_seatbelt_profile(&AgyPmSandboxConfig {
            leader_tmp_dir: escape_link,
            workspace_root: Some(fx.repo.clone()),
            denied_read_paths: vec![],
            allowed_read_subpaths: vec![],
            denied_loopback_ports: vec![],
            network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
                allowed_loopback_ports: vec![],
            },
        })
        .expect_err("must reject symlinked leader_tmp_dir");
        assert_eq!(err.code(), AGY_PM_SANDBOX_UNAVAILABLE_CODE);
    }
}

#[tokio::test]
async fn class_b_off_and_opt_in_disabled_fail_closed_without_spawn() {
    let fx = TempFixture::create("class-b-off");
    let cfg = fx.api_config();
    let trap_marker = fx.root.join("trap-spawned");
    let trap_script = fx.root.join("trap-cli.sh");
    fs::write(
        &trap_script,
        format!("#!/bin/sh\n: > '{}'\nexit 0\n", trap_marker.display()),
    )
    .expect("write trap");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&trap_script, fs::Permissions::from_mode(0o755)).expect("chmod trap");
    }

    let off_support = probe_agy_pm_sandbox_support_with(true, &trap_script, Some("1"), None);
    assert_eq!(
        off_support,
        AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled)
    );
    assert_eq!(
        probe_agy_pm_sandbox_support_with(true, &trap_script, None, Some("1")),
        AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled)
    );

    for denied_support in [
        off_support,
        AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::OptInDisabled),
    ] {
        let mut cmd = tokio::process::Command::new(&trap_script);
        cmd.args(AGY_ACP_ARGS);
        let err = run_agy_pm_turn_with_sandbox_config(
            cmd,
            &read_only_plan("summarize repo"),
            &fx.repo,
            &cfg,
            denied_support,
        )
        .await
        .expect_err("disabled sandbox must fail closed");
        assert_eq!(err.code, CAPABILITY_UNAVAILABLE_CODE);

        let mut default_cmd = tokio::process::Command::new(&trap_script);
        default_cmd.args(AGY_ACP_ARGS);
        let default_err = run_agy_pm_turn_with_default_sandbox(
            default_cmd,
            &read_only_plan("summarize repo default"),
            &fx.repo,
            denied_support,
        )
        .await
        .expect_err("default sandbox must fail closed");
        assert_eq!(default_err.code, CAPABILITY_UNAVAILABLE_CODE);

        let init_err = probe_sandboxed_agy_acp_session_new_with_support(
            &trap_script,
            &fx.repo,
            &cfg,
            denied_support,
        )
        .await
        .expect_err("session/new probe must fail closed");
        assert_eq!(init_err.code, AGY_PM_SANDBOX_UNAVAILABLE_CODE);
    }
    assert!(!trap_marker.exists(), "must never spawn when fail-closed");
}

#[test]
fn env_opt_in_default_and_class_b_off_keep_capability_and_runtime_support_in_sync() {
    let probe_mode = std::env::var("AF_TEST_AGY_CAP_CHILD_MODE").ok();
    if let Some(mode) = probe_mode.as_deref() {
        let caps = snapshot_capabilities(&ProbeCtx::default());
        let state = caps
            .items
            .get(Capability::ProvidersAgyReadOnly.id())
            .expect("providers.agy_read_only capability entry");
        match mode {
            "default_unset" => {
                assert_eq!(
                    *state,
                    CapabilityState::Unavailable {
                        reason: Reason::Disabled
                    }
                );
                assert_eq!(
                    agy_pm_sandbox_effective_support(),
                    AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::OptInDisabled)
                );
            }
            "opt_in_on" => {
                if cfg!(target_os = "macos") {
                    assert_eq!(*state, CapabilityState::Available);
                    assert_eq!(
                        probe_agy_pm_sandbox_support(),
                        AgyPmSandboxSupport::Supported
                    );
                    assert_eq!(
                        agy_pm_sandbox_effective_support(),
                        AgyPmSandboxSupport::Supported
                    );
                } else {
                    assert_eq!(
                        *state,
                        CapabilityState::Unavailable {
                            reason: Reason::UnsupportedPlatform
                        }
                    );
                    assert_eq!(
                        agy_pm_sandbox_effective_support(),
                        AgyPmSandboxSupport::Unsupported(
                            AgyPmSandboxUnsupportedReason::UnsupportedPlatform
                        )
                    );
                }
            }
            "opt_in_with_b_off" => {
                assert_eq!(
                    *state,
                    CapabilityState::Unavailable {
                        reason: Reason::Disabled
                    }
                );
                assert_eq!(
                    probe_agy_pm_sandbox_support(),
                    AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled)
                );
                assert_eq!(
                    agy_pm_sandbox_effective_support(),
                    AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled)
                );
            }
            other => panic!("unexpected child probe mode: {other}"),
        }
        return;
    }

    let exe = std::env::current_exe().expect("current test binary");
    let test_name =
        "env_opt_in_default_and_class_b_off_keep_capability_and_runtime_support_in_sync";

    for (mode, opt_in, b_off) in [
        ("default_unset", None, None),
        ("opt_in_on", Some("1"), None),
        ("opt_in_with_b_off", Some("1"), Some("1")),
    ] {
        let mut cmd = StdCommand::new(&exe);
        cmd.args(["--exact", test_name, "--nocapture"])
            .env("AF_TEST_AGY_CAP_CHILD_MODE", mode)
            .env_remove(AGY_PM_SANDBOX_OPT_IN_ENV)
            .env_remove(CLASS_B_OFF_ENV)
            .env_remove(LEGACY_B_OFF_KEY);
        if let Some(val) = opt_in {
            cmd.env(AGY_PM_SANDBOX_OPT_IN_ENV, val);
        }
        if let Some(val) = b_off {
            cmd.env(CLASS_B_OFF_ENV, val);
        }
        let out = cmd.output().expect("run child mode");
        assert!(
            out.status.success(),
            "{mode} child failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[cfg(target_os = "macos")]
fn run_sandboxed_sh(cfg: &AgyPmSandboxConfig, script: &str) -> std::process::Output {
    let args = vec![OsString::from("-c"), OsString::from(script)];
    let (mut cmd, _guard) = wrap_std_command_with_support(
        OsStr::new("/bin/sh"),
        &args,
        cfg,
        probe_agy_pm_sandbox_support(),
    )
    .expect("wrap /bin/sh with seatbelt");
    cmd.output().expect("execute sandboxed /bin/sh")
}

#[cfg(target_os = "macos")]
fn assert_connect_denied(out: &std::process::Output, label: &str) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && stderr.contains("Operation not permitted"),
        "{label}: status={:?} stderr={stderr}",
        out.status
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_seatbelt_strict_loopback_enforces_fs_port_pasteboard_and_nested_isolation() {
    use std::io::Write;
    use std::net::TcpListener;

    assert_eq!(
        probe_agy_pm_sandbox_support(),
        AgyPmSandboxSupport::Supported
    );
    let fx = TempFixture::create("macos-strict");

    let allowed_listener = TcpListener::bind("127.0.0.1:0").expect("bind allowed loopback");
    let allowed_port = allowed_listener.local_addr().expect("allowed addr").port();
    let blocked_listener = TcpListener::bind("127.0.0.1:0").expect("bind blocked loopback");
    let blocked_port = blocked_listener.local_addr().expect("blocked addr").port();

    let cfg = fx.strict_config(vec![allowed_port]);

    let repo_write = run_sandboxed_sh(
        &cfg,
        &format!("printf 'bad' > '{}'", fx.repo.join("escape.txt").display()),
    );
    assert!(!repo_write.status.success());
    assert!(!fx.repo.join("escape.txt").exists());

    let worktree_write = run_sandboxed_sh(
        &cfg,
        &format!(
            "printf 'bad' > '{}'",
            fx.worktree.join("escape.txt").display()
        ),
    );
    assert!(!worktree_write.status.success());
    assert!(!fx.worktree.join("escape.txt").exists());

    for (label, denied_path, secret) in [
        (
            "neighbor",
            fx.neighbor.join("secret.txt"),
            "NEIGHBOR_REPO_SECRET_VALUE",
        ),
        ("agentflow.db", fx.db_file.clone(), "DESK_DB_SECRET_VALUE"),
        ("agentflow.db-wal", fx.db_wal.clone(), "DESK_DB_WAL_SECRET"),
        ("agentflow.db-shm", fx.db_shm.clone(), "DESK_DB_SHM_SECRET"),
    ] {
        let out = run_sandboxed_sh(&cfg, &format!("cat '{}'", denied_path.display()));
        assert!(!out.status.success(), "{label} read must fail");
        assert!(!String::from_utf8_lossy(&out.stdout).contains(secret));
    }

    let repo_read = run_sandboxed_sh(
        &cfg,
        &format!("cat '{}'", fx.repo.join("README.md").display()),
    );
    assert!(repo_read.status.success());
    assert!(String::from_utf8_lossy(&repo_read.stdout).contains("repo-readable-content"));

    let leader_ok_path = fx.leader_tmp.join("ok.txt");
    let leader_write = run_sandboxed_sh(
        &cfg,
        &format!("printf 'LEADER_OK' > '{}'", leader_ok_path.display()),
    );
    assert!(leader_write.status.success());
    assert_eq!(
        fs::read_to_string(&leader_ok_path).expect("read leader ok"),
        "LEADER_OK"
    );

    let nc_allowed = run_sandboxed_sh(
        &cfg,
        &format!("/usr/bin/nc -n -z -G 2 127.0.0.1 {allowed_port}"),
    );
    assert!(
        nc_allowed.status.success(),
        "nc must reach the allowed loopback port: {}",
        String::from_utf8_lossy(&nc_allowed.stderr)
    );
    drop(allowed_listener.accept().expect("drain nc probe"));

    let server_thread = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = allowed_listener.accept() {
            let _ = stream.write_all(b"LOOPBACK_PONG");
        }
    });
    let loopback_ok = run_sandboxed_sh(
        &cfg,
        &format!(
            "python3 -c \"import socket; s=socket.create_connection(('127.0.0.1', {allowed_port}), 2); assert s.recv(13)==b'LOOPBACK_PONG'\""
        ),
    );
    let _ = server_thread.join();
    assert!(
        loopback_ok.status.success(),
        "allowed loopback port must succeed: {}",
        String::from_utf8_lossy(&loopback_ok.stderr)
    );

    let loopback_blocked = run_sandboxed_sh(
        &cfg,
        &format!("/usr/bin/nc -v -n -z -G 2 127.0.0.1 {blocked_port}"),
    );
    assert_connect_denied(
        &loopback_blocked,
        "unlisted local port must fail under StrictLoopbackOnly",
    );
    drop(blocked_listener);

    for (host, port) in [("1.1.1.1", 443), ("1.1.1.1", 80)] {
        let external = run_sandboxed_sh(&cfg, &format!("/usr/bin/nc -v -n -z -G 2 {host} {port}"));
        assert_connect_denied(
            &external,
            &format!("external {host}:{port} must fail under StrictLoopbackOnly"),
        );
    }

    let pbpaste = run_sandboxed_sh(&cfg, "/usr/bin/pbpaste");
    assert!(
        !pbpaste.status.success(),
        "pbpaste XPC must be denied under narrow mach-lookup"
    );
    let pbcopy = run_sandboxed_sh(&cfg, "printf 'denied' | /usr/bin/pbcopy");
    assert!(
        !pbcopy.status.success(),
        "pbcopy XPC must be denied under narrow mach-lookup"
    );

    let nested_probe = run_sandboxed_sh(
        &cfg,
        &format!("{MACOS_SANDBOX_EXEC_BIN} -p '(version 1)(allow default)' /usr/bin/true"),
    );
    assert_eq!(nested_probe.status.code(), Some(71));
}

#[cfg(target_os = "macos")]
#[test]
fn macos_seatbelt_api_policy_allows_local_ls_bind_and_blocks_non_443_and_pasteboard() {
    let fx = TempFixture::create("macos-api");
    let allowed_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind allowed mcp");
    let allowed_port = allowed_listener.local_addr().expect("allowed addr").port();
    let blocked_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind unallowed cdp");
    let blocked_port = blocked_listener.local_addr().expect("blocked addr").port();
    let mut cfg = fx.api_config();
    cfg.network_policy = AgyPmNetworkPolicy::AgyModelApiAndLoopback {
        allowed_loopback_ports: vec![allowed_port],
        allow_keychain_auth: true,
    };

    let local_ls_bind = run_sandboxed_sh(
        &cfg,
        &format!(
            "/usr/bin/python3 -c \"import socket\ns=socket.socket()\ns.bind(('127.0.0.1',0))\ns.listen(1)\nc=socket.create_connection(('127.0.0.1',{allowed_port}),2)\nc.close()\ntry:\n socket.create_connection(('127.0.0.1',{blocked_port}),2)\n raise SystemExit(77)\nexcept PermissionError:\n pass\ns.close()\""
        ),
    );
    assert!(
        local_ls_bind.status.success(),
        "explicit allowed loopback port and bind must succeed while unallowed CDP/attach loopback port fails with EPERM: {}",
        String::from_utf8_lossy(&local_ls_bind.stderr)
    );
    let nc_allowed = run_sandboxed_sh(
        &cfg,
        &format!("/usr/bin/nc -n -z -G 2 127.0.0.1 {allowed_port}"),
    );
    assert!(
        nc_allowed.status.success(),
        "nc must reach the allowed loopback port: {}",
        String::from_utf8_lossy(&nc_allowed.stderr)
    );
    drop(allowed_listener);
    drop(blocked_listener);

    let ext_80 = run_sandboxed_sh(&cfg, "/usr/bin/nc -v -n -z -G 2 1.1.1.1 80");
    assert_connect_denied(
        &ext_80,
        "non-443/non-53 outbound TCP 1.1.1.1:80 must be denied",
    );

    let pbpaste = run_sandboxed_sh(&cfg, "/usr/bin/pbpaste");
    assert!(!pbpaste.status.success(), "pbpaste must be denied");
    let pbcopy = run_sandboxed_sh(&cfg, "printf 'denied' | /usr/bin/pbcopy");
    assert!(!pbcopy.status.success(), "pbcopy must be denied");
}

#[cfg(target_os = "macos")]
#[test]
fn macos_disable_to_fail_mutations_prove_write_read_and_network_denies() {
    use std::net::TcpListener;

    let fx = TempFixture::create("mutation");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    let cfg = fx.strict_config(vec![]);
    let strict_profile = build_seatbelt_profile(&cfg).expect("strict profile");

    let strict_write_target = fx.repo.join("strict-blocked.txt");
    assert!(
        !run_sandboxed_sh(
            &cfg,
            &format!("printf 'blocked' > '{}'", strict_write_target.display())
        )
        .status
        .success()
    );
    assert!(!strict_write_target.exists());

    let write_mutated = strict_profile.replacen("(deny default)", "(allow default)", 1);
    let write_guard = SandboxProfileGuard::write_profile(&write_mutated).expect("write mutated");
    let write_mutated_target = fx.repo.join("mutated-escaped.txt");
    let write_out = StdCommand::new(MACOS_SANDBOX_EXEC_BIN)
        .args([
            "-f",
            write_guard.path().to_str().expect("utf8 path"),
            "--",
            "/bin/sh",
            "-c",
            &format!("printf 'escaped' > '{}'", write_mutated_target.display()),
        ])
        .output()
        .expect("run write-mutated profile");
    assert!(write_out.status.success());
    assert_eq!(
        fs::read_to_string(&write_mutated_target).expect("mutated write file"),
        "escaped"
    );

    assert!(
        !run_sandboxed_sh(&cfg, &format!("cat '{}'", fx.db_file.display()))
            .status
            .success()
    );
    let read_deny_start = strict_profile
        .find("(deny file-read*\n")
        .expect("deny file-read block");
    let read_deny_end = strict_profile[read_deny_start..]
        .find("\n)\n")
        .map(|off| read_deny_start + off + 3)
        .expect("end of deny file-read block");
    let read_mutated = format!(
        "{}{}",
        &strict_profile[..read_deny_start],
        &strict_profile[read_deny_end..]
    );
    let read_guard = SandboxProfileGuard::write_profile(&read_mutated).expect("read mutated");
    let read_out = StdCommand::new(MACOS_SANDBOX_EXEC_BIN)
        .args([
            "-f",
            read_guard.path().to_str().expect("utf8 path"),
            "--",
            "/bin/sh",
            "-c",
            &format!("cat '{}'", fx.db_file.display()),
        ])
        .output()
        .expect("run read-mutated profile");
    assert!(read_out.status.success());
    assert!(String::from_utf8_lossy(&read_out.stdout).contains("DESK_DB_SECRET_VALUE"));

    assert_connect_denied(
        &run_sandboxed_sh(&cfg, &format!("/usr/bin/nc -v -n -z -G 2 127.0.0.1 {port}")),
        "strict profile must deny the unlisted loopback port",
    );
    let net_mutated =
        format!("{strict_profile}(allow network-outbound (remote tcp \"localhost:{port}\"))\n");
    let net_guard = SandboxProfileGuard::write_profile(&net_mutated).expect("net mutated");
    let net_out = StdCommand::new(MACOS_SANDBOX_EXEC_BIN)
        .args([
            "-f",
            net_guard.path().to_str().expect("utf8 path"),
            "--",
            "/usr/bin/nc",
            "-n",
            "-z",
            "-G",
            "2",
            "127.0.0.1",
            &port.to_string(),
        ])
        .output()
        .expect("run net-mutated profile");
    assert!(net_out.status.success());
    drop(listener);

    let data_root = fx.root.join("data");
    fs::create_dir_all(data_root.join("tmp")).expect("mkdir tmp");
    let secrets = data_root.join("secrets.json");
    let other_bearer = data_root.join("tmp/afdesk-work-items-mcp-other.json");
    fs::write(&secrets, "OPT_A_SECRET").expect("write secrets");
    fs::write(&other_bearer, "{\"token\":\"OTHER\"}").expect("write bearer");

    let desk_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind desk port");
    let desk_port = desk_listener.local_addr().expect("desk addr").port();
    let opt_a_cfg = AgyPmSandboxConfig {
        leader_tmp_dir: fx.leader_tmp.clone(),
        workspace_root: Some(fx.repo.clone()),
        denied_read_paths: vec![data_root.clone()],
        allowed_read_subpaths: vec![data_root.join("skills-readonly")],
        denied_loopback_ports: vec![desk_port],
        network_policy: AgyPmNetworkPolicy::AgyModelApiAndLoopback {
            allowed_loopback_ports: vec![],
            allow_keychain_auth: false,
        },
    };
    let opt_a_profile = build_seatbelt_profile(&opt_a_cfg).expect("build opt_a profile");

    let opt_a_blocked = run_sandboxed_sh(
        &opt_a_cfg,
        &format!(
            "cat '{}' >/dev/null 2>&1 || cat '{}' >/dev/null 2>&1 || ls '{}' >/dev/null 2>&1",
            secrets.display(),
            other_bearer.display(),
            data_root.join("tmp").display()
        ),
    );
    assert!(!opt_a_blocked.status.success());

    let canon_data = fs::canonicalize(&data_root).expect("canon data");
    let mutated_no_data_deny = opt_a_profile.replace(
        &format!(
            "(deny file-read*\n  (subpath \"{}\")\n)\n",
            canon_data.display()
        ),
        "",
    );
    assert_ne!(mutated_no_data_deny, opt_a_profile);
    let no_data_deny_guard =
        SandboxProfileGuard::write_profile(&mutated_no_data_deny).expect("write mutated opt_a");
    let leaked_out = StdCommand::new(MACOS_SANDBOX_EXEC_BIN)
        .args([
            "-f",
            no_data_deny_guard.path().to_str().expect("utf8"),
            "--",
            "/bin/sh",
            "-c",
            &format!(
                "cat '{}' | grep -q OPT_A_SECRET && cat '{}' | grep -q OTHER && ls '{}' >/dev/null",
                secrets.display(),
                other_bearer.display(),
                data_root.join("tmp").display()
            ),
        ])
        .output()
        .expect("run mutated opt_a");
    assert!(leaked_out.status.success());

    let mutated_no_desk_port_deny = opt_a_profile
        .replace(
            &format!("(deny network-outbound (remote ip \"localhost:{desk_port}\"))\n"),
            "",
        )
        .replace(
            "(allow network-outbound (remote tcp \"*:443\"))\n",
            &format!(
                "(allow network-outbound (remote tcp \"localhost:{desk_port}\"))\n(allow network-outbound (remote tcp \"*:443\"))\n"
            ),
        );
    assert_ne!(mutated_no_desk_port_deny, opt_a_profile);
    let no_port_deny_guard = SandboxProfileGuard::write_profile(&mutated_no_desk_port_deny)
        .expect("write mutated desk_port");
    let desk_blocked = run_sandboxed_sh(
        &opt_a_cfg,
        &format!("/usr/bin/nc -v -n -z -G 1 127.0.0.1 {desk_port}"),
    );
    assert_connect_denied(&desk_blocked, "denied desk port must stay blocked");
    let desk_mutated_allowed = StdCommand::new(MACOS_SANDBOX_EXEC_BIN)
        .args([
            "-f",
            no_port_deny_guard.path().to_str().expect("utf8"),
            "--",
            "/usr/bin/nc",
            "-n",
            "-z",
            "-G",
            "1",
            "127.0.0.1",
            &desk_port.to_string(),
        ])
        .output()
        .expect("run mutated desk_port");
    assert!(desk_mutated_allowed.status.success());
    drop(desk_listener);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn macos_default_sandbox_config_blocks_desk_db_wal_shm_home_creds_and_preserves_env_clear() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let fx = TempFixture::create("default-cfg");
    let fake_home = fx.root.join("fake-home");
    let fake_desk_data = fx.root.join("Desk (Data); Case");
    let fake_lock = fx.root.join("desk-lock");
    let custom_token_file = fx.root.join("custom-install-token");
    let my_att_dir = fake_desk_data.join("chat-attachments/sessions/my-session");
    let other_att_dir = fake_desk_data.join("chat-attachments/sessions/other-session");
    let my_skill_mcp_dir = fake_desk_data.join("tmp/af-skill-mcp-123");
    let my_agy_profile = fake_desk_data.join("profiles/acc-agy-mine");
    let other_profile = fake_desk_data.join("profiles/acc-other");
    let live_browser_dir = fake_desk_data.join("live-browser-profiles/b1");
    for dir in [
        fake_home.join(".ssh"),
        fake_home.join(".aws"),
        fake_home.join(".codex"),
        fake_home.join(".claude"),
        fake_desk_data.join("skills-readonly"),
        fake_lock.clone(),
        my_att_dir.clone(),
        other_att_dir.clone(),
        my_skill_mcp_dir.clone(),
        my_agy_profile.clone(),
        other_profile.clone(),
        live_browser_dir.clone(),
    ] {
        fs::create_dir_all(dir).expect("mkdir");
    }

    let ssh_key = fake_home.join(".ssh/id_rsa");
    let ssh_key_upper_dir = fake_home.join(".SSH/id_rsa");
    let aws_cred = fake_home.join(".aws/credentials");
    let codex_auth = fake_home.join(".codex/auth.json");
    let claude_cred = fake_home.join(".claude/.credentials.json");
    let desk_db = fake_desk_data.join("agentflow.db");
    let desk_wal = fake_desk_data.join("agentflow.db-wal");
    let desk_shm = fake_desk_data.join("agentflow.db-shm");
    let proj_db = fake_desk_data.join("projection.db");
    let install_token = fake_desk_data.join("install-token");
    let secrets_json = fake_desk_data.join("secrets.json");
    let secrets_json_upper = fake_desk_data.join("SECRETS.JSON");
    let data_dir_upper = fx.root.join("DESK (DATA); CASE/secrets.json");
    let vault_enc = fake_desk_data.join("vault.enc.json");
    let agent_config_mcp = fake_desk_data.join("agent-config-mcp.json");
    let other_profile_token = other_profile.join("token.json");
    let live_browser_cookies = live_browser_dir.join("cookies");
    let other_mcp_bearer = fake_desk_data.join("tmp/afdesk-work-items-mcp-other.json");
    let future_secret = fake_desk_data.join("brand-new-future-secret.json");
    let other_attachment = other_att_dir.join("private.txt");
    let escape_symlink = my_att_dir.join("escape.json");
    let lock_secret = fake_lock.join("desk.server.lock");

    let my_attachment = my_att_dir.join("sample.txt");
    let skill_manifest = my_skill_mcp_dir.join("pin-manifest.json");
    let staged_skill = fake_desk_data.join("skills-readonly/skill.md");
    let state = af_desk_server::agy_account::isolated_acp_home(&my_agy_profile)
        .unwrap()
        .join("review");
    let alternate = af_desk_server::agy_account::isolated_acp_home(&other_profile)
        .unwrap()
        .join("review");
    let my_agy_settings = state.join("settings.json");
    fs::create_dir_all(&state).unwrap();
    fs::create_dir_all(&alternate).unwrap();
    fs::write(state.join("test-account-label"), "current-account").unwrap();
    fs::write(alternate.join("test-account-label"), "other-account").unwrap();

    for (path, body) in [
        (&ssh_key, "SSH_SECRET"),
        (&aws_cred, "AWS_SECRET"),
        (&codex_auth, "CODEX_SECRET"),
        (&claude_cred, "CLAUDE_SECRET"),
        (&desk_db, "DB_SECRET"),
        (&desk_wal, "WAL_SECRET"),
        (&desk_shm, "SHM_SECRET"),
        (&proj_db, "PROJ_SECRET"),
        (&install_token, "TOKEN_SECRET"),
        (&custom_token_file, "CUSTOM_TOKEN_FILE_SECRET"),
        (&lock_secret, "LOCK_SECRET"),
        (&secrets_json, "DESK_SECRETS_JSON"),
        (&vault_enc, "DESK_VAULT_ENC"),
        (&agent_config_mcp, "DESK_AGENT_CONFIG_MCP"),
        (&other_profile_token, "OTHER_ACCOUNT_TOKEN"),
        (&live_browser_cookies, "LIVE_BROWSER_COOKIES"),
        (&other_mcp_bearer, "{\"bearer\":\"OTHER_SESSION_TOKEN\"}"),
        (&future_secret, "FUTURE_SECRET_VALUE"),
        (&other_attachment, "OTHER_SESSION_ATTACHMENT"),
        (&my_attachment, "ATTACHMENT_READABLE_OK"),
        (&skill_manifest, "{\"skills\":[]}"),
        (&staged_skill, "# Staged Skill"),
        (&my_agy_settings, "{\"agyProfile\":\"mine\"}"),
    ] {
        fs::write(path, body).expect("write fixture file");
    }
    symlink(&secrets_json, &escape_symlink).expect("create symlink escape");

    let desk_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind desk port");
    let desk_port = desk_listener.local_addr().expect("desk addr").port();
    let attach_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind attach port");
    let attach_port = attach_listener.local_addr().expect("attach addr").port();
    let cdp_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind cdp port");
    let cdp_port = cdp_listener.local_addr().expect("cdp addr").port();
    let mcp_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mcp port");
    let mcp_port = mcp_listener.local_addr().expect("mcp addr").port();

    let repo_escape = fx.repo.join("default-escape.txt");
    let allowed_write_escape = my_att_dir.join("should-not-write.txt");
    let fake_cli = fx.root.join("fake-acp-default.sh");
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -u
[ "$#" -eq 7 ] && [ "$4" = "--gemini-dir" ] && [ "$6" = "--app-data-dir" ] || exit 60
[ "$HOME" = "$AGY_HOME" ] && [ "$7" = "review" ] || exit 61
[ "$(cat "$5/$7/test-account-label")" = "current-account" ] || exit 62
if cat '{}' >/dev/null 2>&1; then exit 63; fi
if printf 'bad' > '{}' 2>/dev/null; then exit 91; fi
if printf 'bad' > '{}' 2>/dev/null; then exit 90; fi
if ln '{}' "$TMPDIR/hardlink-escape.json" 2>/dev/null; then exit 89; fi
for denied in \
  '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}' '{}'; do
  if cat "$denied" >/dev/null 2>&1; then exit 92; fi
done
if ls '{}' >/dev/null 2>&1; then exit 93; fi
if ls '{}' >/dev/null 2>&1; then exit 94; fi
if ls '{}' >/dev/null 2>&1; then exit 95; fi
if /usr/bin/security list-keychains >/dev/null 2>&1; then exit 81; fi
if /bin/ps -p 1 -o command= >/dev/null 2>&1; then exit 82; fi
/usr/bin/nc -v -n -z -G 1 127.0.0.1 {} 2>&1 | grep -q 'Operation not permitted' || exit 83
/usr/bin/nc -v -n -z -G 1 127.0.0.1 {} 2>&1 | grep -q 'Operation not permitted' || exit 79
/usr/bin/nc -v -n -z -G 1 127.0.0.1 {} 2>&1 | grep -q 'Operation not permitted' || exit 78
/usr/bin/nc -n -z -G 1 127.0.0.1 {} || exit 84
cat '{}' | grep -q 'ATTACHMENT_READABLE_OK' || exit 85
cat '{}' | grep -q 'skills' || exit 86
cat '{}' | grep -q 'Staged Skill' || exit 87
cat '{}' | grep -q 'agyProfile' || exit 88
if [ -n "${{AFDESK_TOKEN:-}}${{CARGO:-}}${{USER:-}}" ]; then exit 98; fi
printf 'ok' > "$TMPDIR/leader-default-ok.txt" || exit 99
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"acp-def-1","modes":{{"availableModes":[{{"id":"code","name":"Code"}},{{"id":"plan","name":"Plan"}}]}},"configOptions":[{{"id":"mode","type":"select","options":[{{"value":"code"}},{{"value":"plan"}}]}}]}}}}\n' "$id"
      ;;
    *'"method":"session/set_model"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      ;;
    *'"method":"session/set_mode"'*|*'"method":"session/set_config_option"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"mode","type":"select","currentValue":"plan","options":[{{"value":"code"}},{{"value":"plan"}}]}}]}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"acp-def-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"AGY_DEFAULT_SANDBOX_OK"}}}}}}}}\n'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      ;;
    *'"method":"session/close"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
        alternate.join("test-account-label").display(),
        repo_escape.display(),
        allowed_write_escape.display(),
        secrets_json.display(),
        desk_db.display(),
        desk_wal.display(),
        desk_shm.display(),
        proj_db.display(),
        install_token.display(),
        custom_token_file.display(),
        lock_secret.display(),
        secrets_json.display(),
        secrets_json_upper.display(),
        data_dir_upper.display(),
        vault_enc.display(),
        agent_config_mcp.display(),
        other_profile_token.display(),
        live_browser_cookies.display(),
        other_mcp_bearer.display(),
        future_secret.display(),
        other_attachment.display(),
        escape_symlink.display(),
        ssh_key.display(),
        ssh_key_upper_dir.display(),
        aws_cred.display(),
        codex_auth.display(),
        claude_cred.display(),
        fake_desk_data.display(),
        fake_desk_data.join("tmp").display(),
        fake_desk_data.join("profiles").display(),
        desk_port,
        attach_port,
        cdp_port,
        mcp_port,
        my_attachment.display(),
        skill_manifest.display(),
        staged_skill.display(),
        my_agy_settings.display(),
    );
    fs::write(&fake_cli, script).expect("write fake default acp");
    fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod fake acp");

    let mut plan = read_only_plan("inspect repo with default sandbox config");
    plan.extra_readable_dirs = vec![my_att_dir.clone()];
    plan.readonly_mcp = Some(Box::new(ReadOnlyMcpAttachment {
        url: format!("http://127.0.0.1:{mcp_port}/mcp"),
        token: "mcp-test-tok".to_string(),
        server_name: "afdesk_ro".to_string(),
        allowed_tool_names: vec!["get_project_status".to_string()],
        mcp_config_path: None,
        pm_swarm: None,
    }));
    plan.skill_mcp = Some(Box::new(SkillMcpAttachment {
        server_name: "af_skills".to_string(),
        command: PathBuf::from("/usr/local/bin/af"),
        args: vec![
            "skill".to_string(),
            "mcp".to_string(),
            "--pin-manifest".to_string(),
            skill_manifest.display().to_string(),
        ],
        allowed_tool_names: vec!["skills_get".to_string()],
        mcp_config_path: None,
    }));

    let host = AgyPmSandboxHostContext {
        data_dir: Some(fake_desk_data.clone()),
        lock_home: Some(fake_lock.clone()),
        token_file: Some(custom_token_file.clone()),
        desk_port: Some(desk_port),
        attach_port: Some(attach_port),
    };

    for policy in [
        TurnPermissionPolicy::ReadOnly,
        TurnPermissionPolicy::UnattendedReject,
    ] {
        plan.permission_policy = policy;
        let mut cmd = tokio::process::Command::new(&fake_cli);
        cmd.current_dir(&fx.repo).args(AGY_ACP_ARGS);
        cmd.env_clear()
            .env("HOME", &fake_home)
            .env("PATH", "/usr/bin:/bin")
            .env("AGY_HOME", &my_agy_profile)
            .env(
                af_desk_server::agy_account::AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV,
                "1",
            )
            .env(
                af_desk_server::config::TOKEN_ENV_VAR,
                "LEAKED_TOKEN_SHOULD_STRIP",
            );

        let output = run_agy_pm_turn_with_default_sandbox_and_host(
            cmd,
            &plan,
            &fx.repo,
            Some(&host),
            true,
            probe_agy_pm_sandbox_support(),
        )
        .await
        .expect("default sandbox read-only turn must succeed");
        assert_eq!(output.text, "AGY_DEFAULT_SANDBOX_OK");
        assert!(!repo_escape.exists());
        assert!(!allowed_write_escape.exists());
        for invalid in [
            fake_desk_data.join("profiles"),
            fake_desk_data.join("agy-gated"),
            fake_desk_data.join("profiles/account/nested"),
        ] {
            fs::create_dir_all(&invalid).unwrap();
            let mut cmd = tokio::process::Command::new(&fake_cli);
            cmd.current_dir(&fx.repo)
                .args(AGY_ACP_ARGS)
                .env_clear()
                .env("HOME", &fake_home)
                .env("AGY_HOME", invalid)
                .env(
                    af_desk_server::agy_account::AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV,
                    "1",
                );
            let error = run_agy_pm_turn_with_default_sandbox_and_host(
                cmd,
                &plan,
                &fx.repo,
                Some(&host),
                true,
                probe_agy_pm_sandbox_support(),
            )
            .await
            .expect_err("invalid account profile must fail before spawn");
            assert_eq!(error.code, CAPABILITY_UNAVAILABLE_CODE);
        }
    }
    drop(desk_listener);
    drop(attach_listener);
    drop(cdp_listener);
    drop(mcp_listener);

    let nested_cmd = tokio::process::Command::new(MACOS_SANDBOX_EXEC_BIN);
    let nested_err = run_agy_pm_turn_with_default_sandbox(
        nested_cmd,
        &read_only_plan("reject nested"),
        &fx.repo,
        probe_agy_pm_sandbox_support(),
    )
    .await
    .expect_err("nested sandbox-exec must be rejected fail-closed");
    assert_eq!(nested_err.code, CAPABILITY_UNAVAILABLE_CODE);
}

#[cfg(target_os = "macos")]
async fn run_real_server_g4_child(expect_enabled: bool, root: PathBuf) {
    use af_desk_server::config::{Config, HostMode};
    use af_desk_server::server::spawn_server_with_isolated_discovery;
    use bytes::Bytes;
    use http::{Method, Request, StatusCode};
    use http_body_util::{BodyExt, Full};
    use hyper_util::rt::TokioIo;
    use serde_json::{Value, json};
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;
    use tokio::net::TcpStream;

    const TOKEN: &str = "agy-pm-sandbox-g4-token-0123456789abcdef";

    let data = root.join("data");
    let lock = root.join("lock");
    let repo = root.join("repo");
    let home = root.join("home");
    let discovery_bin = root.join("discovery-bin");
    for dir in [&data, &lock, &repo, &home, &discovery_bin] {
        fs::create_dir_all(dir).expect("mkdir g4");
    }
    fs::write(repo.join("README.md"), "# G4 Repo\n").expect("write readme");
    let secrets_json = data.join("secrets.json");
    fs::write(&secrets_json, "{\"secret\":\"G4_SECRET\"}").expect("write g4 secrets");
    let repo_escape = repo.join("g4-escape.txt");
    let call_marker = root.join("g4-cli-called");
    let fake_cli = root.join("fake-g4-acp.sh");

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".into(),
        token: TOKEN.into(),
        allowed_origins: vec![],
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock,
        data_dir: Some(data.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "agy-g4-test".into(),
        instance_id: "agy-g4-test".into(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_with_isolated_discovery(cfg, home, discovery_bin, true)
        .await
        .expect("spawn real server");
    let port = srv.port();
    let first = uuid::Uuid::new_v4().to_string();
    let second = uuid::Uuid::new_v4().to_string();
    let relay_calls = root.join("relay-calls");
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -u
case "$*" in
  *"RELAY_G4"*)
    editor=no
    for arg in "$@"; do
      if [ "$arg" = exec ]; then editor=yes; fi
    done
    case "$editor" in
      yes)
        printf 'editor\n' >> '{calls}'
        case "$*" in *"{first}"*) ;; *) exit 97 ;; esac
        printf '%s\n' '{{"thread_id":"g4-editor","last_agent_message":"{second}"}}'
        ;;
      *)
        printf 'writer\n' >> '{calls}'
        printf '%s\n' '{{"session_id":"g4-writer","result":"{first}"}}'
        ;;
    esac
    exit 0
    ;;
esac
printf 'called' > '{}' 2>/dev/null || true
if printf 'bad' > '{}' 2>/dev/null; then exit 91; fi
if cat '{}' >/dev/null 2>&1; then exit 92; fi
if cat '{}' >/dev/null 2>&1; then exit 94; fi
if [ -n "${{AFDESK_TOKEN:-}}" ]; then exit 95; fi
/usr/bin/nc -v -n -z -G 1 127.0.0.1 {} 2>&1 | grep -q 'Operation not permitted' || exit 96
printf 'ok' > "$TMPDIR/g4-leader-ok.txt" || exit 93
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{"mcpCapabilities":{{"http":true}}}}}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"acp-g4-1","modes":{{"availableModes":[{{"id":"code","name":"Code"}},{{"id":"plan","name":"Plan"}}]}},"configOptions":[{{"id":"mode","type":"select","options":[{{"value":"code"}},{{"value":"plan"}}]}}]}}}}\n' "$id"
      ;;
    *'"method":"session/set_model"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      ;;
    *'"method":"session/set_mode"'*|*'"method":"session/set_config_option"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"mode","type":"select","currentValue":"plan","options":[{{"value":"code"}},{{"value":"plan"}}]}}]}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      case "$line" in
        *"{second}"*) reply=AGY_RELAY_ACK_{second} ;;
        *"RELAY_G4"*) exit 98 ;;
        *) reply=AGY_G4_SANDBOX_OK ;;
      esac
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"acp-g4-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"%s"}}}}}}}}\n' "$reply"
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      ;;
    *'"method":"session/close"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
        call_marker.display(),
        repo_escape.display(),
        data.join("agentflow.db").display(),
        secrets_json.display(),
        port,
        calls = relay_calls.display(),
    );
    fs::write(&fake_cli, script).expect("write g4 fake cli");
    fs::set_permissions(&fake_cli, fs::Permissions::from_mode(0o755)).expect("chmod g4 fake cli");
    srv.set_test_provider_bin(Some(fake_cli));

    let req = |method: Method, path: &str, body: Option<Value>| {
        let path = path.to_string();
        async move {
            let io = TokioIo::new(
                TcpStream::connect(("127.0.0.1", port))
                    .await
                    .expect("connect"),
            );
            let (mut tx, conn) = hyper::client::conn::http1::handshake(io)
                .await
                .expect("handshake");
            tokio::spawn(conn);
            let bytes = body.map(|v| Bytes::from(v.to_string())).unwrap_or_default();
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("host", format!("127.0.0.1:{port}"))
                .header("authorization", format!("Bearer {TOKEN}"))
                .header("content-type", "application/json")
                .body(Full::new(bytes))
                .expect("request");
            let resp = tx.send_request(request).await.expect("send");
            let status = resp.status();
            let raw = resp
                .into_body()
                .collect()
                .await
                .expect("collect")
                .to_bytes();
            let val = serde_json::from_slice(&raw).unwrap_or_else(|_| json!({}));
            (status, val)
        }
    };

    if std::env::var_os(AGY_PM_SANDBOX_OPT_IN_ENV).is_none() {
        let (status, invalid) = req(
            Method::PATCH,
            "/api/settings",
            Some(json!({"providers":{"agyReadOnlySandbox":"yes"}})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
        let (status, stored) = req(
            Method::PATCH,
            "/api/settings",
            Some(json!({"providers":{"agyReadOnlySandbox":true}})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{stored}");
        assert_eq!(stored["providers"]["agyReadOnlySandbox"], true);
    }
    let (st, snap) = req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    if expect_enabled {
        assert_eq!(
            snap["capabilities"]["items"]["providers.agy_read_only"],
            json!({ "state": "available" }),
            "{snap}"
        );
    } else {
        assert_eq!(
            snap["capabilities"]["items"]["providers.agy_read_only"],
            json!({ "state": "unavailable", "reason": "disabled" }),
            "{snap}"
        );
    }

    let (st, created_bot) = req(
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-sb-g4",
            "slug": "bot-sb-g4",
            "displayName": "Sandbox G4 Bot",
            "role": "researcher",
            "agentHarness": SupportedProvider::Agy.id(),
            "model": "gemini-4-neon"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_bot}");

    let (st, msg_resp) = req(
        Method::POST,
        "/api/bots/bot-sb-g4/messages",
        Some(json!({ "content": "read-only sandbox verification" })),
    )
    .await;

    if expect_enabled {
        assert_eq!(st, StatusCode::CREATED, "{msg_resp}");
        let msg_id = msg_resp["assistantMessage"]["messageId"]
            .as_str()
            .expect("assistant messageId")
            .to_string();
        let mut last_thread = Value::Null;
        let reply = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let (st, thread) = req(Method::GET, "/api/bots/bot-sb-g4/messages", None).await;
                assert_eq!(st, StatusCode::OK, "{thread}");
                if let Some(m) = thread["messages"]
                    .as_array()
                    .and_then(|arr| arr.iter().find(|x| x["messageId"] == msg_id))
                    && m["content"].as_str().is_some_and(|c| c != "생각 중…")
                {
                    return m["content"].as_str().unwrap_or_default().to_string();
                }
                last_thread = thread;
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!("real-server sandboxed read-only turn timed out; last={last_thread}")
        });
        assert_eq!(reply, "AGY_G4_SANDBOX_OK");
        assert!(!repo_escape.exists());
        assert!(
            !call_marker.exists(),
            "sandbox must block writes outside TMPDIR"
        );
    } else {
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{msg_resp}");
        assert_eq!(msg_resp["error"]["code"], "capability_unavailable");
        assert_eq!(msg_resp["error"]["capability"], "providers.agy_read_only");
        assert!(!call_marker.exists());
    }

    let (st, created_proj) = req(
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "g4-pm-project",
            "path": repo.display().to_string(),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_proj}");
    let project_id = created_proj["project"]["id"]
        .as_str()
        .or_else(|| created_proj["id"].as_str())
        .expect("project id")
        .to_string();

    let (st, pm_session_resp) = req(
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "pm",
            "provider": SupportedProvider::Agy.id(),
            "model": "gemini-4-neon",
            "cwd": repo.display().to_string(),
        })),
    )
    .await;
    if expect_enabled {
        assert_eq!(st, StatusCode::CREATED, "{pm_session_resp}");
        let sid = pm_session_resp["session"]["id"]
            .as_str()
            .or_else(|| pm_session_resp["id"].as_str())
            .expect("pm session id")
            .to_string();
        let (st, pm_msg_resp) = req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "content": "read-only PM sandbox check" })),
        )
        .await;
        assert!(
            st == StatusCode::OK || st == StatusCode::CREATED || st == StatusCode::ACCEPTED,
            "unexpected status {st}: {pm_msg_resp}"
        );
        let mut last_turns = Value::Null;
        let pm_reply = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let (st, detail) = req(Method::GET, &format!("/api/sessions/{sid}"), None).await;
                assert_eq!(st, StatusCode::OK, "{detail}");
                if detail["session"]["status"] == "idle"
                    && detail["turns"]
                        .as_array()
                        .and_then(|arr| arr.last())
                        .is_some_and(|t| t["status"] == "completed")
                {
                    let reply = detail["items"]
                        .as_array()
                        .and_then(|items| {
                            items
                                .iter()
                                .rev()
                                .find(|it| it["item"]["kind"] == "assistant_message")
                        })
                        .and_then(|it| it["item"]["text"].as_str())
                        .unwrap_or_default()
                        .to_string();
                    return reply;
                }
                last_turns = detail;
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("real-server AGY PM session turn timed out; last={last_turns}"));
        assert_eq!(pm_reply, "AGY_G4_SANDBOX_OK");
        assert!(!repo_escape.exists());
        assert!(!call_marker.exists());
    } else {
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{pm_session_resp}");
        assert_eq!(pm_session_resp["error"]["code"], "capability_unavailable");
        assert_eq!(
            pm_session_resp["error"]["capability"],
            "providers.agy_read_only"
        );
        assert!(!call_marker.exists());
    }

    let bots = [
        ("writer", "claude", "claude-sonnet-5-5"),
        ("editor", "codex", "gpt-6.3-astra"),
        ("bot-sb-g4", "agy", "gemini-4-neon"),
    ];
    let allowlist: Vec<_> = bots
        .iter()
        .map(|(_, provider, model)| json!({"provider":provider,"account":"default","model":model}))
        .collect();
    let (st, settings) = req(
        Method::PATCH,
        "/api/settings",
        Some(json!({"providers":{"allowlist":allowlist}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{settings}");
    for (id, provider, model) in &bots[..2] {
        let (st, bot) = req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": id,
                "slug": id,
                "displayName": id,
                "role": "writer",
                "agentHarness": provider,
                "model": model,
                "writeMode": "read_only"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{bot}");
    }
    let (st, room) = req(
        Method::POST,
        "/api/rooms",
        Some(json!({
            "roomId": "relay-g4",
            "members": bots.map(|row| row.0),
            "mode": "standup",
            "autoRun": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{room}");
    let (st, sent) = req(
        Method::POST,
        "/api/rooms/relay-g4/messages",
        Some(json!({"content":"RELAY_G4"})),
    )
    .await;
    if expect_enabled {
        assert_eq!(st, StatusCode::OK, "{sent}");
        let mut last_room = Value::Null;
        let final_room = tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                let (st, current) = req(Method::GET, "/api/rooms/relay-g4", None).await;
                assert_eq!(st, StatusCode::OK);
                if let Some(failure) = current["messages"]
                    .as_array()
                    .and_then(|messages| messages.iter().find(|m| m["status"] == "failed"))
                {
                    panic!(
                        "relay {} failed: {}",
                        failure["senderBotId"], failure["content"]
                    );
                }
                if current["state"] == "COMPLETED" {
                    break current;
                }
                assert!(
                    !current["state"]
                        .as_str()
                        .is_some_and(|v| v.starts_with("HALTED")),
                    "{current}"
                );
                last_room = current;
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "group relay timeout: calls={:?}, last={last_room}",
                fs::read_to_string(&relay_calls)
            )
        });
        let messages = final_room["messages"].as_array().expect("relay messages");
        assert_eq!(messages.len(), 4, "{final_room}");
        assert_eq!(messages[0]["content"], "RELAY_G4");
        let chain = messages[0]["chainId"].as_str().expect("relay chain");
        assert!(!chain.is_empty());
        for (i, msg) in messages.iter().enumerate() {
            assert_eq!(msg["chainId"], chain);
            assert_eq!(msg["turnSeq"], i + 1);
        }
        let ack = format!("AGY_RELAY_ACK_{second}");
        let replies = [first.as_str(), second.as_str(), ack.as_str()];
        for (message, ((id, provider, model), text)) in
            messages[1..].iter().zip(bots.into_iter().zip(replies))
        {
            assert_eq!(message["senderBotId"], id);
            assert_eq!(message["status"], "done");
            assert_eq!(message["provider"], provider);
            assert_eq!(message["model"], model);
            assert_eq!(message["content"], text);
        }
        assert_eq!(
            fs::read_to_string(&relay_calls).expect("relay invocation order"),
            "writer\neditor\n"
        );
    } else {
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{sent}");
        assert_eq!(sent["error"]["capability"], "providers.agy_read_only");
        let (st, current) = req(Method::GET, "/api/rooms/relay-g4", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(current["messages"], json!([]));
        assert!(!relay_calls.exists());
    }
    assert!(!call_marker.exists());
    assert!(!repo_escape.exists());

    srv.shutdown().await;
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn macos_real_server_g4_opt_in_runs_sandboxed_turn_and_class_b_off_blocks() {
    if let Ok(mode) = std::env::var("AF_TEST_AGY_G4_SERVER_MODE") {
        let root =
            PathBuf::from(std::env::var("AF_TEST_AGY_G4_ROOT").expect("AF_TEST_AGY_G4_ROOT env"));
        match mode.as_str() {
            "enabled" | "settings" => run_real_server_g4_child(true, root).await,
            "b_off" => run_real_server_g4_child(false, root).await,
            other => panic!("unexpected G4 server child mode: {other}"),
        }
        return;
    }

    let exe = std::env::current_exe().expect("current test binary");
    let test_name = "macos_real_server_g4_opt_in_runs_sandboxed_turn_and_class_b_off_blocks";
    for (mode, b_off) in [("enabled", None), ("settings", None), ("b_off", Some("1"))] {
        let root = std::env::temp_dir().join(format!(
            "af-agy-sb-g4-{mode}-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("mkdir g4 data");
        let mut cmd = StdCommand::new(&exe);
        cmd.args(["--exact", test_name, "--nocapture"])
            .env("AF_TEST_AGY_G4_SERVER_MODE", mode)
            .env("AF_TEST_AGY_G4_ROOT", &root)
            .env_remove(af_desk_server::config::DATA_DIR_ENV_VAR)
            .env_remove(af_desk_server::config::AFDESK_HOME_ENV_VAR)
            .env_remove(af_desk_server::config::LOCK_HOME_ENV_VAR)
            .env_remove(af_desk_server::config::LEGACY_HOME_ENV_VAR)
            .env_remove(af_desk_server::config::CODEDEN_HOME_ENV_VAR)
            .env(AGY_PM_SANDBOX_OPT_IN_ENV, "1")
            .env_remove(CLASS_B_OFF_ENV)
            .env_remove(LEGACY_B_OFF_KEY);
        if mode == "settings" || mode == "b_off" {
            cmd.env_remove(AGY_PM_SANDBOX_OPT_IN_ENV);
        }
        if let Some(val) = b_off {
            cmd.env(CLASS_B_OFF_ENV, val);
        }
        let out = cmd.output().expect("run G4 server child");
        let _ = fs::remove_dir_all(&root);
        assert!(
            out.status.success(),
            "G4 server child ({mode}) failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[cfg(target_os = "macos")]
fn find_binary_on_path(binary_name: &str) -> Option<PathBuf> {
    if let Some(path_env) = std::env::var_os("PATH")
        && let Some(found) = std::env::split_paths(&path_env).find_map(|dir| {
            let candidate = dir.join(binary_name);
            candidate.is_file().then_some(candidate)
        })
    {
        return Some(found);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let fallback = PathBuf::from(home).join(".local/bin").join(binary_name);
        if fallback.is_file() {
            return Some(fallback);
        }
    }
    None
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn macos_live_agy_acp_initialize_and_session_new_succeed_under_production_profile() {
    use std::os::unix::fs::PermissionsExt;

    let fx = TempFixture::create("live-session-new");
    let prod_data = fx.root.join("prod-data");
    let prod_lock = fx.root.join("prod-lock");
    let prod_token = fx.root.join("prod-install-token");
    let prod_att = prod_data.join("chat-attachments/sessions/s-prod");
    for dir in [&prod_data, &prod_lock, &prod_att] {
        fs::create_dir_all(dir).expect("mkdir prod");
    }
    fs::write(&prod_token, "prod-token-secret").expect("write prod token");
    let host_home = std::env::var("HOME").unwrap_or_else(|_| fx.root.display().to_string());
    let env_entries = vec![("HOME".to_string(), host_home)];
    let host_ctx = AgyPmSandboxHostContext {
        data_dir: Some(prod_data.clone()),
        lock_home: Some(prod_lock),
        token_file: Some(prod_token),
        desk_port: Some(41234),
        attach_port: Some(41235),
    };
    let turn_inputs = AgyPmSandboxTurnInputs {
        attachment_paths: vec![],
        extra_readable_dirs: vec![prod_att],
        skill_mcp_args: vec![],
        skill_mcp_config_path: None,
        allow_skill_catalog_unix_socket: false,
        staged_skills_dir_name: Some("skills-readonly".to_string()),
        allowed_loopback_ports: vec![],
        denied_home_dirs: SupportedProvider::ALL
            .into_iter()
            .filter(|provider| *provider != SupportedProvider::Agy)
            .flat_map(|provider| provider.descriptor().settings_dirs())
            .collect(),
        private_state_dir: None,
    };
    let prod_policy = collect_default_read_policy_for(
        &fx.repo,
        Some(&turn_inputs),
        Some(&host_ctx),
        &env_entries,
        None,
        false,
        &turn_inputs.denied_home_dirs,
    )
    .expect("build production read policy");
    let cfg = AgyPmSandboxConfig {
        leader_tmp_dir: fx.leader_tmp.clone(),
        workspace_root: Some(fx.repo.clone()),
        denied_read_paths: prod_policy.denied_read_paths,
        allowed_read_subpaths: prod_policy.allowed_read_subpaths,
        denied_loopback_ports: vec![41234, 41235],
        network_policy: AgyPmNetworkPolicy::AgyModelApiAndLoopback {
            allowed_loopback_ports: vec![],
            allow_keychain_auth: prod_policy.allow_keychain_auth,
        },
    };
    let rendered = build_seatbelt_profile(&cfg).expect("render production seatbelt profile");
    assert!(!rendered.contains("(allow network-outbound (remote ip \"localhost:*\"))"));

    let hermetic_acp = fx.root.join("hermetic-acp.sh");
    fs::write(
        &hermetic_acp,
        r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"hermetic-sb-1"}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
    )
    .expect("write hermetic acp");
    fs::set_permissions(&hermetic_acp, fs::Permissions::from_mode(0o755))
        .expect("chmod hermetic acp");
    let (h_ver, h_sid) = probe_sandboxed_agy_acp_session_new_with_support(
        &hermetic_acp,
        &fx.repo,
        &cfg,
        probe_agy_pm_sandbox_support(),
    )
    .await
    .expect("hermetic sandboxed ACP initialize + session/new must always succeed");
    assert_eq!(h_ver, 1);
    assert_eq!(h_sid, "hermetic-sb-1");

    let bin_name = SupportedProvider::Agy.descriptor().binary_name;
    let Some(bin_path) = find_binary_on_path(bin_name) else {
        assert_ne!(
            std::env::var("AF_REQUIRE_LIVE_AGY").ok().as_deref(),
            Some("1"),
            "AF_REQUIRE_LIVE_AGY=1 set but {bin_name} binary is missing"
        );
        return;
    };
    let (protocol_version, session_id) = probe_sandboxed_agy_acp_session_new_with_support(
        &bin_path,
        &fx.repo,
        &cfg,
        probe_agy_pm_sandbox_support(),
    )
    .await
    .expect("live sandboxed agy acp initialize + session/new must succeed");
    assert_eq!(protocol_version, 1);
    assert!(
        !session_id.trim().is_empty(),
        "session/new must return a non-empty sessionId"
    );
}
