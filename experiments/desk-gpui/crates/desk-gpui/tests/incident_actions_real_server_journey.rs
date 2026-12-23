use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig};
use gpui::{App, AppContext, Application, AsyncApp, Entity};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::factory_incidents_pane::FactoryIncidentsPane;
use crate::ui_components::factory_stop::FactoryStopControl;

struct RealServer {
    child: Child,
    root: PathBuf,
}

impl Drop for RealServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn start_server(token: &str) -> (RealServer, String) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("af-gpui-incidents-{}-{nanos}", std::process::id()));
    let [home, lock, data, bin] = ["home", "lock", "data", "bin"].map(|name| root.join(name));
    for dir in [&home, &lock, &data, &bin] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", &bin)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TOKEN", token)
        .args(["--host", "127.0.0.1", "--port", "0"])
        .arg("--lock-home")
        .arg(&lock)
        .arg("--data-dir")
        .arg(&data)
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("server stdout");
    let server = RealServer { child, root };
    let url = BufReader::new(stdout)
        .lines()
        .take(40)
        .map(|line| line.expect("read ready line"))
        .find_map(|line| {
            let ready: Value = serde_json::from_str(line.trim()).ok()?;
            (ready["ready"] == true).then(|| ready["url"].as_str().map(str::to_string))?
        })
        .expect("af-desk-server ready JSON");
    (server, url)
}

async fn act_on_incident(
    cx: &mut AsyncApp,
    pane: &Entity<FactoryIncidentsPane>,
    action: &'static str,
    draft: &str,
    typed: &str,
) -> (Option<String>, Option<String>) {
    pane.update(cx, |pane, cx| {
        pane.set_incident_target(typed);
        pane.submit_incident_action(action, Some(draft.to_string()), cx);
    })
    .expect("press an incident action");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let settled = pane
            .read_with(cx, |pane, _| {
                (!pane.is_busy()).then(|| {
                    (
                        pane.status_message().map(str::to_string),
                        pane.error_banner().map(|error| error.message.clone()),
                    )
                })
            })
            .expect("read the incident action result");
        if let Some(result) = settled {
            return result;
        }
        assert!(Instant::now() < deadline, "{action} never finished");
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
}

async fn check_incident_link_and_merge(
    cx: &mut AsyncApp,
    pane: &Entity<FactoryIncidentsPane>,
    runtime: &Runtime,
    client: &DeskClient,
    draft: &str,
) {
    let read = |id: &str| runtime.block_on(client.get_incident_draft(id));
    let saved_issue = |draft: &Value| draft["tracking"]["issue_reference"]["issue_ref"].clone();

    let (done, refused) = act_on_incident(cx, pane, "link", draft, "owner/repo#77").await;
    let linked = read(draft).expect("read the linked draft");
    assert_eq!(
        saved_issue(&linked),
        json!("owner/repo#77"),
        "the app said {done:?} {refused:?} but the server kept no link"
    );
    assert!(done.is_some() && refused.is_none(), "{done:?} {refused:?}");

    let page = "https://github.com/owner/repo/pull/78";
    act_on_incident(cx, pane, "link", draft, page).await;
    let linked = read(draft).expect("read the draft linked to a pull request");
    assert_eq!(linked["tracking"]["pull_request"]["url"], page);
    assert_eq!(saved_issue(&linked), json!("owner/repo#77"));

    for typed in ["", "77", "owner/repo"] {
        let (done, refused) = act_on_incident(cx, pane, "link", draft, typed).await;
        assert!(done.is_none(), "{typed:?} was reported as linked: {done:?}");
        assert!(refused.is_some(), "{typed:?} must say why it was refused");
    }
    assert_eq!(read(draft).expect("read again"), linked);

    let report = json!({"summary": "합칠 초안"});
    let other = runtime
        .block_on(client.post_incident_action("report", &report))
        .expect("report another draft")
        .id;
    for typed in ["", draft, "no-such-draft"] {
        let (done, refused) = act_on_incident(cx, pane, "merge", draft, typed).await;
        assert!(done.is_none(), "{typed:?} was reported as merged: {done:?}");
        assert!(refused.is_some(), "{typed:?} must say why it was refused");
    }
    assert!(
        read(&other).is_ok(),
        "a refused merge must keep both drafts"
    );
    let (done, refused) = act_on_incident(cx, pane, "merge", draft, &other).await;
    let merged = read(draft).expect("read the merged draft");
    assert!(
        merged["aliases"]
            .as_array()
            .is_some_and(|aliases| aliases.contains(&json!(other))),
        "the app said {done:?} {refused:?} but the server merged nothing: {merged}"
    );
    assert!(read(&other).is_err(), "the merged draft must be gone");
    println!("INCIDENT_LINK_AND_MERGE_SAVED_VERIFIED");
}

async fn check_incident_approve_and_publish(
    cx: &mut AsyncApp,
    pane: &Entity<FactoryIncidentsPane>,
    runtime: &Runtime,
    client: &DeskClient,
    draft: &str,
) {
    let approval = || {
        runtime
            .block_on(client.get_incidents_store())
            .expect("read the approvals")
            .approvals
            .get(draft)
            .cloned()
    };
    let before = approval();
    let (done, refused) = act_on_incident(cx, pane, "approve", draft, "owner/repo").await;
    let approved = approval().expect("the server keeps the approval");
    assert_ne!(Some(&approved), before.as_ref());
    assert_eq!(approved.target_repo, "owner/repo");
    assert!(!approved.used);
    assert!(done.is_some() && refused.is_none(), "{done:?} {refused:?}");
    let deadline = Instant::now() + Duration::from_secs(10);
    while pane
        .read_with(cx, |pane, _| pane.incident_approval(draft).cloned())
        .expect("read the approval the app holds")
        .as_ref()
        != Some(&approved)
    {
        assert!(Instant::now() < deadline, "the app never read the approval");
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }

    for (enabled, reason) in [(false, "꺼져 있어서"), (true, "연결되지 않아서")] {
        let config = json!({"targetRepo": "owner/repo", "enable": enabled});
        runtime
            .block_on(client.post_incident_action("publish-config", &config))
            .expect("set where incidents may be published");
        let (done, refused) = act_on_incident(cx, pane, "publish", draft, "").await;
        assert!(done.is_none(), "nothing was published: {done:?}");
        assert!(
            refused.as_deref().is_some_and(|said| said.contains(reason)),
            "publish enabled={enabled} must show the server's reason: {refused:?}"
        );
        assert_eq!(approval().as_ref(), Some(&approved));
    }
    println!("INCIDENT_APPROVAL_SAVED_AND_PUBLISH_REASON_VERIFIED");
}

pub fn run() {
    let token = "gpui-incident-actions-token-0123456789";
    let (server, url) = start_server(token);
    let server = Arc::new(Mutex::new(Some(server)));
    let panicked = Arc::clone(&server);
    let show_panic = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        show_panic(info);
        if let Ok(mut server) = panicked.lock() {
            drop(server.take());
        }
        std::process::exit(1);
    }));

    let runtime = Arc::new(Runtime::new().expect("tokio runtime"));
    let client = DeskClient::new(DeskConfig::new(&url, token).expect("client config"))
        .expect("connect the client");
    let draft = runtime
        .block_on(client.post_incident_action(
            "report",
            &json!({"title": "로그인 실패", "summary": "로그인 화면이 멈춰요"}),
        ))
        .expect("report an incident")
        .id;

    Application::new().run(move |cx: &mut App| {
        let stop = cx.new(|_| FactoryStopControl::new(|_| false));
        let pane = cx.new(|cx| {
            let mut pane = FactoryIncidentsPane::new(cx, Arc::clone(&runtime), stop);
            pane.set_context(Some(client.clone()), None, None, None, cx);
            pane
        });
        cx.spawn(async move |cx| {
            check_incident_link_and_merge(cx, &pane, &runtime, &client, &draft).await;
            check_incident_approve_and_publish(cx, &pane, &runtime, &client, &draft).await;
            println!("incident_actions_real_server_journey: PASSED");
            drop(server.lock().expect("server").take());
            std::process::exit(0);
        })
        .detach();
    });
}
