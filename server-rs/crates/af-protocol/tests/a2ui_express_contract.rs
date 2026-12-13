use af_protocol::{
    A2UI_CATALOG_ID, A2UI_CORE_CATALOG_COMPONENTS, A2UI_EXPRESS_EXCLUDED_SYNTAX,
    A2UI_EXPRESS_SUPPORTED_SYNTAX, A2UI_MAX_COMBINATION_BUDGET, A2UI_MAX_COMPONENTS,
    A2UI_MAX_DATA_DEPTH, A2UI_MAX_NESTING_DEPTH, A2UI_MAX_SOURCE_BYTES, A2UI_MAX_STRING_LEN,
    A2UI_MAX_TEMPLATE_EXPAND_BYTES, A2UI_REJECTED_CATALOG_COMPONENTS, A2UI_WIRE_VERSION,
    A2UiActionAuthorizationRequest, A2UiActionDenyReason, A2UiActorSessionKind, A2UiCatalogProfile,
    A2UiCompileOptions, A2UiRejectionCode, A2UiReplayMode, A2UiServerApprovalRecord,
    A2UiSurfaceIssuer, A2UiWireFormat, authorize_privileged_action, compile_a2ui_express,
    extract_a2ui_document_blocks, validate_stored_record, validate_wire_messages,
};
use serde_json::{Value, json};

const SAMPLE_SHA256: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn sample_approval() -> A2UiServerApprovalRecord {
    A2UiServerApprovalRecord {
        approval_id: "apr-1018-1".to_string(),
        owner_id: "owner-1".to_string(),
        host_id: "host-mac-1".to_string(),
        root_path: "/workspace/repo".to_string(),
        policy_generation: 7,
        artifact_sha256: SAMPLE_SHA256.to_string(),
        expires_at_ms: 2_000_000,
        consumed: false,
        action_name: "lsp.install.request".to_string(),
    }
}

fn sample_auth_request(
    issuer: A2UiSurfaceIssuer,
    replay_mode: A2UiReplayMode,
    actor_session: A2UiActorSessionKind,
) -> A2UiActionAuthorizationRequest {
    A2UiActionAuthorizationRequest {
        surface_issuer: issuer,
        replay_mode,
        actor_session,
        action_name: "lsp.install.request".to_string(),
        expected_owner_id: "owner-1".to_string(),
        expected_host_id: "host-mac-1".to_string(),
        expected_root_path: "/workspace/repo".to_string(),
        current_policy_generation: 7,
        expected_artifact_sha256: Some(SAMPLE_SHA256.to_string()),
        now_ms: 1_500_000,
    }
}

#[test]
fn official_express_syntax_positional_keyword_nested_lists_objects_and_event() {
    let source = r#"
<a2ui>
  $/flight/number = "NH 105"
  $/flight/gate = "B12"
  $/flight/legs = [
    ["ICN", "NRT"],
    ["NRT", "SFO"]
  ]
  $/flight/meta = {
    carrier: "ANA",
    "cabin-class": "economy",
    tags: ["on_time", "direct"],
    metrics: { seatsLeft: 4, boarding: true, note: null }
  }
  $/selected = ""
  header = Text($/flight/number, "h2")
  root = Card(
    Column([
      header,
      Text($/flight/gate, _, "bold"),
      ChoicePicker(
        [
          { id: "window", label: "Window" },
          { id: "aisle", label: "Aisle" }
        ],
        $/selected,
        "Seat preference"
      ),
      Button(
        Text("Board now"),
        action=Event("check_in", {
          flight: $/flight/number,
          seat: $/selected,
          legs: [["ICN", "NRT"], ["NRT", "SFO"]],
          meta: { source: "inline_card", nested: { ok: true } }
        }),
        enabled=?required($/selected)
      )
    ])
  )
</a2ui>
"#;

    let opts = A2UiCompileOptions::for_untrusted_model("flight-v1");
    let compiled = compile_a2ui_express(source, &opts).expect("compile official Express");

    assert_eq!(compiled.version, A2UI_WIRE_VERSION);
    assert_eq!(compiled.catalog_id, A2UI_CATALOG_ID);
    assert_eq!(compiled.surface_id, "flight-v1");
    assert_eq!(compiled.root, "root");
    assert_eq!(compiled.issuer, A2UiSurfaceIssuer::UntrustedModel);
    assert_eq!(compiled.replay_mode, A2UiReplayMode::Live);
    assert_eq!(compiled.wire_format, A2UiWireFormat::V1BundledCreateSurface);
    assert_eq!(compiled.wire_messages.len(), 1);

    let wire = compiled.to_wire_json_messages();
    assert_eq!(wire.len(), 1);
    let create = &wire[0]["createSurface"];
    assert_eq!(wire[0]["version"], "1.0");
    assert_eq!(create["surfaceId"], "flight-v1");
    assert_eq!(create["root"], "root");
    assert_eq!(
        create["dataModel"]["flight"]["legs"],
        json!([["ICN", "NRT"], ["NRT", "SFO"]])
    );
    assert_eq!(
        create["dataModel"]["flight"]["meta"]["cabin-class"],
        "economy"
    );
    assert_eq!(
        create["dataModel"]["flight"]["meta"]["metrics"]["seatsLeft"],
        4
    );

    let components = create["components"].as_array().expect("components array");
    let button = components
        .iter()
        .find(|c| c["component"] == "Button")
        .expect("button component");
    assert_eq!(button["action"]["event"]["name"], "check_in");
    assert_eq!(
        button["action"]["event"]["context"]["flight"],
        json!({ "@path": "/flight/number" })
    );
    assert_eq!(
        button["enabled"],
        json!({ "@call": "required", "args": { "value": { "@path": "/selected" } } })
    );

    let gate_text = components
        .iter()
        .find(|c| c["text"] == json!({ "@path": "/flight/gate" }))
        .expect("gate text");
    assert!(gate_text.get("variant").is_none());
    assert_eq!(gate_text["weight"], "bold");

    let again = compile_a2ui_express(source, &opts).expect("second compile");
    assert_eq!(
        compiled.to_deterministic_json().expect("json 1"),
        again.to_deterministic_json().expect("json 2")
    );
}

#[test]
fn supported_and_excluded_syntax_tables_are_non_empty_and_catalog_counts_match_ax0() {
    assert!(!A2UI_EXPRESS_SUPPORTED_SYNTAX.is_empty());
    assert!(!A2UI_EXPRESS_EXCLUDED_SYNTAX.is_empty());
    assert_eq!(A2UI_CORE_CATALOG_COMPONENTS.len(), 17);
    assert_eq!(A2UI_REJECTED_CATALOG_COMPONENTS.len(), 6);
}

#[test]
fn extended_catalog_profile_gates_gpui_extension_components() {
    let source = r#"root = Card(Code("fn main() {}", "rust"))"#;

    let core_err = compile_a2ui_express(source, &A2UiCompileOptions::default())
        .expect_err("CoreV1 rejects Code");
    assert_eq!(core_err.code, A2UiRejectionCode::UnknownComponent);

    let ext_opts = A2UiCompileOptions {
        catalog_profile: A2UiCatalogProfile::ExtendedV1,
        ..A2UiCompileOptions::default()
    };
    let compiled = compile_a2ui_express(source, &ext_opts).expect("ExtendedV1 allows Code");
    assert_eq!(compiled.components[1].component, "Code");
}

#[test]
fn button_shorthand_event_kwargs_and_nested_check_expressions_compile() {
    let source = r#"
<a2ui>
  $/items = ["one", "two"]
  $/note = "hello"
  root = Card(
    Column([
      Text(?if(?length($/items, min=1), "Has items", "Empty")),
      Button("Continue", action=Event(name="wizard.next", context={ note: $/note }))
    ])
  )
</a2ui>
"#;
    let opts = A2UiCompileOptions::for_untrusted_model("wizard-1");
    let compiled = compile_a2ui_express(source, &opts).expect("compile shorthand + checks");
    let text_node = compiled
        .components
        .iter()
        .find(|c| c.component == "Text")
        .expect("text node");
    assert_eq!(
        text_node.props.get("text"),
        Some(&json!({
            "@call": "if",
            "args": {
                "condition": {
                    "@call": "length",
                    "args": { "min": 1, "value": { "@path": "/items" } }
                },
                "else": "Empty",
                "then": "Has items"
            }
        }))
    );
    let btn = compiled
        .components
        .iter()
        .find(|c| c.component == "Button")
        .expect("button");
    assert_eq!(btn.props.get("label"), Some(&json!("Continue")));
    assert_eq!(
        btn.props.get("action"),
        Some(&json!({
            "event": {
                "context": { "note": { "@path": "/note" } },
                "name": "wizard.next"
            }
        }))
    );
}

#[test]
fn update_data_model_cannot_mutate_components_and_delete_surface_fails_closed() {
    let opts = A2UiCompileOptions::default();
    let messages = vec![
        json!({
            "version": "0.9.1",
            "createSurface": { "surfaceId": "s1", "root": "root" }
        }),
        json!({
            "version": "0.9.1",
            "updateComponents": {
                "surfaceId": "s1",
                "components": [
                    { "id": "root", "component": "Card", "child": "t1" },
                    { "id": "t1", "component": "Text", "text": "Original" }
                ]
            }
        }),
        json!({
            "version": "0.9.1",
            "updateDataModel": {
                "surfaceId": "s1",
                "path": "/components",
                "value": [{ "id": "root", "component": "Modal" }]
            }
        }),
    ];
    let validated = validate_wire_messages(&messages, &opts, A2UiReplayMode::ReadOnlyReplay)
        .expect("updateDataModel only updates dataModel");
    assert_eq!(validated.surface.components.len(), 2);
    assert_eq!(validated.surface.components[0].component, "Card");

    let deleted = vec![
        json!({
            "version": "1.0",
            "createSurface": {
                "surfaceId": "s1",
                "root": "root",
                "components": [{ "id": "root", "component": "Card" }]
            }
        }),
        json!({
            "version": "1.0",
            "deleteSurface": { "surfaceId": "s1" }
        }),
    ];
    let err = validate_wire_messages(&deleted, &opts, A2UiReplayMode::ReadOnlyReplay)
        .expect_err("deleted surface has no root");
    assert_eq!(err.code, A2UiRejectionCode::MissingRoot);
}

#[test]
fn validates_v1_bundled_create_surface_and_v091_three_message_sequence() {
    let opts = A2UiCompileOptions::for_untrusted_model("compat-1");

    let v1_bundled = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "booking",
            "catalogId": A2UI_CATALOG_ID,
            "root": "root",
            "dataModel": {
                "destination": "Seoul"
            },
            "components": [
                { "id": "root", "component": "Card", "child": "dest" },
                { "id": "dest", "component": "Text", "text": { "@path": "/destination" } }
            ]
        }
    })];
    let v1_validated =
        validate_wire_messages(&v1_bundled, &opts, A2UiReplayMode::Live).expect("v1.0 bundled");
    assert_eq!(
        v1_validated.surface.wire_format,
        A2UiWireFormat::V1BundledCreateSurface
    );
    assert_eq!(v1_validated.surface.surface_id, "booking");
    assert_eq!(v1_validated.surface.data_model["destination"], "Seoul");

    let v091_split = vec![
        json!({
            "version": "0.9.1",
            "createSurface": {
                "surfaceId": "legacy-seq",
                "catalogId": A2UI_CATALOG_ID,
                "root": "root"
            }
        }),
        json!({
            "version": "0.9.1",
            "updateComponents": {
                "surfaceId": "legacy-seq",
                "components": [
                    { "id": "root", "component": "Column", "children": { "explicitList": ["title", "btn"] } },
                    { "id": "title", "component": { "Text": { "text": { "@path": "/title" } } } },
                    {
                        "id": "btn",
                        "component": "Button",
                        "label": "선택",
                        "action": { "event": { "name": "choice.submit" } }
                    }
                ]
            }
        }),
        json!({
            "version": "0.9.1",
            "updateDataModel": {
                "surfaceId": "legacy-seq",
                "path": "/title",
                "value": "Legacy v0.9.1 title"
            }
        }),
    ];
    let v091_validated = validate_wire_messages(&v091_split, &opts, A2UiReplayMode::ReadOnlyReplay)
        .expect("v0.9.1 3-message sequence");
    assert_eq!(
        v091_validated.surface.wire_format,
        A2UiWireFormat::V091SplitSequence
    );
    assert_eq!(
        v091_validated.surface.replay_mode,
        A2UiReplayMode::ReadOnlyReplay
    );
    assert!(!v091_validated.auto_dispatch_actions);
    assert_eq!(v091_validated.surface.components.len(), 3);
    assert_eq!(
        v091_validated.surface.data_model["title"],
        "Legacy v0.9.1 title"
    );

    let legacy_aliases = vec![
        json!({ "beginRendering": { "surfaceId": "alias-1", "rootId": "root" } }),
        json!({
            "surfaceUpdate": {
                "surfaceId": "alias-1",
                "components": [
                    { "id": "root", "type": "Card", "child": "t1" },
                    { "id": "t1", "type": "Text", "text": { "@path": "/msg" } }
                ]
            }
        }),
        json!({ "dataModelUpdate": { "surfaceId": "alias-1", "contents": { "msg": "ok" } } }),
    ];
    let alias_validated =
        validate_wire_messages(&legacy_aliases, &opts, A2UiReplayMode::ReadOnlyReplay)
            .expect("legacy message aliases");
    assert_eq!(alias_validated.surface.data_model["msg"], "ok");
}

#[test]
fn validates_legacy_stored_desk_records_as_read_only_replay_with_zero_auto_actions() {
    let opts = A2UiCompileOptions::default();

    let stored_session_entry = json!({
        "fenceIndex": 0,
        "a2ui": {
            "catalogId": A2UI_CATALOG_ID,
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["title", "confirm"] },
                { "id": "title", "component": "Text", "text": { "@path": "/title" } },
                {
                    "id": "confirm",
                    "component": "Button",
                    "label": "선택",
                    "enabled": { "@call": "required", "args": { "value": { "@path": "/selectedChoice" } } },
                    "action": { "event": { "name": "choice.submit" } }
                }
            ],
            "dataModel": {
                "title": "Select deployment target",
                "selectedChoice": ""
            }
        }
    });
    let session_validated =
        validate_stored_record(&stored_session_entry, &opts).expect("stored session a2ui");
    assert_eq!(
        session_validated.surface.wire_format,
        A2UiWireFormat::LegacyStoredSurface
    );
    assert_eq!(
        session_validated.surface.replay_mode,
        A2UiReplayMode::ReadOnlyReplay
    );
    assert!(!session_validated.auto_dispatch_actions);

    let stored_flat_bot_block = json!({
        "blockId": "blk-42",
        "kind": "choice_list",
        "title": "Pick release channel",
        "content": {
            "options": [
                { "id": "beta", "title": "Beta" },
                { "id": "stable", "title": "Stable" }
            ]
        }
    });
    let flat_validated =
        validate_stored_record(&stored_flat_bot_block, &opts).expect("stored flat genui block");
    assert_eq!(
        flat_validated.surface.wire_format,
        A2UiWireFormat::LegacyFlatGenUiBlock
    );
    assert_eq!(flat_validated.legacy_kind.as_deref(), Some("choice_list"));
    assert_eq!(
        flat_validated.surface.replay_mode,
        A2UiReplayMode::ReadOnlyReplay
    );
    assert!(!flat_validated.auto_dispatch_actions);

    let replay_auth = authorize_privileged_action(
        &sample_auth_request(
            A2UiSurfaceIssuer::host_template("ls3-install").expect("template"),
            flat_validated.surface.replay_mode,
            A2UiActorSessionKind::DesktopOwner,
        ),
        Some(&sample_approval()),
    );
    assert_eq!(replay_auth, Err(A2UiActionDenyReason::ReplayReadOnly));
}

#[test]
fn rejects_all_forbidden_catalog_and_authority_mimicry_components() {
    let opts = A2UiCompileOptions::default();

    for rejected in ["Tabs", "Modal", "Map", "Favicon", "LinkCard", "Citation"] {
        let src = format!("root = Card({rejected}(Text(\"x\")))");
        let err = compile_a2ui_express(&src, &opts).expect_err(rejected);
        assert_eq!(
            err.code,
            A2UiRejectionCode::RejectedCatalogComponent,
            "{rejected}"
        );
    }

    for mimic in [
        "approval_button",
        "card_state_badge",
        "status_badge",
        "cost_metric",
        "gate_result",
        "authority_chrome",
        "install_button",
    ] {
        let src = format!("root = Card({mimic}(\"x\"))");
        let err = compile_a2ui_express(&src, &opts).expect_err(mimic);
        assert_eq!(err.code, A2UiRejectionCode::AuthorityMimicry, "{mimic}");
    }

    let unused_modal = "hidden = Modal(Text(\"sneaky\"))\nroot = Card(Text(\"ok\"))";
    let err = compile_a2ui_express(unused_modal, &opts).expect_err("unused Modal rejected");
    assert_eq!(err.code, A2UiRejectionCode::RejectedCatalogComponent);
}

#[test]
fn rejects_approval_copy_authority_titles_and_privileged_actions_on_untrusted_model() {
    let opts = A2UiCompileOptions::for_untrusted_model("untrusted-1");

    for label in [
        "Approve",
        "Allow access",
        "Confirm install",
        "승인",
        "허용",
        "확인",
        "설치 승인",
    ] {
        let src =
            format!("root = Card(Button(Text(\"{label}\"), action=Event(\"choice.submit\")))");
        let err = compile_a2ui_express(&src, &opts).expect_err(label);
        assert_eq!(err.code, A2UiRejectionCode::AuthorityMimicry, "{label}");
    }

    let title_err = compile_a2ui_express("root = Card(Text(\"AgentFlow 검증 요약: 통과\"))", &opts)
        .expect_err("authority title rejected");
    assert_eq!(title_err.code, A2UiRejectionCode::AuthorityMimicry);

    for action in [
        "approve",
        "approval.grant",
        "install",
        "lsp.install.request",
        "exec",
        "shell",
        "bot_approval.approve",
        "memory.promote",
    ] {
        let src = format!("root = Card(Button(Text(\"진행\"), action=Event(\"{action}\")))");
        let err = compile_a2ui_express(&src, &opts).expect_err(action);
        assert_eq!(
            err.code,
            A2UiRejectionCode::PrivilegedActionForbidden,
            "{action}"
        );
    }
}

#[test]
fn host_template_and_server_one_time_approval_enforce_full_authorization_boundary() {
    let host_opts = A2UiCompileOptions::for_host_template("ls3-card", "ls3_install_proposal")
        .expect("host template options");
    let src = r#"
<a2ui>
  $/serverId = "rust-analyzer"
  root = Card(
    Column([
      Text("언어 서버 설치 제안", "h2"),
      Button(Text("설치 요청"), action=Event("lsp.install.request", { serverId: $/serverId }))
    ])
  )
</a2ui>
"#;
    let compiled = compile_a2ui_express(src, &host_opts).expect("host template compiles");
    assert!(compiled.issuer.is_host_template());

    let approval = sample_approval();

    let grant = authorize_privileged_action(
        &sample_auth_request(
            compiled.issuer.clone(),
            compiled.replay_mode,
            A2UiActorSessionKind::DesktopOwner,
        ),
        Some(&approval),
    )
    .expect("valid host template + desktop owner + unconsumed approval succeeds");
    assert_eq!(grant.approval_id(), "apr-1018-1");
    assert_eq!(grant.template_id(), "ls3_install_proposal");
    assert_eq!(grant.action_name(), "lsp.install.request");

    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                A2UiSurfaceIssuer::UntrustedModel,
                A2UiReplayMode::Live,
                A2UiActorSessionKind::DesktopOwner,
            ),
            Some(&approval),
        ),
        Err(A2UiActionDenyReason::UntrustedModelIssuer)
    );

    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                compiled.issuer.clone(),
                A2UiReplayMode::Live,
                A2UiActorSessionKind::MobileReadOnly,
            ),
            Some(&approval),
        ),
        Err(A2UiActionDenyReason::ActorSessionForbidden)
    );

    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                compiled.issuer.clone(),
                A2UiReplayMode::Live,
                A2UiActorSessionKind::DesktopOwner,
            ),
            None,
        ),
        Err(A2UiActionDenyReason::MissingServerApproval)
    );

    let mut consumed = approval.clone();
    consumed.consumed = true;
    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                compiled.issuer.clone(),
                A2UiReplayMode::Live,
                A2UiActorSessionKind::DesktopOwner,
            ),
            Some(&consumed),
        ),
        Err(A2UiActionDenyReason::ApprovalAlreadyConsumed)
    );

    let mut expired_req = sample_auth_request(
        compiled.issuer.clone(),
        A2UiReplayMode::Live,
        A2UiActorSessionKind::DesktopOwner,
    );
    expired_req.now_ms = approval.expires_at_ms;
    assert_eq!(
        authorize_privileged_action(&expired_req, Some(&approval)),
        Err(A2UiActionDenyReason::ApprovalExpired)
    );

    let mut wrong_owner = approval.clone();
    wrong_owner.owner_id = "other-owner".to_string();
    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                compiled.issuer.clone(),
                A2UiReplayMode::Live,
                A2UiActorSessionKind::DesktopOwner,
            ),
            Some(&wrong_owner),
        ),
        Err(A2UiActionDenyReason::OwnerMismatch)
    );

    let mut wrong_host = approval.clone();
    wrong_host.host_id = "other-host".to_string();
    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                compiled.issuer.clone(),
                A2UiReplayMode::Live,
                A2UiActorSessionKind::DesktopOwner,
            ),
            Some(&wrong_host),
        ),
        Err(A2UiActionDenyReason::HostMismatch)
    );

    let mut wrong_root = approval.clone();
    wrong_root.root_path = "/other/path".to_string();
    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                compiled.issuer.clone(),
                A2UiReplayMode::Live,
                A2UiActorSessionKind::DesktopOwner,
            ),
            Some(&wrong_root),
        ),
        Err(A2UiActionDenyReason::RootPathMismatch)
    );

    let mut wrong_gen = approval.clone();
    wrong_gen.policy_generation = 6;
    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                compiled.issuer.clone(),
                A2UiReplayMode::Live,
                A2UiActorSessionKind::DesktopOwner,
            ),
            Some(&wrong_gen),
        ),
        Err(A2UiActionDenyReason::PolicyGenerationMismatch)
    );

    let mut wrong_sha = approval.clone();
    wrong_sha.artifact_sha256 = "f".repeat(64);
    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                compiled.issuer.clone(),
                A2UiReplayMode::Live,
                A2UiActorSessionKind::DesktopOwner,
            ),
            Some(&wrong_sha),
        ),
        Err(A2UiActionDenyReason::ArtifactDigestMismatch)
    );
}

#[test]
fn rejects_unregistered_components_unregistered_functions_and_excluded_syntax() {
    let opts = A2UiCompileOptions::default();

    let unknown_comp = compile_a2ui_express("root = CustomWidget(\"hello\")", &opts)
        .expect_err("unregistered component rejected");
    assert_eq!(unknown_comp.code, A2UiRejectionCode::UnknownComponent);

    let unknown_fn = compile_a2ui_express("root = Card(Text(?eval(\"1+1\")))", &opts)
        .expect_err("unregistered function rejected");
    assert_eq!(unknown_fn.code, A2UiRejectionCode::UnregisteredFunction);

    for bad_syntax in [
        "surface(\"x\")\nroot = Card(Text(\"a\"))",
        "if true:\nroot = Card(Text(\"a\"))",
        "for x in [1]:\nroot = Card(Text(\"a\"))",
        "def hack():\nroot = Card(Text(\"a\"))",
        "import os\nroot = Card(Text(\"a\"))",
    ] {
        let err = compile_a2ui_express(bad_syntax, &opts).expect_err(bad_syntax);
        assert_eq!(
            err.code,
            A2UiRejectionCode::UnsupportedSyntax,
            "{bad_syntax}"
        );
    }

    let unclosed = extract_a2ui_document_blocks("<a2ui>\nroot = Card(Text(\"x\"))")
        .expect_err("unclosed tag rejected");
    assert_eq!(unclosed.code, A2UiRejectionCode::UnclosedTag);
}

#[test]
fn rejects_script_injection_unsafe_urls_bidi_controls_and_secret_fields() {
    let opts = A2UiCompileOptions::default();

    for payload in [
        "<script>alert(1)</script>",
        "javascript:alert(1)",
        "data:text/html,<svg onload=alert(1)>",
        "hello <img src=x onerror=alert(1)>",
        "vbscript:msgbox(1)",
    ] {
        let src = format!("$/msg = \"{payload}\"\nroot = Card(Text($/msg))");
        let err = compile_a2ui_express(&src, &opts).expect_err(payload);
        assert_eq!(
            err.code,
            A2UiRejectionCode::ScriptInjectionRejected,
            "{payload}"
        );
    }

    for url in [
        "file:///etc/passwd",
        "data:image/svg+xml,<svg/>",
        "ftp://example.com/a.png",
    ] {
        let src = format!("$/img = \"{url}\"\nroot = Card(Image($/img))");
        let err = compile_a2ui_express(&src, &opts).expect_err(url);
        assert_eq!(err.code, A2UiRejectionCode::UnsafeUrlScheme, "{url}");
    }

    let bidi_err = compile_a2ui_express("root = Card(Text(\"safe\\u202Etext\"))", &opts)
        .expect_err("bidi override rejected");
    assert_eq!(bidi_err.code, A2UiRejectionCode::UnsafeControlChars);

    for secret_expr in [
        "root = Card(TextField(\"Password\", $/input))",
        "root = Card(TextField(\"API Key\", $/input))",
        "root = Card(TextField(\"OTP code\", $/input))",
        "root = Card(TextField(\"비밀번호\", $/input))",
        "root = Card(TextField(\"Note\", $/user/password))",
        "root = Card(TextField(\"Value\", $/input, \"obscured\"))",
        "$/lbl = \"Enter PIN\"\nroot = Card(TextField($/lbl, $/input))",
    ] {
        let err = compile_a2ui_express(secret_expr, &opts).expect_err(secret_expr);
        assert_eq!(
            err.code,
            A2UiRejectionCode::SecretFieldForbidden,
            "{secret_expr}"
        );
    }
}

#[test]
fn rejects_cycles_dangling_refs_depth_overflow_size_overflow_and_unsafe_pointers() {
    let opts = A2UiCompileOptions::default();

    let cycle_src = "a = Card(b)\nb = Card(a)\nroot = Card(a)";
    let cycle_err = compile_a2ui_express(cycle_src, &opts).expect_err("cycle rejected");
    assert_eq!(cycle_err.code, A2UiRejectionCode::CycleDetected);

    let dangling_src = "root = Card(missing_child)";
    let dangling_err =
        compile_a2ui_express(dangling_src, &opts).expect_err("dangling ref rejected");
    assert_eq!(dangling_err.code, A2UiRejectionCode::DanglingComponentRef);

    let missing_root = "header = Text(\"no root\")";
    let missing_root_err = compile_a2ui_express(missing_root, &opts).expect_err("missing root");
    assert_eq!(missing_root_err.code, A2UiRejectionCode::MissingRoot);

    let mut deep_cards = "Text(\"leaf\")".to_string();
    for _ in 0..=A2UI_MAX_NESTING_DEPTH {
        deep_cards = format!("Card({deep_cards})");
    }
    let deep_src = format!("root = {deep_cards}");
    let deep_err =
        compile_a2ui_express(&deep_src, &opts).expect_err("deep component tree rejected");
    assert_eq!(deep_err.code, A2UiRejectionCode::DepthLimitExceeded);

    let mut deep_list = "1".to_string();
    for _ in 0..=(A2UI_MAX_DATA_DEPTH + 1) {
        deep_list = format!("[{deep_list}]");
    }
    let deep_data_src = format!("$/deep = {deep_list}\nroot = Card(Text(\"ok\"))");
    let deep_data_err =
        compile_a2ui_express(&deep_data_src, &opts).expect_err("deep data rejected");
    assert_eq!(deep_data_err.code, A2UiRejectionCode::DepthLimitExceeded);

    let many_texts: Vec<String> = (0..=A2UI_MAX_COMPONENTS)
        .map(|i| format!("Text(\"t{i}\")"))
        .collect();
    let too_many_src = format!("root = Column([{}])", many_texts.join(", "));
    let too_many_err = compile_a2ui_express(&too_many_src, &opts).expect_err("component cap");
    assert_eq!(too_many_err.code, A2UiRejectionCode::SizeLimitExceeded);

    let huge_src = format!(
        "root = Card(Text(\"{}\"))",
        "a".repeat(A2UI_MAX_SOURCE_BYTES + 1)
    );
    let huge_err = compile_a2ui_express(&huge_src, &opts).expect_err("source size cap");
    assert_eq!(huge_err.code, A2UiRejectionCode::SizeLimitExceeded);

    for bad_ptr in [
        "$/__proto__/pollute",
        "$/constructor/x",
        "$/prototype/y",
        "$/bad~2escape",
    ] {
        let src = format!("{bad_ptr} = \"x\"\nroot = Card(Text(\"ok\"))");
        let err = compile_a2ui_express(&src, &opts).expect_err(bad_ptr);
        assert_eq!(err.code, A2UiRejectionCode::UnsafePointer, "{bad_ptr}");
    }
}

#[test]
fn rejects_forged_trust_fields_and_invalid_legacy_blocks() {
    let opts = A2UiCompileOptions::default();

    for key in [
        "surfaceTrust",
        "hostTrusted",
        "trustLevel",
        "preApproved",
        "approvalToken",
    ] {
        let legacy: Value = json!({
            "kind": "choice_list",
            "title": "Pick",
            key: "host_trusted"
        });
        let err = validate_stored_record(&legacy, &opts).expect_err(key);
        assert_eq!(err.code, A2UiRejectionCode::ForgedTrustField, "{key}");
    }

    let legacy_approval = json!({
        "kind": "approval_button",
        "title": "Run"
    });
    let err = validate_stored_record(&legacy_approval, &opts).expect_err("legacy approval_button");
    assert_eq!(err.code, A2UiRejectionCode::AuthorityMimicry);

    let legacy_modal = json!({
        "kind": "modal",
        "title": "Popup"
    });
    let err = validate_stored_record(&legacy_modal, &opts).expect_err("legacy modal");
    assert_eq!(err.code, A2UiRejectionCode::RejectedCatalogComponent);
}

#[test]
fn multibyte_unicode_escape_rejects_without_panicking_and_valid_escape_decodes() {
    let opts = A2UiCompileOptions::default();

    for malformed in [
        "root = Text(\"\\u한글\")",
        "root = Text(\"\\u00가\")",
        "root = Text(\"\\u12\")",
        "root = Text(\"\\uD800\")",
    ] {
        let err = compile_a2ui_express(malformed, &opts).expect_err(malformed);
        assert_eq!(err.code, A2UiRejectionCode::InvalidSyntax, "{malformed}");
    }

    let valid = compile_a2ui_express("root = Text(\"\\u0041\\uD55C\")", &opts)
        .expect("valid unicode escapes decode");
    assert_eq!(valid.components[0].props.get("text"), Some(&json!("A한")));
}

#[test]
fn repeated_dag_component_references_are_bounded_and_cycles_remain_distinct() {
    let opts = A2UiCompileOptions::default();

    let mut div_lines = vec!["n15 = Divider()".to_string()];
    for level in (0..15).rev() {
        let next = format!("n{}", level + 1);
        let refs = vec![next; 10].join(", ");
        div_lines.push(format!("n{level} = Column([{refs}])"));
    }
    div_lines.push("root = Card(n0)".to_string());
    let compiled = compile_a2ui_express(&div_lines.join("\n"), &opts)
        .expect("16-level repeated zero-text DAG succeeds in O(V+E)");
    assert_eq!(compiled.components.len(), 17);

    let mut bounded_btn_lines = vec!["b2 = Text(\"Continue\")".to_string()];
    for level in (0..2).rev() {
        let next = format!("b{}", level + 1);
        bounded_btn_lines.push(format!("b{level} = Column([{next}, {next}])"));
    }
    bounded_btn_lines.push("root = Card(Button(b0, action=Event(\"wizard.next\")))".to_string());
    let btn_dag_ok = compile_a2ui_express(&bounded_btn_lines.join("\n"), &opts)
        .expect("bounded button DAG passes");
    assert_eq!(btn_dag_ok.root, "root");

    let mut evil_btn_lines = vec!["e2 = Text(\"Approve\")".to_string()];
    for level in (0..2).rev() {
        let next = format!("e{}", level + 1);
        evil_btn_lines.push(format!("e{level} = Column([{next}, {next}])"));
    }
    evil_btn_lines.push("root = Card(Button(e0, action=Event(\"wizard.next\")))".to_string());
    let evil_err = compile_a2ui_express(&evil_btn_lines.join("\n"), &opts)
        .expect_err("shared approval copy inside button DAG is caught");
    assert_eq!(evil_err.code, A2UiRejectionCode::AuthorityMimicry);

    let mut too_deep_lines = vec!["d16 = Divider()".to_string()];
    for level in (0..16).rev() {
        let next = format!("d{}", level + 1);
        let refs = vec![next; 4].join(", ");
        too_deep_lines.push(format!("d{level} = Column([{refs}])"));
    }
    too_deep_lines.push("root = Card(d0)".to_string());
    let too_deep_err = compile_a2ui_express(&too_deep_lines.join("\n"), &opts)
        .expect_err("DAG exceeding max_nesting_depth is rejected");
    assert_eq!(too_deep_err.code, A2UiRejectionCode::DepthLimitExceeded);

    let cycle_with_dup = "a = Column([b, b])\nb = Column([a, a])\nroot = Card(a)";
    let cycle_err = compile_a2ui_express(cycle_with_dup, &opts)
        .expect_err("cycle with repeated edges still returns CycleDetected");
    assert_eq!(cycle_err.code, A2UiRejectionCode::CycleDetected);
}

#[test]
fn json_pointer_assignment_preserves_arrays_and_rejects_invalid_array_indices() {
    let opts = A2UiCompileOptions::default();

    let src = r#"
$/items = ["a", "b"]
$/items/0 = "z"
$/rows = [{ id: "r1", label: "old" }, { id: "r2", label: "keep" }]
$/rows/0/label = "new"
$/grid = [[1, 2], [3, 4]]
$/grid/1/0 = 9
root = Card(Text($/items/0))
"#;
    let compiled = compile_a2ui_express(src, &opts).expect("array index updates compile");
    assert_eq!(compiled.data_model["items"], json!(["z", "b"]));
    assert_eq!(
        compiled.data_model["rows"],
        json!([{ "id": "r1", "label": "new" }, { "id": "r2", "label": "keep" }])
    );
    assert_eq!(compiled.data_model["grid"], json!([[1, 2], [9, 4]]));

    let wire_msgs = vec![
        json!({
            "version": "0.9.1",
            "createSurface": { "surfaceId": "arr-wire", "root": "root" }
        }),
        json!({
            "version": "0.9.1",
            "updateComponents": {
                "surfaceId": "arr-wire",
                "components": [
                    { "id": "root", "component": "Card", "child": "t" },
                    { "id": "t", "component": "Text", "text": { "@path": "/items/0" } }
                ]
            }
        }),
        json!({
            "version": "0.9.1",
            "updateDataModel": {
                "surfaceId": "arr-wire",
                "path": "/items",
                "value": ["a", "b"]
            }
        }),
        json!({
            "version": "0.9.1",
            "updateDataModel": {
                "surfaceId": "arr-wire",
                "path": "/items/0",
                "value": "z"
            }
        }),
    ];
    let validated = validate_wire_messages(&wire_msgs, &opts, A2UiReplayMode::ReadOnlyReplay)
        .expect("v0.9.1 updateDataModel preserves sibling array elements");
    assert_eq!(validated.surface.data_model["items"], json!(["z", "b"]));

    for invalid in [
        "$/items = [\"a\", \"b\"]\n$/items/2 = \"z\"\nroot = Card(Text(\"x\"))",
        "$/items = [\"a\", \"b\"]\n$/items/foo = \"z\"\nroot = Card(Text(\"x\"))",
        "$/items = [\"a\", \"b\"]\n$/items/01 = \"z\"\nroot = Card(Text(\"x\"))",
        "$/flag = true\n$/flag/sub = 1\nroot = Card(Text(\"x\"))",
    ] {
        let err = compile_a2ui_express(invalid, &opts).expect_err(invalid);
        assert_eq!(err.code, A2UiRejectionCode::UnsafePointer, "{invalid}");
    }
}

#[test]
fn blocks_call_expressions_and_template_interpolations_for_media_urls_approval_titles_and_secrets()
{
    let opts = A2UiCompileOptions::for_untrusted_model("call-bypass-check");

    let media_call = compile_a2ui_express(
        "$/scheme = \"https://\"\nroot = Card(Image(?formatString(\"${/scheme}example.com/a.png\")))",
        &opts,
    )
    .expect_err("media url @call must fail closed");
    assert_eq!(media_call.code, A2UiRejectionCode::UnsafeUrlScheme);

    let media_call_js = compile_a2ui_express(
        "$/proto = \"javascript:\"\nroot = Card(Image(?formatString(\"${/proto}alert(1)\")))",
        &opts,
    )
    .expect_err("javascript: inside dataModel must fail closed");
    assert_eq!(
        media_call_js.code,
        A2UiRejectionCode::ScriptInjectionRejected
    );

    let media_interp = compile_a2ui_express(
        "$/host = \"example.com\"\nroot = Card(Image(\"https://${/host}/a.png\"))",
        &opts,
    )
    .expect_err("media url interpolation must fail closed");
    assert_eq!(media_interp.code, A2UiRejectionCode::UnsafeUrlScheme);

    let media_missing_path = compile_a2ui_express("root = Card(Video($/missing))", &opts)
        .expect_err("unresolved media url @path must fail closed");
    assert_eq!(media_missing_path.code, A2UiRejectionCode::UnsafeUrlScheme);

    let btn_if_branch = compile_a2ui_express(
        "$/flag = false\nroot = Card(Button(Text(?if($/flag, \"Approve\", \"Cancel\")), action=Event(\"choice.submit\")))",
        &opts,
    )
    .expect_err("@call if branch approval copy must be caught");
    assert_eq!(btn_if_branch.code, A2UiRejectionCode::AuthorityMimicry);

    let btn_interp = compile_a2ui_express(
        "$/a = \"App\"\n$/b = \"rove\"\nroot = Card(Button(Text(?formatString(\"${/a}${/b}\")), action=Event(\"choice.submit\")))",
        &opts,
    )
    .expect_err("${/...} interpolated approval copy must be caught");
    assert_eq!(btn_interp.code, A2UiRejectionCode::AuthorityMimicry);

    let title_call = compile_a2ui_express(
        "$/x = true\nroot = Card(Text(?if($/x, \"AgentFlow 검증 요약\", \"ok\")))",
        &opts,
    )
    .expect_err("@call authority title must be caught");
    assert_eq!(title_call.code, A2UiRejectionCode::AuthorityMimicry);

    let secret_call = compile_a2ui_express(
        "$/x = true\nroot = Card(TextField(?if($/x, \"API Key\", \"Name\"), $/val))",
        &opts,
    )
    .expect_err("@call secret field label must be caught");
    assert_eq!(secret_call.code, A2UiRejectionCode::SecretFieldForbidden);

    let secret_variant_call = compile_a2ui_express(
        "$/x = true\nroot = Card(TextField(\"Note\", $/val, ?if($/x, \"obscured\", \"short\")))",
        &opts,
    )
    .expect_err("@call obscured variant must be caught");
    assert_eq!(
        secret_variant_call.code,
        A2UiRejectionCode::SecretFieldForbidden
    );
}

#[test]
fn blocks_unicode_controls_zero_width_chars_and_multi_whitespace_policy_bypasses() {
    let opts = A2UiCompileOptions::default();

    for ctrl in [
        "root = Card(Text(\"bell\\u0007text\"))",
        "root = Card(Text(\"esc\\u001B[31m\"))",
        "root = Card(Text(\"c1\\u0085ctrl\"))",
        "root = Card(Text(\"zwsp\\u200Bapp\"))",
        "root = Card(Text(\"bom\\uFEFFapp\"))",
        "root = Card(Text(\"wj\\u2060app\"))",
    ] {
        let err = compile_a2ui_express(ctrl, &opts).expect_err(ctrl);
        assert_eq!(err.code, A2UiRejectionCode::UnsafeControlChars, "{ctrl}");
    }

    let spaced_approval = compile_a2ui_express(
        "root = Card(Button(Text(\"grant   permission\"), action=Event(\"choice.submit\")))",
        &opts,
    )
    .expect_err("multi-space approval copy must be caught");
    assert_eq!(spaced_approval.code, A2UiRejectionCode::AuthorityMimicry);

    let spaced_title =
        compile_a2ui_express("root = Card(Text(\"AgentFlow   검증\\t요약\"))", &opts)
            .expect_err("multi-space authority title must be caught");
    assert_eq!(spaced_title.code, A2UiRejectionCode::AuthorityMimicry);

    let spaced_secret = compile_a2ui_express("root = Card(TextField(\"비밀   번호\", $/v))", &opts)
        .expect_err("multi-space secret field must be caught");
    assert_eq!(spaced_secret.code, A2UiRejectionCode::SecretFieldForbidden);
}

#[test]
fn enforces_wire_action_exclusivity_all_privileged_separators_catalog_id_and_batch_duplicates() {
    let opts = A2UiCompileOptions::for_untrusted_model("major-checks");

    let dual_key_action = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s1",
            "root": "root",
            "components": [{
                "id": "root",
                "component": "Button",
                "label": "진행",
                "action": {
                    "name": "safe.action",
                    "event": { "name": "install.now" }
                }
            }]
        }
    })];
    let dual_err = validate_wire_messages(&dual_key_action, &opts, A2UiReplayMode::Live)
        .expect_err("dual event+name action must fail closed");
    assert_eq!(dual_err.code, A2UiRejectionCode::InvalidAction);

    for priv_action in [
        "approve:all",
        "install/lsp",
        "install-pkg",
        "install_tool",
        "lsp:install",
        "lsp-install",
        "lsp/install",
        "memory:promote",
        "bot-approval:grant",
        "exec:sh",
    ] {
        let src = format!("root = Card(Button(Text(\"진행\"), action=Event(\"{priv_action}\")))");
        let err = compile_a2ui_express(&src, &opts).expect_err(priv_action);
        assert_eq!(
            err.code,
            A2UiRejectionCode::PrivilegedActionForbidden,
            "{priv_action}"
        );
    }

    let bad_catalog_wire = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s1",
            "catalogId": 123,
            "root": "root",
            "components": [{ "id": "root", "component": "Card" }]
        }
    })];
    let cat_err = validate_wire_messages(&bad_catalog_wire, &opts, A2UiReplayMode::Live)
        .expect_err("non-string catalogId must fail closed");
    assert_eq!(cat_err.code, A2UiRejectionCode::InvalidLegacyRecord);

    let bad_stored_catalog = json!({
        "catalogId": "javascript:alert(1)",
        "root": "root",
        "components": [{ "id": "root", "component": "Card" }]
    });
    let stored_cat_err = validate_stored_record(&bad_stored_catalog, &opts)
        .expect_err("script catalogId in stored surface must fail closed");
    assert_eq!(
        stored_cat_err.code,
        A2UiRejectionCode::ScriptInjectionRejected
    );

    let dup_batch = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s1",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "t1" },
                { "id": "t1", "component": "Text", "text": "a" },
                { "id": "t1", "component": "Text", "text": "b" }
            ]
        }
    })];
    let dup_err = validate_wire_messages(&dup_batch, &opts, A2UiReplayMode::Live)
        .expect_err("duplicate component id in same wire message must fail closed");
    assert_eq!(dup_err.code, A2UiRejectionCode::DuplicateComponentId);

    let over_cap_batch: Vec<Value> = (0..=A2UI_MAX_COMPONENTS)
        .map(|_| json!({ "id": "root", "component": "Card" }))
        .collect();
    let over_cap_wire = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s1",
            "root": "root",
            "components": over_cap_batch
        }
    })];
    let cap_err = validate_wire_messages(&over_cap_wire, &opts, A2UiReplayMode::Live)
        .expect_err("oversized raw components array must fail upfront");
    assert_eq!(cap_err.code, A2UiRejectionCode::SizeLimitExceeded);
}

#[test]
fn blocks_split_text_authority_mimicry_dual_button_props_and_minor_validation_gaps() {
    let opts = A2UiCompileOptions::default();

    let split_btn = compile_a2ui_express(
        "root = Card(Button(Row([Text(\"App\"), Text(\"rove\")]), action=Event(\"choice.submit\")))",
        &opts,
    )
    .expect_err("split approval copy across child Text nodes must be caught");
    assert_eq!(split_btn.code, A2UiRejectionCode::AuthorityMimicry);

    let dual_btn_wire = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s1",
            "root": "root",
            "components": [{
                "id": "root",
                "component": "Button",
                "label": "Continue",
                "text": "승인",
                "action": { "event": { "name": "choice.submit" } }
            }]
        }
    })];
    let dual_btn_err = validate_wire_messages(&dual_btn_wire, &opts, A2UiReplayMode::Live)
        .expect_err("Button text prop must be checked independently of label");
    assert_eq!(dual_btn_err.code, A2UiRejectionCode::AuthorityMimicry);

    let non_text_title =
        compile_a2ui_express("root = Card(CheckBox(\"AgentFlow 검증 요약\", $/v))", &opts)
            .expect_err("forbidden title on non-Text component must be caught");
    assert_eq!(non_text_title.code, A2UiRejectionCode::AuthorityMimicry);

    let split_title = compile_a2ui_express(
        "root = Card(Row([Text(\"Action\"), Text(\"Descriptor\")]))",
        &opts,
    )
    .expect_err("split forbidden title across siblings must be caught");
    assert_eq!(split_title.code, A2UiRejectionCode::AuthorityMimicry);

    let bad_call_args = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s1",
            "root": "root",
            "components": [{
                "id": "root",
                "component": "Text",
                "text": { "@call": "upper", "args": ["not_an_object"] }
            }]
        }
    })];
    let args_err = validate_wire_messages(&bad_call_args, &opts, A2UiReplayMode::Live)
        .expect_err("@call args must be object");
    assert_eq!(args_err.code, A2UiRejectionCode::InvalidProps);

    for bad_meta_msg in [
        json!({ "version": "1.0", "createSurface": { "surfaceId": 42, "root": "root", "components": [{ "id": "root", "component": "Card" }] } }),
        json!({ "version": "1.0", "createSurface": { "surfaceId": "s1", "root": 99, "components": [{ "id": "root", "component": "Card" }] } }),
        json!({ "version": "1.0", "createSurface": { "surfaceId": "s1", "root": "root", "components": [{ "id": "root", "component": "Card", "child": 7 }] } }),
        json!({ "version": "0.9.1", "updateDataModel": { "surfaceId": "s1", "path": 123, "value": "x" } }),
    ] {
        let err = validate_wire_messages(&[bad_meta_msg], &opts, A2UiReplayMode::Live)
            .expect_err("non-string wire metadata must fail closed");
        assert_eq!(err.code, A2UiRejectionCode::InvalidLegacyRecord);
    }

    let mut bad_approval = sample_approval();
    bad_approval.approval_id = "bad id with space".to_string();
    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                A2UiSurfaceIssuer::host_template("ls3_tpl").expect("tpl"),
                A2UiReplayMode::Live,
                A2UiActorSessionKind::DesktopOwner,
            ),
            Some(&bad_approval),
        ),
        Err(A2UiActionDenyReason::InvalidApprovalRecord)
    );

    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                A2UiSurfaceIssuer::HostTemplate {
                    template_id: "   ".to_string(),
                },
                A2UiReplayMode::Live,
                A2UiActorSessionKind::DesktopOwner,
            ),
            Some(&sample_approval()),
        ),
        Err(A2UiActionDenyReason::UntrustedModelIssuer)
    );
}

#[test]
fn input_size_limits_pass_while_expansion_work_budgets_fail_closed() {
    let opts = A2UiCompileOptions::default();

    let big_str = "x".repeat(8_000);
    assert!(big_str.len() <= A2UI_MAX_STRING_LEN);
    for (depth, expected) in [
        (10, A2UiRejectionCode::DepthLimitExceeded),
        (4, A2UiRejectionCode::SizeLimitExceeded),
    ] {
        let mut nested_leaf = Value::Array(vec![json!({ "@path": "/big" }); 5]);
        for _ in 0..depth {
            nested_leaf = Value::Array(vec![nested_leaf]);
        }
        let nested_wire = vec![json!({
            "version": "1.0",
            "createSurface": {
                "surfaceId": "nested-oom-guard",
                "root": "root",
                "dataModel": { "big": big_str },
                "components": [
                    { "id": "root", "component": "Card", "child": "t1" },
                    { "id": "t1", "component": "Text", "text": nested_leaf }
                ]
            }
        })];
        assert!(serde_json::to_vec(&nested_wire).expect("serialize").len() < A2UI_MAX_SOURCE_BYTES);
        let err = validate_wire_messages(&nested_wire, &opts, A2UiReplayMode::Live)
            .expect_err("nested references must respect both depth and expanded byte limits");
        assert_eq!(err.code, expected, "depth {depth}");
    }

    let repeated_interp = "${/p}".repeat(500);
    assert!(repeated_interp.len() <= A2UI_MAX_STRING_LEN);
    let piece = "0123456789".repeat(4);
    assert!(piece.len() * 500 > A2UI_MAX_TEMPLATE_EXPAND_BYTES);
    let interp_src = format!("$/p = \"{piece}\"\nroot = Card(Text([[\"{repeated_interp}\"]]))");
    assert!(interp_src.len() < A2UI_MAX_SOURCE_BYTES);
    let interp_err = compile_a2ui_express(&interp_src, &opts)
        .expect_err("500x template interpolation must fail closed on expansion budget");
    assert_eq!(interp_err.code, A2UiRejectionCode::SizeLimitExceeded);

    let mut fanout_lines = vec!["n15 = Text(\"leaf\")".to_string()];
    for level in (0..15).rev() {
        let next = format!("n{}", level + 1);
        let refs = vec![next; 10].join(", ");
        fanout_lines.push(format!("n{level} = Column([{refs}])"));
    }
    fanout_lines.push("root = Card(n0)".to_string());
    let fanout_src = fanout_lines.join("\n");
    assert!(fanout_src.len() < A2UI_MAX_SOURCE_BYTES);
    assert!(fanout_lines.len() <= A2UI_MAX_COMPONENTS);
    let fanout_err = compile_a2ui_express(&fanout_src, &opts)
        .expect_err("16-level 10x text fanout DAG must fail closed on expansion budget");
    assert_eq!(fanout_err.code, A2UiRejectionCode::SizeLimitExceeded);

    let mut branch_nodes = Vec::new();
    let mut branch_refs = Vec::new();
    for i in 0..7 {
        branch_nodes.push(format!("b{i} = Text(?if($/f, \"a{i}\", \"b{i}\"))"));
        branch_refs.push(format!("b{i}"));
    }
    assert!((1usize << branch_refs.len()) > A2UI_MAX_COMBINATION_BUDGET);
    let combo_src = format!(
        "$/f = true\n{}\nroot = Card(Row([{}]))",
        branch_nodes.join("\n"),
        branch_refs.join(", ")
    );
    assert!(combo_src.len() < A2UI_MAX_SOURCE_BYTES);
    let combo_err = compile_a2ui_express(&combo_src, &opts)
        .expect_err("2^7 multi-branch cartesian explosion must fail closed on combination budget");
    assert_eq!(combo_err.code, A2UiRejectionCode::SizeLimitExceeded);
}

#[test]
fn shared_repeated_child_and_multi_branch_call_interleaving_catch_authority_mimicry() {
    let opts = A2UiCompileOptions::default();

    let shared_child_src = r#"
p = Text("p")
root = Card(Button(Row([Text("A"), p, p, Text("rove")]), action=Event("choice.submit")))
"#;
    let shared_err = compile_a2ui_express(shared_child_src, &opts)
        .expect_err("repeated shared child forming Approve must be caught");
    assert_eq!(shared_err.code, A2UiRejectionCode::AuthorityMimicry);

    let interleaved_btn_src = r#"
$/flag = true
root = Card(Button(Row([Text(?if($/flag, "safe", "App")), Text("rove")]), action=Event("choice.submit")))
"#;
    let interleaved_err = compile_a2ui_express(interleaved_btn_src, &opts)
        .expect_err("@call multi-branch interleaving forming Approve must be caught");
    assert_eq!(interleaved_err.code, A2UiRejectionCode::AuthorityMimicry);

    let interleaved_title_src = r#"
$/flag = true
root = Card(Row([Text(?if($/flag, "ok", "AgentFlow ")), Text("검증 요약")]))
"#;
    let title_err = compile_a2ui_express(interleaved_title_src, &opts)
        .expect_err("@call multi-branch interleaving forming forbidden title must be caught");
    assert_eq!(title_err.code, A2UiRejectionCode::AuthorityMimicry);

    let benign_branch_src = r#"
$/flag = true
root = Card(Button(Row([Text(?if($/flag, "Save", "Send")), Text(" draft")]), action=Event("form.submit")))
"#;
    let benign = compile_a2ui_express(benign_branch_src, &opts)
        .expect("benign multi-branch button compiles cleanly");
    assert_eq!(benign.root, "root");
}

#[test]
fn canonical_array_pointer_resolution_strict_action_keys_and_pre_trim_controls() {
    let opts = A2UiCompileOptions::default();

    for non_canonical_ptr in ["/urls/01", "/urls/+0"] {
        let wire = vec![json!({
            "version": "1.0",
            "createSurface": {
                "surfaceId": "ptr-check",
                "root": "root",
                "dataModel": { "urls": ["https://example.com/a.png", "https://example.com/b.png"] },
                "components": [
                    { "id": "root", "component": "Card", "child": "img" },
                    { "id": "img", "component": "Image", "url": { "@path": non_canonical_ptr } }
                ]
            }
        })];
        let err = validate_wire_messages(&wire, &opts, A2UiReplayMode::Live)
            .expect_err(non_canonical_ptr);
        assert_eq!(
            err.code,
            A2UiRejectionCode::UnsafeUrlScheme,
            "{non_canonical_ptr}"
        );
    }

    for bad_action in [
        json!({ "event": { "name": "choice.submit" }, "extra": 1 }),
        json!({ "name": "choice.submit", "extra": 1 }),
        json!({ "name": "choice.submit", "context": "not_an_object" }),
    ] {
        let wire = vec![json!({
            "version": "1.0",
            "createSurface": {
                "surfaceId": "act-check",
                "root": "root",
                "components": [{
                    "id": "root",
                    "component": "Button",
                    "label": "진행",
                    "action": bad_action
                }]
            }
        })];
        let err = validate_wire_messages(&wire, &opts, A2UiReplayMode::Live)
            .expect_err("extra outer action keys or non-object context must fail closed");
        assert_eq!(err.code, A2UiRejectionCode::InvalidAction);
    }

    let ok_name_ctx_wire = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "act-ok",
            "root": "root",
            "components": [{
                "id": "root",
                "component": "Button",
                "label": "진행",
                "action": { "name": "choice.submit", "context": { "selected": "a" } }
            }]
        }
    })];
    validate_wire_messages(&ok_name_ctx_wire, &opts, A2UiReplayMode::Live)
        .expect("name+object context action is allowed");

    for ctrl_char in ['\u{000B}', '\u{000C}', '\u{0085}'] {
        let bad_sid = format!("{ctrl_char}s1");
        let wire_sid = vec![json!({
            "version": "1.0",
            "createSurface": {
                "surfaceId": bad_sid,
                "root": "root",
                "components": [{ "id": "root", "component": "Card" }]
            }
        })];
        let err_sid = validate_wire_messages(&wire_sid, &opts, A2UiReplayMode::Live)
            .expect_err("leading control char in surfaceId must fail before trim");
        assert_eq!(err_sid.code, A2UiRejectionCode::UnsafeControlChars);

        let bad_cat = format!("{ctrl_char}agentflow.a2ui.v1");
        let wire_cat = vec![json!({
            "version": "1.0",
            "createSurface": {
                "surfaceId": "s1",
                "catalogId": bad_cat,
                "root": "root",
                "components": [{ "id": "root", "component": "Card" }]
            }
        })];
        let err_cat = validate_wire_messages(&wire_cat, &opts, A2UiReplayMode::Live)
            .expect_err("leading control char in catalogId must fail before trim");
        assert_eq!(err_cat.code, A2UiRejectionCode::UnsafeControlChars);
    }

    let bad_opts_sid = A2UiCompileOptions {
        surface_id: "\u{000B}bad".to_string(),
        ..A2UiCompileOptions::default()
    };
    let valid_wire = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "ok",
            "root": "root",
            "components": [{ "id": "root", "component": "Card" }]
        }
    })];
    assert_eq!(
        validate_wire_messages(&valid_wire, &bad_opts_sid, A2UiReplayMode::Live)
            .expect_err("invalid options.surface_id rejected upfront")
            .code,
        A2UiRejectionCode::UnsafeControlChars
    );

    let bad_opts_cat = A2UiCompileOptions {
        catalog_id: "javascript:alert(1)".to_string(),
        ..A2UiCompileOptions::default()
    };
    let valid_stored = json!({
        "kind": "choice_list",
        "title": "Pick"
    });
    assert_eq!(
        validate_stored_record(&valid_stored, &bad_opts_cat)
            .expect_err("invalid options.catalog_id rejected upfront in validate_stored_record")
            .code,
        A2UiRejectionCode::ScriptInjectionRejected
    );
}
