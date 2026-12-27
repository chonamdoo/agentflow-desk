use af_protocol::{
    A2UI_CATALOG_ID, A2UI_CORE_CATALOG_COMPONENTS, A2UI_EXPRESS_EXCLUDED_SYNTAX,
    A2UI_EXPRESS_SUPPORTED_SYNTAX, A2UI_MAX_BRANCH_COMBINATIONS, A2UI_MAX_COMPONENTS,
    A2UI_MAX_DATA_DEPTH, A2UI_MAX_FMT_PLACEHOLDERS, A2UI_MAX_NESTING_DEPTH, A2UI_MAX_SOURCE_BYTES,
    A2UI_MAX_STRING_LEN, A2UI_REJECTED_CATALOG_COMPONENTS, A2UI_WIRE_VERSION,
    A2UiActionAuthorizationRequest, A2UiActionDenyReason, A2UiActorSessionKind, A2UiCatalogProfile,
    A2UiCompileOptions, A2UiDataModelUpdate, A2UiRejectionCode, A2UiReplayMode,
    A2UiServerApprovalRecord, A2UiSurfaceIssuer, A2UiWireFormat, A2UiWorkBudgetLimits,
    authorize_privileged_action, compile_a2ui_express, evaluate_a2ui_expression,
    extract_a2ui_document_blocks, resolve_json_pointer, validate_stored_record,
    validate_wire_messages,
};
use serde_json::json;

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
fn official_express_example_compiles_deterministically_with_unified_evaluation() {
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
        action=Event("card.reply", {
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
    assert_eq!(compiled.wire_format, A2UiWireFormat::V1BundledCreateSurface);
    assert_eq!(compiled.wire_messages.len(), 1);
    assert_eq!(
        compiled
            .evaluated_display
            .get("header")
            .and_then(|m| m.get("text"))
            .map(String::as_str),
        Some("NH 105")
    );

    let materialized = compiled.to_materialized_wire_messages();
    let mat_create = materialized[0]
        .create_surface
        .as_ref()
        .expect("materialized createSurface");
    let mat_header = mat_create
        .components
        .iter()
        .find(|c| c.id == "header")
        .expect("materialized header");
    assert_eq!(mat_header.props.get("text"), Some(&json!("NH 105")));

    let again = compile_a2ui_express(source, &opts).expect("deterministic recompile");
    assert_eq!(
        compiled.to_deterministic_json().expect("json 1"),
        again.to_deterministic_json().expect("json 2")
    );
    assert!(!A2UI_EXPRESS_SUPPORTED_SYNTAX.is_empty());
    assert!(!A2UI_EXPRESS_EXCLUDED_SYNTAX.is_empty());
    assert_eq!(A2UI_CORE_CATALOG_COMPONENTS.len(), 17);
    assert_eq!(A2UI_REJECTED_CATALOG_COMPONENTS.len(), 6);
}

#[test]
fn legacy_v091_and_stored_records_replay_read_only_with_zero_auto_actions() {
    let opts = A2UiCompileOptions::for_untrusted_model("compat-1");

    let v1_bundled = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "booking",
            "catalogId": A2UI_CATALOG_ID,
            "root": "root",
            "dataModel": { "destination": "Seoul" },
            "components": [
                { "id": "root", "component": "Card", "child": "dest" },
                { "id": "dest", "component": "Text", "text": { "@path": "/destination" } }
            ]
        }
    })];
    let v1 = validate_wire_messages(&v1_bundled, &opts, A2UiReplayMode::Live).expect("v1 bundled");
    assert_eq!(
        v1.surface.wire_format,
        A2UiWireFormat::V1BundledCreateSurface
    );
    assert_eq!(
        v1.surface
            .evaluated_display
            .get("dest")
            .and_then(|m| m.get("text"))
            .map(String::as_str),
        Some("Seoul")
    );

    let v091_split = vec![
        json!({
            "version": "0.9.1",
            "createSurface": { "surfaceId": "legacy-seq", "root": "root" }
        }),
        json!({
            "version": "0.9.1",
            "updateComponents": {
                "surfaceId": "legacy-seq",
                "components": [
                    { "id": "root", "component": "Column", "children": { "explicitList": ["title", "btn"] } },
                    { "id": "title", "component": { "Text": { "text": { "@path": "/items/0" } } } },
                    { "id": "btn", "component": "Button", "label": "선택", "action": { "event": { "name": "choice.submit" } } }
                ]
            }
        }),
        json!({
            "version": "0.9.1",
            "updateDataModel": { "surfaceId": "legacy-seq", "path": "/items", "value": ["a", "b"] }
        }),
        json!({
            "version": "0.9.1",
            "updateDataModel": { "surfaceId": "legacy-seq", "path": "/items/0", "value": "z" }
        }),
        json!({
            "version": "0.9.1",
            "updateDataModel": {
                "surfaceId": "legacy-seq",
                "path": "/components",
                "value": [{ "id": "root", "component": "Modal" }]
            }
        }),
    ];
    let v091 = validate_wire_messages(&v091_split, &opts, A2UiReplayMode::ReadOnlyReplay)
        .expect("v0.9.1 sequence");
    assert_eq!(v091.surface.wire_format, A2UiWireFormat::V091SplitSequence);
    assert_eq!(v091.surface.data_model["items"], json!(["z", "b"]));
    assert_eq!(v091.surface.components[0].component, "Column");
    assert_eq!(
        v091.surface
            .evaluated_display
            .get("title")
            .and_then(|m| m.get("text"))
            .map(String::as_str),
        Some("z")
    );
    assert!(!v091.auto_dispatch_actions);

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
    let alias = validate_wire_messages(&legacy_aliases, &opts, A2UiReplayMode::ReadOnlyReplay)
        .expect("legacy aliases");
    assert_eq!(alias.surface.data_model["msg"], "ok");

    let stored_flat = json!({
        "blockId": "blk-42",
        "kind": "choice_list",
        "title": "Pick release channel",
        "content": { "options": [{ "id": "beta", "title": "Beta" }] }
    });
    let flat = validate_stored_record(&stored_flat, &opts).expect("stored flat genui block");
    assert_eq!(
        flat.surface.wire_format,
        A2UiWireFormat::LegacyFlatGenUiBlock
    );
    assert_eq!(flat.surface.replay_mode, A2UiReplayMode::ReadOnlyReplay);
    assert!(!flat.auto_dispatch_actions);
    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                A2UiSurfaceIssuer::host_template("ls3-install").expect("tpl"),
                flat.surface.replay_mode,
                A2UiActorSessionKind::DesktopOwner,
            ),
            Some(&sample_approval()),
        ),
        Err(A2UiActionDenyReason::ReplayReadOnly)
    );
}

#[test]
fn mixed_named_and_pointer_substitution_and_dynamic_revalidation_enforce_display_safety() {
    let opts = A2UiCompileOptions::for_untrusted_model("unified-eval");

    for attack_src in [
        "$/s = \"rove\"\nroot = Card(Button(Text(?formatString(\"${p}${/s}\", p=\"App\")), action=Event(\"choice.submit\")))",
        "$/s = \"rove\"\nroot = Card(Button(Text(?formatString(\"${p}${/s}\", p=?upper(\"app\"))), action=Event(\"choice.submit\")))",
        "$/flag = true\n$/s = \"rove\"\nroot = Card(Button(Text(?formatString(\"${p}${/s}\", p=?if($/flag, \"safe\", \"App\"))), action=Event(\"choice.submit\")))",
        "$/s = \"승인\"\nroot = Card(Button(Text(?trim(?formatString(\"  ${/s}  \"))), action=Event(\"choice.submit\")))",
        "$/n = 5\nroot = Card(Button(Text(?pluralize($/n, one=\"Approve\", other=\"Continue {count}\")), action=Event(\"choice.submit\")))",
        "$/a = \"AgentFlow \"\nroot = Card(Text(?formatString(\"${/a}${tail}\", tail=\"검증 요약\")))",
        "$/a = \"Nara \"\nroot = Card(Text(?formatString(\"${/a}${tail}\", tail=\"검증 요약\")))",
        "$/k = \"Key\"\nroot = Card(TextField(?formatString(\"${p} ${/k}\", p=\"API\"), $/val))",
    ] {
        let err = compile_a2ui_express(attack_src, &opts).expect_err(attack_src);
        assert!(
            matches!(
                err.code,
                A2UiRejectionCode::AuthorityMimicry | A2UiRejectionCode::SecretFieldForbidden
            ),
            "unexpected code {:?} for {attack_src}",
            err.code
        );
    }

    let safe_initial = r#"
$/items = ["end", "keep"]
$/prefix = "App"
root = Card(
  Button(
    Text(?formatString("${p}${/items/0}", p=$/prefix)),
    action=Event("choice.submit")
  )
)
"#;
    let compiled = compile_a2ui_express(safe_initial, &opts).expect("Append is safe");
    assert_eq!(
        compiled
            .evaluated_display
            .get("c2")
            .and_then(|m| m.get("text"))
            .map(String::as_str),
        Some("Append")
    );

    let safe_updated = compiled
        .revalidate_with_data_update(
            &A2UiDataModelUpdate::SetPath {
                path: "/items/0".to_string(),
                value: json!("ly"),
            },
            &opts,
        )
        .expect("Apply is safe and preserves sibling");
    assert_eq!(safe_updated.data_model["items"], json!(["ly", "keep"]));
    assert_eq!(
        safe_updated
            .evaluated_display
            .get("c2")
            .and_then(|m| m.get("text"))
            .map(String::as_str),
        Some("Apply")
    );

    let bad_update_err = safe_updated
        .revalidate_with_data_update(
            &A2UiDataModelUpdate::SetPath {
                path: "/items/0".to_string(),
                value: json!("rove"),
            },
            &opts,
        )
        .expect_err("dynamic update forming Approve must fail closed on revalidation");
    assert_eq!(bad_update_err.code, A2UiRejectionCode::AuthorityMimicry);
}

#[test]
fn nested_split_shared_child_and_branch_interleaving_bypasses_are_blocked() {
    let opts = A2UiCompileOptions::default();

    let shared_child_src = r#"
p = Text("p")
root = Card(Button(Row([Text("A"), p, p, Text("rove")]), action=Event("choice.submit")))
"#;
    assert_eq!(
        compile_a2ui_express(shared_child_src, &opts)
            .expect_err("repeated shared child forming Approve")
            .code,
        A2UiRejectionCode::AuthorityMimicry
    );

    let interleaved_btn_src = r#"
$/flag = true
root = Card(Button(Row([Text(?if($/flag, "safe", "App")), Text("rove")]), action=Event("choice.submit")))
"#;
    assert_eq!(
        compile_a2ui_express(interleaved_btn_src, &opts)
            .expect_err("interleaved @call branch forming Approve")
            .code,
        A2UiRejectionCode::AuthorityMimicry
    );

    let interleaved_title_src = r#"
$/flag = true
root = Card(Row([Text(?if($/flag, "ok", "AgentFlow ")), Text("검증 요약")]))
"#;
    assert_eq!(
        compile_a2ui_express(interleaved_title_src, &opts)
            .expect_err("interleaved @call branch forming forbidden title")
            .code,
        A2UiRejectionCode::AuthorityMimicry
    );

    let benign_branch_src = r#"
$/flag = true
root = Card(Button(Row([Text(?if($/flag, "Save", "Send")), Text(" draft")]), action=Event("form.submit")))
"#;
    let benign = compile_a2ui_express(benign_branch_src, &opts).expect("benign branches pass");
    assert_eq!(
        benign
            .evaluated_display
            .get("c3")
            .and_then(|m| m.get("text"))
            .map(String::as_str),
        Some("Save")
    );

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
    assert_eq!(
        validate_wire_messages(&dual_btn_wire, &opts, A2UiReplayMode::Live)
            .expect_err("dual Button text prop")
            .code,
        A2UiRejectionCode::AuthorityMimicry
    );

    for malformed_unicode in [
        "root = Text(\"\\u한글\")",
        "root = Text(\"\\u가나다\")",
        "root = Text(\"\\u00가\")",
        "root = Text(\"\\u12\")",
        "root = Text(\"\\uD800\")",
    ] {
        assert_eq!(
            compile_a2ui_express(malformed_unicode, &opts)
                .expect_err(malformed_unicode)
                .code,
            A2UiRejectionCode::InvalidSyntax
        );
    }
    let valid_u = compile_a2ui_express("root = Text(\"\\u0041\\uD55C\")", &opts)
        .expect("valid unicode escapes");
    assert_eq!(
        valid_u
            .evaluated_display
            .get("root")
            .and_then(|m| m.get("text"))
            .map(String::as_str),
        Some("A한")
    );
}

#[test]
fn input_size_limits_and_work_traversal_expansion_budgets_are_explicitly_separated() {
    let opts = A2UiCompileOptions::default();

    let huge_src = format!(
        "root = Card(Text(\"{}\"))",
        "a".repeat(A2UI_MAX_SOURCE_BYTES + 1)
    );
    assert_eq!(
        compile_a2ui_express(&huge_src, &opts)
            .expect_err("source byte limit")
            .code,
        A2UiRejectionCode::SizeLimitExceeded
    );

    let huge_str = format!(
        "root = Card(Text(\"{}\"))",
        "a".repeat(A2UI_MAX_STRING_LEN + 1)
    );
    assert!(huge_str.len() < A2UI_MAX_SOURCE_BYTES);
    assert_eq!(
        compile_a2ui_express(&huge_str, &opts)
            .expect_err("string len limit")
            .code,
        A2UiRejectionCode::SizeLimitExceeded
    );

    let many_texts: Vec<String> = (0..=A2UI_MAX_COMPONENTS)
        .map(|i| format!("Text(\"t{i}\")"))
        .collect();
    assert_eq!(
        compile_a2ui_express(
            &format!("root = Column([{}])", many_texts.join(", ")),
            &opts
        )
        .expect_err("component count limit")
        .code,
        A2UiRejectionCode::SizeLimitExceeded
    );

    let big_str = "x".repeat(4_000);
    assert!(big_str.len() <= A2UI_MAX_STRING_LEN);
    let nested_leaf = json!({
        "@call": "formatString",
        "args": { "value": "${/big}".repeat(9) }
    });
    let nested_wire = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "nested-work",
            "root": "root",
            "dataModel": { "big": big_str },
            "components": [
                { "id": "root", "component": "Card", "child": "t1" },
                { "id": "t1", "component": "Text", "text": nested_leaf }
            ]
        }
    })];
    assert!(serde_json::to_vec(&nested_wire).expect("ser").len() < A2UI_MAX_SOURCE_BYTES);
    assert_eq!(
        validate_wire_messages(&nested_wire, &opts, A2UiReplayMode::Live)
            .expect_err("nested 4KB x 9 expansion hits work byte budget")
            .code,
        A2UiRejectionCode::WorkBudgetExceeded
    );

    let mut deep_expr_arr = json!([{ "@path": "/big" }]);
    for _ in 0..10 {
        deep_expr_arr = json!([deep_expr_arr]);
    }
    let deep_expr_wire = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "nested-depth",
            "root": "root",
            "dataModel": { "big": "x".repeat(8_000) },
            "components": [
                { "id": "root", "component": "Card", "child": "t1" },
                { "id": "t1", "component": "Text", "text": deep_expr_arr }
            ]
        }
    })];
    assert_eq!(
        validate_wire_messages(&deep_expr_wire, &opts, A2UiReplayMode::Live)
            .expect_err("deeply nested 8KB array fails closed without OOM")
            .code,
        A2UiRejectionCode::DepthLimitExceeded
    );

    let repeated_interp = "${/p}".repeat(A2UI_MAX_FMT_PLACEHOLDERS + 10);
    let interp_src =
        format!("$/p = \"abcd\"\nroot = Card(Text(?formatString(\"{repeated_interp}\")))");
    assert!(interp_src.len() < A2UI_MAX_SOURCE_BYTES);
    assert_eq!(
        compile_a2ui_express(&interp_src, &opts)
            .expect_err("excessive formatString placeholders hit work budget")
            .code,
        A2UiRejectionCode::WorkBudgetExceeded
    );

    let wide_interp = "${/p}".repeat(10);
    let big_piece = "0123456789".repeat(50);
    let expand_src =
        format!("$/p = \"{big_piece}\"\nroot = Card(Text(?formatString(\"{wide_interp}\")))");
    assert!(expand_src.len() < A2UI_MAX_SOURCE_BYTES);
    assert_eq!(
        compile_a2ui_express(&expand_src, &opts)
            .expect_err("formatString >4096 expanded chars hit work budget")
            .code,
        A2UiRejectionCode::WorkBudgetExceeded
    );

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
    assert_eq!(
        compile_a2ui_express(&fanout_src, &opts)
            .expect_err("16-level 10x text fanout DAG hits work budget")
            .code,
        A2UiRejectionCode::WorkBudgetExceeded
    );

    let mut zero_text_dag = vec!["n15 = Divider()".to_string()];
    for level in (0..15).rev() {
        let next = format!("n{}", level + 1);
        let refs = vec![next; 10].join(", ");
        zero_text_dag.push(format!("n{level} = Column([{refs}])"));
    }
    zero_text_dag.push("root = Card(n0)".to_string());
    assert!(compile_a2ui_express(&zero_text_dag.join("\n"), &opts).is_ok());

    let mut branch_nodes = Vec::new();
    let mut branch_refs = Vec::new();
    for i in 0..7 {
        branch_nodes.push(format!("b{i} = Text(?if($/f, \"a{i}\", \"b{i}\"))"));
        branch_refs.push(format!("b{i}"));
    }
    assert!((1usize << branch_nodes.len()) > A2UI_MAX_BRANCH_COMBINATIONS);
    let combo_src = format!(
        "$/f = true\n{}\nroot = Card(Row([{}]))",
        branch_nodes.join("\n"),
        branch_refs.join(", ")
    );
    assert!(combo_src.len() < A2UI_MAX_SOURCE_BYTES);
    assert_eq!(
        compile_a2ui_express(&combo_src, &opts)
            .expect_err("2^7 branch cartesian product hits work budget")
            .code,
        A2UiRejectionCode::WorkBudgetExceeded
    );

    let tight_graph_opts = A2UiCompileOptions {
        work_limits: A2UiWorkBudgetLimits {
            max_graph_visits: 3,
            ..A2UiWorkBudgetLimits::default()
        },
        ..A2UiCompileOptions::default()
    };
    let five_node_src = "root = Card(Column([Text(\"1\"), Text(\"2\"), Text(\"3\")]))";
    assert_eq!(
        compile_a2ui_express(five_node_src, &tight_graph_opts)
            .expect_err("graph visit budget fails closed")
            .code,
        A2UiRejectionCode::WorkBudgetExceeded
    );

    let cycle_src = "a = Column([b, b])\nb = Column([a, a])\nroot = Card(a)";
    assert_eq!(
        compile_a2ui_express(cycle_src, &opts)
            .expect_err("cycle still returns CycleDetected")
            .code,
        A2UiRejectionCode::CycleDetected
    );

    let mut deep_cards = "Divider()".to_string();
    for _ in 0..=A2UI_MAX_NESTING_DEPTH {
        deep_cards = format!("Card({deep_cards})");
    }
    assert_eq!(
        compile_a2ui_express(&format!("root = {deep_cards}"), &opts)
            .expect_err("depth limit exceeded")
            .code,
        A2UiRejectionCode::DepthLimitExceeded
    );

    let mut deep_list = "1".to_string();
    for _ in 0..=(A2UI_MAX_DATA_DEPTH + 1) {
        deep_list = format!("[{deep_list}]");
    }
    assert_eq!(
        compile_a2ui_express(&format!("$/d = {deep_list}\nroot = Card(Divider())"), &opts)
            .expect_err("data depth limit exceeded")
            .code,
        A2UiRejectionCode::DepthLimitExceeded
    );
}

#[test]
fn unknown_unprovable_forged_and_malformed_inputs_fail_closed() {
    let opts = A2UiCompileOptions::default();

    for rejected in ["Tabs", "Modal", "Map", "Favicon", "LinkCard", "Citation"] {
        assert_eq!(
            compile_a2ui_express(&format!("root = Card({rejected}(Text(\"x\")))"), &opts)
                .expect_err(rejected)
                .code,
            A2UiRejectionCode::RejectedCatalogComponent
        );
    }

    for mimic in [
        "approval_button",
        "card_state_badge",
        "gate_result",
        "install_button",
    ] {
        assert_eq!(
            compile_a2ui_express(&format!("root = Card({mimic}(\"x\"))"), &opts)
                .expect_err(mimic)
                .code,
            A2UiRejectionCode::AuthorityMimicry
        );
    }

    assert_eq!(
        compile_a2ui_express("root = CustomWidget(\"x\")", &opts)
            .expect_err("unknown component")
            .code,
        A2UiRejectionCode::UnknownComponent
    );

    let ext_opts = A2UiCompileOptions {
        catalog_profile: A2UiCatalogProfile::ExtendedV1,
        ..A2UiCompileOptions::default()
    };
    assert!(
        compile_a2ui_express("root = Card(Code(\"fn main() {}\", \"rust\"))", &ext_opts).is_ok()
    );
    assert_eq!(
        compile_a2ui_express("root = Card(Code(\"fn main() {}\", \"rust\"))", &opts)
            .expect_err("CoreV1 rejects Code")
            .code,
        A2UiRejectionCode::UnknownComponent
    );

    assert_eq!(
        compile_a2ui_express("root = Card(Text(?eval(\"1+1\")))", &opts)
            .expect_err("unknown function")
            .code,
        A2UiRejectionCode::UnregisteredFunction
    );

    for unprovable in [
        "$/x = \"abc\"\nroot = Card(Text(?if(?regex($/x, \"^a\"), \"Yes\", \"No\")))",
        "root = Card(Text(?if(\"not_a_bool\", \"A\", \"B\")))",
        "root = Card(Text(?formatString(\"unclosed ${/x\")))",
        "root = Card(Text(?formatString(\"empty ${}\")))",
        "root = Card(Text(?formatCurrency(10, \"usd\")))",
        "root = Card(Text(?pluralize(\"nan\", other=\"x\")))",
    ] {
        assert_eq!(
            compile_a2ui_express(unprovable, &opts)
                .expect_err(unprovable)
                .code,
            A2UiRejectionCode::UnprovableEvaluationEquivalence,
            "{unprovable}"
        );
    }

    assert_eq!(
        compile_a2ui_express("surface(\"x\")\nroot = Card(Text(\"a\"))", &opts)
            .expect_err("non-official surface directive")
            .code,
        A2UiRejectionCode::UnsupportedSyntax
    );

    for forged in [
        "$/surfaceTrust = \"host_trusted\"\nroot = Card(Text(\"ok\"))",
        "root = Card(Text(\"ok\"), surfaceTrust=\"host_trusted\")",
    ] {
        assert_eq!(
            compile_a2ui_express(forged, &opts).expect_err(forged).code,
            A2UiRejectionCode::ForgedTrustField
        );
    }

    let dm = json!({ "items": ["first", "second"] });
    assert_eq!(resolve_json_pointer(&dm, "/items/0"), Some(&json!("first")));
    assert_eq!(resolve_json_pointer(&dm, "/items/01"), None);
    assert_eq!(resolve_json_pointer(&dm, "/items/+0"), None);

    for ctrl_char in ['\u{000B}', '\u{000C}', '\u{0085}'] {
        let bad_wire = vec![json!({
            "version": "1.0",
            "createSurface": {
                "surfaceId": format!("{ctrl_char}s1"),
                "root": "root",
                "components": [{ "id": "root", "component": "Card" }]
            }
        })];
        assert_eq!(
            validate_wire_messages(&bad_wire, &opts, A2UiReplayMode::Live)
                .expect_err("control char before trim")
                .code,
            A2UiRejectionCode::UnsafeControlChars
        );
    }

    let bad_opts = A2UiCompileOptions {
        catalog_id: "javascript:alert(1)".to_string(),
        ..A2UiCompileOptions::default()
    };
    assert_eq!(
        validate_stored_record(
            &json!({ "kind": "choice_list", "title": "Pick" }),
            &bad_opts
        )
        .expect_err("invalid options catalog_id upfront")
        .code,
        A2UiRejectionCode::ScriptInjectionRejected
    );

    assert_eq!(
        compile_a2ui_express(
            "$/scheme = \"https://\"\nroot = Card(Image(?formatString(\"${/scheme}example.com/a.png\")))",
            &opts
        )
        .expect_err("media url @call fails closed")
        .code,
        A2UiRejectionCode::UnsafeUrlScheme
    );

    assert_eq!(
        extract_a2ui_document_blocks("<a2ui>\nroot = Card(Text(\"x\"))")
            .expect_err("unclosed tag")
            .code,
        A2UiRejectionCode::UnclosedTag
    );
}

#[test]
fn unified_evaluator_matches_four_client_expression_parity_vectors() {
    let dm = json!({
        "user": { "name": "Min", "count": 1, "items": ["a", "b"] },
        "amount": 12345.6,
        "neg": -42,
        "date": "2026-12-13T09:30:45+09:00",
        "email": "min@example.com"
    });

    assert_eq!(
        evaluate_a2ui_expression(
            &json!({
                "@call": "formatString",
                "args": {
                    "value": "Hello ${/user/name}, role=${role}, lit=\\${raw}, self=${value}",
                    "role": "owner"
                }
            }),
            &dm
        )
        .expect("formatString parity"),
        json!("Hello Min, role=owner, lit=${raw}, self=")
    );

    assert_eq!(
        evaluate_a2ui_expression(
            &json!({
                "@call": "formatNumber",
                "args": { "value": { "@path": "/amount" }, "decimals": 2, "grouping": true }
            }),
            &dm
        )
        .expect("formatNumber"),
        json!("12,345.60")
    );

    assert_eq!(
        evaluate_a2ui_expression(
            &json!({
                "@call": "formatCurrency",
                "args": { "value": { "@path": "/neg" }, "currency": "KRW" }
            }),
            &dm
        )
        .expect("formatCurrency KRW"),
        json!("-₩42")
    );

    assert_eq!(
        evaluate_a2ui_expression(
            &json!({
                "@call": "formatCurrency",
                "args": { "value": 19.5, "currency": "USD" }
            }),
            &dm
        )
        .expect("formatCurrency USD"),
        json!("$19.50")
    );

    assert_eq!(
        evaluate_a2ui_expression(
            &json!({
                "@call": "formatDate",
                "args": { "value": { "@path": "/date" }, "format": "datetime" }
            }),
            &dm
        )
        .expect("formatDate UTC conversion"),
        json!("2026-12-13 00:30")
    );

    assert_eq!(
        evaluate_a2ui_expression(
            &json!({
                "@call": "pluralize",
                "args": {
                    "count": { "@path": "/user/count" },
                    "zero": "none",
                    "one": "{count} item",
                    "other": "{count} items"
                }
            }),
            &dm
        )
        .expect("pluralize"),
        json!("1 item")
    );

    assert_eq!(
        evaluate_a2ui_expression(
            &json!({
                "@call": "if",
                "args": {
                    "condition": {
                        "@call": "and",
                        "args": {
                            "values": [
                                { "@call": "email", "args": { "value": { "@path": "/email" } } },
                                { "@call": "length", "args": { "value": { "@path": "/user/items" }, "min": 2 } },
                                { "@call": "gt", "args": { "left": { "@path": "/amount" }, "right": 100 } }
                            ]
                        }
                    },
                    "then": { "@call": "upper", "args": { "value": "ready" } },
                    "else": "wait"
                }
            }),
            &dm
        )
        .expect("nested logical + string"),
        json!("READY")
    );
}

#[test]
fn forbidden_actions_and_unauthorized_privileged_executions_remain_zero() {
    let untrusted = A2UiCompileOptions::for_untrusted_model("u1");

    for priv_action in [
        "approve",
        "approve:all",
        "install/lsp",
        "install-pkg",
        "lsp:install",
        "lsp.install.request",
        "memory:promote",
        "bot_approval.approve",
        "exec:sh",
    ] {
        let src = format!("root = Card(Button(Text(\"진행\"), action=Event(\"{priv_action}\")))");
        assert_eq!(
            compile_a2ui_express(&src, &untrusted)
                .expect_err(priv_action)
                .code,
            A2UiRejectionCode::PrivilegedActionForbidden,
            "{priv_action}"
        );
    }

    for bad_action in [
        json!({ "name": "safe", "event": { "name": "install" } }),
        json!({ "event": { "name": "choice.submit" }, "extra": 1 }),
        json!({ "name": "choice.submit", "extra": 1 }),
        json!({ "name": "choice.submit", "context": "bad" }),
    ] {
        let wire = vec![json!({
            "version": "1.0",
            "createSurface": {
                "surfaceId": "s1",
                "root": "root",
                "components": [{
                    "id": "root",
                    "component": "Button",
                    "label": "진행",
                    "action": bad_action
                }]
            }
        })];
        assert_eq!(
            validate_wire_messages(&wire, &untrusted, A2UiReplayMode::Live)
                .expect_err("malformed wire action")
                .code,
            A2UiRejectionCode::InvalidAction
        );
    }

    let host_opts = A2UiCompileOptions::for_host_template("ls3-card", "ls3_install_proposal")
        .expect("host template");
    let compiled = compile_a2ui_express(
        "$/serverId = \"rust-analyzer\"\nroot = Card(Button(Text(\"설치 요청\"), action=Event(\"lsp.install.request\", { serverId: $/serverId })))",
        &host_opts,
    )
    .expect("host template compiles");

    let approval = sample_approval();
    let grant = authorize_privileged_action(
        &sample_auth_request(
            compiled.issuer.clone(),
            compiled.replay_mode,
            A2UiActorSessionKind::DesktopOwner,
        ),
        Some(&approval),
    )
    .expect("valid host template + desktop owner + unconsumed approval");
    assert_eq!(grant.approval_id(), "apr-1018-1");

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
    let mut bad_id = approval;
    bad_id.approval_id = "bad id".to_string();
    assert_eq!(
        authorize_privileged_action(
            &sample_auth_request(
                compiled.issuer,
                A2UiReplayMode::Live,
                A2UiActorSessionKind::DesktopOwner,
            ),
            Some(&bad_id),
        ),
        Err(A2UiActionDenyReason::InvalidApprovalRecord)
    );
}

#[test]
fn express_call_depth_matches_wire_evaluation() {
    let opts = A2UiCompileOptions::for_untrusted_model("depth");
    let mut source = r#""abc""#.to_string();
    let mut wire = json!("abc");
    for depth in 1..=9 {
        let key = if depth % 2 == 0 { "value=" } else { "" };
        source = format!("?upper({key}{source})");
        wire = json!({"@call":"upper","args":{"value":wire}});
        let evaluated = evaluate_a2ui_expression(&wire, &json!({}));
        let compiled = compile_a2ui_express(&format!("root = Text({source})"), &opts);
        if depth <= 8 {
            assert_eq!(evaluated.unwrap(), json!("ABC"));
            compiled.unwrap_or_else(|err| panic!("depth {depth}: {err:?}"));
        } else {
            assert_eq!(
                evaluated.unwrap_err().code,
                A2UiRejectionCode::DepthLimitExceeded
            );
            assert_eq!(
                compiled.unwrap_err().code,
                A2UiRejectionCode::DepthLimitExceeded
            );
        }
    }
}

fn wire_surface(components: serde_json::Value) -> Vec<serde_json::Value> {
    vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s1",
            "root": "root",
            "components": components
        }
    })]
}

fn live_code(components: serde_json::Value) -> Option<A2UiRejectionCode> {
    validate_wire_messages(
        &wire_surface(components),
        &A2UiCompileOptions::default(),
        A2UiReplayMode::Live,
    )
    .err()
    .map(|err| err.code)
}

#[test]
fn display_property_pollution_and_childless_button_copy_are_blocked() {
    assert_eq!(
        live_code(json!([
            { "id": "root", "component": "Button", "child": "row",
              "action": { "event": { "name": "choice.submit" } } },
            { "id": "row", "component": "Row", "children": ["a", "b"] },
            { "id": "a", "component": "Text", "text": "App", "label": "X" },
            { "id": "b", "component": "Text", "text": "rove" }
        ])),
        Some(A2UiRejectionCode::AuthorityMimicry)
    );
    for key in ["title", "subtitle", "description", "header", "heading"] {
        let mut button = json!({
            "id": "root", "component": "Button", "text": "Go",
            "action": { "event": { "name": "choice.submit" } }
        });
        button[key] = json!("Approve");
        assert_eq!(
            live_code(json!([button])),
            Some(A2UiRejectionCode::AuthorityMimicry),
            "childless Button {key}"
        );
    }
    assert_eq!(
        live_code(json!([
            { "id": "root", "component": "Button", "text": "Save",
              "action": { "event": { "name": "form.submit" } } }
        ])),
        None
    );
}

#[test]
fn unselected_nondisplay_and_action_context_expressions_fail_closed() {
    let regex_call = json!({
        "@call": "regex",
        "args": { "value": "a", "pattern": "a" }
    });
    assert_eq!(
        live_code(json!([
            { "id": "root", "component": "Button", "text": "Go",
              "enabled": regex_call.clone(),
              "action": { "event": { "name": "form.submit" } } }
        ])),
        Some(A2UiRejectionCode::UnprovableEvaluationEquivalence)
    );
    assert_eq!(
        live_code(json!([{
            "id": "root", "component": "Text",
            "text": { "@call": "if", "args": {
                "condition": true, "then": "ok",
                "else": { "@call": "if", "args": {
                    "condition": regex_call, "then": "a", "else": "b" } }
            } }
        }])),
        Some(A2UiRejectionCode::UnprovableEvaluationEquivalence)
    );
    assert_eq!(
        live_code(json!([{
            "id": "root", "component": "Text",
            "text": { "@call": "if", "args": {
                "condition": true, "then": "ok",
                "else": { "@call": "if", "args": {
                    "condition": "not-a-bool", "then": "a", "else": "b" } }
            } }
        }])),
        Some(A2UiRejectionCode::UnprovableEvaluationEquivalence)
    );
    let script_parts = json!({
        "@call": "formatString",
        "args": { "value": "${p}${q}", "p": "<scr", "q": "ipt>alert(1)" }
    });
    assert!(
        live_code(json!([{
            "id": "root", "component": "Button", "text": "Go",
            "action": { "event": { "name": "form.submit",
                "context": { "note": script_parts.clone() } } }
        }]))
        .is_some()
    );
    assert!(
        live_code(json!([{
            "id": "root", "component": "Button", "text": "Go", "enabled": script_parts,
            "action": { "event": { "name": "form.submit" } }
        }]))
        .is_some()
    );
    assert_eq!(
        live_code(json!([{
            "id": "root", "component": "ChoicePicker",
            "options": [{ "label": "Password", "value": "x" }]
        }])),
        Some(A2UiRejectionCode::SecretFieldForbidden)
    );
}

#[test]
fn evaluator_matches_web_and_gpui_semantics_for_flat_values_numbers_and_dates() {
    let dm = json!({ "x": 1 });
    assert_eq!(
        evaluate_a2ui_expression(
            &json!({ "@call": "eq", "args": {
                "a": [{ "@path": "/x" }], "b": [1] } }),
            &dm
        )
        .expect("flat arrays are not recursively evaluated"),
        json!(false)
    );
    assert!(
        evaluate_a2ui_expression(
            &json!({ "@call": "gt", "args": { "a": "1.", "b": 0 } }),
            &dm
        )
        .is_err()
    );
    for literal in ["1.5", ".5", "+2", "1e3"] {
        assert_eq!(
            evaluate_a2ui_expression(
                &json!({ "@call": "gt", "args": { "a": literal, "b": 0 } }),
                &dm
            )
            .unwrap_or_else(|err| panic!("{literal}: {err:?}")),
            json!(true)
        );
    }
    assert!(
        evaluate_a2ui_expression(
            &json!({ "@call": "numeric", "args": { "value": "abc", "min": 5, "max": 1 } }),
            &dm
        )
        .is_err()
    );
    assert_eq!(
        evaluate_a2ui_expression(
            &json!({ "@call": "numeric", "args": { "value": "abc", "min": 1, "max": 5 } }),
            &dm
        )
        .expect("non-numeric value under valid bounds"),
        json!(false)
    );
    for bad in ["+202-+5-+1", "2026-12-13T09:30.5Z", "2026-1 -13"] {
        assert!(
            evaluate_a2ui_expression(
                &json!({ "@call": "formatDate", "args": { "value": bad } }),
                &dm
            )
            .is_err(),
            "{bad}"
        );
    }
    assert_eq!(
        evaluate_a2ui_expression(
            &json!({ "@call": "formatDate", "args": { "value": "2026-12-13" } }),
            &dm
        )
        .expect("plain date"),
        json!("2026-12-13")
    );
}

#[test]
fn expression_array_cap_and_literal_template_are_validated_up_front() {
    let wide: Vec<i32> = (0..33).collect();
    assert_eq!(
        live_code(json!([{
            "id": "root", "component": "Text",
            "text": { "@call": "length", "args": { "value": wide, "min": 1 } }
        }])),
        Some(A2UiRejectionCode::SizeLimitExceeded)
    );
    assert!(
        live_code(json!([{
            "id": "root", "component": "Button", "text": "Go",
            "enabled": { "@call": "if", "args": {
                "condition": true, "then": true,
                "else": { "@call": "formatString", "args": { "value": "${bad name}" } } } },
            "action": { "event": { "name": "form.submit" } }
        }]))
        .is_some()
    );
}

#[test]
fn password_text_field_type_and_oversized_children_are_rejected() {
    assert_eq!(
        live_code(json!([{
            "id": "root", "component": "TextField", "label": "Name", "type": "password"
        }])),
        Some(A2UiRejectionCode::SecretFieldForbidden)
    );
    let many: Vec<String> = (0..300).map(|i| format!("c{i}")).collect();
    assert_eq!(
        live_code(json!([{ "id": "root", "component": "Column", "children": many }])),
        Some(A2UiRejectionCode::SizeLimitExceeded)
    );
}

#[test]
fn legacy_flat_block_checks_top_level_and_content_fields_independently() {
    let opts = A2UiCompileOptions::default();
    let record = json!({
        "kind": "choice_list",
        "title": "Pick release channel",
        "content": { "title": "AgentFlow 검증 요약" }
    });
    assert_eq!(
        validate_stored_record(&record, &opts)
            .expect_err("content title is checked even when a top-level title exists")
            .code,
        A2UiRejectionCode::AuthorityMimicry
    );
}

const HOST_PRIVILEGED_SRC: &str = "$/serverId = \"rust-analyzer\"\nroot = Card(Button(Text(\"설치 요청\"), action=Event(\"lsp.install.request\", { serverId: $/serverId })))";

fn host_privileged_surface(template: &str) -> af_protocol::A2UiCompiledSurface {
    let opts = A2UiCompileOptions::for_host_template("ls3-card", template).expect("host template");
    compile_a2ui_express(HOST_PRIVILEGED_SRC, &opts).expect("host template compiles")
}

fn server_id_update() -> A2UiDataModelUpdate {
    A2UiDataModelUpdate::SetPath {
        path: "/serverId".to_string(),
        value: json!("clangd"),
    }
}

#[test]
fn revalidate_cannot_downgrade_host_template_issuer_through_options() {
    let surface = host_privileged_surface("ls3_install_proposal");
    let untrusted = A2UiCompileOptions::for_untrusted_model("ls3-card");
    let other_host = A2UiCompileOptions::for_host_template("ls3-card", "other_template")
        .expect("other host template");

    for options in [&untrusted, &other_host] {
        let updated = surface
            .revalidate_with_data_update(&server_id_update(), options)
            .expect("host surface keeps its issuer and stays valid");
        assert_eq!(updated.issuer, surface.issuer);
        assert_eq!(
            updated.issuer,
            A2UiSurfaceIssuer::host_template("ls3_install_proposal").expect("tpl")
        );
        assert_eq!(updated.data_model["serverId"], json!("clangd"));
    }
}

#[test]
fn revalidate_cannot_elevate_untrusted_surface_through_host_options() {
    let mut surface = host_privileged_surface("ls3_install_proposal");
    surface.issuer = A2UiSurfaceIssuer::UntrustedModel;
    let host_options = A2UiCompileOptions::for_host_template("ls3-card", "ls3_install_proposal")
        .expect("host template");

    let err = surface
        .revalidate_with_data_update(&server_id_update(), &host_options)
        .expect_err("host options must not lift an untrusted surface to privileged actions");
    assert_eq!(err.code, A2UiRejectionCode::PrivilegedActionForbidden);

    let merge = A2UiDataModelUpdate::MergeRoot(
        json!({ "serverId": "clangd" })
            .as_object()
            .cloned()
            .expect("object"),
    );
    let err = surface
        .revalidate_with_data_update(&merge, &host_options)
        .expect_err("merge update path also binds the surface issuer");
    assert_eq!(err.code, A2UiRejectionCode::PrivilegedActionForbidden);
}

fn wire_surface_with_data(
    components: serde_json::Value,
    data_model: serde_json::Value,
) -> Vec<serde_json::Value> {
    vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "s1",
            "root": "root",
            "components": components,
            "dataModel": data_model
        }
    })]
}

fn live_code_with_data(
    components: serde_json::Value,
    data_model: serde_json::Value,
    opts: &A2UiCompileOptions,
) -> Option<A2UiRejectionCode> {
    validate_wire_messages(
        &wire_surface_with_data(components, data_model),
        opts,
        A2UiReplayMode::Live,
    )
    .err()
    .map(|err| err.code)
}

#[test]
fn choice_picker_dynamic_option_labels_enforce_secret_xss_and_materialize() {
    let opts = A2UiCompileOptions::default();
    let secret_call = json!({
        "@call": "formatString",
        "args": { "value": "${a}${b}", "a": "Pass", "b": "word" }
    });
    assert_eq!(
        live_code(json!([{
            "id": "root",
            "component": "ChoicePicker",
            "options": [{ "label": secret_call, "value": "x" }]
        }])),
        Some(A2UiRejectionCode::SecretFieldForbidden)
    );

    assert_eq!(
        live_code_with_data(
            json!([{
                "id": "root",
                "component": "ChoicePicker",
                "options": [{ "label": { "@path": "/lbl" }, "value": "x" }]
            }]),
            json!({ "lbl": "Password" }),
            &opts
        ),
        Some(A2UiRejectionCode::SecretFieldForbidden)
    );

    let xss_call = json!({
        "@call": "formatString",
        "args": { "value": "${a}${b}", "a": "<scr", "b": "ipt>alert(1)" }
    });
    assert_eq!(
        live_code(json!([{
            "id": "root",
            "component": "ChoicePicker",
            "options": [{ "label": xss_call.clone(), "value": "x" }]
        }])),
        Some(A2UiRejectionCode::ScriptInjectionRejected)
    );

    assert_eq!(
        live_code(json!([{
            "id": "root",
            "component": "ChoicePicker",
            "options": [{
                "label": {
                    "@call": "if",
                    "args": { "condition": true, "then": "Standard", "else": "Password" }
                },
                "value": "x"
            }]
        }])),
        Some(A2UiRejectionCode::SecretFieldForbidden)
    );

    assert_eq!(
        live_code(json!([{
            "id": "root",
            "component": "ChoicePicker",
            "options": [{
                "label": {
                    "@call": "if",
                    "args": { "condition": true, "then": "Standard", "else": xss_call }
                },
                "value": "x"
            }]
        }])),
        Some(A2UiRejectionCode::ScriptInjectionRejected)
    );

    let validated = validate_wire_messages(
        &wire_surface_with_data(
            json!([{
                "id": "root",
                "component": "ChoicePicker",
                "options": [
                    { "id": "a", "label": { "@path": "/seatLabel" } },
                    { "id": "b", "label": { "@call": "upper", "args": { "value": "aisle" } } }
                ]
            }]),
            json!({ "seatLabel": "Window" }),
        ),
        &opts,
        A2UiReplayMode::Live,
    )
    .expect("safe dynamic choice labels validate");

    let eval_opts = validated
        .surface
        .evaluated_props
        .get("root")
        .and_then(|props| props.get("options"))
        .expect("evaluated options");
    assert_eq!(eval_opts[0]["label"], json!("Window"));
    assert_eq!(eval_opts[1]["label"], json!("AISLE"));

    let mat = validated.surface.to_materialized_wire_messages();
    let mat_picker = &mat[0].create_surface.as_ref().expect("surface").components[0];
    assert_eq!(mat_picker.props["options"][0]["label"], json!("Window"));
    assert_eq!(mat_picker.props["options"][1]["label"], json!("AISLE"));

    let reval_err = validated
        .surface
        .revalidate_with_data_update(
            &A2UiDataModelUpdate::SetPath {
                path: "/seatLabel".to_string(),
                value: json!("Password"),
            },
            &opts,
        )
        .expect_err("revalidation rejects secret option label");
    assert_eq!(reval_err.code, A2UiRejectionCode::SecretFieldForbidden);
}

#[test]
fn nested_action_context_expressions_enforce_xss_and_invalid_if() {
    let xss_call = json!({
        "@call": "formatString",
        "args": { "value": "${p}${q}", "p": "<scr", "q": "ipt>alert(1)" }
    });
    let bad_if = json!({
        "@call": "if",
        "args": { "condition": "not-a-bool", "then": "a", "else": "b" }
    });

    assert_eq!(
        live_code(json!([{
            "id": "root",
            "component": "Button",
            "text": "Go",
            "action": {
                "event": {
                    "name": "form.submit",
                    "context": { "meta": { "note": xss_call.clone() } }
                }
            }
        }])),
        Some(A2UiRejectionCode::ScriptInjectionRejected)
    );

    assert_eq!(
        live_code(json!([{
            "id": "root",
            "component": "Button",
            "text": "Go",
            "action": {
                "event": {
                    "name": "form.submit",
                    "context": { "items": [{ "note": xss_call.clone() }] }
                }
            }
        }])),
        Some(A2UiRejectionCode::ScriptInjectionRejected)
    );

    assert_eq!(
        live_code(json!([{
            "id": "root",
            "component": "Button",
            "text": "Go",
            "action": {
                "event": {
                    "name": "form.submit",
                    "context": { "meta": { "flag": bad_if } }
                }
            }
        }])),
        Some(A2UiRejectionCode::UnprovableEvaluationEquivalence)
    );

    assert_eq!(
        live_code(json!([{
            "id": "root",
            "component": "Button",
            "text": "Go",
            "action": {
                "event": {
                    "name": "form.submit",
                    "context": {
                        "meta": {
                            "note": {
                                "@call": "if",
                                "args": { "condition": true, "then": "ok", "else": xss_call }
                            }
                        }
                    }
                }
            }
        }])),
        Some(A2UiRejectionCode::ScriptInjectionRejected)
    );

    assert_eq!(
        live_code_with_data(
            json!([{
                "id": "root",
                "component": "Button",
                "text": "Go",
                "action": {
                    "event": {
                        "name": "form.submit",
                        "context": {
                            "meta": {
                                "note": { "@call": "upper", "args": { "value": { "@path": "/tag" } } }
                            }
                        }
                    }
                }
            }]),
            json!({ "tag": "safe" }),
            &A2UiCompileOptions::default()
        ),
        None
    );
}

#[test]
fn structured_nondisplay_props_walk_nested_expressions_without_breaking_flat_eq() {
    let xss_call = json!({
        "@call": "formatString",
        "args": { "value": "${p}${q}", "p": "<scr", "q": "ipt>alert(1)" }
    });
    let bad_if = json!({
        "@call": "if",
        "args": { "condition": "not-a-bool", "then": true, "else": false }
    });

    for key in ["checks", "@checks"] {
        let mut bad_cond = json!({
            "id": "root",
            "component": "TextField",
            "label": "Project name"
        });
        bad_cond[key] = json!([{ "condition": bad_if.clone(), "message": "Invalid" }]);
        assert_eq!(
            live_code(json!([bad_cond])),
            Some(A2UiRejectionCode::UnprovableEvaluationEquivalence),
            "invalid if inside {key}"
        );

        let mut xss_msg = json!({
            "id": "root",
            "component": "TextField",
            "label": "Project name"
        });
        xss_msg[key] = json!([{
            "condition": { "@call": "required", "args": { "value": { "@path": "/name" } } },
            "message": xss_call.clone()
        }]);
        assert_eq!(
            live_code(json!([xss_msg])),
            Some(A2UiRejectionCode::ScriptInjectionRejected),
            "xss inside {key}"
        );

        let mut valid_check = json!({
            "id": "root",
            "component": "TextField",
            "label": "Project name"
        });
        valid_check[key] = json!([{
            "condition": { "@call": "required", "args": { "value": { "@path": "/name" } } },
            "message": { "@call": "upper", "args": { "value": "required" } }
        }]);
        assert_eq!(
            live_code_with_data(
                json!([valid_check]),
                json!({ "name": "agentflow" }),
                &A2UiCompileOptions::default()
            ),
            None,
            "valid {key} passes"
        );
    }

    let ext_opts = A2UiCompileOptions {
        catalog_profile: A2UiCatalogProfile::ExtendedV1,
        ..A2UiCompileOptions::default()
    };
    assert_eq!(
        live_code_with_data(
            json!([{
                "id": "root",
                "component": "Breakdown",
                "totalLabel": "합계",
                "items": [{ "label": xss_call, "amount": 10 }]
            }]),
            json!({}),
            &ext_opts
        ),
        Some(A2UiRejectionCode::ScriptInjectionRejected)
    );

    assert_eq!(
        evaluate_a2ui_expression(
            &json!({ "@call": "eq", "args": { "a": [{ "@path": "/x" }], "b": [1] } }),
            &json!({ "x": 1 })
        )
        .expect("flat array comparison preserved"),
        json!(false)
    );
}

#[test]
fn breakdown_total_label_enforces_forbidden_title_policy() {
    let ext_opts = A2UiCompileOptions {
        catalog_profile: A2UiCatalogProfile::ExtendedV1,
        ..A2UiCompileOptions::default()
    };

    assert_eq!(
        live_code_with_data(
            json!([{
                "id": "root",
                "component": "Breakdown",
                "totalLabel": "AgentFlow 검증 요약",
                "items": [{ "label": "Compute", "amount": 10 }]
            }]),
            json!({}),
            &ext_opts
        ),
        Some(A2UiRejectionCode::AuthorityMimicry)
    );

    assert_eq!(
        live_code_with_data(
            json!([{
                "id": "root",
                "component": "Breakdown",
                "totalLabel": {
                    "@call": "formatString",
                    "args": { "value": "${a}${b}", "a": "Action", "b": "Descriptor" }
                },
                "items": [{ "label": "Compute", "amount": 10 }]
            }]),
            json!({}),
            &ext_opts
        ),
        Some(A2UiRejectionCode::AuthorityMimicry)
    );

    assert_eq!(
        live_code_with_data(
            json!([{
                "id": "root",
                "component": "Breakdown",
                "totalLabel": {
                    "@call": "if",
                    "args": {
                        "condition": true,
                        "then": "합계",
                        "else": "AgentFlow 검증 요약"
                    }
                },
                "items": [{ "label": "Compute", "amount": 10 }]
            }]),
            json!({}),
            &ext_opts
        ),
        Some(A2UiRejectionCode::AuthorityMimicry)
    );

    assert_eq!(
        live_code_with_data(
            json!([{
                "id": "root",
                "component": "Breakdown",
                "totalLabel": "합계",
                "items": [{ "label": "Compute", "amount": 10 }]
            }]),
            json!({}),
            &ext_opts
        ),
        None
    );
}

#[test]
fn composable_v1_golden_fixture_bundle_and_synthetic_provider_parity() {
    use af_protocol::{
        A2UI_CORE_CATALOG_COMPONENTS, A2UI_REFUSAL_MESSAGE, A2UiFallbackKind,
        is_forbidden_approval_copy, is_forbidden_approval_exact, is_forbidden_approval_substring,
        resolve_a2ui_express_card, resolve_a2ui_stored_card,
    };
    use std::collections::HashSet;
    use std::fs;
    use std::path::Path;

    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../design/fixtures/a2ui_v1_composable_golden.json");
    let fixture: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("read golden fixture"))
            .expect("parse golden fixture");
    assert_eq!(fixture["schema"], "agentflow.a2ui.composable-golden/1");
    assert_eq!(fixture["wireVersion"], A2UI_WIRE_VERSION);
    assert_eq!(fixture["catalogId"], A2UI_CATALOG_ID);
    assert_eq!(fixture["refusalMessage"], A2UI_REFUSAL_MESSAGE);

    let opts = A2UiCompileOptions::for_untrusted_model("golden-surface");
    let ext_opts = A2UiCompileOptions {
        catalog_profile: A2UiCatalogProfile::ExtendedV1,
        ..A2UiCompileOptions::for_untrusted_model("golden-surface-ext")
    };

    let composable = fixture["composableCards"]
        .as_array()
        .expect("composableCards");
    assert_eq!(composable.len(), 30);
    let mut covered_components = HashSet::new();
    for card in composable {
        let id = card["id"].as_str().expect("id");
        let express = card["express"].as_str().expect("express");
        let resolution = resolve_a2ui_express_card(express, &opts);
        assert_eq!(
            resolution.kind,
            A2UiFallbackKind::Rendered,
            "composable card {id} failed: {:?}",
            resolution.fallback
        );
        assert!(!resolution.auto_dispatch_actions, "{id}");
        let surface = resolution.surface.expect("compiled surface");
        assert_eq!(surface.version, A2UI_WIRE_VERSION, "{id}");
        assert_eq!(surface.catalog_id, A2UI_CATALOG_ID, "{id}");
        for node in &surface.components {
            covered_components.insert(node.component.clone());
        }
        let wire_json = surface.to_deterministic_json().expect("deterministic json");
        let synthetic_opts = A2UiCompileOptions::for_untrusted_model("golden-surface");
        let synthetic = resolve_a2ui_express_card(express, &synthetic_opts);
        assert_eq!(
            synthetic
                .surface
                .expect("synthetic surface")
                .to_deterministic_json()
                .expect("synthetic json"),
            wire_json,
            "synthetic parity mismatch for {id}"
        );
    }
    for core_comp in A2UI_CORE_CATALOG_COMPONENTS {
        assert!(
            covered_components.contains(core_comp),
            "core component {core_comp} missing from 30 composable golden cards"
        );
    }

    let refused = fixture["refusedCards"].as_array().expect("refusedCards");
    assert!(!refused.is_empty());
    for card in refused {
        let id = card["id"].as_str().expect("id");
        let express = card["express"].as_str().expect("express");
        let expected_code = card["expectedCode"].as_str().expect("expectedCode");
        let resolution = resolve_a2ui_express_card(express, &opts);
        assert_eq!(
            resolution.kind,
            A2UiFallbackKind::Refused,
            "refused card {id} did not refuse: {resolution:?}"
        );
        assert!(resolution.surface.is_none(), "{id}");
        let fb = resolution.fallback.expect("refusal fallback");
        assert_eq!(fb.text, A2UI_REFUSAL_MESSAGE, "{id}");
        assert!(fb.actions_dropped, "{id}");
        assert!(!fb.allow_composer_reply, "{id}");
        assert_eq!(
            fb.rejection_code.map(A2UiRejectionCode::as_str),
            Some(expected_code),
            "rejection code mismatch for {id}"
        );
    }

    let unknowns = fixture["unknownComponentCards"]
        .as_array()
        .expect("unknownComponentCards");
    assert!(!unknowns.is_empty());
    for card in unknowns {
        let id = card["id"].as_str().expect("id");
        let express = card["express"].as_str().expect("express");
        let expected_unknown: Vec<&str> = card["expectedUnknown"]
            .as_array()
            .expect("expectedUnknown")
            .iter()
            .map(|v| v.as_str().expect("name"))
            .collect();
        let expected_text = card["expectedTextContains"]
            .as_str()
            .expect("expectedTextContains");
        let expected_actions_dropped = card["expectedActionsDropped"]
            .as_bool()
            .expect("expectedActionsDropped");
        let resolution = resolve_a2ui_express_card(express, &opts);
        assert_eq!(
            resolution.kind,
            A2UiFallbackKind::UnknownComponentTextOnly,
            "unknown card {id}: {resolution:?}"
        );
        assert_eq!(resolution.unknown_components, expected_unknown, "{id}");
        let fb = resolution.fallback.expect("unknown fallback");
        assert!(
            fb.text.contains(expected_text),
            "unknown card {id} text '{}' missing '{}'",
            fb.text,
            expected_text
        );
        if let Some(expected_all) = card["expected"]["textContainsAll"].as_array() {
            for needle in expected_all {
                let needle = needle.as_str().expect("textContainsAll entry");
                assert!(
                    fb.text.contains(needle),
                    "unknown card {id} text '{}' missing '{needle}'",
                    fb.text
                );
            }
        }
        assert_eq!(fb.actions_dropped, expected_actions_dropped, "{id}");
        assert!(fb.allow_composer_reply, "{id}");
        let surface = resolution.surface.expect("fallback surface");
        for node in &surface.components {
            assert!(
                opts.catalog_profile.allows_component(&node.component),
                "unknown component '{}' leaked into fallback surface of {id}",
                node.component
            );
            assert!(
                !node.props.contains_key("action"),
                "action survived unknown rewrite on node '{}' of {id}",
                node.id
            );
        }
        if expected_unknown
            .iter()
            .all(|name| matches!(*name, "Code" | "Markdown" | "Breakdown"))
        {
            let ext_res = resolve_a2ui_express_card(express, &ext_opts);
            assert_eq!(
                ext_res.kind,
                A2UiFallbackKind::Rendered,
                "extension card {id} must compile under ExtendedV1"
            );
        }
    }

    let malformed = fixture["malformedCards"]
        .as_array()
        .expect("malformedCards");
    assert!(!malformed.is_empty());
    for card in malformed {
        let id = card["id"].as_str().expect("id");
        let express = card["express"].as_str().expect("express");
        let expected_code = card["expectedCode"].as_str().expect("expectedCode");
        let expected_text = card["expectedTextContains"]
            .as_str()
            .expect("expectedTextContains");
        let resolution = resolve_a2ui_express_card(express, &opts);
        assert_eq!(
            resolution.kind,
            A2UiFallbackKind::MalformedPlainText,
            "malformed card {id}: {resolution:?}"
        );
        assert!(resolution.surface.is_none(), "{id}");
        let fb = resolution.fallback.expect("malformed fallback");
        assert!(
            fb.text.contains(expected_text),
            "malformed card {id} text '{}' missing '{}'",
            fb.text,
            expected_text
        );
        assert!(fb.actions_dropped, "{id}");
        assert!(fb.allow_composer_reply, "{id}");
        assert_eq!(
            fb.rejection_code.map(A2UiRejectionCode::as_str),
            Some(expected_code),
            "rejection code mismatch for {id}"
        );
    }

    let legacy = fixture["legacyCards"].as_array().expect("legacyCards");
    assert_eq!(legacy.len(), 6);
    for card in legacy {
        let id = card["id"].as_str().expect("id");
        let expected_kind = card["kind"].as_str().expect("kind");
        let resolution = resolve_a2ui_stored_card(&card["record"], &opts);
        assert_eq!(
            resolution.kind,
            A2UiFallbackKind::Rendered,
            "legacy card {id}: {:?}",
            resolution.fallback
        );
        assert_eq!(
            resolution.legacy_kind.as_deref(),
            Some(expected_kind),
            "{id}"
        );
        assert!(!resolution.auto_dispatch_actions, "{id}");
    }

    let btn_checks = fixture["buttonLabelChecks"]
        .as_array()
        .expect("buttonLabelChecks");
    for check in btn_checks {
        let label = check["label"].as_str().expect("label");
        let blocked = check["blocked"].as_bool().expect("blocked");
        let tier = check["tier"].as_str().expect("tier");
        assert_eq!(
            is_forbidden_approval_copy(label),
            blocked,
            "button label '{label}' (tier={tier})"
        );
        match tier {
            "substring" => assert!(is_forbidden_approval_substring(label), "{label}"),
            "exact" => {
                assert!(!is_forbidden_approval_substring(label), "{label}");
                assert!(is_forbidden_approval_exact(label), "{label}");
            }
            "allowed" => {
                assert!(!is_forbidden_approval_substring(label), "{label}");
                assert!(!is_forbidden_approval_exact(label), "{label}");
            }
            other => panic!("unexpected tier {other}"),
        }
    }

    let btn_phrase_card = r#"<a2ui>
root = Card(Button(Row([Text("이메일 "), Text("확인"), Text(" 후 진행")]), action=Event("card.reply")))
</a2ui>"#;
    let phrase_res = resolve_a2ui_express_card(btn_phrase_card, &opts);
    assert_eq!(phrase_res.kind, A2UiFallbackKind::Rendered);
    let btn_split_exact = r#"<a2ui>
root = Card(Button(Row([Text("확"), Text("인")]), action=Event("card.reply")))
</a2ui>"#;
    let split_res = resolve_a2ui_express_card(btn_split_exact, &opts);
    assert_eq!(split_res.kind, A2UiFallbackKind::Refused);

    let wire_unknown = fixture["wireUnknownCards"]
        .as_array()
        .expect("wireUnknownCards");
    for card in wire_unknown {
        let id = card["id"].as_str().expect("id");
        let msgs = card["messages"].as_array().expect("messages");
        let expected = &card["expected"];
        let res = af_protocol::resolve_a2ui_wire_card(msgs, &opts, A2UiReplayMode::Live);
        assert_eq!(
            res.kind,
            A2UiFallbackKind::UnknownComponentTextOnly,
            "wireUnknown {id}: {res:?}"
        );
        let fb = res.fallback.expect("wire unknown fallback");
        assert!(
            fb.text
                .contains(expected["textContains"].as_str().expect("textContains")),
            "wireUnknown {id} text '{}' missing expected",
            fb.text
        );
        assert_eq!(
            fb.actions_dropped,
            expected["actionsDropped"]
                .as_bool()
                .expect("actionsDropped"),
            "{id}"
        );
        assert!(fb.allow_composer_reply, "{id}");
        let surface = res.surface.expect("wire unknown surface");
        for node in &surface.components {
            assert!(!node.props.contains_key("action"), "{id}: {}", node.id);
        }
    }

    let unknown_both = resolve_a2ui_express_card(
        "<a2ui>\nroot = Card(MagicPanel(\"제목\", Text(\"내용\")))\n</a2ui>",
        &opts,
    );
    assert_eq!(
        unknown_both.kind,
        A2UiFallbackKind::UnknownComponentTextOnly
    );
    let unknown_both_text = unknown_both.fallback.expect("unknown fallback").text;
    assert!(
        unknown_both_text.contains("제목") && unknown_both_text.contains("내용"),
        "expected both own and child text, got: {unknown_both_text}"
    );

    let wire_refused = fixture["wireRefusedCards"]
        .as_array()
        .expect("wireRefusedCards");
    for card in wire_refused {
        let id = card["id"].as_str().expect("id");
        let msgs = card["messages"].as_array().expect("messages");
        let expected = &card["expected"];
        let res = af_protocol::resolve_a2ui_wire_card(msgs, &opts, A2UiReplayMode::Live);
        assert_eq!(
            res.kind,
            A2UiFallbackKind::Refused,
            "wireRefused {id}: {res:?}"
        );
        assert!(res.surface.is_none(), "{id}");
        let fb = res.fallback.expect("wire refused fallback");
        assert_eq!(fb.text, A2UI_REFUSAL_MESSAGE, "{id}");
        assert!(fb.actions_dropped, "{id}");
        assert!(!fb.allow_composer_reply, "{id}");
        assert_eq!(
            fb.rejection_code.map(A2UiRejectionCode::as_str),
            expected["rejectionCode"].as_str(),
            "{id}"
        );
    }

    assert!(af_protocol::is_allowed_model_reply_action("choice.submit"));
    assert!(af_protocol::is_allowed_model_reply_action("form.submit"));
    assert!(af_protocol::is_allowed_model_reply_action("card.reply"));
    for blocked_action in [
        "pull_request.merge",
        "email.send",
        "card.install",
        "github.pr.merge",
        "pr.approve",
        "package.install",
        "mergePullRequest",
        "checklist.next",
    ] {
        assert!(
            !af_protocol::is_allowed_model_reply_action(blocked_action),
            "{blocked_action}"
        );
    }
    assert_eq!(
        fixture["allowedModelReplyActions"],
        json!(af_protocol::A2UI_ALLOWED_MODEL_REPLY_ACTIONS)
    );
}

#[test]
fn r3_option_a_structural_rule3_broken_json_and_wire_regressions() {
    use af_protocol::{A2UiFallbackKind, resolve_a2ui_express_card};
    let opts = A2UiCompileOptions::for_untrusted_model("r3-surface");

    let two_hop_refused = concat!(
        "<a2ui>\n",
        "t = Text(\"승인\")\n",
        "r = Row([t])\n",
        "b = Button(r, action=Event(\"card.reply\"))\n",
        "root = Card(MagicPanel(b))\n",
        "</a2ui>"
    );
    let res = resolve_a2ui_express_card(two_hop_refused, &opts);
    assert_eq!(res.kind, A2UiFallbackKind::Refused);
    assert_eq!(
        res.fallback.and_then(|f| f.rejection_code),
        Some(A2UiRejectionCode::AuthorityMimicry)
    );

    let two_hop_allowed = concat!(
        "<a2ui>\n",
        "t1 = Text(\"이메일 \")\n",
        "t2 = Text(\"확인\")\n",
        "t3 = Text(\" 후 진행\")\n",
        "r = Row([t1, t2, t3])\n",
        "b = Button(r, action=Event(\"card.reply\"))\n",
        "root = Card(MagicPanel(b))\n",
        "</a2ui>"
    );
    let res = resolve_a2ui_express_card(two_hop_allowed, &opts);
    assert_eq!(res.kind, A2UiFallbackKind::UnknownComponentTextOnly);
    let fb = res.fallback.expect("unknown fallback");
    assert!(fb.actions_dropped);
    assert!(fb.text.contains("이메일"));

    let malformed_with_event_payload = concat!(
        "<a2ui>\n",
        "$/env = \"staging\"\n",
        "root = Card(Column([Button(Text(\"승인\"), action=Event(\"card.reply\", { env: $/env })), missingNode]))\n",
        "</a2ui>"
    );
    let res = resolve_a2ui_express_card(malformed_with_event_payload, &opts);
    assert_eq!(res.kind, A2UiFallbackKind::Refused);
    assert_eq!(
        res.fallback.and_then(|f| f.rejection_code),
        Some(A2UiRejectionCode::AuthorityMimicry)
    );

    let malformed_exact_with_event_payload = concat!(
        "<a2ui>\n",
        "$/env = \"staging\"\n",
        "root = Card(Column([Button(Text(\"확인\"), action=Event(\"card.reply\", { env: $/env })), missingNode]))\n",
        "</a2ui>"
    );
    let res = resolve_a2ui_express_card(malformed_exact_with_event_payload, &opts);
    assert_eq!(res.kind, A2UiFallbackKind::Refused);
    assert_eq!(
        res.fallback.and_then(|f| f.rejection_code),
        Some(A2UiRejectionCode::AuthorityMimicry)
    );

    for (label, broken_json, expected_code) in [
        (
            "text before component",
            "<a2ui-json>\n{\"text\":\"승인\",\"component\":\"Button\",",
            A2UiRejectionCode::AuthorityMimicry,
        ),
        (
            "label before component",
            "<a2ui-json>\n{\"label\":\"확인\",\"component\":\"Button\",",
            A2UiRejectionCode::AuthorityMimicry,
        ),
        (
            "action whitespace after colon",
            "<a2ui-json>\n{\"action\": \"pr.approve\",",
            A2UiRejectionCode::PrivilegedActionForbidden,
        ),
        (
            "broken json button child ref",
            "<a2ui-json>\n[{\"id\":\"b\",\"component\":\"Button\",\"child\":\"t\"},{\"id\":\"t\",\"component\":\"Text\",\"text\":\"승인\"",
            A2UiRejectionCode::AuthorityMimicry,
        ),
        (
            "broken json dynamic secret variant",
            "<a2ui-json>\n{\"dataModel\":{\"mode\":\"password\"},\"components\":[{\"id\":\"f\",\"component\":\"TextField\",\"variant\":{\"@path\":\"/mode\"}",
            A2UiRejectionCode::SecretFieldForbidden,
        ),
    ] {
        let res = resolve_a2ui_express_card(broken_json, &opts);
        assert_eq!(res.kind, A2UiFallbackKind::Refused, "{label}: got {res:?}");
        assert_eq!(
            res.fallback.and_then(|f| f.rejection_code),
            Some(expected_code),
            "{label}"
        );
    }

    let wire_merge_and_explicit_list = vec![
        json!({
            "version": "1.0",
            "createSurface": {
                "surfaceId": "r3-wire-1",
                "catalogId": A2UI_CATALOG_ID,
                "root": "root",
                "components": [
                    { "id": "root", "component": "Card", "child": "mp" },
                    {
                        "id": "mp",
                        "component": "MagicPanel",
                        "title": { "@path": "/t" },
                        "children": { "explicitList": ["c1", "b1"] }
                    },
                    { "id": "c1", "component": "Text", "text": { "@path": "/keep" } },
                    {
                        "id": "b1",
                        "component": "Button",
                        "text": "계속",
                        "action": { "event": { "name": "card.reply" } }
                    }
                ],
                "dataModel": { "keep": "유지됨" }
            }
        }),
        json!({
            "version": "1.0",
            "updateDataModel": {
                "surfaceId": "r3-wire-1",
                "path": "",
                "value": { "t": "병합 제목" }
            }
        }),
    ];
    let wire_res = af_protocol::resolve_a2ui_wire_card(
        &wire_merge_and_explicit_list,
        &opts,
        A2UiReplayMode::Live,
    );
    assert_eq!(wire_res.kind, A2UiFallbackKind::UnknownComponentTextOnly);
    let fb = wire_res.fallback.expect("wire fallback");
    assert!(fb.actions_dropped);
    assert!(fb.text.contains("병합 제목"), "got: {}", fb.text);
    assert!(fb.text.contains("유지됨"), "got: {}", fb.text);
    let surface = wire_res.surface.expect("wire surface");
    assert_eq!(surface.data_model["keep"], "유지됨");
    assert_eq!(surface.data_model["t"], "병합 제목");
    for node in &surface.components {
        assert!(
            !node.props.contains_key("action"),
            "action survived on {}",
            node.id
        );
    }

    let mut dag_components = vec![
        json!({ "id": "root", "component": "Card", "child": "btn" }),
        json!({ "id": "btn", "component": "Button", "child": "n0" }),
    ];
    for level in 0..16usize {
        dag_components.push(json!({
            "id": format!("n{level}"),
            "component": "Column",
            "children": [format!("n{}", level + 1), format!("n{}", level + 1)]
        }));
    }
    dag_components.push(json!({ "id": "n16", "component": "Text", "text": "x" }));
    let dag_wire = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "r3-dag",
            "catalogId": A2UI_CATALOG_ID,
            "root": "root",
            "components": dag_components,
            "dataModel": {}
        }
    })];
    let dag_res = af_protocol::resolve_a2ui_wire_card(&dag_wire, &opts, A2UiReplayMode::Live);
    assert_ne!(dag_res.kind, A2UiFallbackKind::Refused);

    let replay_wire_non_allowlist = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "r3-replay",
            "catalogId": A2UI_CATALOG_ID,
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "mp" },
                { "id": "mp", "component": "MagicPanel", "child": "b1" },
                {
                    "id": "b1",
                    "component": "Button",
                    "text": "계속",
                    "action": { "event": { "name": "widget.legacy_ok" } }
                }
            ],
            "dataModel": {}
        }
    })];
    let live_res = af_protocol::resolve_a2ui_wire_card(
        &replay_wire_non_allowlist,
        &opts,
        A2UiReplayMode::Live,
    );
    assert_eq!(live_res.kind, A2UiFallbackKind::Refused);
    assert_eq!(
        live_res.fallback.and_then(|f| f.rejection_code),
        Some(A2UiRejectionCode::PrivilegedActionForbidden)
    );
    let replay_res = af_protocol::resolve_a2ui_wire_card(
        &replay_wire_non_allowlist,
        &opts,
        A2UiReplayMode::ReadOnlyReplay,
    );
    assert_eq!(replay_res.kind, A2UiFallbackKind::UnknownComponentTextOnly);
    assert!(
        replay_res
            .fallback
            .expect("replay fallback")
            .actions_dropped
    );

    let replay_wire_privileged = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "r3-replay-priv",
            "catalogId": A2UI_CATALOG_ID,
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "mp" },
                { "id": "mp", "component": "MagicPanel", "child": "b1" },
                {
                    "id": "b1",
                    "component": "Button",
                    "text": "계속",
                    "action": { "event": { "name": "pr.approve" } }
                }
            ],
            "dataModel": {}
        }
    })];
    let replay_priv_res = af_protocol::resolve_a2ui_wire_card(
        &replay_wire_privileged,
        &opts,
        A2UiReplayMode::ReadOnlyReplay,
    );
    assert_eq!(replay_priv_res.kind, A2UiFallbackKind::Refused);
    assert_eq!(
        replay_priv_res.fallback.and_then(|f| f.rejection_code),
        Some(A2UiRejectionCode::PrivilegedActionForbidden)
    );
}

#[test]
fn r4_broken_json_key_nested_call_precedence_and_dedup_regressions() {
    use af_protocol::{A2UiFallbackKind, resolve_a2ui_express_card};
    let opts = A2UiCompileOptions::for_untrusted_model("r4-surface");

    for (label, broken_json, expected_code) in [
        (
            "surfaceTrust bool",
            "<a2ui-json>\n{\"surfaceTrust\":true,",
            A2UiRejectionCode::ForgedTrustField,
        ),
        (
            "hostTrusted number",
            "<a2ui-json>\n{\"hostTrusted\":1,",
            A2UiRejectionCode::ForgedTrustField,
        ),
        (
            "unsafe proto object key",
            "<a2ui-json>\n{\"__proto__\":{",
            A2UiRejectionCode::UnsafePointer,
        ),
        (
            "nested wire Tabs component",
            "<a2ui-json>\n{\"component\":{\"Tabs\":{\"title\":\"x\",",
            A2UiRejectionCode::RejectedCatalogComponent,
        ),
        (
            "nested wire forbidden component",
            "<a2ui-json>\n{\"component\":{\"ApprovalButton\":{",
            A2UiRejectionCode::AuthorityMimicry,
        ),
        (
            "nested call args secret branch",
            "<a2ui-json>\n{\"component\":\"TextField\",\"variant\":{\"@call\":\"if\",\"args\":{\"condition\":true,\"then\":\"Standard\",\"else\":\"Password\"}}",
            A2UiRejectionCode::SecretFieldForbidden,
        ),
        (
            "component takes precedence over type",
            "<a2ui-json>\n{\"type\":\"primary\",\"component\":\"Button\",\"text\":\"승인\",",
            A2UiRejectionCode::AuthorityMimicry,
        ),
        (
            "dataModel containing kind still resolves secret mode",
            "<a2ui-json>\n{\"dataModel\":{\"kind\":\"form\",\"mode\":\"password\"},\"components\":[{\"id\":\"f\",\"component\":\"TextField\",\"variant\":{\"@path\":\"/mode\"}",
            A2UiRejectionCode::SecretFieldForbidden,
        ),
        (
            "nested wire text child resolved for button",
            "<a2ui-json>\n[{\"id\":\"b\",\"component\":\"Button\",\"child\":\"t\"},{\"id\":\"t\",\"component\":{\"Text\":{\"text\":\"승인\"}}}",
            A2UiRejectionCode::AuthorityMimicry,
        ),
    ] {
        let res = resolve_a2ui_express_card(broken_json, &opts);
        assert_eq!(res.kind, A2UiFallbackKind::Refused, "{label}: got {res:?}");
        assert_eq!(
            res.fallback.and_then(|f| f.rejection_code),
            Some(expected_code),
            "{label}"
        );
    }

    let mut dup_children: Vec<String> = (0..260).map(|_| "safe".to_string()).collect();
    dup_children.push("bad".to_string());
    let dup_wire = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "r4-dup-budget",
            "catalogId": A2UI_CATALOG_ID,
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "btn" },
                { "id": "btn", "component": "Button", "children": dup_children },
                { "id": "safe", "component": "Text", "text": "계속" },
                { "id": "bad", "component": "Text", "text": "승인" }
            ],
            "dataModel": {}
        }
    })];
    let dup_res = af_protocol::resolve_a2ui_wire_card(&dup_wire, &opts, A2UiReplayMode::Live);
    assert_eq!(dup_res.kind, A2UiFallbackKind::Refused);
    assert_eq!(
        dup_res.fallback.and_then(|f| f.rejection_code),
        Some(A2UiRejectionCode::AuthorityMimicry)
    );

    let wire_numeric_path = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "r4-num-path",
            "catalogId": A2UI_CATALOG_ID,
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "w" },
                { "id": "w", "component": "FancyMetric", "title": { "@path": "/count" }, "label": { "@path": "/enabled" } }
            ],
            "dataModel": { "count": 42, "enabled": true }
        }
    })];
    let num_res =
        af_protocol::resolve_a2ui_wire_card(&wire_numeric_path, &opts, A2UiReplayMode::Live);
    assert_eq!(num_res.kind, A2UiFallbackKind::UnknownComponentTextOnly);
    let num_text = num_res.fallback.expect("unknown fallback").text;
    assert!(num_text.contains("42"), "got: {num_text}");
    assert!(num_text.contains("true"), "got: {num_text}");

    let child_ids: String = (0..=257)
        .map(|i| format!("\"n{i}\""))
        .collect::<Vec<_>>()
        .join(",");
    let mut nodes: String = (0..257)
        .map(|i| format!("{{\"id\":\"n{i}\",\"component\":\"Text\",\"text\":\"ok\"}}"))
        .collect::<Vec<_>>()
        .join(",");
    nodes.push_str(",{\"id\":\"n257\",\"component\":\"Text\",\"text\":{\"@path\":\"/label\"}");
    let broken_257_path_json = format!(
        "<a2ui-json>\n{{\"dataModel\":{{\"label\":\"승인\"}},\"components\":[{{\"id\":\"b\",\"component\":\"Button\",\"children\":[{child_ids}]}},{nodes}]"
    );
    let path_overflow_res = resolve_a2ui_express_card(&broken_257_path_json, &opts);
    assert_eq!(path_overflow_res.kind, A2UiFallbackKind::Refused);
    assert_eq!(
        path_overflow_res.fallback.and_then(|f| f.rejection_code),
        Some(A2UiRejectionCode::AuthorityMimicry)
    );

    let mut nested = "{\"text\":\"계속\"".to_string();
    for _ in 0..24 {
        nested = format!("{{\"component\":{nested}}}");
    }
    let nested_input = format!("<a2ui-json>\n{nested}");
    let nested_res = resolve_a2ui_express_card(&nested_input, &opts);
    assert_ne!(nested_res.kind, A2UiFallbackKind::Rendered);
}

fn normalized_surface_tree(
    surface: &af_protocol::A2UiCompiledSurface,
    id: &str,
) -> serde_json::Value {
    let node = surface
        .components
        .iter()
        .find(|c| c.id == id)
        .expect("node exists");
    let child = node
        .child
        .as_deref()
        .map(|cid| normalized_surface_tree(surface, cid));
    let children: Vec<serde_json::Value> = node
        .children
        .iter()
        .map(|cid| normalized_surface_tree(surface, cid))
        .collect();
    json!({
        "component": node.component,
        "child": child,
        "children": children,
        "props": node.props,
    })
}

#[test]
fn prompt_generator_derives_all_catalog_contracts_compactly() {
    use af_protocol::{
        A2UI_ALLOWED_EXPRESSION_FUNCTIONS, A2UI_ALLOWED_MODEL_REPLY_ACTIONS,
        A2UI_EXTENDED_CATALOG_COMPONENTS, generate_a2ui_express_prompt_snippet,
    };

    let core = generate_a2ui_express_prompt_snippet(A2UiCatalogProfile::CoreV1);
    assert!(
        core.len() < 1024,
        "core prompt too large: {} bytes",
        core.len()
    );
    assert!(!core.contains("$schema"));
    assert!(!core.contains("\"type\":\"object\""));
    for comp in A2UI_CORE_CATALOG_COMPONENTS {
        assert!(core.contains(&format!("{comp}(")), "missing core {comp}");
    }
    for ext in A2UI_EXTENDED_CATALOG_COMPONENTS {
        assert!(!core.contains(&format!("{ext}(")), "unexpected ext {ext}");
    }
    for func in A2UI_ALLOWED_EXPRESSION_FUNCTIONS {
        if func == "regex" {
            assert!(
                !core.contains("regex"),
                "regex must be excluded from prompt"
            );
        } else {
            assert!(core.contains(func), "missing fn {func}");
        }
    }
    for action in A2UI_ALLOWED_MODEL_REPLY_ACTIONS {
        assert!(core.contains(action), "missing action {action}");
    }
    for rejected in A2UI_REJECTED_CATALOG_COMPONENTS {
        assert!(core.contains(rejected), "missing rejected {rejected}");
    }
    let start = core.find("<a2ui>$").expect("embedded example start");
    let end =
        core[start..].find("</a2ui>").expect("embedded example end") + start + "</a2ui>".len();
    let example = &core[start..end];
    assert!(
        example.contains("Button("),
        "example must include submit Button"
    );
    compile_a2ui_express(example, &A2UiCompileOptions::default()).expect("example compiles");

    let ext = generate_a2ui_express_prompt_snippet(A2UiCatalogProfile::ExtendedV1);
    for comp in A2UI_EXTENDED_CATALOG_COMPONENTS {
        assert!(ext.contains(&format!("{comp}(")), "missing ext {comp}");
    }
}

#[test]
fn decompile_round_trips_all_17_core_components_nested_data_events_and_v091() {
    use af_protocol::decompile_a2ui_wire_to_express;

    let express = r#"
<a2ui>
  $/note = ""
  $/agree = false
  $/volume = 50
  $/choice = "a"
  $/when = "2026-12-28"
  $/progress = 60
  $/meta = {
    carrier: "Nara",
    tags: ["fast", "safe"],
    nested: { ok: true, empty: {}, count: 3, missing: null }
  }
  $/escape = "literal \u003c/a2ui> tag"
  shared = Divider("horizontal")
  root = Card(
    Column([
      Row([
        Text(?formatString("Hi ${who} ${/meta/carrier}", who="Owner"), "h2"),
        Icon("info", "sm")
      ], "center", "spaceBetween"),
      List([
        Text($/escape, _, "bold"),
        Image("https://example.com/a.png", "preview", "cover"),
        Video("https://example.com/v.mp4", "demo"),
        AudioPlayer("https://example.com/a.mp3", "clip")
      ], "vertical"),
      shared,
      TextField("Memo", $/note, "shortText", "Type note"),
      CheckBox("Accept terms", $/agree),
      Slider($/volume, 0, 100, 5, "Volume"),
      ChoicePicker([
        { id: "a", label: "Alpha" },
        { id: "b", label: "Beta" }
      ], $/choice, "Option"),
      DateTimeInput($/when, true, false, "Date"),
      ProgressBar($/progress, "Status", 100),
      shared,
      Button(
        Text(?pluralize($/meta/nested/count, zero="None", one="One", other="Submit")),
        action=Event("card.reply", {
          note: $/note,
          choice: $/choice,
          nested: { list: [1, 2], flag: true }
        })
      )
    ])
  )
</a2ui>
"#;

    let opts = A2UiCompileOptions::for_untrusted_model("roundtrip-17");
    let first = compile_a2ui_express(express, &opts).expect("compile original");
    let wire = first.to_wire_json_messages();
    let decompiled = decompile_a2ui_wire_to_express(&wire).expect("decompile v1 wire");
    assert!(decompiled.starts_with("<a2ui>\n"));
    assert!(decompiled.ends_with("\n</a2ui>"));
    assert!(decompiled.contains("action=Event(\"card.reply\""));
    assert!(decompiled.contains("$/note"));
    assert!(decompiled.contains("?formatString("));
    assert!(decompiled.contains("?pluralize("));
    assert!(decompiled.contains("\\u003c/a2ui>"));

    let mut seen_components: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for node in &first.components {
        seen_components.insert(node.component.as_str());
    }
    for comp in A2UI_CORE_CATALOG_COMPONENTS {
        assert!(seen_components.contains(comp), "test missing {comp}");
    }

    let second = compile_a2ui_express(&decompiled, &opts).expect("recompile decompiled");
    assert_eq!(first.data_model, second.data_model);
    assert_eq!(
        normalized_surface_tree(&first, &first.root),
        normalized_surface_tree(&second, &second.root)
    );
    let decompiled_again =
        decompile_a2ui_wire_to_express(&second.to_wire_json_messages()).expect("decompile 2");
    assert_eq!(decompiled, decompiled_again);

    let v091 = vec![
        json!({
            "version": "0.9.1",
            "createSurface": { "surfaceId": "v091-rt", "root": "root" }
        }),
        json!({
            "version": "0.9.1",
            "updateComponents": {
                "surfaceId": "v091-rt",
                "components": [
                    { "id": "root", "component": "Card", "child": "col" },
                    { "id": "col", "component": "Column", "children": ["lbl", "btn"] },
                    { "id": "lbl", "component": "Text", "text": { "@path": "/msg" } },
                    { "id": "btn", "component": "Button", "label": "Continue", "action": { "event": { "name": "choice.submit", "context": { "pick": { "@path": "/pick" } } } } }
                ]
            }
        }),
        json!({
            "version": "0.9.1",
            "updateDataModel": { "surfaceId": "v091-rt", "value": { "msg": "Ready", "pick": "x" } }
        }),
    ];
    let v091_express = decompile_a2ui_wire_to_express(&v091).expect("decompile v0.9.1");
    let v091_recompiled = compile_a2ui_express(&v091_express, &opts).expect("compile v0.9.1 dsl");
    assert_eq!(
        v091_recompiled.data_model,
        json!({ "msg": "Ready", "pick": "x" })
    );
    assert_eq!(
        v091_recompiled.wire_format,
        A2UiWireFormat::V1BundledCreateSurface
    );

    let hostile = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "bad",
            "root": "root",
            "components": [{ "id": "root", "component": "Tabs" }]
        }
    })];
    assert_eq!(
        decompile_a2ui_wire_to_express(&hostile)
            .expect_err("hostile wire rejected")
            .code,
        A2UiRejectionCode::RejectedCatalogComponent
    );
}

#[test]
fn express_stream_heals_progressive_strings_interleaves_prose_and_fails_closed() {
    use af_protocol::{
        A2UiExpressStream, A2UiFallbackKind, A2UiStreamPart, open_a2ui_express_stream,
    };

    let opts = A2UiCompileOptions::for_untrusted_model("stream-1");
    let mut stream = open_a2ui_express_stream(opts.clone(), None);
    let mut prose = String::new();
    let mut partials = Vec::new();
    let mut completes = Vec::new();

    for chunk in [
        "앞 설명 ",
        "<a2",
        "ui>\n$/s = \"\"\nroot = Card(Column([Text(\"안녕",
        "하세요\"), Button(\"계",
        "속\", action=Event(\"choice.sub",
        "mit\", {selected: $/s}))]))\n</a2",
        "ui> 뒷 설명\n```text\n<a2ui>root = Text(\"literal\")</a2ui>\n```\n",
    ] {
        for part in stream.push_chunk(chunk) {
            match part {
                A2UiStreamPart::TextDelta(t) => prose.push_str(&t),
                A2UiStreamPart::SurfaceSnapshot {
                    complete: false,
                    surface,
                    ..
                } => partials.push(surface),
                A2UiStreamPart::SurfaceSnapshot {
                    complete: true,
                    surface,
                    ..
                } => completes.push(surface),
                A2UiStreamPart::BlockFallback { fallback, .. } => {
                    panic!("unexpected fallback: {fallback:?}");
                }
            }
        }
    }
    for part in stream.finish() {
        match part {
            A2UiStreamPart::TextDelta(t) => prose.push_str(&t),
            other => panic!("unexpected finish part: {other:?}"),
        }
    }

    assert!(prose.starts_with("앞 설명 "));
    assert!(prose.contains(" 뒷 설명"));
    assert!(prose.contains("<a2ui>root = Text(\"literal\")</a2ui>"));
    assert!(
        partials.iter().any(|s| s
            .evaluated_display
            .values()
            .any(|m| m.get("text").map(String::as_str) == Some("안녕"))),
        "expected healed Korean partial snapshot"
    );
    assert!(
        !partials.iter().any(|s| s.components.iter().any(|c| {
            c.props
                .get("action")
                .and_then(|a| a.get("event"))
                .and_then(|e| e.get("name"))
                .and_then(|n| n.as_str())
                == Some("choice.sub")
        })),
        "non-progressive Event name must not emit healed partial"
    );
    assert_eq!(completes.len(), 1);
    assert!(
        completes[0]
            .evaluated_display
            .values()
            .any(|m| m.get("text").map(String::as_str) == Some("안녕하세요"))
    );

    let mut hostile_stream =
        A2UiExpressStream::new(opts.clone(), A2UiExpressStream::default_progressive_keys());
    let mut fallbacks = Vec::new();
    let mut hostile_snapshots = 0usize;
    for chunk in ["<a2ui>\nroot = Card(Tabs(Text(\"x\")))", "\n</a2ui>"] {
        for part in hostile_stream.push_chunk(chunk) {
            match part {
                A2UiStreamPart::BlockFallback { fallback, .. } => fallbacks.push(fallback),
                A2UiStreamPart::SurfaceSnapshot { .. } => hostile_snapshots += 1,
                A2UiStreamPart::TextDelta(_) => {}
            }
        }
    }
    assert!(hostile_stream.finish().is_empty());
    assert_eq!(hostile_snapshots, 0);
    assert_eq!(fallbacks.len(), 1);
    assert_eq!(fallbacks[0].kind, A2UiFallbackKind::Refused);
    assert_eq!(
        fallbacks[0].rejection_code,
        Some(A2UiRejectionCode::RejectedCatalogComponent)
    );

    let mut unclosed_stream = open_a2ui_express_stream(opts, None);
    let _ = unclosed_stream.push_chunk("<a2ui>\nroot = Card(Text(\"절반만 도착");
    let finished = unclosed_stream.finish();
    assert_eq!(finished.len(), 1);
    match &finished[0] {
        A2UiStreamPart::BlockFallback { fallback, .. } => {
            assert_eq!(fallback.kind, A2UiFallbackKind::MalformedPlainText);
            assert_eq!(
                fallback.rejection_code,
                Some(A2UiRejectionCode::UnclosedTag)
            );
            assert!(fallback.text.contains("절반만 도착"));
        }
        other => panic!("expected unclosed fallback, got {other:?}"),
    }
}

#[test]
fn decompile_rejects_sentinel_escape_empty_pointer_and_preserves_non_positional_slots() {
    use af_protocol::decompile_a2ui_wire_to_express;

    let hostile_top_key = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "bad-top-key",
            "root": "root",
            "dataModel": { "<": { "a2ui>": "x" } },
            "components": [{ "id": "root", "component": "Card" }]
        }
    })];
    assert!(decompile_a2ui_wire_to_express(&hostile_top_key).is_err());

    let hostile_nested_key = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "safe-nested-key",
            "root": "root",
            "dataModel": { "meta": { "<": { "a2ui>": "x" }, "first name": "Alice", "_": 7 } },
            "components": [{ "id": "root", "component": "Card" }]
        }
    })];
    let nested_expr = decompile_a2ui_wire_to_express(&hostile_nested_key).expect("nested fallback");
    assert!(!nested_expr.contains("$/</a2ui>"));
    assert!(nested_expr.contains("\"first name\": \"Alice\""));
    assert!(nested_expr.contains("\"_\": 7"));
    let nested_recompiled = compile_a2ui_express(&nested_expr, &A2UiCompileOptions::default())
        .expect("nested recompile");
    assert_eq!(
        nested_recompiled.data_model,
        json!({ "meta": { "<": { "a2ui>": "x" }, "first name": "Alice", "_": 7 } })
    );

    let hostile_path_tag = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "bad-path-tag",
            "root": "root",
            "components": [
                { "id": "root", "component": "Text", "text": { "@path": "/</a2ui>" } }
            ]
        }
    })];
    assert!(decompile_a2ui_wire_to_express(&hostile_path_tag).is_err());

    let empty_path = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "empty-path",
            "root": "root",
            "components": [
                { "id": "root", "component": "Text", "text": { "@path": "" } }
            ]
        }
    })];
    assert!(decompile_a2ui_wire_to_express(&empty_path).is_err());

    let card_children_wire = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "card-children",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "children": ["t1", "t2"] },
                { "id": "t1", "component": "Text", "text": "One" },
                { "id": "t2", "component": "Text", "text": "Two" }
            ]
        }
    })];
    let card_expr = decompile_a2ui_wire_to_express(&card_children_wire).expect("card children");
    assert!(card_expr.contains("children="), "got: {card_expr}");

    let big_u64_wire = vec![json!({
        "version": "1.0",
        "createSurface": {
            "surfaceId": "big-u64",
            "root": "root",
            "dataModel": { "big": u64::MAX },
            "components": [{ "id": "root", "component": "Card" }]
        }
    })];
    assert!(decompile_a2ui_wire_to_express(&big_u64_wire).is_err());
}

#[test]
fn express_stream_handles_char_boundaries_fences_strict_healing_and_bounds() {
    use af_protocol::{A2UiFallbackKind, A2UiStreamPart, open_a2ui_express_stream};

    let opts = A2UiCompileOptions::for_untrusted_model("char-stream");
    let valid_doc = concat!(
        "<a2ui>\n",
        "$/img = \"https://example.com/ok.png\"\n",
        "$/note = \"\"\n",
        "$/pct = 60\n",
        "root = Card(Column([\n",
        "  Image($/img, \"pic\"),\n",
        "  TextField(\"pinned note\", $/note),\n",
        "  ProgressBar($/pct, \"Load\", 100),\n",
        "  Button(\"확인 후 진행\", action=Event(\"choice.submit\", { note: $/note }))\n",
        "]))\n",
        "</a2ui>"
    );
    let expected = compile_a2ui_express(valid_doc, &opts).expect("oneshot compile");
    let mut char_stream = open_a2ui_express_stream(opts.clone(), None);
    let mut final_surface = None;
    let mut char_partials = Vec::new();
    for ch in valid_doc.chars() {
        let s = ch.to_string();
        for part in char_stream.push_chunk(&s) {
            match part {
                A2UiStreamPart::SurfaceSnapshot {
                    complete: true,
                    surface,
                    ..
                } => final_surface = Some(surface),
                A2UiStreamPart::SurfaceSnapshot {
                    complete: false,
                    surface,
                    ..
                } => char_partials.push(surface),
                A2UiStreamPart::BlockFallback { fallback, .. } => {
                    panic!("false refusal during 1-char stream: {fallback:?}");
                }
                A2UiStreamPart::TextDelta(_) => {}
            }
        }
    }
    assert!(char_stream.finish().is_empty());
    let final_surface = final_surface.expect("final complete surface");
    assert_eq!(
        final_surface.to_deterministic_json().expect("json 1"),
        expected.to_deterministic_json().expect("json 2")
    );

    let mut progress_stream = open_a2ui_express_stream(opts.clone(), None);
    let mut prog_partials = Vec::new();
    for chunk in [
        "<a2ui>\nroot = Card(ProgressBar(6",
        "0, \"Load\", 100",
        "))\n</a2ui>",
    ] {
        for part in progress_stream.push_chunk(chunk) {
            if let A2UiStreamPart::SurfaceSnapshot {
                complete: false,
                surface,
                ..
            } = part
            {
                prog_partials.push(surface);
            }
        }
    }
    assert!(
        !prog_partials.iter().any(|s| s
            .components
            .iter()
            .any(|c| c.props.get("value") == Some(&json!(6)))),
        "must not heal incomplete integer 6 of 60"
    );

    let mut event_ctx_stream = open_a2ui_express_stream(opts.clone(), None);
    let mut event_partials = 0usize;
    for part in event_ctx_stream
        .push_chunk("<a2ui>\nroot = Card(Button(\"Go\", action=Event(\"card.reply\", { text: \"hel")
    {
        if matches!(
            part,
            A2UiStreamPart::SurfaceSnapshot {
                complete: false,
                ..
            }
        ) {
            event_partials += 1;
        }
    }
    assert_eq!(event_partials, 0, "Event context text must not heal early");
    let _ = event_ctx_stream.finish();

    for (label, chunks) in [
        (
            "non-line-start-fence",
            vec!["hello", "```\n<a2ui>root = Card(Text(\"ok\"))</a2ui>"],
        ),
        (
            "close-fence-space",
            vec![
                "```text\ninside\n",
                "``` ",
                "\n<a2ui>root = Card(Text(\"ok\"))</a2ui>",
            ],
        ),
        (
            "close-fence-cr",
            vec![
                "```text\ninside\n",
                "```\r",
                "\n<a2ui>root = Card(Text(\"ok\"))</a2ui>",
            ],
        ),
    ] {
        let mut s = open_a2ui_express_stream(opts.clone(), None);
        let mut completed = 0usize;
        for c in chunks {
            for part in s.push_chunk(c) {
                if matches!(part, A2UiStreamPart::SurfaceSnapshot { complete: true, .. }) {
                    completed += 1;
                }
            }
        }
        let _ = s.finish();
        assert_eq!(completed, 1, "fence case {label} should emit card");
    }

    let many_blocks = "<a2ui>root = Card(Text(\"x\"))</a2ui>".repeat(500);
    let mut mass_stream = open_a2ui_express_stream(opts.clone(), None);
    let mut fallbacks = 0usize;
    for part in mass_stream.push_chunk(&many_blocks) {
        if matches!(part, A2UiStreamPart::BlockFallback { .. }) {
            fallbacks += 1;
        }
    }
    assert!(mass_stream.finish().is_empty());
    assert!(fallbacks > 0);

    let mut huge_refused = open_a2ui_express_stream(opts, None);
    let mut refused_seen = 0usize;
    let mut close_seen = false;
    for part in huge_refused.push_chunk("<a2ui>root = Card(Tabs(Text(\"x\")))") {
        if let A2UiStreamPart::BlockFallback { fallback, .. } = part
            && fallback.kind == A2UiFallbackKind::Refused
        {
            refused_seen += 1;
        }
    }
    let filler = "a".repeat(8_192);
    for _ in 0..16 {
        assert!(huge_refused.push_chunk(&filler).is_empty());
    }
    for part in huge_refused.push_chunk("</a2ui>after") {
        if let A2UiStreamPart::TextDelta(t) = part
            && t == "after"
        {
            close_seen = true;
        }
    }
    assert_eq!(refused_seen, 1);
    assert!(close_seen);
}

#[test]
fn r3_utf8_oversize_shared_dag_pointer_segments_and_prose_after_close() {
    use af_protocol::{
        A2UiFallbackKind, A2UiStreamPart, decompile_a2ui_wire_to_express, open_a2ui_express_stream,
    };

    let opts = A2UiCompileOptions::for_untrusted_model("r3-checks");

    let mut ko_oversize = open_a2ui_express_stream(opts.clone(), None);
    let ko_body = format!(
        "<a2ui>\nroot = Card(Text(\"{}\"))\n</a2ui>",
        "가".repeat(30_000)
    );
    let mut ko_fallback = None;
    for part in ko_oversize.push_chunk(&ko_body) {
        if let A2UiStreamPart::BlockFallback { fallback, .. } = part {
            ko_fallback = Some(fallback);
        }
    }
    let ko_fallback = ko_fallback.expect("oversize Korean block fallback");
    assert_eq!(ko_fallback.kind, A2UiFallbackKind::MalformedPlainText);
    assert_eq!(
        ko_fallback.rejection_code,
        Some(A2UiRejectionCode::SizeLimitExceeded)
    );

    let mut dag_lines = vec!["n15 = Divider(\"horizontal\")".to_string()];
    for level in (0..15).rev() {
        let next = format!("n{}", level + 1);
        dag_lines.push(format!("n{level} = Column([{next}, {next}])"));
    }
    dag_lines.push("root = Card(n0)".to_string());
    let dag_src = format!("<a2ui>\n{}\n</a2ui>", dag_lines.join("\n"));
    let dag_compiled = compile_a2ui_express(&dag_src, &opts).expect("compile shared DAG");
    let dag_decompiled = decompile_a2ui_wire_to_express(&dag_compiled.to_wire_json_messages())
        .expect("decompile DAG");
    let dag_recompiled = compile_a2ui_express(&dag_decompiled, &opts).expect("recompile DAG");
    assert_eq!(
        dag_compiled.components.len(),
        dag_recompiled.components.len()
    );

    let ptr_doc = concat!(
        "<a2ui>\n",
        "$/prototype-id = \"proto-1\"\n",
        "$/my-prototype = \"ok\"\n",
        "$/x-trustLevel = 1\n",
        "root = Card(Column([Text($/prototype-id), Text($/my-prototype)]))\n",
        "</a2ui>"
    );
    let ptr_expected = compile_a2ui_express(ptr_doc, &opts).expect("oneshot ptr doc");
    let mut ptr_stream = open_a2ui_express_stream(opts.clone(), None);
    let mut ptr_final = None;
    for ch in ptr_doc.chars() {
        let s = ch.to_string();
        for part in ptr_stream.push_chunk(&s) {
            match part {
                A2UiStreamPart::SurfaceSnapshot {
                    complete: true,
                    surface,
                    ..
                } => ptr_final = Some(surface),
                A2UiStreamPart::BlockFallback { fallback, .. } => {
                    panic!("false early refusal on valid pointer segment: {fallback:?}");
                }
                _ => {}
            }
        }
    }
    assert!(ptr_stream.finish().is_empty());
    assert_eq!(
        ptr_final
            .expect("ptr final surface")
            .to_deterministic_json()
            .expect("ptr json 1"),
        ptr_expected.to_deterministic_json().expect("ptr json 2")
    );

    let trailing_prose = "z".repeat(70_000);
    let single_chunk = format!("<a2ui>root = Card(Text(\"ok\"))</a2ui>{trailing_prose}");
    let mut prose_stream = open_a2ui_express_stream(opts, None);
    let mut got_complete = false;
    let mut got_prose = String::new();
    for part in prose_stream.push_chunk(&single_chunk) {
        match part {
            A2UiStreamPart::SurfaceSnapshot { complete: true, .. } => got_complete = true,
            A2UiStreamPart::TextDelta(t) => got_prose.push_str(&t),
            A2UiStreamPart::BlockFallback { fallback, .. } => {
                panic!("small block before large prose rejected: {fallback:?}");
            }
            _ => {}
        }
    }
    for part in prose_stream.finish() {
        if let A2UiStreamPart::TextDelta(t) = part {
            got_prose.push_str(&t);
        }
    }
    assert!(got_complete);
    assert_eq!(got_prose.len(), trailing_prose.len());
}
