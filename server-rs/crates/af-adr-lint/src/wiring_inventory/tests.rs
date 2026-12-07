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
    assert!(
        pairs.contains(&("GET", "/api/bots/rooms/{param}/messages")),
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
fn rust_extractor_recovers_preview_room_fallback_and_respects_cfg_and_receiver_bounds() {
    let src = r#"
impl DeskClient {
    #[cfg(not(test))]
    pub async fn prod_paths(&self, room_id: &str) -> Result<(), DeskError> {
        let u1 = self.config().http_url("api/bots/templates/link/preview")?;
        let _ = self.bots_send_import_preview(u1, &req).await;
        for (ix, prefix) in ["api/bots/rooms", "api/rooms"].into_iter().enumerate() {
            let url = self.build_room_url(prefix, Some(room_id), &["messages"])?;
            let _ = self.authorized_request(Method::GET, url)?.send().await;
        }
        let cached = cache.get("/api/cache-not-http");
        let _ = self.http.post(self.config().http_url("api/real-http")?).send().await;

        let mut u2 = self.config().http_url("api/items")?;
        {
            let mut segs = u2.path_segments_mut().unwrap();
            segs.extend(&[room_id, "archive"]);
        }
        let _ = self.authorized_request(Method::POST, u2)?.send().await;

        let scoped = "outer";
        let u_before = self.config().http_url(&format!("api/scoped/{scoped}"))?;
        let _ = self.authorized_request(Method::GET, u_before)?.send().await;
        {
            let scoped = unknown_dynamic();
            let u3 = self.config().http_url(&format!("api/scoped/{scoped}/sub"))?;
            let _ = self.authorized_request(Method::GET, u3)?.send().await;
        }
        let u4 = self.config().http_url(&format!("api/after/{scoped}"))?;
        let _ = self.authorized_request(Method::GET, u4)?.send().await;

        #[cfg(test)]
        {
            let _ = self.get_json("api/nested-cfg-test-block").await;
        }
        #[cfg(test)]
        fn nested_test_fn(&self) {
            let _ = self.get_json("api/nested-test-fn").await;
        }
        Ok(())
    }

    #[cfg(any(test, unix))]
    pub async fn non_test_any_cfg(&self) {
        let _ = self.get_json("api/cfg-any-unix").await;
    }
}
"#;
    let calls = extract_rust_calls(src, "r2.rs").expect("parse");
    let pairs: Vec<_> = calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    for expected in [
        ("POST", "/api/bots/templates/link/preview"),
        ("GET", "/api/bots/rooms/{param}/messages"),
        ("GET", "/api/rooms/{param}/messages"),
        ("POST", "/api/real-http"),
        ("POST", "/api/items/{param}/archive"),
        ("GET", "/api/scoped/outer"),
        ("GET", "/api/scoped/{param}/sub"),
        ("GET", "/api/after/outer"),
        ("GET", "/api/cfg-any-unix"),
    ] {
        assert!(
            pairs.contains(&expected),
            "missing {expected:?} in {pairs:?}"
        );
    }
    for forbidden in [
        "/api/cache-not-http",
        "/api/scoped/outer/sub",
        "/api/after/{param}",
        "/api/nested-cfg-test-block",
        "/api/nested-test-fn",
    ] {
        assert!(
            !pairs.iter().any(|(_, p)| *p == forbidden),
            "unexpected {forbidden} in {pairs:?}"
        );
    }

    assert_eq!(
        normalize_api_path("api/sessions?redirect=/api/other"),
        Some("/api/sessions".to_string())
    );
    assert_eq!(normalize_api_path("/login?next=/api/health"), None);
    let missing_err = collect_rust_repo_calls(&PathBuf::from("/nonexistent/g1-pr1-missing-root"))
        .expect_err("missing root should error");
    assert!(missing_err.contains("missing scan root"), "{missing_err}");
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
    let pairs: Vec<_> = calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    for expected in [
        ("POST", "/api/bots/templates/link/preview"),
        ("POST", "/api/bots/import/bundle/preview"),
        ("GET", "/api/rooms"),
        ("GET", "/api/bots/rooms"),
        ("POST", "/api/rooms"),
        ("POST", "/api/bots/rooms"),
        ("GET", "/api/rooms/{param}"),
        ("GET", "/api/bots/rooms/{param}"),
        ("GET", "/api/bots/rooms/{param}/messages"),
        ("GET", "/api/rooms/{param}/messages"),
        ("POST", "/api/rooms/{param}/messages"),
        ("POST", "/api/bots/rooms/{param}/messages"),
        ("POST", "/api/rooms/{param}/advance"),
        ("POST", "/api/bots/rooms/{param}/advance"),
        ("PATCH", "/api/rooms/{param}"),
        ("PATCH", "/api/bots/rooms/{param}"),
        ("POST", "/api/rooms/{param}/stop"),
        ("POST", "/api/bots/rooms/{param}/stop"),
        ("POST", "/api/rooms/{param}/halt"),
        ("POST", "/api/bots/rooms/{param}/halt"),
        ("POST", "/api/rooms/{param}/cards/{param}/commit"),
        ("POST", "/api/bots/rooms/{param}/cards/{param}/commit"),
        ("POST", "/api/rooms/{param}/cards/{param}/triangulate"),
        ("POST", "/api/bots/rooms/{param}/cards/{param}/triangulate"),
        ("POST", "/api/rooms/{param}/archive"),
        ("POST", "/api/bots/rooms/{param}/archive"),
    ] {
        assert!(pairs.contains(&expected), "missing live call {expected:?}");
    }
}
