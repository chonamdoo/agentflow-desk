use af_protocol::a2ui_express::{
    A2UI_WIRE_VERSION, A2UiActionAuthorizationRequest, A2UiActionDenyReason, A2UiActorSessionKind,
    A2UiAuthorizedActionGrant, A2UiCatalogProfile, A2UiCompileOptions, A2UiReplayMode,
    A2UiServerApprovalRecord, A2UiSurfaceIssuer, authorize_privileged_action, compile_a2ui_express,
};
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::LspError;
use super::install::{InstallLifecycleState, PendingInstallIntent, is_local_desktop_owner_actor};
use crate::auth::IngressMode;

pub const AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID: &str = "af.lsp.install_proposal";
pub const LSP_ACTION_APPROVE: &str = "lsp.install.approve";
pub const LSP_ACTION_DEFER: &str = "lsp.install.defer";
pub const LSP_ACTION_CONTINUE_WITHOUT: &str = "lsp.install.continue_without";
pub const LSP_ACTION_CANCEL: &str = "lsp.install.cancel";
pub const LSP_ACTION_REDISCOVER: &str = "lsp.rediscover";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompiledLspInstallProposalCard {
    pub template_id: String,
    pub surface_id: String,
    pub version: String,
    pub catalog_id: String,
    pub wire_messages: Vec<Value>,
}

fn quote_a2ui_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn lifecycle_label(state: InstallLifecycleState) -> &'static str {
    match state {
        InstallLifecycleState::NotInstalled => "not_installed",
        InstallLifecycleState::PendingApproval => "pending_approval",
        InstallLifecycleState::Installing => "installing",
        InstallLifecycleState::Installed => "installed",
        InstallLifecycleState::Cancelled => "cancelled",
    }
}

pub fn build_lsp_install_proposal_express_source(
    intent: &PendingInstallIntent,
    state: InstallLifecycleState,
    last_error: Option<&str>,
) -> String {
    let title = format!("Install {} ({})", intent.server_name, intent.version);
    let source_summary = format!(
        "{} | {} bytes | sha256 {}",
        intent.source.official_provider, intent.source.size_bytes, intent.source.sha256
    );
    let target_summary = format!(
        "Target: {} | Domain: {}",
        intent.target_path.display(),
        intent.required_permissions.outbound_domain
    );
    let status_summary = match last_error {
        Some(err) if !err.trim().is_empty() => {
            format!(
                "State: {} | Last error: {}",
                lifecycle_label(state),
                err.trim()
            )
        }
        _ => format!("State: {}", lifecycle_label(state)),
    };
    let mut lines = Vec::new();
    lines.push("<a2ui>".to_string());
    lines.push(format!(
        "  $/proposal/approvalId = {}",
        quote_a2ui_string(&intent.approval_id)
    ));
    lines.push(format!(
        "  $/proposal/intentHash = {}",
        quote_a2ui_string(&intent.intent_hash)
    ));
    lines.push(format!(
        "  $/proposal/language = {}",
        quote_a2ui_string(intent.language.as_str())
    ));
    lines.push(format!(
        "  $/proposal/serverName = {}",
        quote_a2ui_string(&intent.server_name)
    ));
    lines.push(format!(
        "  $/proposal/version = {}",
        quote_a2ui_string(&intent.version)
    ));
    lines.push(format!(
        "  $/proposal/state = {}",
        quote_a2ui_string(lifecycle_label(state))
    ));
    lines.push(format!(
        "  $/proposal/title = {}",
        quote_a2ui_string(&title)
    ));
    lines.push(format!(
        "  $/proposal/source = {}",
        quote_a2ui_string(&source_summary)
    ));
    lines.push(format!(
        "  $/proposal/target = {}",
        quote_a2ui_string(&target_summary)
    ));
    lines.push(format!(
        "  $/proposal/status = {}",
        quote_a2ui_string(&status_summary)
    ));
    lines.push("  root = Card(".to_string());
    lines.push("    Column([".to_string());
    lines.push("      Text($/proposal/title, \"h3\"),".to_string());
    lines.push("      Text($/proposal/source, \"caption\"),".to_string());
    lines.push("      Text($/proposal/target, \"caption\"),".to_string());
    lines.push("      Text($/proposal/status, \"caption\"),".to_string());
    lines.push("      Row([".to_string());
    lines.push(format!(
        "        Button(Text(\"Install verified binary\"), action=Event({}, {{approvalId: $/proposal/approvalId, intentHash: $/proposal/intentHash}})),",
        quote_a2ui_string(LSP_ACTION_APPROVE)
    ));
    lines.push(format!(
        "        Button(Text(\"Later\"), action=Event({}, {{approvalId: $/proposal/approvalId}})),",
        quote_a2ui_string(LSP_ACTION_DEFER)
    ));
    lines.push(format!(
        "        Button(Text(\"Continue without LSP\"), action=Event({}, {{approvalId: $/proposal/approvalId, language: $/proposal/language}})),",
        quote_a2ui_string(LSP_ACTION_CONTINUE_WITHOUT)
    ));
    lines.push(format!(
        "        Button(Text(\"Cancel\"), action=Event({}, {{approvalId: $/proposal/approvalId}})),",
        quote_a2ui_string(LSP_ACTION_CANCEL)
    ));
    lines.push(format!(
        "        Button(Text(\"Re-check host\"), action=Event({}, {{language: $/proposal/language}}))",
        quote_a2ui_string(LSP_ACTION_REDISCOVER)
    ));
    lines.push("      ])".to_string());
    lines.push("    ])".to_string());
    lines.push("  )".to_string());
    lines.push("</a2ui>".to_string());
    lines.join("\n")
}

pub fn compile_lsp_install_proposal_card(
    intent: &PendingInstallIntent,
    state: InstallLifecycleState,
    last_error: Option<&str>,
) -> Result<CompiledLspInstallProposalCard, LspError> {
    let surface_id = format!("lsp-install-proposal-{}", Uuid::new_v4());
    let mut options =
        A2UiCompileOptions::for_host_template(&surface_id, AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID)
            .map_err(|err| {
                LspError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "lsp_proposal_card_compile_failed",
                    format!("Invalid LSP proposal template options: {err}"),
                )
            })?;
    options.catalog_profile = A2UiCatalogProfile::CoreV1;

    let express_source = build_lsp_install_proposal_express_source(intent, state, last_error);
    let compiled = compile_a2ui_express(&express_source, &options).map_err(|err| {
        LspError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lsp_proposal_card_compile_failed",
            format!("Failed to compile trusted LSP install proposal card: {err}"),
        )
    })?;

    Ok(CompiledLspInstallProposalCard {
        template_id: AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID.to_string(),
        surface_id: compiled.surface_id.clone(),
        version: compiled.version.clone(),
        catalog_id: compiled.catalog_id.clone(),
        wire_messages: compiled.to_wire_json_messages(),
    })
}

pub fn classify_lsp_actor_session(actor: &str, ingress_mode: &IngressMode) -> A2UiActorSessionKind {
    if !matches!(ingress_mode, IngressMode::Local) {
        return A2UiActorSessionKind::UntrustedExternal;
    }
    if is_local_desktop_owner_actor(actor) {
        return A2UiActorSessionKind::DesktopOwner;
    }
    if actor.starts_with("ssh_attach:") {
        return A2UiActorSessionKind::SshAttach;
    }
    if actor.starts_with("mobile:readonly:") || actor == "mobile:readonly" {
        return A2UiActorSessionKind::MobileReadOnly;
    }
    if actor.starts_with("mobile:") {
        return A2UiActorSessionKind::MobileStandard;
    }
    A2UiActorSessionKind::UntrustedExternal
}

pub fn server_approval_record_from_intent(
    intent: &PendingInstallIntent,
    action_name: &str,
) -> A2UiServerApprovalRecord {
    A2UiServerApprovalRecord {
        approval_id: intent.approval_id.clone(),
        owner_id: intent.owner.clone(),
        host_id: intent.host.clone(),
        root_path: intent.root.clone(),
        policy_generation: intent.policy_generation,
        artifact_sha256: intent.source.sha256.clone(),
        expires_at_ms: i64::try_from(intent.expires_at_ms).unwrap_or(i64::MAX),
        consumed: false,
        action_name: action_name.to_string(),
    }
}

pub struct LspProposalActionAuthInput<'a> {
    pub actor: &'a str,
    pub ingress_mode: &'a IngressMode,
    pub surface_issuer: A2UiSurfaceIssuer,
    pub replay_mode: A2UiReplayMode,
    pub action_name: &'a str,
    pub expected_owner_id: &'a str,
    pub expected_host_id: &'a str,
    pub expected_root_path: &'a str,
    pub current_policy_generation: u64,
    pub expected_artifact_sha256: Option<&'a str>,
    pub now_ms: i64,
}

pub fn authorize_lsp_install_proposal_action(
    input: &LspProposalActionAuthInput<'_>,
    server_approval: Option<&A2UiServerApprovalRecord>,
) -> Result<A2UiAuthorizedActionGrant, LspError> {
    let actor_session = classify_lsp_actor_session(input.actor, input.ingress_mode);
    if actor_session != A2UiActorSessionKind::DesktopOwner {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_owner_required",
            "LSP install actions require local desktop owner authorization",
        ));
    }
    let request = A2UiActionAuthorizationRequest {
        surface_issuer: input.surface_issuer.clone(),
        replay_mode: input.replay_mode,
        actor_session,
        action_name: input.action_name.to_string(),
        expected_owner_id: input.expected_owner_id.to_string(),
        expected_host_id: input.expected_host_id.to_string(),
        expected_root_path: input.expected_root_path.to_string(),
        current_policy_generation: input.current_policy_generation,
        expected_artifact_sha256: input.expected_artifact_sha256.map(ToString::to_string),
        now_ms: input.now_ms,
    };
    authorize_privileged_action(&request, server_approval).map_err(map_deny_reason_to_lsp_error)
}

fn map_deny_reason_to_lsp_error(reason: A2UiActionDenyReason) -> LspError {
    match reason {
        A2UiActionDenyReason::ReplayReadOnly => LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_replay_read_only",
            "Replayed A2UI surfaces cannot execute LSP install actions",
        ),
        A2UiActionDenyReason::UntrustedModelIssuer => LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_untrusted_surface_issuer",
            "Model-authored or untrusted A2UI cards cannot execute LSP install actions",
        ),
        A2UiActionDenyReason::ActorSessionForbidden => LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_owner_required",
            "LSP install actions require local desktop owner authorization",
        ),
        A2UiActionDenyReason::MissingServerApproval
        | A2UiActionDenyReason::InvalidApprovalRecord
        | A2UiActionDenyReason::ApprovalAlreadyConsumed
        | A2UiActionDenyReason::ApprovalExpired => LspError::new(
            StatusCode::CONFLICT,
            "lsp_approval_expired_or_consumed",
            "Pending LSP install approval is missing, expired, or already consumed",
        ),
        A2UiActionDenyReason::ActionMismatch
        | A2UiActionDenyReason::OwnerMismatch
        | A2UiActionDenyReason::HostMismatch
        | A2UiActionDenyReason::RootPathMismatch
        | A2UiActionDenyReason::PolicyGenerationMismatch
        | A2UiActionDenyReason::ArtifactDigestMismatch => LspError::new(
            StatusCode::CONFLICT,
            "lsp_approval_binding_mismatch",
            "LSP install approval binding or artifact digest does not match current server state",
        ),
    }
}

pub fn compiled_card_wire_version_is_v1(card: &CompiledLspInstallProposalCard) -> bool {
    card.version == A2UI_WIRE_VERSION && !card.wire_messages.is_empty()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use af_protocol::a2ui_express::A2UiRejectionCode;

    use super::*;
    use crate::lsp_manager::install::{InstallSourceSpec, LspLanguage, RequiredPermissions};

    const SAMPLE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn sample_intent() -> PendingInstallIntent {
        PendingInstallIntent {
            approval_id: "appr-ls3-001".to_string(),
            intent_hash: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                .to_string(),
            owner: "desktop_owner:local-human".to_string(),
            host: "host-a".to_string(),
            root: "/tmp/af-ls3-root".to_string(),
            policy_generation: 7,
            language: LspLanguage::Rust,
            server_name: "rust-analyzer".to_string(),
            version: "2026-01-01".to_string(),
            source: InstallSourceSpec {
                official_provider: "github.com/rust-lang/rust-analyzer".to_string(),
                https_url:
                    "https://github.com/rust-lang/rust-analyzer/releases/download/2026-01-01/rust-analyzer"
                        .to_string(),
                sha256: SAMPLE_SHA.to_string(),
                size_bytes: 1_048_576,
            },
            target_path: PathBuf::from("/tmp/af-ls3-root/tools/lsp/rust-analyzer"),
            required_permissions: RequiredPermissions {
                outbound_domain: "github.com".to_string(),
                write_dir: "/tmp/af-ls3-root/tools/lsp".to_string(),
                executable_mode: "0700".to_string(),
                toolchain_invocation: false,
                read_scope: "worktree_only".to_string(),
            },
            expires_at_ms: 1_900_000_000_000,
        }
    }

    fn sample_server_record() -> A2UiServerApprovalRecord {
        A2UiServerApprovalRecord {
            approval_id: "appr-ls3-001".to_string(),
            owner_id: "desktop_owner:local-human".to_string(),
            host_id: "host-a".to_string(),
            root_path: "/tmp/af-ls3-root".to_string(),
            policy_generation: 7,
            artifact_sha256: SAMPLE_SHA.to_string(),
            expires_at_ms: 1_900_000_000_000,
            consumed: false,
            action_name: LSP_ACTION_APPROVE.to_string(),
        }
    }

    #[test]
    fn host_template_compiles_v1_bundled_surface_without_trust_fields() {
        let intent = sample_intent();
        let card = compile_lsp_install_proposal_card(
            &intent,
            InstallLifecycleState::PendingApproval,
            None,
        )
        .expect("host template must compile cleanly");

        assert!(compiled_card_wire_version_is_v1(&card));
        assert_eq!(card.template_id, AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID);
        assert_eq!(card.wire_messages.len(), 1);
        let serialized = serde_json::to_string(&card.wire_messages).expect("serialize wire");
        for action in [
            LSP_ACTION_APPROVE,
            LSP_ACTION_DEFER,
            LSP_ACTION_CONTINUE_WITHOUT,
            LSP_ACTION_CANCEL,
            LSP_ACTION_REDISCOVER,
        ] {
            assert!(serialized.contains(action), "missing action {action}");
        }
        for forbidden in [
            "surfaceTrust",
            "host_trusted",
            "approvalToken",
            "preApproved",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "compiled card must never embed trust field {forbidden}"
            );
        }
    }

    #[test]
    fn same_express_source_is_rejected_for_untrusted_model_issuer() {
        let intent = sample_intent();
        let src = build_lsp_install_proposal_express_source(
            &intent,
            InstallLifecycleState::PendingApproval,
            None,
        );
        let err =
            compile_a2ui_express(&src, &A2UiCompileOptions::for_untrusted_model("forged-lsp"))
                .expect_err("untrusted model must never compile privileged lsp.install actions");
        assert_eq!(
            err.code,
            A2UiRejectionCode::PrivilegedActionForbidden,
            "unexpected rejection code: {:?}",
            err.code
        );
    }

    #[test]
    fn authorization_enforces_local_desktop_owner_and_blocks_ssh_mobile_and_forgeries() {
        let record = sample_server_record();
        let host_issuer = A2UiSurfaceIssuer::host_template(AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID)
            .expect("valid template id");

        let ok_grant = authorize_lsp_install_proposal_action(
            &LspProposalActionAuthInput {
                actor: "desktop_owner:local-human",
                ingress_mode: &IngressMode::Local,
                surface_issuer: host_issuer.clone(),
                replay_mode: A2UiReplayMode::Live,
                action_name: LSP_ACTION_APPROVE,
                expected_owner_id: "desktop_owner:local-human",
                expected_host_id: "host-a",
                expected_root_path: "/tmp/af-ls3-root",
                current_policy_generation: 7,
                expected_artifact_sha256: Some(SAMPLE_SHA),
                now_ms: 1_800_000_000_000,
            },
            Some(&record),
        )
        .expect("local desktop owner with valid host-template record must succeed");
        assert_eq!(ok_grant.approval_id(), "appr-ls3-001");
        assert_eq!(ok_grant.template_id(), AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID);

        let local = IngressMode::Local;
        let tailscale = IngressMode::TailscaleServe {
            host: "desk.ts.net".to_string(),
        };
        let ssh_ingress = IngressMode::SshAttach { attach_port: 49152 };
        for (actor, ingress) in [
            ("ssh_attach:session-1", &local),
            ("mobile:standard:dev-1", &local),
            ("mobile:readonly:dev-2", &local),
            ("desktop_owner:local-human", &tailscale),
            ("desktop_owner:local-human", &ssh_ingress),
        ] {
            let err = authorize_lsp_install_proposal_action(
                &LspProposalActionAuthInput {
                    actor,
                    ingress_mode: ingress,
                    surface_issuer: host_issuer.clone(),
                    replay_mode: A2UiReplayMode::Live,
                    action_name: LSP_ACTION_APPROVE,
                    expected_owner_id: "desktop_owner:local-human",
                    expected_host_id: "host-a",
                    expected_root_path: "/tmp/af-ls3-root",
                    current_policy_generation: 7,
                    expected_artifact_sha256: Some(SAMPLE_SHA),
                    now_ms: 1_800_000_000_000,
                },
                Some(&record),
            )
            .expect_err("non-local or non-desktop-owner actor must be rejected");
            assert_eq!(err.code, "lsp_owner_required");
        }

        let untrusted_err = authorize_lsp_install_proposal_action(
            &LspProposalActionAuthInput {
                actor: "desktop_owner:local-human",
                ingress_mode: &local,
                surface_issuer: A2UiSurfaceIssuer::UntrustedModel,
                replay_mode: A2UiReplayMode::Live,
                action_name: LSP_ACTION_APPROVE,
                expected_owner_id: "desktop_owner:local-human",
                expected_host_id: "host-a",
                expected_root_path: "/tmp/af-ls3-root",
                current_policy_generation: 7,
                expected_artifact_sha256: Some(SAMPLE_SHA),
                now_ms: 1_800_000_000_000,
            },
            Some(&record),
        )
        .expect_err("untrusted model issuer must be rejected");
        assert_eq!(untrusted_err.code, "lsp_untrusted_surface_issuer");

        let replay_err = authorize_lsp_install_proposal_action(
            &LspProposalActionAuthInput {
                actor: "desktop_owner:local-human",
                ingress_mode: &local,
                surface_issuer: host_issuer.clone(),
                replay_mode: A2UiReplayMode::ReadOnlyReplay,
                action_name: LSP_ACTION_APPROVE,
                expected_owner_id: "desktop_owner:local-human",
                expected_host_id: "host-a",
                expected_root_path: "/tmp/af-ls3-root",
                current_policy_generation: 7,
                expected_artifact_sha256: Some(SAMPLE_SHA),
                now_ms: 1_800_000_000_000,
            },
            Some(&record),
        )
        .expect_err("replayed surface must be rejected");
        assert_eq!(replay_err.code, "lsp_replay_read_only");

        let mut consumed = record.clone();
        consumed.consumed = true;
        let consumed_err = authorize_lsp_install_proposal_action(
            &LspProposalActionAuthInput {
                actor: "desktop_owner:local-human",
                ingress_mode: &local,
                surface_issuer: host_issuer.clone(),
                replay_mode: A2UiReplayMode::Live,
                action_name: LSP_ACTION_APPROVE,
                expected_owner_id: "desktop_owner:local-human",
                expected_host_id: "host-a",
                expected_root_path: "/tmp/af-ls3-root",
                current_policy_generation: 7,
                expected_artifact_sha256: Some(SAMPLE_SHA),
                now_ms: 1_800_000_000_000,
            },
            Some(&consumed),
        )
        .expect_err("consumed approval must be rejected");
        assert_eq!(consumed_err.code, "lsp_approval_expired_or_consumed");

        let wrong_host_err = authorize_lsp_install_proposal_action(
            &LspProposalActionAuthInput {
                actor: "desktop_owner:local-human",
                ingress_mode: &local,
                surface_issuer: host_issuer,
                replay_mode: A2UiReplayMode::Live,
                action_name: LSP_ACTION_APPROVE,
                expected_owner_id: "desktop_owner:local-human",
                expected_host_id: "host-b",
                expected_root_path: "/tmp/af-ls3-root",
                current_policy_generation: 7,
                expected_artifact_sha256: Some(SAMPLE_SHA),
                now_ms: 1_800_000_000_000,
            },
            Some(&record),
        )
        .expect_err("mismatched host must be rejected");
        assert_eq!(wrong_host_err.code, "lsp_approval_binding_mismatch");
    }
}
