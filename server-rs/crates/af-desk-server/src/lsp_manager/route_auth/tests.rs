use std::fs;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use http::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::install::{
    ApprovalOrigin, InstallApprovalRequest, InstallLifecycleState, InstallPreviewInput,
    InstallSourceSpec, LspLanguage, StrictOfflineRejectSource, verify_managed_binary_integrity,
};
use super::jsonrpc::ReadQueryKind;
use super::path_guard::CanonicalWorktreeRoot;
use super::process::SystemRssSampler;
use super::routes::{LspRouteContext, try_handle_lsp};
use super::test_support::{
    LocalFakeArtifactSource, TempTestDir, config_with_fake_rust, owner_binding, sha256_hex_bytes,
};
use super::{LspManager, LspReadRequest};
use crate::config::HostMode;

#[tokio::test]
async fn routes_block_mobile_readonly_boot_hold_estop_and_non_lsp_prefix() {
    let tmp = TempTestDir::new("routes-auth");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let db = Arc::new(DeskDb::open(&data_dir.join("desk.sqlite"), None).expect("open test db"));
    let wt = tmp.create_worktree("wt-a", &[("src/lib.rs", "fn a() {}\n")]);
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");

    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        Some(Arc::clone(&db)),
    );

    assert!(
        try_handle_lsp(
            &Method::GET,
            "/api/lsp-other",
            &LspRouteContext {
                manager: &manager,
                host_mode: HostMode::Normal,
                ingress_mode: &crate::auth::IngressMode::Local,
                actor: "mobile:readonly",
                body: &[],
                csp_host: None,
                skip_csp: true,
            },
        )
        .await
        .is_none()
    );

    let mobile_resp = try_handle_lsp(
        &Method::GET,
        "/api/lsp/status",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: "mobile:readonly",
            body: &[],
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("route matches");
    assert_eq!(mobile_resp.status(), StatusCode::FORBIDDEN);

    let query_body = serde_json::to_vec(&json!({
        "language": "rust",
        "worktreeRoot": wt.display().to_string(),
        "operation": "definition",
        "path": "src/lib.rs",
        "line": 0,
        "character": 0
    }))
    .unwrap();

    let hold_resp = try_handle_lsp(
        &Method::POST,
        "/api/lsp/query",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::BootHold,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: "desktop_owner:local-human",
            body: &query_body,
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("route matches");
    assert_eq!(hold_resp.status(), StatusCode::CONFLICT);

    let ok_resp = try_handle_lsp(
        &Method::POST,
        "/api/lsp/query",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: "desktop_owner:local-human",
            body: &query_body,
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("route matches");
    assert_eq!(ok_resp.status(), StatusCode::OK);
    assert_eq!(manager.status().await.active_instances, 1);

    db.set_estop(true).expect("enable estop");
    let estop_resp = try_handle_lsp(
        &Method::POST,
        "/api/lsp/query",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: "desktop_owner:local-human",
            body: &query_body,
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("route matches");
    assert_eq!(estop_resp.status(), StatusCode::FORBIDDEN);
    let estop_body: Value = serde_json::from_slice(
        &http_body_util::BodyExt::collect(estop_resp.into_body())
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    assert_eq!(estop_body["error"]["code"], "estop_active");
    assert_eq!(manager.status().await.active_instances, 0);

    let auth_cfg = crate::auth::AuthConfig::new("tok".to_string(), 0, &[]);
    let cds_req = http::Request::builder()
        .method(Method::GET)
        .uri("/api/lsp/status")
        .header(http::header::HOST, "desk.example.ts.net")
        .header(http::header::AUTHORIZATION, "Bearer cds_testtoken")
        .body(())
        .unwrap();
    let (parts, _) = cds_req.into_parts();
    let ingress = crate::auth::IngressMode::TailscaleServe {
        host: "desk.example.ts.net".to_string(),
    };
    let decision = crate::auth::authorize_request_with_verifiers_and_mode(
        &parts,
        std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
        &auth_cfg,
        false,
        crate::auth::AuthVerifiers {
            cds_bearer: Some(&|_token, _host| Some("mobile:readonly".to_string())),
            ..crate::auth::AuthVerifiers::default()
        },
        &ingress,
    );
    match decision {
        crate::auth::AuthDecision::Respond(resp) => {
            assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        }
        crate::auth::AuthDecision::Allow { .. } | crate::auth::AuthDecision::ProxyOnly { .. } => {
            panic!("expected mobile:readonly /api/lsp reject")
        }
    }

    let ok_status = try_handle_lsp(
        &Method::GET,
        "/api/lsp/status",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: "desktop_owner:local-human",
            body: &[],
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(ok_status.status(), StatusCode::OK);
    let body_bytes = http_body_util::BodyExt::collect(ok_status.into_body())
        .await
        .unwrap()
        .to_bytes();
    let parsed: Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(parsed["afWorkerConnected"], Value::Bool(false));

    manager.shutdown().await;
}

#[tokio::test]
async fn negative_rejection_codes_ssh_attach_and_binary_tamper_guards() {
    let tmp = TempTestDir::new("neg-codes");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let outside = tmp.path().join("outside.rs");
    fs::write(&outside, "secret").unwrap();
    let wt = tmp.create_worktree(
        "wt-a",
        &[("src/lib.rs", "fn a() {}\n"), (".git/config", "[core]\n")],
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, wt.join("src/esc.rs")).unwrap();
        let alias_dir = tmp.path().join("wt-alias");
        std::os::unix::fs::symlink(&wt, &alias_dir).unwrap();
        let root_check = CanonicalWorktreeRoot::parse(&wt.display().to_string()).unwrap();
        let non_canon_symlink = alias_dir.join("src/esc.rs");
        assert_eq!(
            root_check
                .resolve_document(&non_canon_symlink.display().to_string())
                .unwrap_err()
                .code,
            "symlink_escape_blocked"
        );
    }

    assert!(crate::auth::is_ssh_attach_denied_path(
        &Method::GET,
        "/api/lsp/status"
    ));
    assert!(crate::auth::is_ssh_attach_denied_path(
        &Method::POST,
        "/api/lsp/query"
    ));

    assert_eq!(
        LspLanguage::parse("cobol").unwrap_err().code,
        "unsupported_language"
    );
    assert_eq!(
        CanonicalWorktreeRoot::parse("relative/path")
            .unwrap_err()
            .code,
        "invalid_worktree_root"
    );
    let root = CanonicalWorktreeRoot::parse(&wt.display().to_string()).unwrap();
    assert_eq!(
        root.resolve_document("").unwrap_err().code,
        "invalid_document_path"
    );
    assert_eq!(
        root.resolve_document("../outside.rs").unwrap_err().code,
        "path_traversal_blocked"
    );
    assert_eq!(
        root.resolve_document(&outside.display().to_string())
            .unwrap_err()
            .code,
        "path_escape_blocked"
    );
    assert_eq!(
        root.resolve_document(".git/config").unwrap_err().code,
        "protected_path_blocked"
    );
    assert_eq!(
        root.resolve_document("src/missing.rs").unwrap_err().code,
        "document_not_found"
    );
    #[cfg(unix)]
    assert_eq!(
        root.resolve_document("src/esc.rs").unwrap_err().code,
        "symlink_escape_blocked"
    );

    let fake_bytes = b"#!/bin/sh\nexit 0\n".to_vec();
    let valid_sha = sha256_hex_bytes(&fake_bytes);
    let slow_src = Arc::new(LocalFakeArtifactSource::new(
        fake_bytes.clone(),
        2,
        Duration::from_millis(20),
    ));
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");
    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir.clone(),
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        Arc::new(SystemRssSampler),
        slow_src,
        rx,
        None,
    );
    let binding = owner_binding(&manager);

    let ssh_resp = try_handle_lsp(
        &Method::GET,
        "/api/lsp/status",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::SshAttach { attach_port: 49152 },
            actor: "ssh_attach:sess-1",
            body: &[],
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(ssh_resp.status(), StatusCode::FORBIDDEN);
    let ssh_body: Value = serde_json::from_slice(
        &http_body_util::BodyExt::collect(ssh_resp.into_body())
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    assert_eq!(ssh_body["error"]["code"], "lsp_owner_required");

    let tailscale_resp = try_handle_lsp(
        &Method::GET,
        "/api/lsp/status",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::TailscaleServe {
                host: "desk.ts.net".to_string(),
            },
            actor: "desktop_owner:local-human",
            body: &[],
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(tailscale_resp.status(), StatusCode::FORBIDDEN);

    let defer_preview = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-01-01".to_string(),
                source: InstallSourceSpec {
                    official_provider: "github.com/rust-lang/rust-analyzer".to_string(),
                    https_url:
                        "https://github.com/rust-lang/rust-analyzer/releases/download/2026-01-01/rust-analyzer"
                            .to_string(),
                    sha256: valid_sha.clone(),
                    size_bytes: fake_bytes.len() as u64,
                },
            },
        )
        .expect("preview for defer binding check");
    let mut wrong_host_binding = binding.clone();
    wrong_host_binding.host = "other-host".to_string();
    assert_eq!(
        manager
            .installs()
            .defer_install(&wrong_host_binding, &defer_preview.approval_id)
            .expect_err("defer with mismatched host binding must fail")
            .code,
        "install_binding_mismatch"
    );
    assert_eq!(
        manager
            .installs()
            .continue_without_lsp(
                &wrong_host_binding,
                Some(&defer_preview.approval_id),
                Some(LspLanguage::Rust),
            )
            .expect_err("continue_without_lsp with mismatched host binding must fail")
            .code,
        "install_binding_mismatch"
    );
    assert!(
        manager
            .installs()
            .peek_pending_intent(&defer_preview.approval_id)
            .is_some(),
        "rejected continue_without_lsp must not cancel pending intent"
    );
    let _ = manager
        .installs()
        .cancel_install(&defer_preview.approval_id);

    let install_preview = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-01-02".to_string(),
                source: InstallSourceSpec {
                    official_provider: "github.com/rust-lang/rust-analyzer".to_string(),
                    https_url:
                        "https://github.com/rust-lang/rust-analyzer/releases/download/2026-01-02/rust-analyzer"
                            .to_string(),
                    sha256: valid_sha.clone(),
                    size_bytes: fake_bytes.len() as u64,
                },
            },
        )
        .expect("preview for installed state preservation check");
    manager
        .installs()
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: install_preview.approval_id.clone(),
                intent_hash: install_preview.intent_hash.clone(),
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect("verified install succeeds");
    assert_eq!(
        manager.installs().state_for(LspLanguage::Rust),
        InstallLifecycleState::Installed
    );
    let preserved_state = manager
        .installs()
        .continue_without_lsp(
            &binding,
            Some("lsp-apr-stale-after-install"),
            Some(LspLanguage::Rust),
        )
        .expect("continue_without_lsp after installed must preserve state");
    assert_eq!(preserved_state, InstallLifecycleState::Installed);
    let upgrade_preview = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-01-03".to_string(),
                source: InstallSourceSpec {
                    official_provider: "github.com/rust-lang/rust-analyzer".to_string(),
                    https_url:
                        "https://github.com/rust-lang/rust-analyzer/releases/download/2026-01-03/rust-analyzer"
                            .to_string(),
                    sha256: valid_sha.clone(),
                    size_bytes: fake_bytes.len() as u64,
                },
            },
        )
        .expect("preview upgrade while already installed");
    let preserved_after_upgrade_dismiss = manager
        .installs()
        .continue_without_lsp(
            &binding,
            Some(&upgrade_preview.approval_id),
            Some(LspLanguage::Rust),
        )
        .expect("dismissing upgrade preview must preserve Installed state");
    assert_eq!(
        preserved_after_upgrade_dismiss,
        InstallLifecycleState::Installed
    );
    assert_eq!(
        manager.installs().state_for(LspLanguage::Rust),
        InstallLifecycleState::Installed
    );

    let bad_json_resp = try_handle_lsp(
        &Method::POST,
        "/api/lsp/query",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: "desktop_owner:local-human",
            body: b"{not-json",
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(bad_json_resp.status(), StatusCode::BAD_REQUEST);
    let bad_json_body: Value = serde_json::from_slice(
        &http_body_util::BodyExt::collect(bad_json_resp.into_body())
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    assert_eq!(bad_json_body["error"]["code"], "invalid_lsp_request");

    let missing_path_err = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: None,
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(5_000),
        })
        .await
        .unwrap_err();
    assert_eq!(missing_path_err.code, "missing_document_path");

    assert_eq!(
        manager
            .installs()
            .cancel_install("lsp-apr-missing")
            .unwrap_err()
            .code,
        "install_intent_not_found"
    );

    let bad_prop = manager.installs().preview_install(
        &binding,
        InstallPreviewInput {
            language: LspLanguage::Rust,
            version: "".to_string(),
            source: InstallSourceSpec {
                official_provider: "rust-lang".to_string(),
                https_url:
                    "https://github.com/rust-lang/rust-analyzer/releases/download/v1/rust-analyzer"
                        .to_string(),
                sha256: valid_sha.clone(),
                size_bytes: fake_bytes.len() as u64,
            },
        },
    );
    assert_eq!(bad_prop.unwrap_err().code, "invalid_install_proposal");

    let valid_source = InstallSourceSpec {
        official_provider: "rust-lang/rust-analyzer".to_string(),
        https_url:
            "https://github.com/rust-lang/rust-analyzer/releases/download/2026-03-01/rust-analyzer"
                .to_string(),
        sha256: valid_sha.clone(),
        size_bytes: fake_bytes.len() as u64,
    };
    let p_mismatch = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".to_string(),
                source: valid_source.clone(),
            },
        )
        .unwrap();
    assert_eq!(
        manager
            .installs()
            .approve_and_install(
                &binding,
                InstallApprovalRequest {
                    approval_id: p_mismatch.approval_id.clone(),
                    intent_hash: "wrong-hash".to_string(),
                    origin: ApprovalOrigin::Owner,
                },
            )
            .await
            .unwrap_err()
            .code,
        "install_intent_hash_mismatch"
    );

    let mut wrong_size_source = valid_source.clone();
    wrong_size_source.size_bytes = fake_bytes.len() as u64 + 10;
    let p_size = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".to_string(),
                source: wrong_size_source,
            },
        )
        .unwrap();
    assert_eq!(
        manager
            .installs()
            .approve_and_install(
                &binding,
                InstallApprovalRequest {
                    approval_id: p_size.approval_id,
                    intent_hash: p_size.intent_hash,
                    origin: ApprovalOrigin::Owner,
                },
            )
            .await
            .unwrap_err()
            .code,
        "artifact_size_mismatch"
    );

    let p_a = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".to_string(),
                source: valid_source.clone(),
            },
        )
        .unwrap();
    let p_b = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".to_string(),
                source: valid_source.clone(),
            },
        )
        .unwrap();
    let inst_clone = Arc::clone(manager.installs());
    let binding_clone = binding.clone();
    let first_task = tokio::spawn(async move {
        inst_clone
            .approve_and_install(
                &binding_clone,
                InstallApprovalRequest {
                    approval_id: p_a.approval_id,
                    intent_hash: p_a.intent_hash,
                    origin: ApprovalOrigin::Owner,
                },
            )
            .await
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    let dup_err = manager
        .installs()
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: p_b.approval_id,
                intent_hash: p_b.intent_hash,
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(dup_err.code, "install_already_in_progress");

    let installed = first_task.await.unwrap().expect("first install succeeds");
    assert!(verify_managed_binary_integrity(&installed.installed_path).is_ok());

    fs::write(&installed.installed_path, b"#!/bin/sh\necho tampered\n").unwrap();
    assert_eq!(
        verify_managed_binary_integrity(&installed.installed_path)
            .unwrap_err()
            .code,
        "lsp_binary_integrity_failed"
    );

    #[cfg(unix)]
    {
        let _ = fs::remove_file(&installed.installed_path);
        std::os::unix::fs::symlink(&outside, &installed.installed_path).unwrap();
        let p_sym = manager
            .installs()
            .preview_install(
                &binding,
                InstallPreviewInput {
                    language: LspLanguage::Rust,
                    version: "2026-03-01".to_string(),
                    source: valid_source,
                },
            )
            .unwrap();
        let sym_err = manager
            .installs()
            .approve_and_install(
                &binding,
                InstallApprovalRequest {
                    approval_id: p_sym.approval_id,
                    intent_hash: p_sym.intent_hash,
                    origin: ApprovalOrigin::Owner,
                },
            )
            .await
            .unwrap_err();
        assert_eq!(sym_err.code, "symlink_target_forbidden");
    }

    manager.shutdown().await;
}
