use super::*;
use crate::factory_incidents_pane::{FactoryIncidentsPane, FactoryIncidentsTab};

type Pane = gpui::WindowHandle<FactoryIncidentsPane>;

const TEST_REPO: &str = "example/repo";
const KEPT_SUMMARY: &str = "연결이 끊긴 뒤 답이 오지 않음";
const UNREPORTED: &str = "아직 등록하지 않은 다른 장애";

static FAKE_GH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub(crate) struct Server {
    pub(crate) client: DeskClient,
    pub(crate) runtime: Arc<tokio::runtime::Runtime>,
}

impl Server {
    fn ask<T>(
        &self,
        what: &str,
        request: impl Future<Output = Result<T, desk_protocol::DeskError>>,
    ) -> T {
        self.runtime
            .block_on(request)
            .unwrap_or_else(|error| panic!("{what}: {error:?}"))
    }
}

pub(crate) fn fake_gh() -> PathBuf {
    FAKE_GH.get().expect("fake gh is written first").clone()
}

fn gh_calls() -> Vec<String> {
    std::fs::read_to_string(fake_gh().with_file_name("calls.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

pub(crate) fn path_with_fake_gh(root: &Path) -> std::ffi::OsString {
    let dir = root.join("fake-gh");
    let gh = FAKE_GH.get_or_init(|| dir.join("gh"));
    std::fs::create_dir_all(&dir).expect("create fake gh folder");
    let log = dir.join("calls.log");
    std::fs::write(
        gh,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 1\n",
            log.display()
        ),
    )
    .expect("write fake gh");
    std::fs::set_permissions(gh, std::fs::Permissions::from_mode(0o755)).expect("chmod fake gh");
    let rest = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(std::iter::once(dir).chain(std::env::split_paths(&rest)))
        .expect("PATH with fake gh")
}

pub(crate) async fn verify(cx: &mut gpui::AsyncApp, pane: Pane, server: &Server) {
    let kept = report(server, KEPT_SUMMARY);
    let other = report(server, "답이 두 번 보임");
    pane.update(cx, |pane, _, cx| {
        pane.set_tab(FactoryIncidentsTab::Incidents, cx);
        pane.reload(cx);
    })
    .expect("open incidents");
    wait_for_ui(cx, "both drafts on the screen", |cx| {
        pane.read_with(cx, |pane, _| pane.incident_entries().len() == 2)
            .unwrap()
    })
    .await;

    let before = draft(server, &kept);
    for (action, typed, reason) in [
        ("link", "", "소유자/저장소#번호"),
        ("link", "12", "소유자/저장소#번호"),
        ("link", "https://github.com/acme/app", "소유자/저장소#번호"),
        ("merge", "", "다른 초안의 ID"),
        ("merge", kept.as_str(), "다른 초안의 ID"),
        ("merge", "no-such-draft", "찾지 못해"),
        ("reassign", "민지", "desk, core, both"),
        ("tracking", "", "담당자"),
        ("evaluate-reopen", "zz", "16진수"),
        (
            "approve",
            "acme",
            factory_incidents_pane::INCIDENT_PUBLISH_UNSUPPORTED_NOTICE,
        ),
        (
            "publish",
            "",
            factory_incidents_pane::INCIDENT_PUBLISH_UNSUPPORTED_NOTICE,
        ),
    ] {
        refused(cx, pane, action, &kept, typed, reason).await;
        assert_eq!(
            draft(server, &kept),
            before,
            "{action} {typed:?} changed the draft"
        );
        pane.read_with(cx, |pane, _| {
            assert_eq!(pane.typed_incident_value(), typed, "{action} lost the text")
        })
        .expect("read the typed value");
    }
    refused(
        cx,
        pane,
        "link",
        "no-such-draft",
        "acme/app#12",
        "이제 없어요",
    )
    .await;
    assert!(
        server
            .runtime
            .block_on(server.client.get_incident_draft("no-such-draft"))
            .is_err()
    );

    saved(cx, pane, "link", &kept, "acme/app#12").await;
    assert_eq!(
        draft(server, &kept)["linked_issue"],
        "acme/app#12",
        "the server did not keep the linked issue"
    );
    saved(
        cx,
        pane,
        "link",
        &kept,
        "https://github.com/acme/app/pull/3",
    )
    .await;
    assert_eq!(
        draft(server, &kept)["tracking"]["pullRequest"]["url"],
        "https://github.com/acme/app/pull/3"
    );
    for repo in ["core", "desk"] {
        saved(cx, pane, "reassign", &kept, repo).await;
        assert_eq!(draft(server, &kept)["owner_repo"], repo);
    }
    saved(cx, pane, "tracking", &kept, "민지").await;
    let tracking = draft(server, &kept)["tracking"].clone();
    assert_eq!(tracking["assigned"], true);
    assert_eq!(tracking["assignedBy"], "민지");
    saved(cx, pane, "evaluate-reopen", &kept, "abcdef1234").await;
    assert_eq!(draft(server, &kept)["data"]["recurrenceSha"], "abcdef1234");
    saved(cx, pane, "merge", &kept, &other).await;
    assert_eq!(draft(server, &kept)["aliases"], json!([other]));
    assert!(
        server
            .runtime
            .block_on(server.client.get_incident_draft(&other))
            .is_err()
    );

    let shown = [
        "연결한 이슈: acme/app#12",
        "풀 리퀘스트: acme/app#3",
        "담당자: 민지",
        "합친 초안: 1개",
        "재확인 결과: 사람이 확인",
    ];
    wait_for_ui(cx, "the saved values on the card", |cx| {
        pane.read_with(cx, |pane, _| pane.saved_values_on_the_card() == shown)
            .unwrap()
    })
    .await;

    assert_eq!(draft(server, &kept)["summary"], KEPT_SUMMARY);
    server.ask(
        "change the assignee elsewhere",
        server.client.post_incident_action(
            "tracking",
            &json!({ "id": kept, "draftId": kept, "assigned": true, "assignedBy": "지민" }),
        ),
    );
    pane.update(cx, |pane, _, cx| pane.reload(cx))
        .expect("press reload");
    wait_for_ui(cx, "the new assignee after a reload", |cx| {
        pane.read_with(cx, |pane, _| {
            pane.saved_values_on_the_card()
                .contains(&"담당자: 지민".to_string())
        })
        .unwrap()
    })
    .await;

    server.ask(
        "the server looks for gh",
        server.client.get_setup_status(true),
    );
    assert!(
        gh_calls().iter().any(|call| call == "--version"),
        "the server did not use the fake gh: {:?}",
        gh_calls()
    );
    let before_publish = gh_calls().len();
    publish_with_approval(cx, pane, server, &kept).await;
    let sent: Vec<_> = gh_calls()
        .into_iter()
        .skip(before_publish)
        .filter(|call| call != "--version" && !call.starts_with("auth status"))
        .collect();
    assert_eq!(
        sent,
        Vec::<String>::new(),
        "pressing publish must not call gh"
    );
    assert_eq!(draft(server, &kept)["summary"], KEPT_SUMMARY);

    pane.update(cx, |pane, _, cx| {
        clear(pane, cx);
        pane.type_incident("", "acme/app#14");
        pane.submit_incident_action("link", Some(kept.clone()), cx);
        pane.sync_project_context(None, None, cx);
    })
    .expect("leave the project while the link is being saved");
    let started = Instant::now();
    while draft(server, &kept)["linked_issue"] != "acme/app#14" {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "link not saved"
        );
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    pane.read_with(cx, |pane, _| {
        assert_eq!(pane.status_message(), None);
        assert_eq!(
            pane.typed_incident_value(),
            "acme/app#14",
            "a late answer changed the screen of another project"
        );
    })
    .expect("read the other project's screen");

    let before = draft(server, &kept);
    pane.update(cx, |pane, _, cx| {
        pane.set_context(None, Some("proj-nav-1".into()), None, None, cx);
        clear(pane, cx);
        pane.type_incident("", "acme/app#99");
        pane.submit_incident_action("link", Some(kept.clone()), cx);
        let reason = pane.error_banner().map(|error| error.message.clone());
        assert!(
            reason
                .as_deref()
                .is_some_and(|reason| reason.contains("연결되지 않았습니다")),
            "{reason:?}"
        );
    })
    .expect("press without a connection");
    cx.background_executor()
        .timer(Duration::from_millis(200))
        .await;
    assert_eq!(draft(server, &kept), before);
    println!("incident_values: PASSED");
}

async fn publish_with_approval(cx: &mut gpui::AsyncApp, pane: Pane, server: &Server, id: &str) {
    pane.update(cx, |pane, _, cx| {
        clear(pane, cx);
        pane.type_incident(UNREPORTED, TEST_REPO);
        pane.submit_incident_action("approve", Some(id.to_string()), cx);
        pane.submit_incident_action("approve", Some(id.to_string()), cx);
    })
    .expect("press approve twice while unsupported");
    let blocked_approve = outcome(cx, pane, "approve")
        .await
        .expect_err("unsupported approve must be refused");
    assert_eq!(
        blocked_approve,
        factory_incidents_pane::INCIDENT_PUBLISH_UNSUPPORTED_NOTICE
    );
    pane.read_with(cx, |pane, _| {
        assert_eq!(pane.typed_incident_value(), TEST_REPO);
    })
    .expect("read kept target repo");
    refused(
        cx,
        pane,
        "publish",
        id,
        "",
        factory_incidents_pane::INCIDENT_PUBLISH_UNSUPPORTED_NOTICE,
    )
    .await;
    let blocked = draft(server, id);
    let blocked_approvals = blocked["history"]
        .as_array()
        .expect("history")
        .iter()
        .filter(|entry| entry["action"] == "approve")
        .count();
    assert_eq!(
        blocked_approvals, 0,
        "blocked approve must not reach the server"
    );
    assert_eq!(blocked["summary"], KEPT_SUMMARY);

    saved_send(
        server,
        "approve",
        id,
        Some(("targetRepo", TEST_REPO.to_string())),
    );
    let approved = draft(server, id);
    let approvals = approved["history"]
        .as_array()
        .expect("history")
        .iter()
        .filter(|entry| entry["action"] == "approve")
        .count();
    assert_eq!(approvals, 1, "one press must approve once");
    assert_eq!(approved["summary"], KEPT_SUMMARY);

    refused_send(server, "publish", id, None, "꺼져");
    server.ask(
        "turn on publishing",
        server.client.post_incident_action(
            "publish-config",
            &json!({ "enabled": true, "targetRepo": TEST_REPO, "targetEnabled": true }),
        ),
    );
    refused_send(server, "publish", id, None, "연결이 아직 없어");
    let approval = server
        .ask("read the approval", server.client.get_incident_approval(id))
        .expect("the approval is kept");
    assert_eq!(approval.target_repo, TEST_REPO);
    assert!(!approval.used);
    saved(cx, pane, "reassign", id, "core").await;
    refused_send(server, "publish", id, None, "다시 승인");
    saved(cx, pane, "reassign", id, "desk").await;
    saved_send(
        server,
        "approve",
        id,
        Some(("targetRepo", TEST_REPO.to_string())),
    );
    refused_send(server, "publish", id, None, "연결이 아직 없어");
    saved(cx, pane, "link", id, "acme/app#13").await;
    refused_send(server, "publish", id, None, "다시 승인");
}

fn send_incident(
    server: &Server,
    action: &str,
    id: &str,
    typed: factory_incidents_pane::incident_action::TypedValue,
) -> Result<desk_protocol::ops_studios::IncidentActionResponse, String> {
    let body = json!({ "id": id, "draftId": id, "projectId": "proj-nav-1" })
        .as_object()
        .expect("object body")
        .clone();
    server
        .runtime
        .block_on(factory_incidents_pane::incident_action::send(
            &server.client,
            action,
            body,
            typed,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        ))
}

fn refused_send(
    server: &Server,
    action: &str,
    id: &str,
    typed: factory_incidents_pane::incident_action::TypedValue,
    reason: &str,
) {
    let error =
        send_incident(server, action, id, typed).expect_err("a refused action must not look done");
    assert!(error.contains(reason), "{action}: {error}");
}

fn saved_send(
    server: &Server,
    action: &str,
    id: &str,
    typed: factory_incidents_pane::incident_action::TypedValue,
) {
    send_incident(server, action, id, typed).unwrap_or_else(|error| panic!("{action}: {error}"));
}

fn report(server: &Server, summary: &str) -> String {
    let body = json!({ "summary": summary });
    server
        .ask(
            "report an incident",
            server.client.post_incident_action("report", &body),
        )
        .id
}

fn draft(server: &Server, id: &str) -> Value {
    server.ask("read the draft", server.client.get_incident_draft(id))
}

fn clear(pane: &mut FactoryIncidentsPane, cx: &mut gpui::Context<FactoryIncidentsPane>) {
    pane.clear_status(cx);
    pane.clear_error(cx);
}

async fn outcome(cx: &mut gpui::AsyncApp, pane: Pane, action: &str) -> Result<String, String> {
    wait_for_ui(cx, action, |cx| {
        pane.read_with(cx, |pane, _| {
            pane.status_message().is_some() || pane.error_banner().is_some()
        })
        .unwrap()
    })
    .await;
    pane.read_with(cx, |pane, _| match pane.error_banner() {
        Some(error) => Err(error.message.clone()),
        None => Ok(pane.status_message().unwrap_or_default().to_string()),
    })
    .expect("read the outcome")
}

async fn press(
    cx: &mut gpui::AsyncApp,
    pane: Pane,
    action: &'static str,
    id: &str,
    typed: &str,
) -> Result<String, String> {
    pane.update(cx, |pane, _, cx| {
        clear(pane, cx);
        pane.type_incident(UNREPORTED, typed);
        pane.submit_incident_action(action, Some(id.to_string()), cx);
    })
    .expect("press the button");
    outcome(cx, pane, action).await
}

async fn refused(
    cx: &mut gpui::AsyncApp,
    pane: Pane,
    action: &'static str,
    id: &str,
    typed: &str,
    reason: &str,
) {
    let error = press(cx, pane, action, id, typed)
        .await
        .expect_err("a refused action must not look done");
    assert!(error.contains(reason), "{action} {typed:?}: {error}");
}

async fn saved(cx: &mut gpui::AsyncApp, pane: Pane, action: &'static str, id: &str, typed: &str) {
    let done = press(cx, pane, action, id, typed)
        .await
        .unwrap_or_else(|error| panic!("{action} {typed:?}: {error}"));
    assert!(done.contains("기록했습니다"), "{action}: {done}");
}
