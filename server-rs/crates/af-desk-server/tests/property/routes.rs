#[path = "../../../../../tests/property/runner.rs"]
mod runner;

use super::*;

#[test]
fn property_p02_config_files() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let root = unique_temp_dir("property-paths");
    let (srv, repo) = rt.block_on(spawn_parity_server(&root, None));
    let port = srv.port();
    let (status, response) = rt.block_on(http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({"name":"paths","path":repo})),
    ));
    assert_eq!(status, StatusCode::CREATED, "{response}");
    let pid = response["project"]["id"].as_str().unwrap();
    let names = [".git", ".agent-flow", ".GiT", ".ssh", "docs"];
    for (i, name) in names.iter().enumerate() {
        fs::create_dir_all(repo.join(name)).unwrap();
        symlink(repo.join(name), repo.join(format!("dir{i}"))).unwrap();
        symlink(repo.join(format!("dir{i}")), repo.join(format!("link{i}"))).unwrap();
    }
    fs::create_dir_all(repo.join("nested")).unwrap();
    let finite =
        (0..5).flat_map(|dir| (0..4).flat_map(move |form| (0..5).map(move |op| [dir, form, op])));
    runner::check("P-02", finite, [5, 4, 5], 12, |[dir, form, op]| {
        let name = names[dir as usize];
        let target = repo.join(name).join("notes.md");
        fs::write(&target, b"before").unwrap();
        let rel = match form {
            0 => format!("{name}/notes.md"),
            1 => format!("dir{dir}/notes.md"),
            2 => format!("link{dir}/notes.md"),
            _ => format!("nested/../{name}/notes.md"),
        };
        let endpoint = if op < 2 {
            "/api/files"
        } else {
            "/api/agent-config/file"
        };
        let method = match op {
            0 | 2 => Method::GET,
            1 | 3 => Method::PUT,
            _ => Method::DELETE,
        };
        let (uri, body) = if method == Method::PUT {
            (
                endpoint.to_owned(),
                Some(json!({"root":"project","projectId":pid,"path":rel,"content":"after"})),
            )
        } else {
            (
                format!("{endpoint}?root=project&projectId={pid}&path={rel}"),
                None,
            )
        };
        let (status, response) = rt.block_on(http_req(port, method.clone(), &uri, body));
        let bytes = fs::read(&target).ok();
        if dir != 4 {
            if status != StatusCode::FORBIDDEN
                || response["error"]["code"] != "forbidden_file"
                || bytes.as_deref() != Some(b"before")
            {
                return Err(format!("{method} {rel}: {status}, {response}"));
            }
        } else if status.is_success() || form == 0 {
            let expected = match method {
                Method::PUT => Some(b"after".as_slice()),
                Method::DELETE => None,
                _ => Some(b"before".as_slice()),
            };
            if !status.is_success() || bytes.as_deref() != expected {
                return Err(format!("ordinary {method} {rel}: {status}, {response}"));
            }
        } else if !status.is_client_error() || bytes.as_deref() != Some(b"before") {
            return Err(format!(
                "ordinary path rejection changed disk: {method} {rel}, {status}"
            ));
        }
        Ok(())
    });
    runner::check("P-02", [[0], [1]], [65535], 4, |[n]| {
        let content = format!("project instructions {n}");
        let body =
            json!({"root":"agentflow","projectId":pid,"path":"INSTRUCTIONS.md","content":content});
        let (write, _) = rt.block_on(http_req(
            port,
            Method::PUT,
            "/api/agent-config/file",
            Some(body),
        ));
        let uri =
            format!("/api/agent-config/file?root=agentflow&projectId={pid}&path=INSTRUCTIONS.md");
        let (read, result) = rt.block_on(http_req(port, Method::GET, &uri, None));
        if !write.is_success()
            || !read.is_success()
            || result["content"] != content
            || fs::read_to_string(project_instructions_path(&repo))
                .ok()
                .as_ref()
                != Some(&content)
        {
            return Err(format!(
                "project instructions exception: PUT {write}, GET {read}, {result}"
            ));
        }
        Ok(())
    });
    rt.block_on(srv.shutdown());
    fs::remove_dir_all(root).unwrap();
}

async fn provider_trace(
    port: u16,
    db: &DeskDb,
    provider: &str,
    mask: u64,
    web: bool,
) -> Result<Vec<Value>, String> {
    let other = if provider == "codex" {
        "claude"
    } else {
        "codex"
    };
    let (status, _) = web_path_patch_disabled(port, json!([other])).await;
    assert_eq!(status, StatusCode::OK);
    let mut trace = vec![];
    for bit in 0..4 {
        let enabled = mask & (1 << bit) != 0;
        let seq = db.head_seq().unwrap();
        let (status, _) = if web {
            web_path_toggle(port, provider, enabled).await
        } else {
            gpui_path_toggle(port, provider, enabled).await
        };
        let rows = db.list_events_after(seq, 100).unwrap();
        let settings_events: Vec<_> = rows
            .iter()
            .filter(|e| e.event_type == "settings.updated")
            .map(|e| &e.payload["settings"]["providers"]["disabled"])
            .collect();
        let stored = stored_disabled_providers(port).await;
        let (_, read) = http_req(
            port,
            Method::GET,
            &format!("/api/providers/{provider}"),
            None,
        )
        .await;
        if !stored.as_array().unwrap().contains(&json!(other))
            || status != StatusCode::OK
            || read["enabled"] != enabled
            || settings_events != [&stored]
        {
            return Err(format!(
                "{provider} enabled={enabled}, HTTP {status}, state={read}, events={settings_events:?}"
            ));
        }
        trace.push(json!([status.as_u16(), stored, read, settings_events]));
    }
    Ok(trace)
}

#[test]
fn property_p04_provider_commands() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let root = unique_temp_dir("property-provider-parity");
    let (srv, _) = rt.block_on(spawn_parity_server(&root, None));
    let port = srv.port();
    let db = DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).unwrap();
    runner::check(
        "P-04",
        (0..3).flat_map(|id| (0..4).map(move |mask| [id, mask])),
        [3, 16],
        8,
        |[id, mask]| {
            let provider = ["claude", "codex", "gemini"][id as usize];
            let web = rt.block_on(provider_trace(port, &db, provider, mask, true))?;
            let native = rt.block_on(provider_trace(port, &db, provider, mask, false))?;
            if web != native {
                return Err(format!("different observations: {web:?} / {native:?}"));
            }
            Ok(())
        },
    );
    rt.block_on(srv.shutdown());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn property_p05_settings_faults() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let root = unique_temp_dir("property-settings-faults");
    let srv = rt.block_on(spawn_test_server(&root, None));
    let data = root.join("data");
    let settings = data.join("settings.json");
    let db = DeskDb::open(&data.join("agentflow.db"), Some(&migrations_dir())).unwrap();
    let port = srv.port();
    runner::check("P-05", [[0, 0], [1, 0]], [2, 4], 6, |[disk, count]| {
        for n in 0..=count {
            let (status, body) = rt.block_on(web_path_patch_disabled(
                port,
                if n % 2 == 0 {
                    json!(["codex"])
                } else {
                    json!([])
                },
            ));
            assert_eq!(status, StatusCode::OK, "{body}");
        }
        let before = fs::read(&settings).unwrap();
        let sql = "CREATE TRIGGER fail_settings_event BEFORE INSERT ON events WHEN NEW.type = 'settings.updated' BEGIN SELECT RAISE(ABORT,'settings event fault'); END;";
        if disk == 0 {
            db.with_conn(|conn| Ok(conn.execute_batch(sql)?)).unwrap();
        } else {
            fs::rename(&settings, data.join("prior.json")).unwrap();
            symlink("settings.json", &settings).unwrap();
        }
        let seq = db.head_seq().unwrap();
        let (status, _) = rt.block_on(web_path_patch_disabled(port, json!(["claude"])));
        let persisted = if disk == 0 {
            db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER fail_settings_event")?))
                .unwrap();
            true
        } else {
            let untouched =
                fs::read_link(&settings).ok().as_deref() == Some(Path::new("settings.json"));
            fs::remove_file(&settings).unwrap();
            fs::rename(data.join("prior.json"), &settings).unwrap();
            untouched
        };
        let emitted = db.list_events_after(seq, 100).unwrap();
        if !status.is_server_error()
            || !persisted
            || before != fs::read(&settings).unwrap()
            || emitted.iter().any(|e| e.event_type == "settings.updated")
        {
            return Err(format!(
                "failed settings patch: HTTP {status}, new events={emitted:?}"
            ));
        }
        Ok(())
    });
    rt.block_on(srv.shutdown());
    fs::remove_dir_all(root).unwrap();
}
