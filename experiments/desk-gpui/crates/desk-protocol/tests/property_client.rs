#[path = "../../../../../tests/property/runner.rs"]
mod runner;

use desk_protocol::{mcp_tool_name, normalize_name_for_mcp};

#[test]
fn p03_qualified_names() {
    assert_eq!(normalize_name_for_mcp("..."), "");
    assert_eq!(mcp_tool_name("...", "..."), "mcp__unnamed__tool");
    let alphabet = ["A", "0", "-", "_", ".", " ", "/", "한", "é", "🙂"];
    let finite = (0..=66).flat_map(|n| [[n, 0, 0], [0, n, 9], [n, n, 1]]);
    runner::check(
        "P-03",
        finite,
        [160, 160, u64::MAX],
        256,
        |[a, b, pattern]| {
            let name = |len: u64, offset: u64| -> String {
                (0..len)
                    .map(|i| {
                        let digit = pattern.rotate_left(((i + offset) % 64) as u32);
                        alphabet[(digit % alphabet.len() as u64) as usize]
                    })
                    .collect()
            };
            let server = name(a, 0);
            let tool = name(b, 1);
            let valid =
                |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_');
            for raw in [&server, &tool] {
                let normalized = normalize_name_for_mcp(raw);
                if normalize_name_for_mcp(&normalized) != normalized
                    || !normalized.bytes().all(valid)
                {
                    return Err(format!("normalization of {raw:?} yielded {normalized:?}"));
                }
            }
            let full = mcp_tool_name(&server, &tool);
            let normalized = normalize_name_for_mcp(&tool);
            let old = format!(
                "{}{}",
                desk_protocol::mcp_tool_prefix(&server),
                if normalized.is_empty() {
                    "tool"
                } else {
                    &normalized
                }
            );
            if old.len() <= 64 && old != full {
                return Err(format!("previous name {old} changed to {full}"));
            }
            if !(1..=64).contains(&full.len())
                || full.contains("___")
                || full.matches("__").count() != 2
                || !full.bytes().all(valid)
            {
                return Err(format!("assembled name {full:?}"));
            }
            if full == mcp_tool_name(&server, &format!("{tool}z")) {
                return Err(format!("distinct tool suffixes assembled to {full:?}"));
            }
            Ok(())
        },
    );
}

#[test]
fn p08_snapshot_reader() {
    use desk_protocol::types::{Capabilities, CapabilityId, is_capability_available};
    use serde_json::json;
    let ids = CapabilityId::ALL;
    let finite = (0..ids.len() as u64).flat_map(|id| (0..4).map(move |state| [id, state]));
    runner::check(
        "P-08",
        finite,
        [ids.len() as u64, 4],
        0,
        |[index, state]| {
            let id = ids[index as usize];
            let item = match state {
                0 => json!({"state":"available"}),
                1 => json!({"state":"unavailable","reason":"missing_dependency"}),
                2 => json!({"state":"unavailable","reason":"disabled"}),
                _ => json!({"state":"available"}),
            };
            let caps: Capabilities = serde_json::from_value(
                json!({"schema":if state == 3 {2} else {1}, "items":{(id.id()):item}}),
            )
            .unwrap();
            let empty: Capabilities =
                serde_json::from_value(json!({"schema":1,"items":{}})).unwrap();
            if is_capability_available(Some(&caps), id) != (state == 0)
                || is_capability_available(Some(&empty), id)
                || is_capability_available(None, id)
            {
                return Err(format!("{} unexpectedly displayed or hidden", id.id()));
            }
            Ok(())
        },
    );
}

#[test]
fn p09_realtime_reader() {
    use desk_protocol::{RealtimeNotice, classify_realtime_event_notices, types::RawEventEnvelope};
    use serde_json::json;
    let finite = (0..4).map(|event| [event, 0]);
    runner::check("P-09", finite, [4, 10000], 96, |[event, n]| {
        let id = format!("test-{n}");
        let (kind, payload) = match event {
            0 => (
                "providers.updated",
                json!({"provider":id, "reason":"provider_toggled"}),
            ),
            1 => (
                "room.progress",
                json!({"roomId":id,"botId":"test","phase":"running","label":"working"}),
            ),
            2 => (
                "provider.limit_reached",
                json!({"provider":"test","sessionId":id,"role":"pm","message":"limit","lastPrompt":"prompt"}),
            ),
            _ => ("automation.updated", json!({"automationId":id})),
        };
        let env: RawEventEnvelope = serde_json::from_value(json!({"seq":n+1,"sessionId":id,"type":kind,"payload":payload,"ts":"2026-01-01T00:00:00Z"})).unwrap();
        let notices = classify_realtime_event_notices(&env);
        let routed = match notices.as_slice() {
            [
                RealtimeNotice::ProvidersUpdated {
                    provider: Some(p), ..
                },
            ] => event == 0 && p == &id,
            [RealtimeNotice::RoomProgress(progress)] => event == 1 && progress.room_id == id,
            [RealtimeNotice::ProviderLimitReached(limit)] => event == 2 && limit.session_id == id,
            [
                RealtimeNotice::AutomationsUpdated {
                    automation_id: Some(a),
                    ..
                },
            ] => event == 3 && a == &id,
            _ => false,
        };
        if !routed {
            return Err(format!("{kind} routed to {notices:?}"));
        }
        Ok(())
    });
}
