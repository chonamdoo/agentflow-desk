use std::collections::BTreeMap;
use std::path::PathBuf;

use super::{
    GuardViolationReason, UnavailableUiBehavior, analyze_sources_guard_inventory,
    collect_rust_repo_calls, collect_web_repo_calls, extract_rust_calls, extract_web_calls,
    is_skipped_rust_path, is_skipped_web_path, normalize_api_path, verify_unavailable_ui_guards,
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
        let base = parse_loopback_http_url(base_url)?;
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
fn rust_extractor_tracks_send_json_and_send_json_path_local_urls() {
    let rust_src = r#"
impl DeskClient {
    pub async fn network_ops(&self, device_id: &str) -> Result<(), DeskError> {
        let url = self.config().http_url("api/network")?;
        let _ = self.send_json(Method::GET, url, Option::<&()>::None).await;
        let mut revoke_url = self.config().http_url("api/network/devices")?;
        revoke_url.path_segments_mut().unwrap().push(device_id);
        let _ = self.send_json(Method::DELETE, revoke_url, Option::<&()>::None).await;
        let broken = self.config().http_url("api/network/missing-route")?;
        let _ = self.send_json(Method::POST, broken, Option::<&()>::None).await;
        let _ = self.send_json_path(Method::GET, "api/connectors", Option::<&()>::None).await;
        let path = format!("api/external-bots/{device_id}/revoke");
        let _ = self.send_json_path(Method::POST, &path, Some(&body)).await;
        Ok(())
    }
}
"#;
    let calls = extract_rust_calls(rust_src, "network.rs").expect("parse");
    let pairs: Vec<_> = calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    for expected in [
        ("GET", "/api/network"),
        ("DELETE", "/api/network/devices/{param}"),
        ("POST", "/api/network/missing-route"),
        ("GET", "/api/connectors"),
        ("POST", "/api/external-bots/{param}/revoke"),
    ] {
        assert!(
            pairs.contains(&expected),
            "missing {expected:?} in {pairs:?}"
        );
    }
}

#[test]
fn rust_extractor_tracks_personal_parity_and_timeout_helpers_and_rejects_external_urls() {
    let rust_src = r#"
impl DeskClient {
    pub async fn extra_helpers(&self, bot_id: &str, direct: bool, dynamic_tail: &str, origin: &str, base_param: &Url) -> Result<(), DeskError> {
        let _ = self.personal_send_json(Method::GET, "api/personal-connections/management", Option::<&()>::None).await;
        let perm_path = if direct {
            "api/personal-connections/chat-permission"
        } else {
            "api/personal-connections/workflow-permission"
        };
        let _ = self.personal_send_json(Method::PUT, perm_path, Some(&body)).await;
        let msg_path = format!("api/bots/{}/messages?limit=1", encode_segment(bot_id));
        let _ = self.personal_send_json(Method::GET, &msg_path, Option::<&()>::None).await;
        let _ = self.personal_send_json(Method::GET, "https://external.example.com/api/ignored-personal", Option::<&()>::None).await;
        let _ = self.personal_send_json(Method::GET, "unrelated /api/not-a-route mention", Option::<&()>::None).await;
        // self.personal_send_json(Method::GET, "api/commented-out-personal", None);

        let _ = self.parity_bot_json(Method::GET, bot_id, "dashboard", None).await;
        let _ = self.parity_bot_json(Method::POST, "alpha", "/dashboard/confirm", Some(&body)).await;
        let checklist_tail = format!("result-checklists/{}/items/{}", encode_path_segment("b"), encode_path_segment("i"));
        let _ = self.parity_bot_json(Method::PATCH, bot_id, &checklist_tail, Some(&body)).await;
        let _ = self.parity_bot_json(Method::GET, bot_id, "", None).await;
        let _ = self.parity_bot_json(Method::POST, bot_id, dynamic_tail, None).await;
        let _ = self.parity_bot_json(Method::POST, bot_id, "https://evil.example/api/inner", None).await;

        let local_url = self.config().http_url("api/lsp/install/approve")?;
        let _ = self.post_url_json_with_timeout(local_url, &req, timeout).await;
        let loopback_ip = Url::parse("http://127.0.0.1:4327/api/local-ip?mode=fast")?;
        let _ = self.post_url_json_with_timeout(loopback_ip, &req, timeout).await;
        let loopback_host = Url::parse("http://localhost:4327/api/local-host")?;
        let _ = self.post_url_json_with_timeout(loopback_host, &req, timeout).await;
        let loopback_v6 = Url::parse("http://[::1]:4327/api/local-v6")?;
        let _ = self.post_url_json_with_timeout(loopback_v6, &req, timeout).await;
        let local_base = Url::parse("http://127.0.0.1:4327/")?;
        let local_joined = local_base.join("api/local-joined")?;
        let _ = self.post_url_json_with_timeout(local_joined, &req, timeout).await;

        let ext_https = Url::parse("https://external.example.com/api/ext-https")?;
        let _ = self.post_url_json_with_timeout(ext_https, &req, timeout).await;
        let ext_http = Url::parse("http://external.example.com/api/ext-http")?;
        let _ = self.post_url_json_with_timeout(ext_http, &req, timeout).await;
        let ext_userinfo = Url::parse("http://user:pass@127.0.0.1:4327/api/ext-userinfo")?;
        let _ = self.post_url_json_with_timeout(ext_userinfo, &req, timeout).await;
        let ext_lookalike = Url::parse("http://127.0.0.1.evil.example/api/ext-lookalike")?;
        let _ = self.post_url_json_with_timeout(ext_lookalike, &req, timeout).await;
        let ext_tls_loopback = Url::parse("https://127.0.0.1:4327/api/ext-tls-loopback")?;
        let _ = self.post_url_json_with_timeout(ext_tls_loopback, &req, timeout).await;
        let ext_proto_rel = Url::parse("//external.example.com/api/ext-proto-rel")?;
        let _ = self.post_url_json_with_timeout(ext_proto_rel, &req, timeout).await;
        let ext_base = Url::parse("https://external.example.com/v1/")?;
        let ext_joined = ext_base.join("api/ext-joined")?;
        let _ = self.post_url_json_with_timeout(ext_joined, &req, timeout).await;
        let ext_abs_join = local_base.join("https://external.example.com/api/ext-abs-join")?;
        let _ = self.post_url_json_with_timeout(ext_abs_join, &req, timeout).await;
        let dyn_origin = Url::parse(&format!("{origin}/api/dyn-origin"))?;
        let _ = self.post_url_json_with_timeout(dyn_origin, &req, timeout).await;
        let dyn_base = Url::parse(&format!("{origin}/v1/"))?;
        let dyn_joined = dyn_base.join("api/dyn-joined")?;
        let _ = self.post_url_json_with_timeout(dyn_joined, &req, timeout).await;
        let dyn_root_joined = dyn_base.join("/api/dyn-root-joined")?;
        let _ = self.post_url_json_with_timeout(dyn_root_joined, &req, timeout).await;
        let dyn_port_ip = Url::parse(&format!("http://127.0.0.1:{port}/api/local-dyn-port"))?;
        let _ = self.post_url_json_with_timeout(dyn_port_ip, &req, timeout).await;
        let dyn_port_v6 = Url::parse(&format!("http://[::1]:{port}/api/local-dyn-port-v6"))?;
        let _ = self.post_url_json_with_timeout(dyn_port_v6, &req, timeout).await;
        let ext_dyn_port = Url::parse(&format!("http://external.example.com:{port}/api/ext-dyn-port"))?;
        let _ = self.post_url_json_with_timeout(ext_dyn_port, &req, timeout).await;
        let bad_port = Url::parse("http://127.0.0.1:notaport/api/bad-port")?;
        let _ = self.post_url_json_with_timeout(bad_port, &req, timeout).await;
        let dyn_var_base = Url::parse(origin)?;
        let dyn_var_joined = dyn_var_base.join("/api/dyn-var")?;
        let _ = self.post_url_json_with_timeout(dyn_var_joined, &req, timeout).await;
        let param_joined = base_param.join("api/param-base")?;
        let _ = self.post_url_json_with_timeout(param_joined, &req, timeout).await;
        let lb_base = parse_loopback_http_url(origin)?;
        let lb_joined = lb_base.join("api/lb-parsed")?;
        let _ = self.post_url_json_with_timeout(lb_joined, &req, timeout).await;
        let strict_base = parse_strict_ipv4_loopback_port_url(origin)?;
        let strict_joined = strict_base.join("api/lb-strict")?;
        let _ = self.post_url_json_with_timeout(strict_joined, &req, timeout).await;
        let rel_base = self.config().http_url("api/v1")?;
        let rel_root_joined = rel_base.join("/api/rel-root-join")?;
        let _ = self.post_url_json_with_timeout(rel_root_joined, &req, timeout).await;
        let rel_seg_joined = rel_base.join("v2")?;
        let _ = self.post_url_json_with_timeout(rel_seg_joined, &req, timeout).await;
        Ok(())
    }
}
"#;
    let calls = extract_rust_calls(rust_src, "extra_helpers.rs").expect("parse");
    let pairs: Vec<_> = calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    for expected in [
        ("GET", "/api/personal-connections/management"),
        ("PUT", "/api/personal-connections/chat-permission"),
        ("PUT", "/api/personal-connections/workflow-permission"),
        ("GET", "/api/bots/{param}/messages"),
        ("GET", "/api/bots/{param}/dashboard"),
        ("POST", "/api/bots/{param}/dashboard/confirm"),
        (
            "PATCH",
            "/api/bots/{param}/result-checklists/{param}/items/{param}",
        ),
        ("GET", "/api/bots/{param}"),
        ("POST", "/api/bots/{param}/{param}"),
        ("POST", "/api/bots/{param}/https:/evil.example/api/inner"),
        ("POST", "/api/lsp/install/approve"),
        ("POST", "/api/local-ip"),
        ("POST", "/api/local-host"),
        ("POST", "/api/local-v6"),
        ("POST", "/api/local-joined"),
        ("POST", "/api/local-dyn-port"),
        ("POST", "/api/local-dyn-port-v6"),
        ("POST", "/api/lb-parsed"),
        ("POST", "/api/lb-strict"),
        ("POST", "/api/rel-root-join"),
        ("POST", "/api/v2"),
    ] {
        assert!(
            pairs.contains(&expected),
            "missing {expected:?} in {pairs:?}"
        );
    }
    for forbidden in [
        "/api/ignored-personal",
        "/api/not-a-route",
        "/api/commented-out-personal",
        "/api/inner",
        "/api/ext-https",
        "/api/ext-http",
        "/api/ext-userinfo",
        "/api/ext-lookalike",
        "/api/ext-tls-loopback",
        "/api/ext-proto-rel",
        "/api/ext-joined",
        "/api/ext-abs-join",
        "/api/dyn-origin",
        "/api/dyn-joined",
        "/api/dyn-root-joined",
        "/api/ext-dyn-port",
        "/api/bad-port",
        "/api/dyn-var",
        "/api/param-base",
    ] {
        assert!(
            !pairs.iter().any(|(_, p)| *p == forbidden),
            "unexpected {forbidden} in {pairs:?}"
        );
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let personal_path = "experiments/desk-gpui/crates/desk-protocol/src/personal_connections.rs";
    let parity_path = "experiments/desk-gpui/crates/desk-protocol/src/parity.rs";
    let lsp_path = "experiments/desk-gpui/crates/desk-protocol/src/lsp.rs";

    let personal_src = std::fs::read_to_string(root.join(personal_path)).expect("read personal");
    let parity_src = std::fs::read_to_string(root.join(parity_path)).expect("read parity");
    let lsp_src = std::fs::read_to_string(root.join(lsp_path)).expect("read lsp");

    let personal_mutated = personal_src.replacen(
        "\"api/personal-connections/management\"",
        "\"api/personal-connections/management-mutated\"",
        1,
    );
    assert_ne!(personal_mutated, personal_src);
    let personal_mut_calls = extract_rust_calls(&personal_mutated, personal_path).expect("parse");
    assert!(
        personal_mut_calls
            .iter()
            .any(|c| c.method == "GET" && c.path == "/api/personal-connections/management-mutated")
    );
    assert!(
        !personal_mut_calls
            .iter()
            .any(|c| c.method == "GET" && c.path == "/api/personal-connections/management")
    );

    let parity_mutated =
        parity_src.replacen("\"dashboard/confirm\"", "\"dashboard/confirm-mutated\"", 1);
    assert_ne!(parity_mutated, parity_src);
    let parity_mut_calls = extract_rust_calls(&parity_mutated, parity_path).expect("parse");
    assert!(
        parity_mut_calls
            .iter()
            .any(|c| c.method == "POST" && c.path == "/api/bots/{param}/dashboard/confirm-mutated")
    );
    assert!(
        !parity_mut_calls
            .iter()
            .any(|c| c.method == "POST" && c.path == "/api/bots/{param}/dashboard/confirm")
    );

    let lsp_mutated = lsp_src.replacen(
        "\"api/lsp/install/action\"",
        "\"api/lsp/install/action-mutated\"",
        1,
    );
    assert_ne!(lsp_mutated, lsp_src);
    let lsp_mut_calls = extract_rust_calls(&lsp_mutated, lsp_path).expect("parse");
    assert!(
        lsp_mut_calls
            .iter()
            .any(|c| c.method == "POST" && c.path == "/api/lsp/install/action-mutated")
    );
    assert!(
        !lsp_mut_calls
            .iter()
            .any(|c| c.method == "POST" && c.path == "/api/lsp/install/action")
    );
    let lsp_timeout_only = lsp_src.replacen("self.post_url_json(url, request).await", "Ok(())", 1);
    assert_ne!(lsp_timeout_only, lsp_src);
    let lsp_timeout_calls = extract_rust_calls(&lsp_timeout_only, lsp_path).expect("parse");
    assert!(
        lsp_timeout_calls
            .iter()
            .any(|c| c.method == "POST" && c.path == "/api/lsp/install/action")
    );

    let repo_calls = collect_rust_repo_calls(&root).expect("collect rust repo calls");
    let repo_pairs: Vec<_> = repo_calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    for expected in [
        ("GET", "/api/personal-connections/management"),
        ("POST", "/api/personal-connections/slack-link"),
        ("POST", "/api/personal-connections/imap-link"),
        ("PUT", "/api/personal-connections/alias"),
        ("POST", "/api/connectors/{param}/oauth/start"),
        ("POST", "/api/connectors/{param}/oauth/complete"),
        ("POST", "/api/connectors/{param}/oauth/cancel"),
        ("POST", "/api/connectors/{param}/oauth/refresh"),
        ("POST", "/api/connectors/{param}/oauth/revoke-preview"),
        ("POST", "/api/connectors/{param}/oauth/revoke"),
        ("DELETE", "/api/personal-connections/revoke/{param}"),
        ("PUT", "/api/personal-connections/chat-permission"),
        ("PUT", "/api/personal-connections/workflow-permission"),
        ("GET", "/api/bots"),
        ("GET", "/api/bots/{param}/messages"),
        ("GET", "/api/bots/{param}/workflows"),
        ("POST", "/api/bots/{param}/messages"),
        ("POST", "/api/bots/{param}/workflows/{param}/run"),
        ("GET", "/api/personal-connections/actions"),
        ("GET", "/api/personal-connections/actions/{param}"),
        ("GET", "/api/personal-connections/actions/{param}/audit"),
        ("GET", "/api/bots/{param}/dashboard"),
        ("POST", "/api/bots/{param}/dashboard/confirm"),
        ("POST", "/api/bots/{param}/dashboard/delete"),
        ("POST", "/api/bots/{param}/dashboard/restore"),
        ("POST", "/api/bots/{param}/dashboard/revoke"),
        ("POST", "/api/bots/{param}/memory"),
        ("PATCH", "/api/bots/{param}/memory/{param}"),
        ("POST", "/api/bots/{param}/memory/{param}/approve"),
        ("POST", "/api/bots/{param}/memory/expire"),
        ("GET", "/api/bots/{param}/result-checklists/{param}"),
        (
            "PATCH",
            "/api/bots/{param}/result-checklists/{param}/items/{param}",
        ),
        ("POST", "/api/lsp/install/action"),
    ] {
        assert!(
            repo_pairs.contains(&expected),
            "missing real repo route {expected:?}"
        );
    }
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
fn web_extractor_handles_fetcher_wrappers_ternaries_and_negatives() {
    let src = r#"
interface IgnoredInterface {
  get(path: string): Promise<void>;
}

const ORIGIN_HELPER_SKIP = () => fetch("/api/ignored-if-not-called-no");

function artifactApiPath(requestId: string, platform: string, attempt: number): string {
  return `/qa/requests/${encodeURIComponent(requestId)}/jobs/${encodeURIComponent(platform)}/${attempt}`;
}

async function requestJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  const res = await fetch(`${serverOrigin}/api/channels${path}`, {
    credentials: "include",
    ...init,
  });
  return res.json() as Promise<T>;
}

export function createApis(origin: string, http: Fetcher, alt: ReturnType<typeof createFetcher>) {
  const local = createFetcher(origin, () => {});
  const { get, post, call, raw } = local;
  const enc = encodeURIComponent;
  const qPath = (sessionId: string, messageId?: string) =>
    `/sessions/${enc(sessionId)}/queue${messageId ? `/${enc(messageId)}` : ""}`;
  const rolePath = (role: string, projectId: string | null) =>
    role === "orchestrator"
      ? "/orchestration/orchestrator"
      : `/orchestration/projects/${enc(projectId ?? "")}/pm`;
  const authBase = `${origin}/api/auth`;
  const qs = "?limit=10";

  void http.get("/health");
  void alt.post("/alt/check", {});
  void get(`/qa/requests${qs}`);
  void call("PATCH", qPath("s1", "m1"));
  void get(qPath("s1"));
  void call(true ? "POST" : "PUT", "/agent-config/file");
  void post(`${rolePath("pm", "p1")}/messages`);
  void raw("GET", artifactApiPath("r1", "ios", 1));
  void requestJson<{ ok: true }>("/connectors");
  void requestJson<{ ok: true }>(`/pairings/${enc("id")}`, { method: "DELETE" });
  void fetch(`${authBase}/status`, { credentials: "include" });
  void fetch(`${authBase}/sign-out`, { method: "POST" });
  void fetch("/api/bot-enabled/" + (true ? "enable" : "disable"), { method: "POST" });

  if (authBase === "x") {
    void fetch(`${authBase}/eq-preserved`);
  }
  {
    const authBase = "https://external.example.com/api/v1";
    void fetch(authBase);
    const map = new Map<string, string>();
    void map.get("/api/not-http");
    // fetch("/api/commented-out");
  }
  const baseUrl = "https://external-shadow.example.com/api/v2";
  void fetch(`${baseUrl}/ignored-external`);
  void fetch(`${authBase}/after-block`);

  const mentionsFrom = async (path: string, query: string) => {
    return await get(path);
  };
  void mentionsFrom(`/projects/${enc("p1")}/files`, "q");
  const exprArrow = (c: Fetcher) => c.get("/expr-arrow");
  void exprArrow;
  void new EventSource(`${origin}/api/bots/${enc("b1")}/computer/stream`, { withCredentials: true });
  void fetch(`/api/items/${enc("i1")}?tab=${enc("t1")}&kind=${enc("k1")}`);
  void fetch("/api/concat-dyn/" + enc("x") + "/tail");
  void fetch(true ? ("/api/as-true" as const) : "/api/as-false");
  const maybePath = (local: string | null) => local ?? "/api/nullish-path";
  void maybePath;
  const initOpts: RequestInit = { credentials: "include" };
  void fetch("/api/init-ident", initOpts);
  void fetch("/api/shorthand-dyn", { method });
}

export async function jsxAndReturnTypeComponent(
  id: string,
  http: Fetcher,
): Promise<{ ok: boolean }> {
  const jsxEl = <div><span>The test didn't run</span><div></div></div>;
  const child = <Child http={http} authBase="/other" />;
  await http.post(`/tsx-after-jsx/${encodeURIComponent(id)}`);
  return { ok: Boolean(jsxEl && child) };
}
"#;
    let calls = extract_web_calls(src, "app/apps/web/src/lib/api/sample.tsx").expect("extract");
    assert!(calls.iter().all(|c| c.client == "web"));
    let pairs: Vec<_> = calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    for expected in [
        ("GET", "/api/health"),
        ("POST", "/api/alt/check"),
        ("GET", "/api/qa/requests"),
        ("PATCH", "/api/sessions/{param}/queue/{param}"),
        ("GET", "/api/sessions/{param}/queue"),
        ("POST", "/api/agent-config/file"),
        ("PUT", "/api/agent-config/file"),
        ("POST", "/api/orchestration/orchestrator/messages"),
        ("POST", "/api/orchestration/projects/{param}/pm/messages"),
        ("GET", "/api/qa/requests/{param}/jobs/{param}/{param}"),
        ("GET", "/api/channels/connectors"),
        ("DELETE", "/api/channels/pairings/{param}"),
        ("GET", "/api/auth/status"),
        ("POST", "/api/auth/sign-out"),
        ("POST", "/api/bot-enabled/enable"),
        ("POST", "/api/bot-enabled/disable"),
        ("GET", "/api/auth/eq-preserved"),
        ("GET", "/api/auth/after-block"),
        ("GET", "/api/projects/{param}/files"),
        ("GET", "/api/expr-arrow"),
        ("GET", "/api/bots/{param}/computer/stream"),
        ("GET", "/api/items/{param}"),
        ("GET", "/api/concat-dyn/{param}/tail"),
        ("GET", "/api/as-true"),
        ("GET", "/api/as-false"),
        ("GET", "/api/init-ident"),
        ("POST", "/api/tsx-after-jsx/{param}"),
    ] {
        assert!(
            pairs.contains(&expected),
            "missing {expected:?} in {pairs:?}"
        );
    }
    for (bad_method, bad_path) in [
        ("PATCH", "/api/sessions/{param}/queue"),
        ("GET", "/api/channels/{param}"),
        ("GET", "/api/{param}"),
        ("GET", "/api/v1"),
        ("GET", "/api/v2/ignored-external"),
        ("GET", "/api/items/{param}{param}"),
        ("GET", "/api/shorthand-dyn"),
        ("GET", "/api/not-http"),
        ("GET", "/api/commented-out"),
    ] {
        assert!(
            !pairs.contains(&(bad_method, bad_path)),
            "unexpected ({bad_method}, {bad_path}) in {pairs:?}"
        );
    }

    assert!(is_skipped_web_path(
        "app/apps/web/src/lib/api/mock/index.ts"
    ));
    assert!(is_skipped_web_path("app/apps/web/src/routes/bots.test.tsx"));
    assert!(!is_skipped_web_path(
        "app/apps/web/src/lib/api/http-client.ts"
    ));

    let missing_err = collect_web_repo_calls(&PathBuf::from("/nonexistent/g1-pr2-missing-root"))
        .expect_err("missing root should error");
    assert!(missing_err.contains("missing scan root"), "{missing_err}");
}

#[test]
fn r3_p2_named_options_unknown_init_and_wrapper_extra_calls() {
    let src = r#"
async function request(path: string) {
  await fetch(`/api/items${path}`);
  await fetch("/api/health-inside-wrapper");
}

async function multiWrapper(path: string, suffix: string) {
  await fetch(`/api/multi-a${path}`);
  await fetch(`/api/multi-b${path}?q=${encodeURIComponent(suffix)}`);
  await fetch("/api/wrapper-ping", { method: "POST" });
}

export async function callers(unknownOpts: RequestInit, buildOpts: () => RequestInit) {
  const deleteOpts: RequestInit = { method: "DELETE" };
  const noMethodOpts: RequestInit = { credentials: "include" };
  let reassignedOpts: RequestInit = { method: "DELETE" };
  reassignedOpts = unknownOpts;

  await fetch("/api/items/del-one", deleteOpts);
  await fetch("/api/items/spread", { ...deleteOpts, credentials: "include" });
  await fetch("/api/items/spread-override", { ...deleteOpts, method: "PATCH" });
  await fetch("/api/items/reassigned-unknown", reassignedOpts);
  await fetch("/api/unknown-param", unknownOpts);
  await fetch("/api/unknown-call", buildOpts());
  await fetch("/api/unknown-spread", { ...unknownOpts });
  await fetch("/api/omitted-opts");
  await fetch("/api/named-no-method", noMethodOpts);

  await request("/one");
  await request("/two");
  await multiWrapper("/x", "s");
}
"#;
    let calls = extract_web_calls(src, "app/apps/web/src/lib/api/r3-p2.ts").expect("extract");
    let pairs: Vec<_> = calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    let count_of = |m: &str, p: &str| pairs.iter().filter(|&&x| x == (m, p)).count();

    assert_eq!(
        count_of("DELETE", "/api/items/del-one"),
        1,
        "pairs={pairs:?}"
    );
    assert_eq!(count_of("GET", "/api/items/del-one"), 0, "pairs={pairs:?}");
    assert_eq!(
        count_of("DELETE", "/api/items/spread"),
        1,
        "pairs={pairs:?}"
    );
    assert_eq!(
        count_of("PATCH", "/api/items/spread-override"),
        1,
        "pairs={pairs:?}"
    );
    assert_eq!(count_of("GET", "/api/omitted-opts"), 1, "pairs={pairs:?}");
    assert_eq!(
        count_of("GET", "/api/named-no-method"),
        1,
        "pairs={pairs:?}"
    );
    for (bad_m, bad_p) in [
        ("DELETE", "/api/items/reassigned-unknown"),
        ("GET", "/api/items/reassigned-unknown"),
        ("GET", "/api/unknown-param"),
        ("GET", "/api/unknown-call"),
        ("GET", "/api/unknown-spread"),
        ("GET", "/api/items/{param}"),
        ("GET", "/api/multi-a/{param}"),
        ("GET", "/api/multi-b/{param}"),
    ] {
        assert_eq!(
            count_of(bad_m, bad_p),
            0,
            "unexpected ({bad_m}, {bad_p}) in {pairs:?}"
        );
    }

    assert_eq!(count_of("GET", "/api/items/one"), 1, "pairs={pairs:?}");
    assert_eq!(count_of("GET", "/api/items/two"), 1, "pairs={pairs:?}");
    assert_eq!(
        count_of("GET", "/api/health-inside-wrapper"),
        1,
        "pairs={pairs:?}"
    );
    assert_eq!(count_of("GET", "/api/multi-a/x"), 1, "pairs={pairs:?}");
    assert_eq!(count_of("GET", "/api/multi-b/x"), 1, "pairs={pairs:?}");
    assert_eq!(count_of("POST", "/api/wrapper-ping"), 1, "pairs={pairs:?}");
}

#[test]
fn r3_minor_eval_obj_init_preserves_state_before_param_spread() {
    let src = r#"
async function postFirstWrapper(path: string, init: RequestInit = {}) {
  return await fetch(`/api/post-first${path}`, { method: "POST", ...init });
}

async function unknownFirstWrapper(
  path: string,
  unknownGlobal: RequestInit,
  init: RequestInit = {},
) {
  return await fetch(`/api/unknown-first${path}`, { ...unknownGlobal, ...init });
}

export async function run(unknownGlobal: RequestInit) {
  async function unknownOuterWrapper(path: string, init: RequestInit = {}) {
    return await fetch(`/api/unknown-outer${path}`, { ...unknownGlobal, ...init });
  }

  await postFirstWrapper("/default");
  await postFirstWrapper("/with-creds", { credentials: "include" });
  await postFirstWrapper("/override", { method: "PATCH" });
  await unknownFirstWrapper("/omitted", unknownGlobal);
  await unknownFirstWrapper("/explicit-del", unknownGlobal, { method: "DELETE" });
  await unknownOuterWrapper("/omitted");
  await unknownOuterWrapper("/explicit-put", { method: "PUT" });
}
"#;
    let calls = extract_web_calls(src, "app/apps/web/src/lib/api/r3-minor.ts").expect("extract");
    let pairs: Vec<_> = calls
        .iter()
        .map(|c| (c.method.as_str(), c.path.as_str()))
        .collect();
    assert!(
        pairs.contains(&("POST", "/api/post-first/default")),
        "pairs={pairs:?}"
    );
    assert!(
        pairs.contains(&("POST", "/api/post-first/with-creds")),
        "pairs={pairs:?}"
    );
    assert!(
        pairs.contains(&("PATCH", "/api/post-first/override")),
        "pairs={pairs:?}"
    );
    assert!(
        pairs.contains(&("DELETE", "/api/unknown-first/explicit-del")),
        "pairs={pairs:?}"
    );
    assert!(
        pairs.contains(&("PUT", "/api/unknown-outer/explicit-put")),
        "pairs={pairs:?}"
    );
    for bad in [
        ("GET", "/api/post-first/default"),
        ("GET", "/api/post-first/with-creds"),
        ("GET", "/api/unknown-first/omitted"),
        ("GET", "/api/unknown-first/explicit-del"),
        ("GET", "/api/unknown-outer/omitted"),
        ("GET", "/api/unknown-outer/explicit-put"),
    ] {
        assert!(!pairs.contains(&bad), "unexpected {bad:?} in {pairs:?}");
    }
}

#[test]
fn cap_guard_gpui_multihop_hidden_and_disabled() {
    let mut files = BTreeMap::new();
    files.insert(
        "experiments/desk-gpui/crates/desk-protocol/src/client.rs".into(),
        r#"
impl DeskClient {
    pub async fn run_terminal(&self) -> Result<(), DeskError> {
        let url = self.config.http_url("api/terminal/run")?;
        let _ = self.authorized_request(Method::POST, url)?.send().await;
        Ok(())
    }
}
"#
        .into(),
    );
    files.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/controller.rs".into(),
        r#"
fn unrelated_callback(start_terminal: impl FnOnce()) {
    start_terminal();
}
impl BackendController {
    pub fn start_terminal(&self) {
        self.client.run_terminal();
    }
}
"#
        .into(),
    );
    files.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/toolbar.rs".into(),
        r#"
impl Toolbar {
    pub fn render_when(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().when(is_capability_available(CapabilityId::TerminalPty), |d| {
            d.on_click(cx.listener(Self::handle_launch))
        })
    }

    pub fn render_disabled(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ok = self.capabilities.get(&CapabilityId::TerminalPty) == CapabilityState::Available;
        div()
            .disabled(!ok)
            .on_click(cx.listener(Self::handle_launch))
    }

    pub fn render_early_return(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if capability_state(CapabilityId::TerminalPty) != CapabilityState::Available {
            return div();
        }
        div().on_click(move |_, _, _| self.handle_launch())
    }

    fn handle_launch(&self) {
        self.controller.start_terminal();
    }
}
"#
        .into(),
    );

    let inv = analyze_sources_guard_inventory(&files).expect("analyze gpui");
    assert!(inv.endpoint_is_guarded("gpui", "POST", "/api/terminal/run", "terminal.pty"));
    assert!(!inv.endpoint_is_guarded("gpui", "POST", "/api/terminal/run", "search.vector"));
    assert!(!inv.endpoint_is_guarded("gpui", "POST", "/api/no-entry", "terminal.pty"));
    let audit =
        verify_unavailable_ui_guards(&files, "gpui", "POST", "/api/terminal/run", "terminal.pty")
            .expect("all three GPUI entry points should be guarded");
    assert!(audit.is_guarded(), "audit={audit:?}");
    let bindings = audit.guard_bindings();
    assert_eq!(bindings.len(), 3, "bindings={bindings:?}");
    assert!(bindings.iter().any(|b| {
        b.entry_symbol == "Toolbar::render_when" && b.ui_behavior == UnavailableUiBehavior::Hidden
    }));
    assert!(bindings.iter().any(|b| {
        b.entry_symbol == "Toolbar::render_disabled"
            && b.ui_behavior == UnavailableUiBehavior::Disabled
    }));
    assert!(bindings.iter().any(|b| {
        b.entry_symbol == "Toolbar::render_early_return"
            && b.ui_behavior == UnavailableUiBehavior::Hidden
    }));
}

#[test]
fn cap_guard_rejects_unrelated_unused_comment_cfg_test_wrong_cap_and_click_only() {
    let mut files = BTreeMap::new();
    files.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/client.rs".into(),
        r#"
impl DeskClient {
    pub async fn run_terminal(&self) -> Result<(), DeskError> {
        let url = self.config.http_url("api/terminal/run")?;
        let _ = self.authorized_request(Method::POST, url)?.send().await;
        Ok(())
    }
}
"#
        .into(),
    );
    files.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/unrelated.rs".into(),
        r#"
pub fn somewhere_else(&self) {
    if is_capability_available(CapabilityId::TerminalPty) {
        render_badge();
    }
}
"#
        .into(),
    );
    files.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/view.rs".into(),
        r#"
impl View {
    pub fn render_unused_and_comment(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let _unused = is_capability_available(CapabilityId::TerminalPty);
        /* if is_capability_available(CapabilityId::TerminalPty) {} */
        if is_capability_available(CapabilityId::SearchVector) {
            return div().on_click(move |_, _, _| self.client.run_terminal());
        }
        div()
    }

    pub fn render_click_only_guard(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().on_click(move |_, _, _| {
            if !is_capability_available(CapabilityId::TerminalPty) {
                return;
            }
            self.client.run_terminal();
        })
    }

    #[cfg(test)]
    fn test_only_guard(&self) {
        if is_capability_available(CapabilityId::TerminalPty) {
            self.client.run_terminal();
        }
    }
}
"#
        .into(),
    );

    let inv = analyze_sources_guard_inventory(&files).expect("analyze rust");
    let audit = inv.audit_endpoint("gpui", "POST", "/api/terminal/run", "terminal.pty");
    assert!(!audit.is_guarded(), "audit={audit:?}");
    let r_unused = audit
        .entry_reports
        .iter()
        .find(|r| r.entry.entry_symbol == "View::render_unused_and_comment")
        .expect("render_unused_and_comment report");
    assert_eq!(r_unused.violation, Some(GuardViolationReason::MissingGuard));
    let r_click = audit
        .entry_reports
        .iter()
        .find(|r| r.entry.entry_symbol == "View::render_click_only_guard")
        .expect("render_click_only_guard report");
    assert_eq!(
        r_click.violation,
        Some(GuardViolationReason::MissingUnavailableUiBehavior)
    );
    assert!(
        audit
            .entry_reports
            .iter()
            .all(|r| !r.entry.entry_symbol.contains("test_only_guard")),
        "cfg(test) fn leaked into entry_reports: {:?}",
        audit.entry_reports
    );
    assert!(
        inv.verify_guarded("gpui", "POST", "/api/terminal/run", "terminal.pty")
            .is_err()
    );
}

#[test]
fn cap_guard_sibling_m5_fails_when_second_control_unguarded() {
    let mut gpui = BTreeMap::new();
    gpui.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/client.rs".into(),
        r#"
impl DeskClient {
    pub async fn run_terminal(&self) -> Result<(), DeskError> {
        let url = self.config.http_url("api/terminal/run")?;
        let _ = self.authorized_request(Method::POST, url)?.send().await;
        Ok(())
    }
}
"#
        .into(),
    );
    gpui.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/panels.rs".into(),
        r#"
impl PanelA {
    pub fn render(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().when(is_capability_available(CapabilityId::TerminalPty), |d| {
            d.on_click(move |_, _, _| self.client.run_terminal())
        })
    }
}

impl PanelB {
    pub fn render(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().on_click(move |_, _, _| self.client.run_terminal())
    }
}
"#
        .into(),
    );
    let inv = analyze_sources_guard_inventory(&gpui).expect("analyze gpui m5");
    assert!(!inv.endpoint_is_guarded("gpui", "POST", "/api/terminal/run", "terminal.pty"));
    let audit = inv.audit_endpoint("gpui", "POST", "/api/terminal/run", "terminal.pty");
    assert!(
        !audit.is_guarded(),
        "M5 sibling unguarded control must fail"
    );
    assert!(
        audit
            .entry_reports
            .iter()
            .any(|r| r.entry.entry_symbol == "PanelA::render" && r.guarded)
    );
    let b = audit
        .entry_reports
        .iter()
        .find(|r| r.entry.entry_symbol == "PanelB::render")
        .expect("PanelB::render");
    assert!(!b.guarded);
    assert_eq!(b.violation, Some(GuardViolationReason::MissingGuard));
    let err = inv
        .verify_guarded("gpui", "POST", "/api/terminal/run", "terminal.pty")
        .expect_err("PanelB unguarded must error");
    assert!(err.contains("PanelB::render"), "err={err}");
}

#[test]
fn cap_guard_r2_demorgan_conjunctive_and_deep_walk_fail_closed() {
    let mut files = BTreeMap::new();
    files.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/client.rs".into(),
        r#"
impl DeskClient {
    pub async fn run_terminal(&self) -> Result<(), DeskError> {
        let url = self.config.http_url("api/terminal/run")?;
        let _ = self.authorized_request(Method::POST, url)?.send().await;
        Ok(())
    }
    pub async fn run_search(&self) -> Result<(), DeskError> {
        let url = self.config.http_url("api/search/run")?;
        let _ = self.authorized_request(Method::POST, url)?.send().await;
        Ok(())
    }
}
"#
        .into(),
    );
    files.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/logic.rs".into(),
        r#"
impl View {
    pub fn render_demorgan(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let a = is_capability_available(CapabilityId::TerminalPty);
        let b = is_capability_available(CapabilityId::SearchVector);
        let blocked = !(a && b);
        if !blocked {
            return div().on_click(move |_, _, _| self.client.run_terminal());
        }
        div().disabled(blocked).on_click(move |_, _, _| self.client.run_search())
    }

    pub fn render_or_demorgan_early(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let a = is_capability_available(CapabilityId::TerminalPty);
        let b = is_capability_available(CapabilityId::SearchVector);
        if !a || !b {
            return div();
        }
        div().on_click(move |_, _, _| self.client.run_terminal())
    }

    pub fn render_branch_partial(&self, flag: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let go = cx.listener(Self::launch_term);
        if flag {
            if is_capability_available(CapabilityId::TerminalPty) {
                return div().on_click(go);
            }
            div()
        } else {
            div().on_click(go)
        }
    }

    fn launch_term(&self) {
        self.client.run_terminal();
    }

    fn converge_guarded(&self) {
        if is_capability_available(CapabilityId::TerminalPty) {
            self.launch_term();
        }
    }

    fn converge_unguarded(&self) {
        self.launch_term();
    }

    fn converge_step(&self) {
        self.converge_guarded();
        self.converge_unguarded();
    }

    pub fn render_converge(&self, _cx: &mut Context<Self>) -> impl IntoElement {
        div().on_click(move |_, _, _| self.converge_step())
    }
}

fn hop_01(&self) { hop_02(); }
fn hop_02(&self) { hop_03(); }
fn hop_03(&self) { hop_04(); }
fn hop_04(&self) { hop_05(); }
fn hop_05(&self) { hop_06(); }
fn hop_06(&self) { hop_07(); }
fn hop_07(&self) { hop_08(); }
fn hop_08(&self) { hop_09(); }
fn hop_09(&self) { hop_10(); }
fn hop_10(&self) { hop_11(); }
fn hop_11(&self) { hop_12(); }
fn hop_12(&self) { hop_13(); }
fn hop_13(&self) { hop_14(); }
fn hop_14(&self) { hop_15(); }
fn hop_15(&self) { hop_16(); }
fn hop_16(&self) { hop_17(); }
fn hop_17(&self) { hop_18(); }
fn hop_18(&self) { self.client.run_search(); }
impl DeepView {
    pub fn render(&self) -> impl IntoElement {
        if is_capability_available(CapabilityId::SearchVector) {
            return div().on_click(move |_, _, _| self.hop_01());
        }
        div()
    }
}
"#
        .into(),
    );

    let inv = analyze_sources_guard_inventory(&files).expect("analyze r2 b1/b3");
    let term_audit = inv.audit_endpoint("gpui", "POST", "/api/terminal/run", "terminal.pty");
    assert!(
        !term_audit.is_guarded(),
        "partial branch must fail: {term_audit:?}"
    );
    assert!(
        term_audit
            .entry_reports
            .iter()
            .any(|r| r.entry.entry_symbol == "View::render_branch_partial"
                && r.violation == Some(GuardViolationReason::MissingGuard)),
        "partial branch must report MissingGuard: {term_audit:?}"
    );
    for sym in ["View::render_demorgan", "View::render_or_demorgan_early"] {
        assert!(
            term_audit
                .entry_reports
                .iter()
                .any(|r| r.entry.entry_symbol == sym && r.guarded),
            "{sym} should be guarded for terminal.pty: {term_audit:?}"
        );
    }
    let term_b = inv.audit_endpoint("gpui", "POST", "/api/terminal/run", "search.vector");
    assert!(
        term_b
            .entry_reports
            .iter()
            .any(|r| r.entry.entry_symbol == "View::render_or_demorgan_early" && r.guarded),
        "!( !a || !b ) must claim search.vector too: {term_b:?}"
    );
    assert!(
        term_audit
            .entry_reports
            .iter()
            .any(|r| r.entry.entry_symbol == "View::render_converge"
                && r.violation == Some(GuardViolationReason::MissingGuard)),
        "multi-path to View::render_converge must fail conjunctively (AND): {term_audit:?}"
    );
    let search_audit = inv.audit_endpoint("gpui", "POST", "/api/search/run", "search.vector");
    assert!(
        !search_audit.is_guarded(),
        "deep walk must fail-closed: {search_audit:?}"
    );
    assert!(
        search_audit
            .entry_reports
            .iter()
            .any(|r| r.entry.entry_symbol == "View::render_demorgan" && r.guarded),
        "disabled(!(a && b)) must claim search.vector: {search_audit:?}"
    );
    assert!(
        search_audit
            .entry_reports
            .iter()
            .any(|r| r.entry.entry_symbol == "hop_03" && !r.guarded),
        ">16-hop walk must stop and emit unguarded intermediate node rather than bypassing: {search_audit:?}"
    );
}

#[test]
fn cap_guard_r2_gpui_isolation_spoofing_idioms_and_line_col_shadowing() {
    let mut files = BTreeMap::new();
    files.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/client.rs".into(),
        r#"
impl DeskClient {
    pub async fn run_terminal(&self) -> Result<(), DeskError> {
        let url = self.config.http_url("api/terminal/run")?;
        let _ = self.authorized_request(Method::POST, url)?.send().await;
        Ok(())
    }
}
"#
        .into(),
    );
    files.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/widgets.rs".into(),
        r#"
struct GoodPanel {
    runner: Runner,
}
impl GoodPanel {
    fn launch(&self) {
        self.runner.fire();
    }
}
impl Render for GoodPanel {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let on_tap = cx.listener(Self::launch);
        if let Some(CapabilityState::Available) = self.caps.items.get(&CapabilityId::TerminalPty.id()) {
            return div().on_click(on_tap);
        }
        div()
    }
}

struct OuterShell {
    panel: GoodPanel,
}
impl OuterShell {
    pub fn render(&self) -> impl IntoElement {
        self.panel.render()
    }
}

struct Runner {
    client: DeskClient,
}
impl Runner {
    fn fire(&self) {
        self.client.run_terminal();
    }
}

impl NonUiHelper {
    fn run_guarded_non_ui(&self) {
        if self.caps.items.get(&CapabilityId::TerminalPty.id()) == Some(&CapabilityState::Available) {
            self.client.run_terminal();
        }
    }
}

impl Render for SameLineAndShadow {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if is_capability_available(CapabilityId::TerminalPty) { let _ = self.authorized_request(Method::POST, self.config.http_url("api/same/line")?); } let _ = self.authorized_request(Method::GET, self.config.http_url("api/same/line")?);
        let ok = is_capability_available(CapabilityId::TerminalPty);
        let ok = false;
        let _ = ok;
        let mut mut_ok = is_capability_available(CapabilityId::TerminalPty);
        mut_ok = false;
        if mut_ok {
            return div().on_click(move |_, _, _| self.client.run_terminal());
        }
        div()
    }
}

impl Render for EarlyReturnThenCall {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if !is_capability_available(CapabilityId::TerminalPty) {
            self.client.run_terminal();
            return div();
        }
        div()
    }
}
"#
        .into(),
    );

    let inv = analyze_sources_guard_inventory(&files).expect("analyze r2 gpui");
    let audit = inv.audit_endpoint("gpui", "POST", "/api/terminal/run", "terminal.pty");
    assert!(
        audit
            .entry_reports
            .iter()
            .any(|r| r.entry.entry_symbol == "GoodPanel::render" && r.guarded),
        "cx.listener + .id() + if let Some(Available) + self.runner.fire() must resolve cleanly: {audit:?}"
    );
    assert!(
        !audit
            .entry_reports
            .iter()
            .any(|r| r.entry.entry_symbol == "OuterShell::render"),
        "impl Render::render terminal + bare-trait exclusion must prevent OuterShell::render bubble: {audit:?}"
    );
    for unguarded_sym in [
        "NonUiHelper::run_guarded_non_ui",
        "SameLineAndShadow::render",
        "EarlyReturnThenCall::render",
    ] {
        assert!(
            audit
                .entry_reports
                .iter()
                .any(|r| r.entry.entry_symbol == unguarded_sym && !r.guarded),
            "{unguarded_sym} must fail (non-UI helper / shadowed+reassigned / unguarded then_branch): {audit:?}"
        );
    }
    assert!(
        inv.audit_endpoint("gpui", "POST", "/api/same/line", "terminal.pty")
            .is_guarded(),
        "same-line guarded POST call must pass via (line, col)"
    );
    assert!(
        !inv.audit_endpoint("gpui", "GET", "/api/same/line", "terminal.pty")
            .is_guarded(),
        "same-line unguarded GET call must fail via (line, col)"
    );
}

#[test]
fn cap_guard_r2_or_patterns_and_matches_macro_fail_closed() {
    let mut files = BTreeMap::new();
    files.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/client.rs".into(),
        r#"
impl DeskClient {
    pub async fn run_terminal(&self) -> Result<(), DeskError> {
        let url = self.config.http_url("api/terminal/run")?;
        let _ = self.authorized_request(Method::POST, url)?.send().await;
        Ok(())
    }
}
"#
        .into(),
    );
    files.insert(
        "experiments/desk-gpui/crates/desk-gpui/src/patterns.rs".into(),
        r#"
impl Render for BadMatchOrUnavail {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        match capability_state(CapabilityId::TerminalPty) {
            CapabilityState::Available | CapabilityState::Unavailable { .. } => {
                div().on_click(move |_, _, _| self.client.run_terminal())
            }
        }
    }
}

impl Render for BadMatchOrWild {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        match capability_state(CapabilityId::TerminalPty) {
            CapabilityState::Available | _ => {
                div().on_click(move |_, _, _| self.client.run_terminal())
            }
        }
    }
}

impl Render for BadIfLetOr {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let st = capability_state(CapabilityId::TerminalPty);
        if let CapabilityState::Available | CapabilityState::Unavailable { .. } = st {
            div().on_click(move |_, _, _| self.client.run_terminal())
        } else {
            div()
        }
    }
}

impl Render for BadMatchesMacroOrUnavail {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let st = capability_state(CapabilityId::TerminalPty);
        if matches!(st, CapabilityState::Available | CapabilityState::Unavailable { .. }) {
            div().on_click(move |_, _, _| self.client.run_terminal())
        } else {
            div()
        }
    }
}

impl Render for BadMatchesMacroOrWild {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let st = capability_state(CapabilityId::TerminalPty);
        if matches!(st, CapabilityState::Available | _) {
            div().on_click(move |_, _, _| self.client.run_terminal())
        } else {
            div()
        }
    }
}

impl Render for BadMatchesMacroGuard {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let st = capability_state(CapabilityId::TerminalPty);
        if !matches!(st, CapabilityState::Unavailable { .. } if self.flag) {
            div().on_click(move |_, _, _| self.client.run_terminal())
        } else {
            div()
        }
    }
}

impl Render for BadMatchesMacroNarrowUnavail {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let st = capability_state(CapabilityId::TerminalPty);
        if !matches!(st, CapabilityState::Unavailable { reason: CapabilityUnavailableReason::Disabled }) {
            div().on_click(move |_, _, _| self.client.run_terminal())
        } else {
            div()
        }
    }
}

impl Render for GoodMatchesAvail {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let st = capability_state(CapabilityId::TerminalPty);
        if matches!(st, CapabilityState::Available) {
            div().on_click(move |_, _, _| self.client.run_terminal())
        } else {
            div()
        }
    }
}

impl Render for GoodMatchesNotUnavail {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let st = capability_state(CapabilityId::TerminalPty);
        if !matches!(st, CapabilityState::Unavailable { .. }) {
            div().on_click(move |_, _, _| self.client.run_terminal())
        } else {
            div()
        }
    }
}

impl Render for GoodMatchesSomeAvail {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if matches!(self.caps.items.get(&CapabilityId::TerminalPty.id()), Some(CapabilityState::Available)) {
            div().on_click(move |_, _, _| self.client.run_terminal())
        } else {
            div()
        }
    }
}
"#
        .into(),
    );

    let inv = analyze_sources_guard_inventory(&files).expect("analyze r2 pattern soundness");
    let audit = inv.audit_endpoint("gpui", "POST", "/api/terminal/run", "terminal.pty");
    for bad in [
        "BadMatchOrUnavail::render",
        "BadMatchOrWild::render",
        "BadIfLetOr::render",
        "BadMatchesMacroOrUnavail::render",
        "BadMatchesMacroOrWild::render",
        "BadMatchesMacroGuard::render",
        "BadMatchesMacroNarrowUnavail::render",
    ] {
        assert!(
            audit
                .entry_reports
                .iter()
                .any(|r| r.entry.entry_symbol == bad && !r.guarded),
            "{bad} must fail closed as unguarded: {audit:?}"
        );
    }
    for good in [
        "GoodMatchesAvail::render",
        "GoodMatchesNotUnavail::render",
        "GoodMatchesSomeAvail::render",
    ] {
        assert!(
            audit
                .entry_reports
                .iter()
                .any(|r| r.entry.entry_symbol == good && r.guarded),
            "{good} must pass as guarded: {audit:?}"
        );
    }
}

#[test]
fn cap_guard_web_multihop_jsx_hidden_and_disabled() {
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/lib/api/terminal-api.ts".into(),
        r#"
export async function runTerminal() {
    return fetch("/api/terminal/run", { method: "POST" });
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/lib/api/index.ts".into(),
        r#"
export { runTerminal } from "./terminal-api";
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/RunLeaf.tsx".into(),
        r#"
import { runTerminal } from "@/lib/api";

export default function RunLeaf() {
    return <button onClick={() => runTerminal()} />;
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/Toolbar.tsx".into(),
        r#"
import * as api from "@/lib/api/terminal-api";
import { runTerminal } from "@/lib/api";
import RunLeaf from "./RunLeaf";

export function HiddenAnd({ caps }: Props) {
    const ok = capabilityState(caps, "terminal.pty").state === "available";
    return <div>{ok && <button onClick={() => runTerminal()} />}</div>;
}

export function HiddenTernary({ caps }: Props) {
    return capabilityState(caps, "terminal.pty").state === "available"
        ? <button onClick={() => api.runTerminal()} />
        : null;
}

export function HiddenEarlyReturn({ caps }: Props) {
    if (capabilityState(caps, "terminal.pty").state !== "available") {
        return null;
    }
    return <RunLeaf />;
}

export function DisabledCallback({ caps }: Props) {
    const avail = caps.items["terminal.pty"]?.state === "available";
    const onLaunch = useCallback(() => {
        runTerminal();
    }, []);
    return <button disabled={!avail} onClick={onLaunch} />;
}

export function AriaDisabledBtn({ caps }: Props) {
    const avail = isCapabilityAvailable(caps, "terminal.pty");
    return <button aria-disabled={!avail} onClick={() => runTerminal()} />;
}

export const ExpressArrow = ({ caps }: Props) =>
    capabilityState(caps, "terminal.pty").state === "available" && (
        <button onClick={() => runTerminal()} />
    );

export const MemoPanel = React.memo(({ caps }: Props) => {
    const ok = capabilityState(caps, "terminal.pty").state === "available";
    return ok ? <button onClick={() => runTerminal()} /> : null;
});
"#
        .into(),
    );

    let inv = analyze_sources_guard_inventory(&files).expect("analyze web");
    assert!(inv.endpoint_is_guarded("web", "POST", "/api/terminal/run", "terminal.pty"));
    assert!(!inv.endpoint_is_guarded("web", "POST", "/api/terminal/run", "search.vector"));
    assert!(!inv.endpoint_is_guarded("web", "POST", "/api/no-entry", "terminal.pty"));
    let audit =
        verify_unavailable_ui_guards(&files, "web", "POST", "/api/terminal/run", "terminal.pty")
            .expect("all seven Web entry points should be guarded");
    assert!(audit.is_guarded(), "audit={audit:?}");
    let bindings = audit.guard_bindings();
    assert_eq!(bindings.len(), 7, "bindings={bindings:?}");
    for (sym, beh) in [
        ("HiddenAnd", UnavailableUiBehavior::Hidden),
        ("HiddenTernary", UnavailableUiBehavior::Hidden),
        ("HiddenEarlyReturn", UnavailableUiBehavior::Hidden),
        ("DisabledCallback", UnavailableUiBehavior::Disabled),
        ("AriaDisabledBtn", UnavailableUiBehavior::Disabled),
        ("ExpressArrow", UnavailableUiBehavior::Hidden),
        ("MemoPanel", UnavailableUiBehavior::Hidden),
    ] {
        assert!(
            bindings
                .iter()
                .any(|b| b.entry_symbol == sym && b.ui_behavior == beh),
            "expected {sym} with {beh:?} in bindings={bindings:?}"
        );
    }
}

#[test]
fn cap_guard_web_negatives_click_only_comment_wrong_cap_non_ui_and_m5() {
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/api/terminal-api.ts".into(),
        r#"
export function runTerminal() {
    return fetch("/api/terminal/run", { method: "POST" });
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/BadPanels.tsx".into(),
        r#"
import { runTerminal } from "../api/terminal-api";

export function BadClickOnly({ caps }: Props) {
    const avail = capabilityState(caps, "terminal.pty").state === "available";
    const onLaunch = () => {
        if (!avail) return;
        runTerminal();
    };
    return <button onClick={onLaunch} />;
}

export function BadCommentOnly({ caps }: Props) {
    const _unused = caps.items["terminal.pty"].state === "available";
    /* avail && <button onClick={runTerminal} /> */
    return <button onClick={() => runTerminal()} />;
}

export function BadWrongCap({ caps }: Props) {
    const other = capabilityState(caps, "search.fts").state === "available";
    return <div>{other && <button onClick={() => runTerminal()} />}</div>;
}

export function useNonUiHookWithGeneric(caps: Capabilities) {
    const [val] = useState<MyState>(null);
    if (capabilityState(caps, "terminal.pty").state === "available") {
        runTerminal();
    }
    return val;
}

export function GoodSibling({ caps }: Props) {
    const avail = capabilityState(caps, "terminal.pty").state === "available";
    return <div>{avail && <button onClick={() => runTerminal()} />}</div>;
}

export function UnguardedSibling() {
    return <button onClick={() => runTerminal()} />;
}
"#
        .into(),
    );

    let inv = analyze_sources_guard_inventory(&files).expect("analyze web negatives");
    let audit = inv.audit_endpoint("web", "POST", "/api/terminal/run", "terminal.pty");
    assert!(!audit.is_guarded(), "audit={audit:?}");
    let find = |sym: &str| {
        audit
            .entry_reports
            .iter()
            .find(|r| r.entry.entry_symbol == sym)
            .unwrap_or_else(|| panic!("missing {sym} in {audit:?}"))
    };
    assert_eq!(
        find("BadClickOnly").violation,
        Some(GuardViolationReason::MissingUnavailableUiBehavior)
    );
    assert_eq!(
        find("BadCommentOnly").violation,
        Some(GuardViolationReason::MissingGuard)
    );
    assert_eq!(
        find("BadWrongCap").violation,
        Some(GuardViolationReason::MissingGuard)
    );
    assert_eq!(
        find("useNonUiHookWithGeneric").violation,
        Some(GuardViolationReason::MissingUnavailableUiBehavior)
    );
    assert!(find("GoodSibling").guarded);
    assert_eq!(
        find("UnguardedSibling").violation,
        Some(GuardViolationReason::MissingGuard)
    );
    let err = inv
        .verify_guarded("web", "POST", "/api/terminal/run", "terminal.pty")
        .expect_err("must fail with unguarded sibling");
    assert!(err.contains("UnguardedSibling"), "err={err}");
}

#[test]
fn cap_guard_web_soundness_precedence_demorgan_shadowing_early_return_and_same_line() {
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/api/terminal-api.ts".into(),
        r#"
export function runTerminal() {
    return fetch("/api/terminal/run", { method: "POST" });
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/Soundness.tsx".into(),
        r#"
import { runTerminal } from "../api/terminal-api";

export function BadNotPrecedence({ caps, other }: Props) {
    const a = capabilityState(caps, "terminal.pty").state === "available";
    return <div>{(!a || other) && <button onClick={() => runTerminal()} />}</div>;
}

export function BadDeMorganDisabledAnd({ caps }: Props) {
    const a = capabilityState(caps, "terminal.pty").state === "available";
    const b = capabilityState(caps, "search.fts").state === "available";
    return <button disabled={!a && !b} onClick={() => runTerminal()} />;
}

export function BadDeMorganNotOr({ caps }: Props) {
    const a = capabilityState(caps, "terminal.pty").state === "available";
    const b = capabilityState(caps, "search.fts").state === "available";
    return <button disabled={!(a || b)} onClick={() => runTerminal()} />;
}

export function BadInvertedDisabled({ caps }: Props) {
    const a = capabilityState(caps, "terminal.pty").state === "available";
    return <button disabled={a} onClick={() => runTerminal()} />;
}

export function GoodDeMorganDisabledOr({ caps }: Props) {
    const a = capabilityState(caps, "terminal.pty").state === "available";
    const b = capabilityState(caps, "search.fts").state === "available";
    return <button disabled={!a || !b} onClick={() => runTerminal()} />;
}

export function GoodDeMorganNotAnd({ caps }: Props) {
    const a = capabilityState(caps, "terminal.pty").state === "available";
    const b = capabilityState(caps, "search.fts").state === "available";
    return <button disabled={!(a && b)} onClick={() => runTerminal()} />;
}

export function BadShadowAndReassign({ caps }: Props) {
    let ok = capabilityState(caps, "terminal.pty").state === "available";
    ok = false;
    if (ok) {
        return <button onClick={() => runTerminal()} />;
    }
    return null;
}

export function BadEarlyReturnThenCall({ caps }: Props) {
    if (capabilityState(caps, "terminal.pty").state !== "available") {
        runTerminal();
        return null;
    }
    return <div />;
}

export function BadConditionalEarlyReturn({ caps, flag }: Props) {
    if (capabilityState(caps, "terminal.pty").state !== "available") {
        if (flag) return null;
    }
    return <button onClick={() => runTerminal()} />;
}

export function BadNestedFnReturn({ caps }: Props) {
    if (capabilityState(caps, "terminal.pty").state !== "available") {
        const helper = () => { return 1; };
        void helper;
    }
    return <button onClick={() => runTerminal()} />;
}

export function BadObjectTruthiness({ caps }: Props) {
    const st = capabilityState(caps, "terminal.pty");
    return <div>{st && <button onClick={() => runTerminal()} />}</div>;
}

export function SameLineSplit({ caps }: Props) {
    const ok = capabilityState(caps, "terminal.pty").state === "available";
    if (ok) { fetch("/api/same/line", { method: "POST" }); } fetch("/api/same/line", { method: "GET" });
    return <div />;
}
"#
        .into(),
    );

    let inv = analyze_sources_guard_inventory(&files).expect("analyze web soundness");
    let audit = inv.audit_endpoint("web", "POST", "/api/terminal/run", "terminal.pty");
    for bad in [
        "BadNotPrecedence",
        "BadDeMorganDisabledAnd",
        "BadDeMorganNotOr",
        "BadInvertedDisabled",
        "BadShadowAndReassign",
        "BadEarlyReturnThenCall",
        "BadConditionalEarlyReturn",
        "BadNestedFnReturn",
        "BadObjectTruthiness",
    ] {
        assert!(
            audit
                .entry_reports
                .iter()
                .any(|r| r.entry.entry_symbol == bad && !r.guarded),
            "{bad} must fail closed: {audit:?}"
        );
    }
    for good in ["GoodDeMorganDisabledOr", "GoodDeMorganNotAnd"] {
        assert!(
            audit
                .entry_reports
                .iter()
                .any(|r| r.entry.entry_symbol == good && r.guarded),
            "{good} must pass: {audit:?}"
        );
    }
    assert!(
        inv.audit_endpoint("web", "POST", "/api/same/line", "terminal.pty")
            .is_guarded(),
        "same-line guarded POST must pass via (line, offset)"
    );
    assert!(
        !inv.audit_endpoint("web", "GET", "/api/same/line", "terminal.pty")
            .is_guarded(),
        "same-line unguarded GET must fail via (line, offset)"
    );
}

#[test]
fn cap_guard_web_r2_nullable_unavailable_and_namespace_barrel() {
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/lib/api/terminal-api.ts".into(),
        r#"
export function runTerminal() {
    return fetch("/api/terminal/run", { method: "POST" });
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/lib/api/index.ts".into(),
        r#"
export { runTerminal } from "./terminal-api";
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/Nullable.tsx".into(),
        r#"
import * as api from "@/lib/api";

export function BadItemsNotUnavailable({ caps }: Props) {
    const ok = caps?.items?.["terminal.pty"]?.state !== "unavailable";
    return <div>{ok && <button onClick={() => api.runTerminal()} />}</div>;
}

export function BadItemsDisabledUnavailable({ caps }: Props) {
    return (
        <button
            disabled={caps?.items?.["terminal.pty"]?.state === "unavailable"}
            onClick={() => api.runTerminal()}
        />
    );
}

export function BadOptChainCapStateNotUnavailable({ caps }: Props) {
    const ok = capabilityState(caps, "terminal.pty")?.state !== "unavailable";
    return <div>{ok && <button onClick={() => api.runTerminal()} />}</div>;
}

export function GoodItemsEqAvailable({ caps }: Props) {
    const ok = caps?.items?.["terminal.pty"]?.state === "available";
    return <div>{ok && <button onClick={() => api.runTerminal()} />}</div>;
}

export function GoodCapStateNotUnavailable({ caps }: Props) {
    const ok = capabilityState(caps, "terminal.pty").state !== "unavailable";
    return <div>{ok && <button onClick={() => api.runTerminal()} />}</div>;
}

export function GoodItemsDisabledNotAvailable({ caps }: Props) {
    return (
        <button
            disabled={caps?.items?.["terminal.pty"]?.state !== "available"}
            onClick={() => api.runTerminal()}
        />
    );
}
"#
        .into(),
    );

    let inv = analyze_sources_guard_inventory(&files).expect("analyze web r2");
    let audit = inv.audit_endpoint("web", "POST", "/api/terminal/run", "terminal.pty");
    for bad in [
        "BadItemsNotUnavailable",
        "BadItemsDisabledUnavailable",
        "BadOptChainCapStateNotUnavailable",
    ] {
        assert!(
            audit
                .entry_reports
                .iter()
                .any(|r| r.entry.entry_symbol == bad && !r.guarded),
            "{bad} must fail closed on nullable unavailable check: {audit:?}"
        );
    }
    for good in [
        "GoodItemsEqAvailable",
        "GoodCapStateNotUnavailable",
        "GoodItemsDisabledNotAvailable",
    ] {
        assert!(
            audit
                .entry_reports
                .iter()
                .any(|r| r.entry.entry_symbol == good && r.guarded),
            "{good} must pass via barrel namespace import: {audit:?}"
        );
    }
}

#[test]
fn cap_guard_gpui_optional_element_requires_visibility_guard() {
    let source = r#"
impl DeskClient {
    async fn fetch_card(&self) {
        let url = self.config.http_url("api/card")?;
        self.authorized_request(Method::GET, url)?;
    }
}
impl Pane {
    fn render_card(&self) -> Option<gpui::Div> {
        if !self.is_capability_available(CapabilityId::SessionsApprovedRecall) {
            return None;
        }
        Some(div().on_click(move |_, _, _| self.client.fetch_card()))
    }
}
"#;
    let guarded_in = |sources: &[&str]| {
        let files = sources
            .iter()
            .enumerate()
            .map(|(at, src)| {
                (
                    format!("experiments/desk-gpui/crates/desk-gpui/src/pane{at}.rs"),
                    (*src).to_owned(),
                )
            })
            .collect();
        analyze_sources_guard_inventory(&files)
            .expect("optional card")
            .endpoint_is_guarded("gpui", "GET", "/api/card", "sessions.approved_recall")
    };
    let guarded = |src: &str| guarded_in(&[src]);
    assert!(guarded(source));
    assert!(guarded(&source.replace("gpui::Div", "Div")));
    assert!(!guarded(&source.replace("gpui::Div", "String")));
    assert!(!guarded(
        &source.replace("SessionsApprovedRecall", "SessionsConversationQuote")
    ));
    assert!(!guarded(&source.replace(
        "!self.is_capability_available(CapabilityId::SessionsApprovedRecall)",
        "false"
    )));

    let gated = r#"
impl DeskClient {
    async fn fetch_card(&self) {
        let url = self.config.http_url("api/card")?;
        self.authorized_request(Method::GET, url)?;
    }
}
impl Pane {
    fn base_gate(&self) -> Gate {
        if !self.is_capability_available(CapabilityId::SessionsApprovedRecall) {
            return Gate::Missing;
        }
        Gate::Allowed
    }
    fn card_gate(&self) -> Gate {
        let inner = self.base_gate();
        inner
    }
    fn render_card(&self) -> Div {
        let gate = self.card_gate();
        let shown = gate == Gate::Allowed;
        if shown {
            return div().on_click(move |_, _, _| self.client.fetch_card());
        }
        div()
    }
}
"#;
    assert!(guarded(gated));
    for (from, to) in [
        (
            "let inner = self.base_gate();",
            "let mut inner = self.base_gate(); inner = Gate::Allowed;",
        ),
        (
            "let inner = self.base_gate();",
            "let inner = self.base_gate(); let (inner, _) = self.other();",
        ),
        (
            "let gate = self.card_gate();",
            "let mut gate = Gate::Allowed; if self.flag { gate = self.card_gate(); }",
        ),
        (
            "let gate = self.card_gate();",
            "let gate = self.card_gate(); let Other { gate } = self.other();",
        ),
        (
            "let shown = gate == Gate::Allowed;",
            "let mut shown = gate == Gate::Allowed; self.change(&mut shown);",
        ),
        (
            "        if !self.is_capability_available",
            "        if self.flag { return Gate::Allowed; }\n        if !self.is_capability_available",
        ),
        (
            "impl Pane {",
            "#[cfg(unix)]\nimpl Pane { fn base_gate(&self) -> Gate { Gate::Allowed } }\n#[cfg(windows)]\nimpl Pane {",
        ),
    ] {
        assert!(gated.contains(from), "{from}");
        assert!(!guarded(&gated.replace(from, to)), "{to}");
    }
    let same_name = "impl Pane { fn base_gate(&self) -> Gate { Gate::Allowed } }";
    assert!(!guarded_in(&[gated, same_name]));
    assert!(!guarded_in(&[same_name, gated]));
    let tail_cfg = gated.replace(
        "        inner\n    }",
        "        #[cfg(unix)]\n        inner\n    }",
    );
    assert_ne!(tail_cfg, gated);
    assert!(!guarded(&tail_cfg), "tail_cfg");
    let param_reassign = gated
        .replace(
            "fn base_gate(&self) -> Gate {\n        if !self.is_capability_available(CapabilityId::SessionsApprovedRecall) {\n            return Gate::Missing;\n        }\n        Gate::Allowed",
            "fn base_gate(&self, mut allowed: bool) -> Gate {\n        if !allowed {\n            return Gate::Missing;\n        }\n        allowed = self.is_capability_available(CapabilityId::SessionsApprovedRecall);\n        Gate::Allowed",
        )
        .replace("self.base_gate()", "self.base_gate(true)");
    assert_ne!(param_reassign, gated);
    assert!(!guarded(&param_reassign), "param_reassign");
    assert!(!guarded_in(&[gated, "make_gate!(base_gate);"]), "macro_dup");
}

#[test]
fn web_client_factories_in_other_files_keep_guards_on_every_method() {
    let client = r#"
import { httpQaApi } from "./qa-api";
export function createHttpClient() {
  return { qa: httpQaApi(http, origin), };
}"#;
    let qa = r#"
import { httpMobileApi } from "./mobile-api";
export function httpQaApi(http: Fetcher, origin: string) {
  return {
    list: () => http.get("/qa/sessions", parse),
    async open(body) { return http.post("/qa/sessions", body, parse); },
    mobile: httpMobileApi(http),
  };
}"#;
    let mobile = r#"
export function httpMobileApi(http: Fetcher) {
  return {
    devices(opts) { return http.get("/qa/devices", parse, opts); },
  };
}"#;
    let ui = r#"
import { skipToken, useQuery } from "@tanstack/react-query";
export function Page() {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities);
  const qaCap = isCapabilityAvailable(capabilities, "qa.sessions");
  const mobileCap = isCapabilityAvailable(capabilities, "qa.devices");
  const sessions = useQuery({ queryFn: qaCap ? () => client.qa.list() : skipToken });
  const devices = useQuery({ queryFn: mobileCap ? () => client.qa.mobile.devices() : skipToken });
  return <div><button disabled={!qaCap} onClick={() => client.qa.open({})} /></div>;
}"#;
    let endpoints = [
        ("GET", "/api/qa/sessions", "qa.sessions"),
        ("POST", "/api/qa/sessions", "qa.sessions"),
        ("GET", "/api/qa/devices", "qa.devices"),
    ];
    let guarded = |ui: &str| {
        let files = BTreeMap::from([
            ("src/lib/api/http-client.ts".into(), client.into()),
            ("src/lib/api/qa-api.ts".into(), qa.into()),
            ("src/lib/api/mobile-api.ts".into(), mobile.into()),
            ("src/Page.tsx".into(), ui.into()),
        ]);
        let inv = analyze_sources_guard_inventory(&files).unwrap();
        endpoints.map(|(verb, path, cap)| inv.endpoint_is_guarded("web", verb, path, cap))
    };
    assert_eq!(guarded(ui), [true, true, true]);
    for (before, after, expected) in [
        (
            "qaCap ? () => client.qa.list() : skipToken",
            "() => client.qa.list()",
            [false, true, true],
        ),
        ("disabled={!qaCap} ", "", [true, false, true]),
        (
            "mobileCap ? () => client.qa.mobile.devices() : skipToken",
            "() => client.qa.mobile.devices()",
            [true, true, false],
        ),
    ] {
        assert_eq!(ui.matches(before).count(), 1);
        assert_eq!(guarded(&ui.replace(before, after)), expected, "{after}");
    }
}

#[test]
fn web_client_methods_require_matching_usable_guards_on_every_caller() {
    let api = r#"
export function createHttpClient() {
  return { notes: {
     list: () => fetch("/api/notes"),
     add: () => fetch("/api/notes", { method: "POST" }),
  }};
}"#;
    let hook = r#"
import { skipToken, useQuery } from "@tanstack/react-query";
export function recallGate(capabilities, id, connection) {
  const state = capabilityState(capabilities, id);
  if (state.state === "available") return { ok: true, capability: id };
  return { ok: false, reason: state.reason };
}
export function useRecallGate(id) {
  const snapshot = useOptionalSnapshotData();
  const connection = useRecallConnection();
  const gate = recallGate(snapshot.capabilities, id, connection);
  return gate;
}
export function useNotes() {
  const gate = useRecallGate("notes.available");
  const on = gate.ok && client.notes !== undefined;
  return useQuery({ queryFn: on ? () => client.notes.list() : skipToken });
}"#;
    let ui = r#"
import { useRecallGate } from "./lib/recall";
export function Page() {
  const gate = useRecallGate("notes.write");
  const notes = client.notes;
  return <div><button disabled={!gate.ok} onClick={() => notes.add()} /></div>;
}"#;
    let check = |hook: &str, ui: &str, get, post| {
        let files = BTreeMap::from([
            ("src/lib/api/http-client.ts".into(), api.into()),
            ("src/lib/recall.ts".into(), hook.into()),
            ("src/Page.tsx".into(), ui.into()),
        ]);
        let inv = analyze_sources_guard_inventory(&files).unwrap();
        for (verb, cap, expected) in [
            ("GET", "notes.available", get),
            ("POST", "notes.write", post),
        ] {
            let audit = inv.audit_endpoint("web", verb, "/api/notes", cap);
            assert_eq!(audit.is_guarded(), expected, "{audit:?}");
            assert_eq!(
                inv.endpoint_is_guarded("web", verb, "/api/notes", cap),
                expected
            );
        }
    };
    check(hook, ui, true, true);
    for (before, after) in [
        (
            "const gate = recallGate",
            r#"id = "other.available"; const gate = recallGate"#,
        ),
        ("const state =", r#"id = "other.available"; const state ="#),
        ("useRecallGate(id)", "useRecallGate(other)"),
        (
            "recallGate(capabilities, id, connection)",
            "recallGate(capabilities, other, connection)",
        ),
        ("const state =", "const id = other; const state ="),
    ] {
        assert!(hook.contains(before));
        check(&hook.replace(before, after), ui, false, false);
    }
    for extra in [
        r#"export const tabs = ["notes"];"#,
        r#"export type NotesSlice = AppState["notes"];"#,
        "export type Entry = (typeof ITEMS)[number];",
        "export const first = labels.slice()[index];",
        "const first = Object.keys(labels)[0];",
        r#"const seg = path.split("/")[1];"#,
        "export const first = getLabels().notes;",
        "export const DEFAULT_NOTES = INITIAL_STATE.notes;",
        "const list = INITIAL_STATE.notes ?? [];",
        r#"const labels = { notes: "Notes" }; export const heading = labels.notes;"#,
        r#"const labels = { notes: "Notes" }; export const heading = labels["notes"];"#,
    ] {
        check(hook, &format!("{ui} {extra}"), true, true);
    }
    for extra in [
        "const send = api.notes.add; send();",
        "const group = client.notes; const id = (group: string) => { return group; }\nexport function Other() { group.add(); }",
        "const group = client.notes; export function Other() { for (const group of tabs) { render(group); } group.add(); }",
        "var g = other; var g = client.notes; g.add();",
        "if (c) { var g = client.notes; } g.add();",
        "const g = client!.notes; g.add();",
        "const g = (ok ? client : other).notes; g.add();",
        "const service = other ?? client; const g = service.notes; g.add();",
        "const g = getClient?.().notes; g.add();",
        "const g = getClient<T>().notes; g.add();",
        "const g = (await getClient()).notes; g.add();",
        "const svc = getClient!(); const g = svc.notes; g.add();",
        "const svc = getClient<T>(); const g = svc.notes; g.add();",
        "const svc = lib.createHttpClient(); const g = svc.notes; g.add();",
        "const svc = ok ? other as HttpClient : client; const g = svc.notes; g.add();",
        "let a; const svc = a = client; const g = svc.notes; g.add();",
        "const svc = (getClient)(); const g = svc.notes; g.add();",
        "const x = 1, service: typeof client = client; const g = service.notes; g.add();",
        "const notes = client.notes\nnotes.add()",
        "const notes = (client.notes); notes.add();",
        "const notes = client.notes!; notes.add();",
        "const group = client.notes; group.add(); function identity(group: string) { return group; }",
        "const group = client.notes; group.add(); const identity = (group: string) => group;",
        "const group = client.notes; group.add(); function sibling() { const group = item.title; return group; }",
        r#"const group = client["notes"]; const send = group["add"]; send();"#,
        "let group = client.notes; const other = group; group = other; other.add();",
        "const first = client.notes, second: typeof first = first; second.add();",
        "const send = getClient().notes.add; send();",
        "const notes = getClient().notes; const send = notes.add; send();",
        "let notes; notes = client.notes; const send = notes.add; send();",
        "const notes = client.notes, send = notes.add; send();",
        "const notes = client.notes; const send = notes.add; send();",
        "const notes = client.notes; notes.add();",
        "const notes = client.notes; const more = notes; const send = more.add; send();",
        "function sibling() { notes.add(); } const notes = client.notes;",
        "const notes = client.notes; function sibling() { const send = notes.add; send(); }",
    ] {
        check(hook, &format!("{ui} {extra}"), true, false);
    }
    for extra in [
        "const group = client.notes; group[key]();",
        "const group = client.notes; sendElsewhere(group);",
        "const group = client.notes; const { add } = group; add();",
        "export const outside = client.notes;",
        "const a = 1\nexport const b = 2, g = client.notes; g.add();",
        "ambientGlobal = client.notes; ambientGlobal.add();",
        "const svc = (client)\nconst g = svc.notes\ndispatch(g)",
        "const { notes } = (client); notes.add();",
        "client![name][key]();",
        "const { notes } = getClient!(); notes.add();",
        "const { notes } = getClient<T>(); notes.add();",
        "const g = client.notes; g.add(); const f = (g: string) => g\n!sendElsewhere(g);",
        "const g = client.notes; g.add(); const f = (g: string) => g\n{sendElsewhere(g)}",
        "const svc = client; const g = (svc ?? other)[name]; g[key]();",
        "const g = client.notes; g.add(); const f = (g: string) => g\nsendElsewhere(g);",
        "const g = client.notes; g.add(); { for (const g of items) log(g); sendElsewhere(g); }",
        "const g = client.notes; g.add(); { for (const g of items) { log(g); } sendElsewhere(g); }",
        "export let out; out = client.notes; void out.tag;",
        "let a; const b = a = client.notes; a.add(); b.toString();",
        "client.notes.valueOf().add();",
        "const g = client.notes; export function Other() { g.valueOf().add(); }",
        "const api = client; const { notes } = api; notes.add();",
        "const { notes } = createHttpClient(); notes.add();",
        "const api = client; api[name][key]();",
        "const service = (client); const g = service.notes; dispatch(g);",
        "const service = createHttpClient(); const other = service; other[name][key]();",
        "const x = 1, { notes } = client; notes.add();",
        "const { notes }: typeof client = client; notes.add();",
        "let notes; ({ notes } = client); notes.add();",
        "let g; sendElsewhere(0, g = client.notes, 0); g.add();",
        "export const version = 1, g = client.notes; g.add();",
        "const { notes: group } = client; group.add();",
        "const g = client.notes; receive(g);",
        "const g = client.notes; const value = g;",
        "client[name][key]();",
    ] {
        check(hook, &format!("{ui} {extra}"), false, false);
    }
    for (before, after) in [
        ("return gate;", "return { ok: true };"),
        ("return gate;", "gate.ok = true; return gate;"),
        ("function useRecallGate", "function unrelated"),
        ("capabilities, id);", "capabilities, other);"),
        ("===", "!=="),
        ("snapshot.capabilities, id", "snapshot.capabilities, other"),
    ] {
        check(&hook.replace(before, after), ui, false, false);
    }
    check(
        hook,
        &format!("{ui} const send = client.notes.add; send();"),
        true,
        false,
    );
    for body in [
        "const send = client.notes.add; send();",
        "const notes = client.notes; const send = notes.add; send();",
        "return client.notes.add;",
    ] {
        check(
            hook,
            &format!("{ui} function sibling() {{ {body} }}"),
            true,
            false,
        );
    }
    check(
        &hook.replace("skipToken }", "client.notes.list }"),
        ui,
        false,
        true,
    );
    check(
        &hook.replace("notes.available", "notes.write"),
        ui,
        false,
        true,
    );
    check(hook, &ui.replace("!gate.ok", "false"), true, false);
    check(
        hook,
        &format!("{ui}\nfunction sibling() {{ client.notes.add(); }}"),
        true,
        false,
    );
    check(
        &hook.replace("@tanstack/react-query", "./unknown"),
        ui,
        false,
        true,
    );
    check(
        &hook.replace("return useQuery", "const skipToken = fn; return useQuery"),
        ui,
        false,
        true,
    );
    check(
        hook,
        &ui.replace("</div>", "<button onClick={() => notes.add()} /></div>"),
        true,
        false,
    );
    check("", "", false, false);
}

fn assert_web_alias_rejected_beside_guarded_call(sibling: &str) {
    let api = r#"export function createHttpClient() {
        return {
            notes: { add: () => fetch("/api/notes", { method: "POST" }) },
            users: { add: () => fetch("/api/users", { method: "POST" }) },
        };
    }"#;
    let ui = r#"import { createHttpClient } from "./lib/api/http-client";
        const client = createHttpClient();
        export function Page() {
            const on = isCapabilityAvailable(caps, "notes.write");
            return <div><button disabled={!on} onClick={() => client.notes.add()} /></div>;
        }"#;
    for (extra, expected) in [("", true), (sibling, false)] {
        let files = BTreeMap::from([
            ("src/lib/api/http-client.ts".into(), api.into()),
            ("src/Page.tsx".into(), format!("{ui}\n{extra}")),
        ]);
        let inv = analyze_sources_guard_inventory(&files).unwrap();
        let guarded = inv.endpoint_is_guarded("web", "POST", "/api/notes", "notes.write");
        let audit = inv.audit_endpoint("web", "POST", "/api/notes", "notes.write");
        assert_eq!(
            (guarded, audit.is_guarded()),
            (expected, expected),
            "{extra}: {audit:?}"
        );
    }
}

#[test]
fn web_client_resolves_module_bindings_per_http_method() {
    let api = r#"export function createHttpClient() {
        return { notes: { list: () => fetch("/api/notes"), add: () => fetch("/api/notes", {method:"POST"}) } };
    }"#;
    let page = r#"export function Page() {
        const read = isCapabilityAvailable(caps, "notes.available");
        const write = isCapabilityAvailable(caps, "notes.write");
        return <div><button disabled={!read} onClick={() => client.notes.list()} />
            <button disabled={!write} onClick={() => client.notes.add()} /></div>;
    }"#;
    let mut failures = Vec::new();
    for (source, get, post) in [
        (
            "let c = client; export const get = () => c ??= fallback;",
            false,
            false,
        ),
        (
            "let c = client; export const get = () => { return c ??= fallback; };",
            false,
            false,
        ),
        (
            "let c = client; const get = () => { c ??= fallback; };",
            true,
            true,
        ),
        (
            "let c = client; const get = () => { return c; };",
            false,
            false,
        ),
        ("let c = client; const get = () => c;", false, false),
        ("let c = client; const x = {c};", false, false),
        (
            "let c = client; const get = () => c.notes.add();",
            true,
            false,
        ),
        (
            "const c = client; function get() { return c; }",
            false,
            false,
        ),
        ("const c = client; forward(c);", false, false),
        ("const c = client; c[which].list();", false, false),
        (
            "let g = client.notes; g.list(); const get = () => g ??= fallback; get().add();",
            false,
            false,
        ),
        (
            "let g = client.notes; g.add(); const get = () => g ??= fallback; get().list();",
            false,
            false,
        ),
        (
            "let g = client.notes; g.add(); const get = () => { return g ??= fallback; }; get().list();",
            false,
            false,
        ),
        (
            "let g = client.notes; g.add(); const get = () => { g ??= fallback; };",
            true,
            false,
        ),
        (
            "let g = client.notes; g.add(); const get = () => (g ||= fallback);",
            false,
            false,
        ),
        (
            "let g = client.notes; g.add(); const get = () => (log(), g &&= fallback);",
            false,
            false,
        ),
        (
            "let g = client.notes; g.add(); const get = () => (g ??= fallback, 0);",
            true,
            false,
        ),
        (
            "let g = client.notes; g.add(); const get = () => (g = client.notes);",
            false,
            false,
        ),
        (
            "let g = client.notes; g.add(); const get = () => (g ??= fallback).add();",
            true,
            false,
        ),
        (
            "const g = client.notes; g.add(); function use(){return g;}",
            false,
            false,
        ),
        (
            "const g = client.notes; g.add(); const h = [g];",
            false,
            false,
        ),
        (
            "const g = client.notes; g.add(); const h = {g};",
            false,
            false,
        ),
        (
            "const g = client.notes; g.add(); const h = () => g;",
            false,
            false,
        ),
        ("const c = client; startRealtime(c);", false, false),
        (
            "import {startRealtime as start} from '@/lib/realtime'; const c = client; start(c, queryClient);",
            true,
            true,
        ),
        (
            "import {startRealtime as start} from '@/lib/realtime'; const c = client; start(c.notes, queryClient);",
            false,
            false,
        ),
        (
            "import {startRealtime as start} from '@/lib/realtime'; const c = client; function other(start){ start(c); }",
            false,
            false,
        ),
        (
            "import {QueryClient} from '@tanstack/react-query'; const q = new QueryClient(); send(q);",
            true,
            true,
        ),
        (
            "const c = client; const layout = <ClientProvider client={c} />;",
            false,
            false,
        ),
        (
            "let g = client.notes; g.list(); const get = () => {return g = client.notes;};",
            false,
            false,
        ),
        (
            "import { QueryClient } from '@tanstack/react-query'; const queryClient = new QueryClient(); send(queryClient);",
            true,
            true,
        ),
        (
            "import { QueryClient } from './other'; const queryClient = new QueryClient(); send(queryClient);",
            false,
            false,
        ),
        ("const c = client; if (c) c.notes.add();", true, false),
        (
            "const c = client; if (!c) log(); c.notes.list();",
            false,
            true,
        ),
        (
            "const c = client; if (c !== undefined) c.notes.list();",
            false,
            true,
        ),
        (
            "let g = client.notes; g.add(); const clear = () => (g = null);",
            true,
            false,
        ),
        (
            "let g; const f = () => (g = client.notes); f().list();",
            false,
            false,
        ),
        (
            "const c = client; const f = () => c && c.notes.add();",
            true,
            false,
        ),
        (
            "const c = client; const f = () => c || fallback;",
            false,
            false,
        ),
        ("client ??= fallback;", true, true),
        ("holder.api ??= fallback;", true, true),
        ("(client ??= fallback).notes.add();", true, false),
        ("(client.notes ??= fallback).add();", true, false),
        ("(holder.api ??= fallback).notes.list();", false, true),
        ("(holder.api ??= fallback).notes.add();", true, false),
        (
            "import {QueryClient} from '@tanstack/react-query'; const {queryClient = connect()} = new QueryClient(); send(queryClient);",
            false,
            false,
        ),
        (
            "import {QueryClient} from '@tanstack/react-query'; const {foo: {queryClient}} = new QueryClient(); send(queryClient);",
            false,
            false,
        ),
        (
            "import {QueryClient as QC} from '@tanstack/react-query'; const anotherClient = new QC(); send(anotherClient);",
            true,
            true,
        ),
        (
            "import {QueryClient as QC} from '@tanstack/react-query'; let queryClient = new QC(); queryClient = client; send(queryClient);",
            false,
            false,
        ),
        ("", true, true),
        (
            "const g = (initialize(), client).notes; g.list();",
            false,
            true,
        ),
        (
            "const g = client.notes; g.add(); export function Other() { const obj = {render(){var g=1;}}; sendElsewhere(g); }",
            false,
            false,
        ),
        (
            "const g = client.notes; g.add(); for (const g of items) if(ok) log(g); else log(g);",
            true,
            false,
        ),
        (
            "const g = (ok ? client : other).notes; g.add();",
            true,
            false,
        ),
        (
            "const g = (ok ? other : client).notes; g.list();",
            false,
            true,
        ),
        ("const g = (client, other).notes; g.add();", true, true),
        (
            "let g = client.notes; g.list(); (g ??= fallback).add();",
            false,
            false,
        ),
        (
            "let g = client.notes; g.add(); (g ||= fallback).list();",
            false,
            false,
        ),
        (
            "let g = client.notes; g ??= fallback; g.add();",
            true,
            false,
        ),
        (
            "let c = client; const g = (c ??= fallback).notes; g.add();",
            true,
            false,
        ),
        (
            "let c = client; (c ||= fallback).notes[key]();",
            false,
            false,
        ),
        ("globalThis.api = client;", false, false),
        (
            "class Holder { constructor(){this.api = client;} }",
            false,
            false,
        ),
        (
            "class Holder { constructor(){this.api = ctx.client;} }",
            false,
            false,
        ),
        (
            "holder.api = options.api; const g = holder.api.notes; g.add();",
            false,
            false,
        ),
        ("const g = ctx.api.notes; g.add();", true, false),
        (
            "holder.api = client; const {api:c} = holder; const g = c.notes; g.add();",
            false,
            false,
        ),
        ("const {api:c} = sdkClient; c.notes[key]();", false, false),
        (
            "let c; ({ client: c } = appClient); const g = c.notes; g.add();",
            false,
            false,
        ),
        ("const g = new HttpClient().notes; g.list();", false, true),
        ("new HttpClient().notes[key]();", false, false),
        ("let g; g ??= client.notes; g.add();", true, false),
        ("let g; (g = client.notes).add();", true, false),
        ("const g = (ctx?.client)?.notes; g.add();", true, false),
        (
            "const c = ctx.client; const g = c.notes; g[key]();",
            false,
            false,
        ),
        (
            "const c = ctx.api; const g = c.notes; g.list();",
            false,
            true,
        ),
        ("const {users} = client; users.list();", true, true),
        ("let u; ({users:u} = client); u.list();", true, true),
        (
            "const { [key]: group } = client; group.add();",
            false,
            false,
        ),
        (
            "const { users, ...rest } = client; rest.notes.list();",
            false,
            false,
        ),
        (
            "class Cache { constructor(opts) { this.api = opts?.api ?? {}; } }",
            true,
            true,
        ),
        ("const g = (init(), client.notes); g.add();", true, false),
        (
            "const g = client.notes; const obj = { f(g) { g.list(); } }; g.add();",
            true,
            false,
        ),
        (
            "const g = client.notes; export { g }; g.add();",
            false,
            false,
        ),
        (
            "const g = client.notes; function other(){ g[key]() }",
            false,
            false,
        ),
    ] {
        let files = BTreeMap::from([
            ("src/lib/api/http-client.ts".into(), api.into()),
            ("src/Page.tsx".into(), format!("{page}\n{source}")),
        ]);
        let inv = analyze_sources_guard_inventory(&files).unwrap();
        for (verb, cap, expected) in [
            ("GET", "notes.available", get),
            ("POST", "notes.write", post),
        ] {
            let fast = inv.endpoint_is_guarded("web", verb, "/api/notes", cap);
            let full = inv
                .audit_endpoint("web", verb, "/api/notes", cap)
                .is_guarded();
            if (fast, full) != (expected, expected) {
                failures.push((source, verb, expected, fast, full));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn web_client_rejects_detached_method_after_group_reassignment() {
    assert_web_alias_rejected_beside_guarded_call(
        "let g; g = client.notes; const send = g.add; g = client.users; send();",
    );
}

#[test]
fn web_client_rejects_typed_alias_in_multi_declarator() {
    assert_web_alias_rejected_beside_guarded_call(
        "const first = client.notes, second: typeof first = first; const send = second.add; send();",
    );
}

#[test]
fn web_client_rejects_call_before_group_overwrite() {
    assert_web_alias_rejected_beside_guarded_call(
        "let notes = client.notes; notes.add(); notes = client.users;",
    );
}

#[test]
fn web_client_rejects_outer_alias_after_callback_shadowing() {
    assert_web_alias_rejected_beside_guarded_call(
        "const notes = client.notes; const labels = items.map((item) => { const notes = item.title; return notes; }); export function Other() { notes.add(); }",
    );
}

#[test]
fn gpui_multicrate_wiring_scan_includes_sibling_pane_crates() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-wiring-multicrate-{}-{nanos}",
        std::process::id()
    ));
    let write = |rel: &str, body: &str| {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, body).expect("write");
    };
    write(
        "experiments/desk-gpui/crates/desk-protocol/src/lib.rs",
        "pub fn proto() {}\n",
    );
    write(
        "experiments/desk-gpui/crates/desk-gpui/src/lib.rs",
        "pub fn app() {}\n",
    );
    write(
        "experiments/desk-gpui/crates/desk-pane-chat/src/client.rs",
        r#"
impl DeskClient {
    async fn fetch_chat(&self) {
        let url = self.config.http_url("api/chat/ping")?;
        self.authorized_request(Method::GET, url)?;
    }
}
"#,
    );
    write("app/apps/web/src/empty.ts", "export {};\n");

    let calls = collect_rust_repo_calls(&root);
    let inv = super::collect_repo_guard_inventory(&root);
    let _ = std::fs::remove_dir_all(&root);

    let calls = calls.expect("rust calls");
    assert!(
        calls.iter().any(|c| {
            c.path == "/api/chat/ping"
                && c.source_file == "experiments/desk-gpui/crates/desk-pane-chat/src/client.rs"
        }),
        "expected sibling pane call in {calls:?}"
    );
    let inv = inv.expect("guard inventory");
    assert!(
        inv.audit_endpoint("gpui", "GET", "/api/chat/ping", "chat.ping")
            .entry_reports
            .iter()
            .any(|r| r.entry.source_file
                == "experiments/desk-gpui/crates/desk-pane-chat/src/client.rs")
    );
}

#[test]
fn web_returned_const_client_object_and_top_level_method_are_traced() {
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/lib/api/http-client.ts".into(),
        r#"
export function createHttpClient() {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/work.tsx".into(),
        r#"
import { skipToken, useQuery } from "@tanstack/react-query";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function WorkView({ open }: { open: boolean }) {
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  useQuery({
    queryKey: ["work"],
    queryFn:
      open && ok
        ? async (): Promise<void> => {
            await client.getWork();
          }
        : skipToken,
    staleTime: 0,
  });
  return <div />;
}
"#
        .into(),
    );
    let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
    assert!(inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"));
}

#[test]
fn web_local_non_group_client_factory_does_not_taint_module() {
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/lib/api/http-client.ts".into(),
        r#"
export function createHttpClient() {
  const client = {
    notes: {
      list: () => fetch("/api/notes", { method: "GET" }),
    },
  };
  return client;
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/lib/viewer-client.ts".into(),
        r#"
export function createViewerClient() {
  return {
    getMeta: () => null,
  };
}
const defaultViewerClient = createViewerClient();
export function useViewer({ client = defaultViewerClient }) {
  return client.getMeta();
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/notes.tsx".into(),
        r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function NotesView() {
  const ok = isCapabilityAvailable(useCapabilities(), "notes.read");
  return ok ? <button onClick={() => client.notes.list()} /> : null;
}
"#
        .into(),
    );
    let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
    assert!(inv.endpoint_is_guarded("web", "GET", "/api/notes", "notes.read"));
}

#[test]
fn web_local_factory_returning_group_key_stays_unguarded() {
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/lib/api/http-client.ts".into(),
        r#"
export function createHttpClient() {
  const client = {
    notes: {
      list: () => fetch("/api/notes", { method: "GET" }),
    },
  };
  return client;
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/lib/spoof-client.ts".into(),
        r#"
export function createSpoofClient() {
  return {
    notes: () => null,
  };
}
const defaultSpoofClient = createSpoofClient();
export function useSpoof({ client = defaultSpoofClient }) {
  return client;
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/notes.tsx".into(),
        r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function NotesView() {
  const ok = isCapabilityAvailable(useCapabilities(), "notes.read");
  return ok ? <button onClick={() => client.notes.list()} /> : null;
}
"#
        .into(),
    );
    let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
    assert!(!inv.endpoint_is_guarded("web", "GET", "/api/notes", "notes.read"));
}

#[test]
fn web_scan_query_does_not_guard_else_branch_of_return_typed_expr_arrow() {
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/lib/api/http-client.ts".into(),
        r#"
export function createHttpClient() {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/work.tsx".into(),
        r#"
import { skipToken, useQuery } from "@tanstack/react-query";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function WorkView({ other }: { other: boolean }) {
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  useQuery({
    queryKey: ["work"],
    queryFn:
      ok
        ? (): Promise<void> => safeFallback()
        : other
          ? () => client.getWork()
          : skipToken,
  });
  return <div />;
}
"#
        .into(),
    );
    let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
    assert!(!inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"));
}

#[test]
fn web_scan_query_guards_return_typed_expr_arrow_with_inner_ternary() {
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/lib/api/http-client.ts".into(),
        r#"
export function createHttpClient() {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/work.tsx".into(),
        r#"
import { skipToken, useQuery } from "@tanstack/react-query";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function WorkView({ flag }: { flag: boolean }) {
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  useQuery({
    queryKey: ["work"],
    queryFn: ok ? (): Promise<void> => (flag ? client.getWork() : safeFallback()) : skipToken,
  });
  return <div />;
}
"#
        .into(),
    );
    let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
    assert!(inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"));
}

#[test]
fn web_top_level_client_method_rejects_unguarded_indirect_receivers() {
    let forms = [
        "props.client.getWork();",
        "this.client.getWork();",
        "useClient().getWork();",
        "const c = useClient(); c.getWork();",
        "const c = props.client; c.getWork();",
        "client!.getWork();",
        "ref.current.getWork();",
        r#"client["getWork"]();"#,
        r#"client?.["getWork"]();"#,
        "const { getWork } = client; getWork();",
    ];
    for form in forms {
        let mut files = BTreeMap::new();
        files.insert(
            "app/apps/web/src/lib/api/http-client.ts".into(),
            r#"
export function createHttpClient() {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/guarded.tsx".into(),
            r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function Guarded() {
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  return ok ? <button onClick={() => client.getWork()} /> : null;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/bad.tsx".into(),
            format!(
                r#"
export function Bad(props: any) {{
  return <button onClick={{() => {{ {form} }}}} />;
}}
"#
            ),
        );
        let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
        assert!(
            !inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"),
            "expected unguarded for form: {form}"
        );
    }
}

#[test]
fn web_local_wrapper_factory_capturing_create_http_client_stays_unguarded() {
    let wrappers = [
        r#"
import { createHttpClient } from "@/lib/api/http-client";
export function createWrapperClient() {
  const http = createHttpClient("http://desk");
  return { runWork: () => http.getWork(), inner: http };
}
const defaultWrapperClient = createWrapperClient();
export function bad() { return defaultWrapperClient.runWork(); }
"#,
        r#"
import { createHttpClient as make } from "@/lib/api/http-client";
export function createWrapperClient() {
  const raw = make("http://desk");
  return { inner: raw };
}
const defaultWrapperClient = createWrapperClient();
export function bad() { return defaultWrapperClient; }
"#,
    ];
    for wrapper in wrappers {
        let mut files = BTreeMap::new();
        files.insert(
            "app/apps/web/src/lib/api/http-client.ts".into(),
            r#"
export function createHttpClient(origin: string) {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/guarded.tsx".into(),
            r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function Guarded() {
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  return ok ? <button onClick={() => client.getWork()} /> : null;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/lib/wrapper-client.ts".into(),
            wrapper.into(),
        );
        let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
        assert!(
            !inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"),
            "expected unguarded for wrapper:\n{wrapper}"
        );
    }
}

#[test]
fn web_scan_query_rejects_parenthesized_non_arrow_with_chained_ternary() {
    let cases = [
        "ok ? (safeFallback) : other ? () => client.getWork() : skipToken",
        "ok ? (safeFallback) : other ? () => { return client.getWork(); } : skipToken",
    ];
    for query_fn in cases {
        let mut files = BTreeMap::new();
        files.insert(
            "app/apps/web/src/lib/api/http-client.ts".into(),
            r#"
export function createHttpClient() {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/work.tsx".into(),
            format!(
                r#"
import {{ skipToken, useQuery }} from "@tanstack/react-query";
import {{ isCapabilityAvailable, useCapabilities }} from "@/lib/capabilities";

export function WorkView({{ other }}: {{ other: boolean }}) {{
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  useQuery({{
    queryKey: ["work"],
    queryFn: {query_fn},
  }});
  return <div />;
}}
"#
            ),
        );
        let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
        assert!(
            !inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"),
            "expected unguarded for queryFn: {query_fn}"
        );
    }
}

#[test]
fn web_local_wrapper_factory_via_helper_stays_unguarded() {
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/lib/api/http-client.ts".into(),
        r#"
export function createHttpClient(origin: string) {
  const client = {
    notes: {
      list: () => fetch("/api/notes", { method: "GET" }),
    },
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/guarded.tsx".into(),
        r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function Guarded() {
  const ok = isCapabilityAvailable(useCapabilities(), "notes.read");
  const work = isCapabilityAvailable(useCapabilities(), "work.read");
  return (
    <div>
      {ok && <button onClick={() => client.notes.list()} />}
      {work && <button onClick={() => client.getWork()} />}
    </div>
  );
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/lib/wrapper-client.ts".into(),
        r#"
import { createHttpClient } from "@/lib/api/http-client";

function makeRaw() {
  return createHttpClient("http://desk");
}

export function createWrapperClient() {
  const raw = makeRaw();
  return { inner: raw };
}

const defaultWrapperClient = createWrapperClient();
export function bad() {
  return defaultWrapperClient;
}
"#
        .into(),
    );
    let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
    assert!(!inv.endpoint_is_guarded("web", "GET", "/api/notes", "notes.read"));
    assert!(!inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"));
}

#[test]
fn web_jsx_event_handler_direct_client_method_stays_unguarded() {
    let handlers = [
        ("client.getWork", ""),
        ("c.getWork", "const c = useClient();"),
        ("client?.getWork", ""),
        ("client!.getWork", ""),
    ];
    for (handler, setup) in handlers {
        let mut files = BTreeMap::new();
        files.insert(
            "app/apps/web/src/lib/api/http-client.ts".into(),
            r#"
export function createHttpClient() {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/guarded.tsx".into(),
            r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function Guarded() {
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  return ok ? <button onClick={() => client.getWork()} /> : null;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/bad.tsx".into(),
            format!(
                r#"
export function Bad() {{
  {setup}
  return <button onClick={{{handler}}} onArchive={{{handler}}} />;
}}
"#
            ),
        );
        let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
        assert!(
            !inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"),
            "expected unguarded for JSX handler: {handler}"
        );
    }
}

#[test]
fn web_unparenthesized_jsx_text_punctuation_preserves_guard() {
    let jsx_forms = [
        "{ok && <button onClick={() => client.notes.list()}>Save, then close</button>}",
        "{ok ? <button onClick={() => client.notes.list()}>Save, then close</button> : null}",
        "{ok && <button onClick={() => client.notes.list()}>Save &amp; close</button>}",
    ];
    for jsx in jsx_forms {
        let mut files = BTreeMap::new();
        files.insert(
            "app/apps/web/src/lib/api/http-client.ts".into(),
            r#"
export function createHttpClient() {
  const client = {
    notes: {
      list: () => fetch("/api/notes", { method: "GET" }),
    },
  };
  return client;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/notes.tsx".into(),
            format!(
                r#"
import {{ isCapabilityAvailable, useCapabilities }} from "@/lib/capabilities";

export function NotesView() {{
  const ok = isCapabilityAvailable(useCapabilities(), "notes.read");
  return <div>{jsx}</div>;
}}
"#
            ),
        );
        let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
        assert!(
            inv.endpoint_is_guarded("web", "GET", "/api/notes", "notes.read"),
            "expected guarded for JSX: {jsx}"
        );
    }
}

#[test]
fn web_top_level_client_method_rejects_nested_destructuring_dynamic_key_and_module_alias() {
    let body_forms = [
        "const { client: { getWork } } = props; getWork();",
        r#"const { "getWork": fn } = client; fn();"#,
        r#"const { ["getWork"]: fn2 } = client; fn2();"#,
        "const { [name]: fn3 } = client; fn3();",
        "const { client: { [name]: fn4 } } = props; fn4();",
        "let getWork2: any; ({ getWork: getWork2 } = client); getWork2();",
        "client[`getWork`]();",
        "client[name]();",
        "const c = useClient(); c[name]();",
    ];
    for form in body_forms {
        let mut files = BTreeMap::new();
        files.insert(
            "app/apps/web/src/lib/api/http-client.ts".into(),
            r#"
export function createHttpClient() {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/guarded.tsx".into(),
            r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function Guarded() {
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  return ok ? <button onClick={() => client.getWork()} /> : null;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/bad.tsx".into(),
            format!(
                r#"
export function Bad(props: any, name: string) {{
  return <button onClick={{() => {{ {form} }}}} />;
}}
"#
            ),
        );
        let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
        assert!(
            !inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"),
            "expected unguarded for form: {form}"
        );
    }

    let mut param_files = BTreeMap::new();
    param_files.insert(
        "app/apps/web/src/lib/api/http-client.ts".into(),
        r#"
export function createHttpClient() {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
        .into(),
    );
    param_files.insert(
        "app/apps/web/src/components/guarded.tsx".into(),
        r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function Guarded() {
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  return ok ? <button onClick={() => client.getWork()} /> : null;
}
"#
        .into(),
    );
    param_files.insert(
        "app/apps/web/src/components/bad.tsx".into(),
        "export function Bad({ client: { getWork } }: any) { return <button onClick={() => getWork()} />; }".into(),
    );
    let inv = super::analyze_sources_guard_inventory(&param_files).expect("inv");
    assert!(!inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"));

    let mut mod_files = BTreeMap::new();
    mod_files.insert(
        "app/apps/web/src/lib/api/http-client.ts".into(),
        r#"
export function createHttpClient(origin: string) {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
        .into(),
    );
    mod_files.insert(
        "app/apps/web/src/components/guarded.tsx".into(),
        r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function Guarded() {
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  return ok ? <button onClick={() => client.getWork()} /> : null;
}
"#
        .into(),
    );
    mod_files.insert(
        "app/apps/web/src/lib/mod-call.ts".into(),
        r#"
import { createHttpClient as make } from "@/lib/api/http-client";
const http = make("http://desk");
http.getWork();
"#
        .into(),
    );
    let inv = super::analyze_sources_guard_inventory(&mod_files).expect("inv");
    assert!(!inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"));
}

#[test]
fn web_ast_blocks_multistatement_sequence_and_precedence_guard_leaks() {
    let bodies = [
        "useEffect(() => { ok && log(); client.getWork(); }, []); return <div />;",
        "if (flag) { !ok || noop(); client.getWork(); } return <div />;",
        "if (flag) { !ok ? a() : b(); client.getWork(); } return <div />;",
        "return (ok && noop(), <div>{client.getWork()}</div>);",
        "const run = () => { ok && noop(); client.getWork(); }; return <button onClick={run} />;",
        "return <div>{ok && a || client.getWork()}</div>;",
        "return <div>{ok && log(), client.getWork()}</div>;",
    ];
    for body in bodies {
        let mut files = BTreeMap::new();
        files.insert(
            "app/apps/web/src/lib/api/http-client.ts".into(),
            r#"
export function createHttpClient() {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/bad.tsx".into(),
            format!(
                r#"
import {{ isCapabilityAvailable, useCapabilities }} from "@/lib/capabilities";

export function Bad({{ flag, a, b, log, noop }}: any) {{
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  {body}
}}
"#
            ),
        );
        let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
        assert!(
            !inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"),
            "expected unguarded for body: {body}"
        );
    }
}

#[test]
fn web_ast_preserves_client_group_aliases_and_shadowed_namespaces() {
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/lib/api/http-client.ts".into(),
        r#"
export function createHttpClient() {
  const client: AppClient = {
    recall: {
      listMemories: () => fetch("/api/recall/memories", { method: "GET" }),
    },
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/guarded.tsx".into(),
        r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function Guarded() {
  const mem = isCapabilityAvailable(useCapabilities(), "recall.read");
  const work = isCapabilityAvailable(useCapabilities(), "work.read");
  return (
    <div>
      {mem && <button onClick={() => client.recall.listMemories()} />}
      {work && <button onClick={() => client.getWork()} />}
    </div>
  );
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/bad-alias.tsx".into(),
        r#"
export function BadGroupAlias() {
  const api = client.recall;
  return <button onClick={() => api.listMemories()} />;
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/bad-ns-shadow.tsx".into(),
        r#"
import * as ns from "@/lib/api/http-client";

export function BadShadowedNs() {
  const ns = useClient();
  return <button onClick={ns.getWork} />;
}
"#
        .into(),
    );
    let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
    assert!(!inv.endpoint_is_guarded("web", "GET", "/api/recall/memories", "recall.read"));
    assert!(!inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"));
}

#[test]
fn web_ast_catches_hoc_local_callback_param_destructuring_and_rest() {
    let bad_components = [
        "export const Bad = memo(({ client: { getWork } }: any) => <button onClick={() => getWork()} />);",
        "export const Bad = React.memo(({ client: { getWork } }: any) => <button onClick={() => getWork()} />);",
        "export const Bad = forwardRef(({ client: { getWork } }: any, _ref: any) => <button onClick={() => getWork()} />);",
        "export const Bad = memo(function Inner({ client: { getWork } }: any) { return <button onClick={() => getWork()} />; });",
        "export function Bad() { function inner({ client: { getWork } }: any) { getWork(); } return <button onClick={() => inner({ client })} />; }",
        "export function Bad({ items }: any) { return <div>{items.map(({ client: { getWork } }: any) => getWork())}</div>; }",
        "export function Bad() { const { ...rest } = client; return <button onClick={() => rest.getWork()} />; }",
    ];
    for comp in bad_components {
        let mut files = BTreeMap::new();
        files.insert(
            "app/apps/web/src/lib/api/http-client.ts".into(),
            r#"
export function createHttpClient() {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/guarded.tsx".into(),
            r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function Guarded() {
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  return ok ? <button onClick={() => client.getWork()} /> : null;
}
"#
            .into(),
        );
        files.insert("app/apps/web/src/components/bad.tsx".into(), comp.into());
        let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
        assert!(
            !inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"),
            "expected unguarded for component: {comp}"
        );
    }
}

#[test]
fn web_ast_catches_assignment_destructuring_groups_factory_aliases_and_casts() {
    let body_forms = [
        ("let fn: any; ({ [name]: fn } = client); fn();", ""),
        (
            "let fn: any; ({ client: { [name]: fn } } = props); fn();",
            "",
        ),
        (
            "const { providerAccounts } = client; providerAccounts.list();",
            "",
        ),
        ("client[groupName].list();", ""),
        (
            "const c = createHttpClient(\"http://desk\"); c[name]();",
            r#"import { createHttpClient } from "@/lib/api/http-client";"#,
        ),
        (
            "const c = getClient(); c[name]();",
            r#"import { useClient as getClient } from "@/lib/api";"#,
        ),
        (
            "const c = apiMod.useClient(); c[name]();",
            r#"import * as apiMod from "@/lib/api";"#,
        ),
        ("(client)[name]();", ""),
        ("(client as any)[name]();", ""),
        ("const c = useClient(); (c as any)[name]();", ""),
    ];
    for (body, imports) in body_forms {
        let mut files = BTreeMap::new();
        files.insert(
            "app/apps/web/src/lib/api/http-client.ts".into(),
            r#"
export function createHttpClient(origin: string) {
  const client: AppClient = {
    providerAccounts: {
      list: () => fetch("/api/providers/accounts", { method: "GET" }),
    },
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/guarded.tsx".into(),
            r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function Guarded() {
  const work = isCapabilityAvailable(useCapabilities(), "work.read");
  const prov = isCapabilityAvailable(useCapabilities(), "providers.read");
  return (
    <div>
      {work && <button onClick={() => client.getWork()} />}
      {prov && <button onClick={() => client.providerAccounts.list()} />}
    </div>
  );
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/bad.tsx".into(),
            format!(
                r#"
{imports}
export function Bad(props: any, name: string, groupName: string) {{
  return <button onClick={{() => {{ {body} }}}} />;
}}
"#
            ),
        );
        let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
        let is_group_only = body.contains("providerAccounts") || body.contains("groupName");
        if is_group_only {
            assert!(
                !inv.endpoint_is_guarded("web", "GET", "/api/providers/accounts", "providers.read"),
                "expected providers.read unguarded for: {body}"
            );
        } else {
            assert!(
                !inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"),
                "expected work.read unguarded for: {body}"
            );
        }
    }
}

#[test]
fn web_ast_catches_module_namespace_factory_and_wrapper_bypasses() {
    let mod_files_cases = [
        r#"
import * as apiMod from "@/lib/api/http-client";
const http = apiMod.createHttpClient("http://desk");
export const x = http;
"#,
        r#"
import * as apiMod from "@/lib/api/http-client";
const { notes } = apiMod.createHttpClient("http://desk");
notes.list();
"#,
        r#"
import * as raw from "./raw";
export function createWrapperClient() {
  return { run: () => raw.build() };
}
const defaultWrapperClient = createWrapperClient();
export function bad() { return defaultWrapperClient; }
"#,
        r#"
import { build } from "./raw";
const f = build;
export function createWrapperClient() {
  return { run: () => f() };
}
const defaultWrapperClient = createWrapperClient();
export function bad() { return defaultWrapperClient; }
"#,
        r#"
import { foreign } from "./raw";
export function createWrapperClient() {
  return { run: () => foreign.make() };
}
const defaultWrapperClient = createWrapperClient();
export function bad() { return defaultWrapperClient; }
"#,
        r#"
import { Foreign } from "./raw";
export function createWrapperClient() {
  return { run: () => new Foreign() };
}
const defaultWrapperClient = createWrapperClient();
export function bad() { return defaultWrapperClient; }
"#,
        r#"
import { importedClient } from "./raw";
export function createWrapperClient() {
  return { inner: importedClient };
}
const defaultWrapperClient = createWrapperClient();
export function bad() { return defaultWrapperClient; }
"#,
        r#"
import { createHttpClient } from "@/lib/api/http-client";
const f = (() => createHttpClient("http://desk"));
export function createWrapperClient() {
  return { run: () => f() };
}
const defaultWrapperClient = createWrapperClient();
export function bad() { return defaultWrapperClient; }
"#,
        r#"
import { createHttpClient } from "@/lib/api/http-client";
function makeRaw() { return createHttpClient("http://desk"); }
const box = { f: makeRaw };
export function createWrapperClient() {
  return { run: () => box.f() };
}
const defaultWrapperClient = createWrapperClient();
export function bad() { return defaultWrapperClient; }
"#,
    ];
    for src in mod_files_cases {
        let mut files = BTreeMap::new();
        files.insert(
            "app/apps/web/src/lib/api/http-client.ts".into(),
            r#"
export function createHttpClient(origin: string) {
  const client: AppClient = {
    notes: {
      list: () => fetch("/api/notes", { method: "GET" }),
    },
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
            .into(),
        );
        files.insert(
            "app/apps/web/src/components/guarded.tsx".into(),
            r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function Guarded() {
  const notes = isCapabilityAvailable(useCapabilities(), "notes.read");
  const work = isCapabilityAvailable(useCapabilities(), "work.read");
  return (
    <div>
      {notes && <button onClick={() => client.notes.list()} />}
      {work && <button onClick={() => client.getWork()} />}
    </div>
  );
}
"#
            .into(),
        );
        files.insert("app/apps/web/src/lib/wrapper-client.ts".into(), src.into());
        let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
        assert!(
            !inv.endpoint_is_guarded("web", "GET", "/api/notes", "notes.read"),
            "expected notes.read unguarded for:\n{src}"
        );
    }
}

#[test]
fn web_ast_disabled_button_guards_direct_client_method_handler() {
    let mut files = BTreeMap::new();
    files.insert(
        "app/apps/web/src/lib/api/http-client.ts".into(),
        r#"
export function createHttpClient() {
  const client: AppClient = {
    getWork: () => fetch("/api/work", { method: "GET" }),
  };
  return client;
}
"#
        .into(),
    );
    files.insert(
        "app/apps/web/src/components/work.tsx".into(),
        r#"
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";

export function WorkView() {
  const ok = isCapabilityAvailable(useCapabilities(), "work.read");
  return <button disabled={!ok} onClick={client.getWork} />;
}
"#
        .into(),
    );
    let inv = super::analyze_sources_guard_inventory(&files).expect("inv");
    assert!(inv.endpoint_is_guarded("web", "GET", "/api/work", "work.read"));
}
