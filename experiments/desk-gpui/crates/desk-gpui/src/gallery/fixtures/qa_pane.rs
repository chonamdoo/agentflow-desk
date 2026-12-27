use std::sync::Arc;

use desk_protocol::{QaNodeRecord, QaNodesResponse, QaRequest};
use gpui::{AppContext, IntoElement, ParentElement, Styled, div};
use serde_json::{Value, json};

use super::{gallery_entries, sv};
use crate::features::qa::pane::{QaPane, QaPaneCallbacks};
use crate::features::qa::state::QaNodeStatus;
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};

const SOURCES: &[&str] = &["features/qa/pane.rs"];
const LONG_ERROR: &str = "https://qa-node.internal.example.com/api/v1/requests/req-904/artifacts/build-manifest.json 다운로드 중 네트워크 연결이 끊어져 플랫폼 검증을 완료하지 못했습니다.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(QaPane, SOURCES;
    "typical", Typical, typical, || sv(&["로컬 바로 점검", "QA 노드 연결됨", "원격 PR 검증"]), None;
    "empty", Empty, empty, || sv(&["로컬 바로 점검", "PR 없음 · 원격 노드 대기"]), None;
    "dense", Dense, dense, || sv(&["로컬 바로 점검", "Android", "iOS", "시도 #1", "시도 #2"]), None;
    "blocked", Blocked, blocked, || sv(&["로컬 바로 점검", "QA 노드 오프라인", "접기", "+ 원격 PR 검증 요청 만들기", "원격 QA 노드가 연결되지 않아 실행할 수 없습니다."]), None;
    "long-text", LongText, long_text, || sv(&["로컬 바로 점검", LONG_ERROR]), None;
);

fn noop_callbacks() -> QaPaneCallbacks {
    QaPaneCallbacks {
        on_open_browser: Arc::new(|| {}),
        on_refresh: Arc::new(|_, _| {}),
        on_create_request: Arc::new(|_, _, _| {}),
        on_approve_request: Arc::new(|_, _| {}),
        on_discard_request: Arc::new(|_| {}),
        on_cancel_job: Arc::new(|_, _, _| {}),
        on_rerun_job: Arc::new(|_, _| {}),
    }
}

fn pass_attempt(attempt: u32) -> Value {
    json!({
        "platform": "android",
        "attempt": attempt,
        "state": "reported",
        "bindingChain": {
            "approvedSha": "23fe971cc691",
            "checkoutSha": "23fe971cc691",
            "builtSha": "23fe971cc691",
            "installedSha": "abcdef012345",
            "runId": "qa-run-1",
            "matched": true
        },
        "result": {
            "status": "PASS",
            "builtCommitSha": "23fe971cc691",
            "artifactSha256": "abcdef012345",
            "installedSha256": "abcdef012345",
            "deviceName": "Pixel 8",
            "osVersion": "Android 15"
        },
        "artifacts": [
            {
                "artifactId": "summary.json",
                "kind": "summary_json",
                "relPath": format!("requests/req-qa-1/android/{attempt}/summary.json"),
                "sha256": "abcdef012345",
                "bytes": 512,
                "requestId": "req-qa-1",
                "platform": "android",
                "attempt": attempt
            },
            {
                "artifactId": "launch-screen.png",
                "kind": "screenshot",
                "relPath": format!("requests/req-qa-1/android/{attempt}/launch-screen.png"),
                "sha256": "fedcba543210",
                "bytes": 4096,
                "requestId": "req-qa-1",
                "platform": "android",
                "attempt": attempt
            }
        ]
    })
}

fn sample_request(state: &str, attempts: Value) -> QaRequest {
    serde_json::from_value(json!({
        "requestId": "req-qa-1",
        "projectId": "proj-1",
        "afRun": "run-42",
        "commitSha": "23fe971cc691",
        "suiteId": "af-mobile-smoke",
        "suiteVersion": "v4",
        "requiredPlatforms": ["android", "ios"],
        "payloadSha256": "deadbeef0123",
        "state": state,
        "nodeOnline": true,
        "attempts": attempts
    }))
    .unwrap()
}

fn build_pane(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut QaPane, &mut gpui::Context<QaPane>) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = QaPane::new(noop_callbacks());
        pane.theme_mode = theme;
        configure(&mut pane, cx);
        pane
    });
    Box::new(move || {
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(pane.clone())
            .into_any_element()
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        p.set_context(
            Some("proj-1".into()),
            Some("run-42".into()),
            Some("23fe971c".into()),
            cx,
        );
        let node: QaNodeRecord = serde_json::from_value(
            json!({"nodeId": "mac-mini-qa", "label": "QA Mini", "online": true}),
        )
        .unwrap();
        p.set_nodes(
            QaNodesResponse {
                any_online: true,
                nodes: vec![node],
            },
            cx,
        );
        let attempts = json!([pass_attempt(1)]);
        p.set_requests(vec![sample_request("approved", attempts)], cx);
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        p.node_status = QaNodeStatus::Offline;
        p.set_context(Some("proj-1".into()), None, None, cx);
    })
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        p.set_context(
            Some("proj-1".into()),
            Some("run-42".into()),
            Some("23fe971c".into()),
            cx,
        );
        p.manual_checklist_expanded = true;
        let attempts = json!([
            {"platform": "android", "attempt": 1, "state": "reported", "cause": "build_error", "reasonCode": "gradle_failed", "result": {"status": "FAIL"}},
            pass_attempt(2),
            {"platform": "ios", "attempt": 1, "state": "running"}
        ]);
        p.set_requests(vec![sample_request("approved", attempts)], cx);
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        p.set_context(Some("proj-1".into()), Some("run-42".into()), None, cx);
        p.node_status = QaNodeStatus::Offline;
        p.remote_pr_expanded = true;
        p.error_message = Some("원격 QA 노드가 연결되지 않아 실행할 수 없습니다.".into());
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        p.error_message = Some(LONG_ERROR.into());
        p.set_context(
            Some("proj-1".into()),
            Some("run-42".into()),
            Some("23fe971c".into()),
            cx,
        );
        let attempts = json!([{"platform": "android", "attempt": 1, "state": "reported", "cause": "network_error", "result": {"status": "BLOCKED"}}]);
        p.set_requests(vec![sample_request("closed", attempts)], cx);
    })
}
