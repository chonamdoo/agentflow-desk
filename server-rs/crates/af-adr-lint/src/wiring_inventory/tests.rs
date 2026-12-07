use std::path::PathBuf;

use super::{
    collect_rust_repo_calls, extract_rust_calls, is_skipped_rust_path, normalize_api_path,
};

#[test]
fn rust_extractor_tracks_format_vars_and_path_segments_mut() {
    let src = r#"
impl DeskClient {
    pub async fn get_si(&self, project_id: &str) -> Result<(), DeskError> {
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("x".into()))?
            .push(project_id)
            .push("self-improvement")
            .push("refresh");
        let _ = self.authorized_request(Method::POST, url)?.send().await;
        Ok(())
    }

    pub async fn bot_op(&self, bot_id: &str, routine_id: &str) -> Result<(), DeskError> {
        let tail = format!("routines/{routine_id}/run");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let _ = self.bots_send_json(Method::POST, url, Some(&body)).await;
        Ok(())
    }

    pub async fn room_op(&self, room_id: &str) -> Result<(), DeskError> {
        self.send_room_request(Method::GET, Some(room_id), &["messages"], None, None).await
    }
}
#[cfg(test)]
mod tests {
    fn test_only() {
        let url = self.config.http_url("api/test-only-ignored").unwrap();
        let _ = self.authorized_request(Method::GET, url);
    }
}
"#;
    let calls = extract_rust_calls(src, "test.rs").expect("parse");
    let pairs: Vec<_> = calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    assert!(
        pairs.contains(&("POST", "/api/projects/{param}/self-improvement/refresh")),
        "{pairs:?}"
    );
    assert!(
        pairs.contains(&("POST", "/api/bots/{param}/routines/{param}/run")),
        "{pairs:?}"
    );
    assert!(
        pairs.contains(&("GET", "/api/rooms/{param}/messages")),
        "{pairs:?}"
    );
    assert!(!pairs.iter().any(|(_, p)| p.contains("test-only-ignored")));
}

#[test]
fn rust_extractor_expands_match_and_matches_action_literals() {
    let src = r#"
impl DeskClient {
    pub async fn ctrl(&self, pid: &str, action: &str) -> Result<(), DeskError> {
        let clean_action = match action {
            "kill-switch" | "factory/resume" => action,
            _ => return Ok(()),
        };
        let url = self.config().http_url(&format!("api/projects/{pid}/{clean_action}"))?;
        let _ = self.bots_send_json(Method::POST, url, None::<&()>).await;
        Ok(())
    }

    pub async fn incident(&self, action: &str) -> Result<(), DeskError> {
        let valid = matches!(action, "report" | "tracking");
        let url = self.config().http_url(&format!("api/af/incidents/{action}"))?;
        let _ = self.bots_send_json(Method::POST, url, None::<&()>).await;
        Ok(())
    }
}
"#;
    let calls = extract_rust_calls(src, "ops.rs").expect("parse");
    let pairs: Vec<_> = calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    assert!(
        pairs.contains(&("POST", "/api/projects/{param}/kill-switch")),
        "{pairs:?}"
    );
    assert!(
        pairs.contains(&("POST", "/api/projects/{param}/factory/resume")),
        "{pairs:?}"
    );
    assert!(
        pairs.contains(&("POST", "/api/af/incidents/report")),
        "{pairs:?}"
    );
    assert!(
        pairs.contains(&("POST", "/api/af/incidents/tracking")),
        "{pairs:?}"
    );
}

#[test]
fn rust_extractor_recovers_r1_blocked_routes_and_skips_tests() {
    let rust_src = r#"
const SESSIONS: &str = "api/qa/browser/sessions";
impl DeskClient {
    pub async fn list_qa(&self) -> Result<(), DeskError> {
        let _ = self.get_json(SESSIONS).await;
        let _ = self.network_send_json(Method::GET, self.config.http_url("api/network")?, None::<&()>).await;
        let url = self.session_url("s1", "work-items")?;
        let _ = self.get_url_json(url).await;
        let url2 = self.account_url("a1", Some("refresh"))?;
        let _ = self.bots_send_json(Method::POST, url2, None::<&()>).await;
        let url3 = self.browser_url("b1", &["navigate"])?;
        let _ = self.post_url_json(url3, &()).await;
        let _ = self.get_bytes(self.browser_url("b1", &["screenshot"])?.path()).await;
        let _ = self.get_bytes(self.mobile_url(QaPlatform::Ios, "d1", "screenshot")?.path()).await;
        let _ = self.authorized_stream_request(Method::GET, self.config.http_url("api/bots/b1/computer/stream")?);
        let h_url = self.config.http_url("api/health")?;
        let _ = get_unauthenticated_json(&self.http, h_url, "127.0.0.1").await;
        let ex_url = base.join("api/auth/device/exchange")?;
        let _ = self.http.post(ex_url).send().await;
        Ok(())
    }

    #[tokio::test]
    async fn fake_test_route() {
        let _ = self.get_json("api/fake-test-route").await;
    }
}
"#;
    let rust_calls = extract_rust_calls(rust_src, "client.rs").expect("parse");
    let rust_pairs: Vec<_> = rust_calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    for expected in [
        ("GET", "/api/qa/browser/sessions"),
        ("GET", "/api/network"),
        ("GET", "/api/sessions/{param}/work-items"),
        ("POST", "/api/provider-accounts/{param}/refresh"),
        ("POST", "/api/qa/browser/sessions/{param}/navigate"),
        ("GET", "/api/qa/browser/sessions/{param}/screenshot"),
        ("GET", "/api/qa/mobile/devices/{param}/{param}/screenshot"),
        ("GET", "/api/bots/b1/computer/stream"),
        ("GET", "/api/health"),
        ("POST", "/api/auth/device/exchange"),
    ] {
        assert!(
            rust_pairs.contains(&expected),
            "missing {expected:?} in {rust_pairs:?}"
        );
    }
    assert!(
        !rust_pairs
            .iter()
            .any(|(_, p)| p.contains("fake-test-route"))
    );
    assert!(is_skipped_rust_path(
        "experiments/desk-gpui/crates/desk-gpui/src/chat_transport_tests.rs"
    ));
    assert_eq!(
        normalize_api_path("api/sessions/${id}/browser?tab=1"),
        Some("/api/sessions/{param}/browser".to_string())
    );
}

#[test]
fn collect_rust_repo_calls_scans_desk_gpui() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("repo root");
    let calls = collect_rust_repo_calls(repo_root).expect("scan desk-gpui");
    assert!(!calls.is_empty(), "expected non-empty GPUI HTTP calls");
    assert!(calls.iter().all(|c| c.client == "gpui"));
}
