use std::fs;
use std::path::PathBuf;

use af_desk_server::agent_instructions::{
    compute_unified_diff, discover_loaded_session_config_with_context,
};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::server::{RunningServer, spawn_server};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{http_req, test_config, unique_temp_dir};

const UNSEEN: &str = "a-new-provider";
const NEW_SECRET: &str = "only-for-the-one-who-saved";

struct Desk {
    root: PathBuf,
    data: PathBuf,
    home: PathBuf,
    server: RunningServer,
}

fn provider_ids() -> [&'static str; SupportedProvider::ALL.len()] {
    SupportedProvider::ALL.map(SupportedProvider::id)
}

fn shared_spec(name: &str) -> Value {
    json!({
        "type": "stdio",
        "command": "node",
        "args": [format!("{name}.js")],
        "env": { "TOKEN": format!("{name}-shared") }
    })
}

fn shared_servers(names: &[&str]) -> Value {
    names
        .iter()
        .map(|name| (name.to_string(), shared_spec(name)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn new_spec() -> Value {
    json!({
        "type": "http",
        "url": "https://mcp.example.com/alpha",
        "headers": { "Authorization": NEW_SECRET }
    })
}

fn save_body(provider: &str, name: &str) -> Value {
    json!({ "provider": provider, "scope": "user", "name": name, "spec": new_spec() })
}

fn entry(provider: &str, name: &str, spec: Value) -> Value {
    json!({
        "provider": provider,
        "scope": "user",
        "name": name,
        "spec": spec,
        "file": "agent-config-mcp.json",
        "projectId": null
    })
}

fn named<'a>(servers: &'a [Value], name: &str) -> Vec<&'a Value> {
    servers.iter().filter(|s| s["name"] == name).collect()
}

fn sorted_names(servers: &[Value]) -> Vec<&str> {
    let mut names: Vec<&str> = servers
        .iter()
        .map(|s| s["name"].as_str().expect("name"))
        .collect();
    names.sort_unstable();
    names
}

impl Desk {
    async fn start(label: &str) -> Self {
        let root = unique_temp_dir(label);
        let [data, lock, home] = ["data", "lock", "home"].map(|dir| root.join(dir));
        for dir in [&data, &lock, &home] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        let server = spawn_server(test_config(data.clone(), lock), None)
            .await
            .expect("spawn server");
        Self {
            root,
            data,
            home,
            server,
        }
    }

    async fn stop(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }

    fn write(&self, doc: &Value) {
        fs::write(
            self.data.join("agent-config-mcp.json"),
            format!("{}\n", serde_json::to_string_pretty(doc).expect("encode")),
        )
        .expect("write store");
    }

    fn share_three(&self) {
        self.write(&json!({
            "servers": shared_servers(&["alpha", "beta", "gamma"]),
            "entries": []
        }));
    }

    fn stored(&self) -> Value {
        let raw = fs::read_to_string(self.data.join("agent-config-mcp.json")).expect("read store");
        serde_json::from_str(&raw).expect("parse store")
    }

    fn stored_text(&self) -> String {
        format!(
            "{}\n",
            serde_json::to_string_pretty(&self.stored()).expect("encode")
        )
    }

    fn loaded(&self, provider: &str) -> Vec<Value> {
        discover_loaded_session_config_with_context(
            &self.data, &self.home, None, None, "s-shared", None, provider,
        )["mcpServers"]
            .as_array()
            .expect("mcpServers")
            .clone()
    }

    async fn ask(&self, method: Method, path: &str, body: Option<Value>) -> Value {
        let (status, answer) = http_req(self.server.port(), method, path, body).await;
        assert_eq!(status, StatusCode::OK, "{path}: {answer}");
        answer
    }

    async fn listed(&self) -> Vec<Value> {
        self.ask(Method::GET, "/api/agent-config/mcp", None).await["servers"]
            .as_array()
            .expect("servers")
            .clone()
    }

    async fn save(&self, body: Value) {
        let answer = self
            .ask(Method::PUT, "/api/agent-config/mcp", Some(body))
            .await;
        assert_eq!(answer["servers"], json!(self.listed().await));
    }

    async fn remove(&self, provider: &str, name: &str) {
        let path = format!("/api/agent-config/mcp?provider={provider}&scope=user&name={name}");
        let answer = self.ask(Method::DELETE, &path, None).await;
        assert_eq!(answer["servers"], json!(self.listed().await));
    }

    async fn diff(&self, body: Value) -> Value {
        self.ask(Method::POST, "/api/agent-config/mcp/diff", Some(body))
            .await
    }

    async fn previewed(&self) -> Vec<(String, String)> {
        let answer = self.ask(Method::GET, "/api/mcp/preview", None).await;
        let mut rows: Vec<(String, String)> = answer["servers"]
            .as_array()
            .expect("preview")
            .iter()
            .map(|row| {
                let text = |key: &str| row[key].as_str().expect("text").to_string();
                (text("name"), text("transport"))
            })
            .collect();
        rows.sort();
        rows
    }

    async fn check_untouched_stay_shared(&self) {
        assert_eq!(self.stored()["servers"], shared_servers(&["beta", "gamma"]));
        let listed = self.listed().await;
        for name in ["beta", "gamma"] {
            assert_eq!(named(&listed, name).len(), 1, "{name} in {listed:?}");
            for provider in provider_ids().into_iter().chain([UNSEEN]) {
                let loaded = self.loaded(provider);
                let found = named(&loaded, name);
                assert_eq!(found.len(), 1, "{name} for {provider}: {loaded:?}");
                assert_eq!(found[0]["spec"], shared_spec(name), "{name} for {provider}");
            }
        }
    }
}

fn check_diff_leaves_the_rest_alone(diff: &Value) {
    assert_eq!(diff["changed"], true);
    let text = diff["diff"].as_str().expect("diff");
    for line in text.lines().filter(|line| line.starts_with(['+', '-'])) {
        assert!(
            !line.contains("beta") && !line.contains("gamma"),
            "{line}\nin\n{text}"
        );
    }
}

fn row(name: &str, transport: &str) -> (String, String) {
    (name.to_string(), transport.to_string())
}

#[tokio::test]
async fn every_provider_gets_the_shared_servers_even_one_never_seen_before() {
    let desk = Desk::start("shared-all").await;
    desk.share_three();
    for provider in provider_ids().into_iter().chain([UNSEEN]) {
        let loaded = desk.loaded(provider);
        assert_eq!(
            sorted_names(&loaded),
            ["alpha", "beta", "gamma"],
            "{provider}"
        );
        assert!(
            loaded
                .iter()
                .all(|s| s["provider"] == provider && s["referenceOnly"] == true),
            "{loaded:?}"
        );
    }
    assert_eq!(desk.loaded("  "), Vec::<Value>::new());
    desk.stop().await;
}

#[tokio::test]
async fn saving_a_shared_server_changes_it_for_that_provider_only() {
    let desk = Desk::start("shared-save").await;
    for saver in provider_ids() {
        desk.share_three();
        check_diff_leaves_the_rest_alone(&desk.diff(save_body(saver, "alpha")).await);
        desk.save(save_body(saver, "alpha")).await;
        assert_eq!(desk.diff(save_body(saver, "alpha")).await["changed"], false);

        desk.check_untouched_stay_shared().await;
        let listed = desk.listed().await;
        let rows = named(&listed, "alpha");
        assert_eq!(rows.len(), provider_ids().len());
        assert_eq!(
            rows.last().expect("alpha")["spec"],
            new_spec(),
            "a client that keeps one server per name keeps the last one"
        );
        for provider in provider_ids() {
            let expected = if provider == saver {
                new_spec()
            } else {
                shared_spec("alpha")
            };
            let loaded = desk.loaded(provider);
            let found = named(&loaded, "alpha");
            assert_eq!(found.len(), 1, "{provider} after {saver}: {loaded:?}");
            assert_eq!(found[0]["spec"], expected, "{provider} after {saver}");
            assert_eq!(found[0]["referenceOnly"], true, "{provider} after {saver}");
            assert!(
                listed.contains(&entry(provider, "alpha", expected)),
                "{provider} after {saver}: {listed:?}"
            );
        }
        assert_eq!(sorted_names(&desk.loaded(UNSEEN)), ["beta", "gamma"]);
        assert_eq!(
            desk.previewed().await,
            [
                row("alpha", "stdio"),
                row("alpha", "streamable-http"),
                row("beta", "stdio"),
                row("gamma", "stdio"),
            ]
        );
    }
    desk.stop().await;
}

#[tokio::test]
async fn removing_a_shared_server_removes_it_for_that_provider_only() {
    let desk = Desk::start("shared-remove").await;
    for remover in provider_ids() {
        desk.share_three();
        let gone = json!({ "provider": remover, "scope": "user", "name": "alpha" });
        check_diff_leaves_the_rest_alone(&desk.diff(gone.clone()).await);
        desk.remove(remover, "alpha").await;
        assert_eq!(desk.diff(gone).await["changed"], false);

        desk.check_untouched_stay_shared().await;
        let listed = desk.listed().await;
        for provider in provider_ids() {
            let loaded = desk.loaded(provider);
            let found = named(&loaded, "alpha");
            let kept = entry(provider, "alpha", shared_spec("alpha"));
            assert_eq!(listed.contains(&kept), provider != remover, "{listed:?}");
            if provider == remover {
                assert!(found.is_empty(), "{provider}: {loaded:?}");
            } else {
                assert_eq!(found.len(), 1, "{provider} after {remover}: {loaded:?}");
                assert_eq!(found[0]["spec"], shared_spec("alpha"));
            }
        }
        assert_eq!(
            desk.previewed().await,
            [
                row("alpha", "stdio"),
                row("beta", "stdio"),
                row("gamma", "stdio")
            ]
        );

        assert_eq!(sorted_names(&desk.loaded(UNSEEN)), ["beta", "gamma"]);
        for provider in provider_ids() {
            desk.remove(provider, "alpha").await;
        }
        desk.check_untouched_stay_shared().await;
        assert_eq!(sorted_names(&desk.listed().await), ["beta", "gamma"]);
        assert_eq!(
            desk.previewed().await,
            [row("beta", "stdio"), row("gamma", "stdio")]
        );
    }
    desk.stop().await;
}

#[tokio::test]
async fn a_server_the_provider_already_has_is_not_replaced_by_the_shared_one() {
    let desk = Desk::start("shared-own").await;
    let [owner, saver, others @ ..] = provider_ids();
    let own = json!({ "type": "stdio", "command": "node", "args": ["own-alpha.js"] });
    desk.write(&json!({
        "servers": shared_servers(&["alpha", "beta", "gamma"]),
        "entries": [entry(owner, "alpha", own.clone())]
    }));
    desk.save(save_body(saver, "alpha")).await;

    desk.check_untouched_stay_shared().await;
    let expected = [(owner, own), (saver, new_spec())]
        .into_iter()
        .chain(others.map(|provider| (provider, shared_spec("alpha"))));
    for (provider, spec) in expected {
        let loaded = desk.loaded(provider);
        let found = named(&loaded, "alpha");
        assert_eq!(found.len(), 1, "{provider}: {loaded:?}");
        assert_eq!(found[0]["spec"], spec, "{provider}");
    }
    desk.stop().await;
}

#[tokio::test]
async fn a_server_saved_for_one_provider_never_reaches_another() {
    let desk = Desk::start("shared-private").await;
    for saver in provider_ids() {
        desk.share_three();
        desk.save(save_body(saver, "private")).await;
        assert_eq!(
            desk.stored(),
            json!({
                "servers": shared_servers(&["alpha", "beta", "gamma"]),
                "entries": [entry(saver, "private", new_spec())]
            })
        );
        for provider in provider_ids().into_iter().chain([UNSEEN]) {
            let loaded = desk.loaded(provider);
            assert_eq!(
                named(&loaded, "private").len(),
                usize::from(provider == saver),
                "{provider} after {saver}: {loaded:?}"
            );
            assert_eq!(
                json!(loaded).to_string().contains(NEW_SECRET),
                provider == saver
            );
        }
    }
    desk.stop().await;
}

#[tokio::test]
async fn project_servers_leave_the_shared_ones_alone() {
    let desk = Desk::start("shared-project").await;
    desk.share_three();
    let before = desk.stored();
    let mut body = save_body(provider_ids()[0], "alpha");
    body["scope"] = json!("project");
    body["projectId"] = json!("proj-1");
    desk.ask(Method::PUT, "/api/agent-config/mcp", Some(body))
        .await;
    assert_eq!(desk.stored()["servers"], before["servers"]);
    let path = format!(
        "/api/agent-config/mcp?provider={}&scope=project&projectId=proj-1&name=alpha",
        provider_ids()[0]
    );
    desk.ask(Method::DELETE, &path, None).await;
    assert_eq!(desk.stored(), before);
    desk.stop().await;
}

#[tokio::test]
async fn the_diff_of_a_removal_shows_what_the_removal_does_when_a_part_is_left_out() {
    let desk = Desk::start("shared-by-part").await;
    let last = provider_ids()[provider_ids().len() - 1];
    for (body, query) in [
        (json!({ "name": "alpha" }), "name=alpha".to_string()),
        (
            json!({ "name": "alpha", "provider": last }),
            format!("name=alpha&provider={last}"),
        ),
        (
            json!({ "name": "alpha", "scope": "project", "projectId": "proj-1" }),
            "name=alpha&scope=project&projectId=proj-1".to_string(),
        ),
    ] {
        let mut own = entry(provider_ids()[0], "alpha", new_spec());
        own["scope"] = json!("project");
        own["projectId"] = json!("proj-1");
        desk.write(&json!({
            "servers": shared_servers(&["alpha", "beta", "gamma"]),
            "entries": [own]
        }));
        let before = desk.stored_text();
        let shown = desk.diff(body).await;
        assert_eq!(shown["changed"], true, "{query}");
        let path = format!("/api/agent-config/mcp?{query}");
        desk.ask(Method::DELETE, &path, None).await;
        assert_eq!(
            shown["diff"],
            compute_unified_diff(&before, &desk.stored_text(), "agent-config-mcp.json"),
            "{query}"
        );
    }
    for part in ["provider", "scope"] {
        let mut body = json!({ "provider": last, "scope": "user", "name": "alpha" });
        body[part] = json!(1);
        let (status, answer) = http_req(
            desk.server.port(),
            Method::POST,
            "/api/agent-config/mcp/diff",
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{part}: {answer}");
    }
    desk.stop().await;
}

#[tokio::test]
async fn the_bot_preview_shows_equal_copies_once_and_different_ones_apart() {
    let desk = Desk::start("shared-preview").await;
    let [first, second, others @ ..] = provider_ids();
    let copies = others
        .into_iter()
        .chain([second])
        .map(|provider| entry(provider, "alpha", shared_spec("alpha")));
    let entries = [entry(first, "alpha", new_spec())]
        .into_iter()
        .chain(copies)
        .collect::<Vec<_>>();
    desk.write(&json!({
        "servers": {},
        "entries": entries
    }));
    assert_eq!(
        desk.previewed().await,
        [row("alpha", "stdio"), row("alpha", "streamable-http")]
    );
    desk.stop().await;
}
