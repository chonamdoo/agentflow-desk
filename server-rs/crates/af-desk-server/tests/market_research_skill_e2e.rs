#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch3::bots_platform::is_market_research_bot;
use af_desk_server::server::{RunningServer, spawn_server};
use af_skill_bundle::registry::find_reviewed_release;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "market-research-skill-test-token-0123456789";

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn start_server(root: &Path) -> RunningServer {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("create lock dir");
    fs::create_dir_all(&data_dir).expect("create data dir");
    spawn_server(
        Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "market-research-e2e".to_string(),
            instance_id: "market-research-e2e".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        },
        None,
    )
    .await
    .expect("start server")
}

async fn send_json(
    server: &RunningServer,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let port = server.port();
    let socket = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
        .await
        .expect("handshake");
    tokio::spawn(conn);
    let payload = body.map(|v| v.to_string()).unwrap_or_default();
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Full::new(Bytes::from(payload)))
        .expect("build request");
    let response = sender.send_request(request).await.expect("send request");
    let status = response.status();
    let raw = response
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let value = serde_json::from_slice(&raw).expect("parse json response");
    (status, value)
}

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new(label: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("af-mkt-skill-{label}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).expect("create temp root");
        Self { path }
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn market_research_bot_matcher_handles_slug_prefix_and_origin_template() {
    assert!(is_market_research_bot("market-research", None));
    assert!(is_market_research_bot("market-research-2", None));
    assert!(is_market_research_bot(
        "custom-slug",
        Some("market-research")
    ));
    assert!(is_market_research_bot(
        "custom-slug",
        Some("market_research")
    ));
    assert!(!is_market_research_bot("coding-lead", None));
    assert!(!is_market_research_bot("market-researcher", None));
    assert!(!is_market_research_bot("ui-design", Some("ui-design")));
}

#[tokio::test]
async fn post_bots_auto_equips_deep_research_only_for_market_research_bots() {
    let temp = TempRoot::new("post-bots");
    let server = start_server(&temp.path).await;
    let release = find_reviewed_release("deep-research", "1.0.0")
        .expect("lookup deep-research release")
        .expect("deep-research@1.0.0 must be bundled");

    let (status, created_by_slug) = send_json(
        &server,
        Method::POST,
        "/api/bots",
        Some(json!({
            "slug": "market-research",
            "displayName": "시장조사",
            "role": "시장·경쟁 분석"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created_by_slug}");
    let slug_bot_id = created_by_slug["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let (skills_status, skills_payload) = send_json(
        &server,
        Method::GET,
        &format!("/api/bots/{slug_bot_id}/skills"),
        None,
    )
    .await;
    assert_eq!(skills_status, StatusCode::OK, "{skills_payload}");
    let skills = skills_payload["skills"].as_array().expect("skills array");
    assert_eq!(skills.len(), 1, "{skills_payload}");
    assert_eq!(skills[0]["skillId"], "deep-research");
    assert_eq!(skills[0]["version"], "1.0.0");
    assert_eq!(skills[0]["treeSha256"], release.release.tree.sha256);

    let materialized = temp
        .path
        .join("data")
        .join("bots")
        .join(&slug_bot_id)
        .join("skills")
        .join("deep-research")
        .join("SKILL.md");
    assert!(
        materialized.is_file(),
        "expected {}",
        materialized.display()
    );
    let materialized_text = fs::read_to_string(&materialized).expect("read SKILL.md");
    assert!(materialized_text.contains("# Deep Research"));

    let (tpl_status, created_by_template) = send_json(
        &server,
        Method::POST,
        "/api/bots",
        Some(json!({
            "slug": "competitor-intel",
            "displayName": "경쟁 분석 봇",
            "originTemplateId": "market-research",
            "role": "경쟁사 분석"
        })),
    )
    .await;
    assert_eq!(tpl_status, StatusCode::CREATED, "{created_by_template}");
    let tpl_bot_id = created_by_template["bot"]["botId"]
        .as_str()
        .expect("tpl botId")
        .to_string();
    let (tpl_skills_status, tpl_skills_payload) = send_json(
        &server,
        Method::GET,
        &format!("/api/bots/{tpl_bot_id}/skills"),
        None,
    )
    .await;
    assert_eq!(tpl_skills_status, StatusCode::OK, "{tpl_skills_payload}");
    let tpl_skills = tpl_skills_payload["skills"].as_array().expect("tpl skills");
    assert_eq!(tpl_skills.len(), 1, "{tpl_skills_payload}");
    assert_eq!(tpl_skills[0]["skillId"], "deep-research");
    assert_eq!(tpl_skills[0]["version"], "1.0.0");
    let tpl_skill_md = temp
        .path
        .join("data")
        .join("bots")
        .join(&tpl_bot_id)
        .join("skills")
        .join("deep-research")
        .join("SKILL.md");
    assert!(
        tpl_skill_md.is_file(),
        "expected {}",
        tpl_skill_md.display()
    );

    let (coding_status, created_coding) = send_json(
        &server,
        Method::POST,
        "/api/bots",
        Some(json!({
            "slug": "coding-lead",
            "displayName": "코딩",
            "role": "코드 구현"
        })),
    )
    .await;
    assert_eq!(coding_status, StatusCode::CREATED, "{created_coding}");
    let coding_bot_id = created_coding["bot"]["botId"]
        .as_str()
        .expect("coding botId")
        .to_string();
    let (coding_skills_status, coding_skills_payload) = send_json(
        &server,
        Method::GET,
        &format!("/api/bots/{coding_bot_id}/skills"),
        None,
    )
    .await;
    assert_eq!(
        coding_skills_status,
        StatusCode::OK,
        "{coding_skills_payload}"
    );
    assert_eq!(
        coding_skills_payload["skills"]
            .as_array()
            .expect("coding skills")
            .len(),
        0
    );
    let coding_skill_dir = temp
        .path
        .join("data")
        .join("bots")
        .join(&coding_bot_id)
        .join("skills")
        .join("deep-research");
    assert!(!coding_skill_dir.exists());

    server.shutdown().await;
}

#[tokio::test]
async fn boot_backfill_equips_existing_market_research_bot_idempotently() {
    let temp = TempRoot::new("boot-backfill");
    let data_dir = temp.path.join("data");
    fs::create_dir_all(&data_dir).expect("create data dir");
    let db_path = data_dir.join("agentflow.db");
    let qa_release = find_reviewed_release("qa-summary", "1.0.0")
        .expect("lookup qa-summary release")
        .expect("qa-summary@1.0.0 must be bundled");
    let custom_instructions = "기존 시장조사 봇의 사용자 지정 지침을 보존합니다.";
    let (existing_mkt_id, existing_other_id) = {
        let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
        let mkt = db
            .create_bot(&json!({
                "slug": "market-research",
                "displayName": "시장조사 봇",
                "role": "시장·경쟁 분석",
                "instructionsMd": custom_instructions
            }))
            .expect("seed market-research bot");
        let other = db
            .create_bot(&json!({
                "slug": "coding-lead",
                "displayName": "코딩",
                "role": "코드 구현"
            }))
            .expect("seed coding-lead bot");
        let mkt_id = mkt["botId"].as_str().expect("mkt id").to_string();
        let other_id = other["botId"].as_str().expect("other id").to_string();
        db.install_bot_skill_release(
            &mkt_id,
            &data_dir.join("bots"),
            "qa-summary",
            "1.0.0",
            &qa_release.release.tree.sha256,
        )
        .expect("pin existing qa-summary skill");
        assert_eq!(db.list_bot_skills(&mkt_id).expect("pre skills").len(), 1);
        let _ = db.close();
        (mkt_id, other_id)
    };

    let first_boot = start_server(&temp.path).await;
    let (status1, skills1) = send_json(
        &first_boot,
        Method::GET,
        &format!("/api/bots/{existing_mkt_id}/skills"),
        None,
    )
    .await;
    assert_eq!(status1, StatusCode::OK, "{skills1}");
    let list1 = skills1["skills"].as_array().expect("skills1 array");
    let ids1: Vec<&str> = list1
        .iter()
        .filter_map(|item| item["skillId"].as_str())
        .collect();
    assert_eq!(ids1, vec!["deep-research", "qa-summary"], "{skills1}");
    assert_eq!(list1[0]["version"], "1.0.0");

    let (other_status, other_skills) = send_json(
        &first_boot,
        Method::GET,
        &format!("/api/bots/{existing_other_id}/skills"),
        None,
    )
    .await;
    assert_eq!(other_status, StatusCode::OK, "{other_skills}");
    assert!(
        other_skills["skills"]
            .as_array()
            .expect("other skills")
            .is_empty()
    );

    let (detail_status, detail_payload) = send_json(
        &first_boot,
        Method::GET,
        &format!("/api/bots/{existing_mkt_id}"),
        None,
    )
    .await;
    assert_eq!(detail_status, StatusCode::OK, "{detail_payload}");
    assert_eq!(detail_payload["instructionsMd"], custom_instructions);
    first_boot.shutdown().await;

    let second_boot = start_server(&temp.path).await;
    let (status2, skills2) = send_json(
        &second_boot,
        Method::GET,
        &format!("/api/bots/{existing_mkt_id}/skills"),
        None,
    )
    .await;
    assert_eq!(status2, StatusCode::OK, "{skills2}");
    let list2 = skills2["skills"].as_array().expect("skills2 array");
    let ids2: Vec<&str> = list2
        .iter()
        .filter_map(|item| item["skillId"].as_str())
        .collect();
    assert_eq!(ids2, vec!["deep-research", "qa-summary"], "{skills2}");
    assert_eq!(list2[0]["version"], "1.0.0");
    let (detail_status2, detail_payload2) = send_json(
        &second_boot,
        Method::GET,
        &format!("/api/bots/{existing_mkt_id}"),
        None,
    )
    .await;
    assert_eq!(detail_status2, StatusCode::OK, "{detail_payload2}");
    assert_eq!(detail_payload2["instructionsMd"], custom_instructions);
    let skill_md = data_dir
        .join("bots")
        .join(&existing_mkt_id)
        .join("skills")
        .join("deep-research")
        .join("SKILL.md");
    assert!(skill_md.is_file(), "expected {}", skill_md.display());
    second_boot.shutdown().await;
}
