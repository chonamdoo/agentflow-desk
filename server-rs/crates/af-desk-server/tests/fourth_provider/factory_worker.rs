use std::sync::Arc;
use std::time::Duration;

use af_desk_server::factory::loop_task::{
    DEFAULT_INTAKE_INTERVAL_SECS, DEFAULT_VIEWER_LOGIN_TTL_SECS, FactoryLoopConfig, PassReport,
    PassTrigger,
};
use af_desk_server::factory::ports::{
    AfCallRecord, FakeAf, FakeClock, FakeGithub, IssueSnapshot, IssueState, RepoRef,
};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::server::{RunningServer, spawn_server_with_factory_ports_and_db_inbox};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Install, call};

const CAN_CODE: SupportedProvider = SupportedProvider::Synthetic;
const CANNOT_CODE: SupportedProvider = SupportedProvider::SyntheticLocal;
const UNREGISTERED: &str = "never-registered";
const NOW: i64 = 1_764_892_800;

struct Factory {
    srv: RunningServer,
    af: Arc<FakeAf>,
    project: String,
}

impl Factory {
    async fn with_one_issue(install: &Install) -> Self {
        let github = Arc::new(FakeGithub::new("maintainer"));
        github.upsert_issue(
            &RepoRef::parse("acme/demo").expect("repo"),
            IssueSnapshot {
                number: 1,
                title: "Waiting work".to_string(),
                body: "Body".to_string(),
                author: "maintainer".to_string(),
                labels: vec!["bug".to_string()],
                state: IssueState::Open,
                created_at: NOW + 10,
                updated_at: NOW + 10,
                url: "https://github.com/acme/demo/issues/1".to_string(),
            },
        );
        let af = Arc::new(FakeAf::new());
        let srv = spawn_server_with_factory_ports_and_db_inbox(
            install.config(),
            github,
            af.clone(),
            Arc::new(FakeClock::new(NOW)),
            FactoryLoopConfig {
                pass_interval: Duration::from_secs(60),
                intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
                viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
                spawn_background_tasks: false,
            },
        )
        .await
        .expect("spawn server");
        let repo = install.root.join("repo");
        std::fs::create_dir_all(repo.join(".git")).expect("create git dir");
        let mut factory = Self {
            srv,
            af,
            project: String::new(),
        };
        let created = factory
            .send(
                Method::POST,
                "/api/projects",
                json!({
                    "name": "Demo",
                    "path": repo,
                    "kind": "github",
                    "github": {
                        "owner": "acme",
                        "repo": "demo",
                        "remoteUrl": "https://github.com/acme/demo.git",
                        "defaultBranch": "main"
                    }
                }),
            )
            .await;
        let id = created["project"]["id"].as_str().expect("project id");
        factory.project = format!("/api/projects/{id}");
        factory
            .send(
                Method::PATCH,
                "/api/settings",
                json!({ "factory": { "enabled": true } }),
            )
            .await;
        for (path, body) in [
            ("vision", json!({ "vision": "# Goals\n- Safe intake only" })),
            (
                "autonomy",
                json!({ "mode": "software_factory", "limits": { "dailyBudgetUsd": 20.0 } }),
            ),
        ] {
            let path = format!("{}/{path}", factory.project);
            factory.send(Method::PUT, &path, body).await;
        }
        factory
    }

    async fn send(&self, method: Method, path: &str, body: Value) -> Value {
        let (status, answer) = call(self.srv.port(), method, path, body).await;
        assert!(
            [StatusCode::OK, StatusCode::CREATED].contains(&status),
            "{path} -> {status}: {answer}"
        );
        answer
    }

    async fn pass_with_default(&self, provider: &str) -> PassReport {
        self.send(
            Method::PATCH,
            &self.project,
            json!({ "defaultProvider": provider }),
        )
        .await;
        let id = self.project.rsplit('/').next().expect("project id");
        self.srv
            .factory_supervisor()
            .expect("supervisor")
            .run_pass(id, PassTrigger::Tick)
            .await
            .expect("pass")
    }

    async fn pass_with_stored_default(&self, install: &Install, provider: &str) -> PassReport {
        let id = self.project.rsplit('/').next().expect("project id");
        let db = install.open_db();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET default_provider = ?1 WHERE id = ?2",
                af_desk_db::rusqlite::params![provider, id],
            )?;
            Ok(())
        })
        .expect("store unregistered default provider");
        drop(db);
        self.srv
            .factory_supervisor()
            .expect("supervisor")
            .run_pass(id, PassTrigger::Tick)
            .await
            .expect("pass")
    }

    async fn status(&self) -> Value {
        let path = format!("{}/factory", self.project);
        self.send(Method::GET, &path, Value::Null).await
    }

    async fn open_inbox(&self) -> Vec<Value> {
        let id = self.project.rsplit('/').next().expect("project id");
        let path = format!("/api/inbox?status=open&projectId={id}");
        let inbox = self.send(Method::GET, &path, Value::Null).await;
        inbox.as_array().expect("inbox").clone()
    }

    fn started_providers(&self) -> Vec<String> {
        self.af
            .calls()
            .into_iter()
            .filter_map(|record| match record {
                AfCallRecord::Start { request, .. } => Some(request.provider),
                _ => None,
            })
            .collect()
    }
}

#[tokio::test]
async fn the_factory_starts_a_new_provider_by_its_own_id_or_says_why_it_cannot() {
    let install = Install::existing_before_the_provider_was_registered(CAN_CODE, "factory-worker");
    let factory = Factory::with_one_issue(&install).await;

    for (provider, code, seed_legacy) in [
        (CANNOT_CODE.id(), "unsupported_af_coding_provider", false),
        (UNREGISTERED, "unknown_provider", true),
    ] {
        let report = if seed_legacy {
            let (status, refused) = call(
                factory.srv.port(),
                Method::PATCH,
                &factory.project,
                json!({ "defaultProvider": provider }),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
            assert_eq!(refused["error"]["code"], code, "{refused}");
            factory.pass_with_stored_default(&install, provider).await
        } else {
            factory.pass_with_default(provider).await
        };
        assert_eq!(report.builds_started, 0);
        assert!(factory.started_providers().is_empty(), "{provider}");
        let status = factory.status().await;
        let refusal = &status["workerRefusal"];
        assert_eq!(refusal["provider"], provider, "{status}");
        assert_eq!(refusal["code"], code, "{status}");
        let message = refusal["message"].as_str().expect("message");
        let open = factory.open_inbox().await;
        assert_eq!(open.len(), 1, "{open:?}");
        assert!(
            open[0]["title"]
                .as_str()
                .is_some_and(|title| title.contains(message)),
            "{open:?}"
        );
    }

    let started = factory.pass_with_default(CAN_CODE.id()).await;
    assert_eq!(started.builds_started, 1);
    assert_eq!(factory.started_providers(), [CAN_CODE.id()]);
    assert_eq!(factory.status().await["workerRefusal"], Value::Null);
    assert!(factory.open_inbox().await.is_empty());

    factory.srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}
