use http::Method;

pub(crate) fn is_send_execute(method: &Method, path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    *method == Method::POST
        && matches!(
            parts.as_slice(),
            ["", "api", "connectors", id, "send-execute"] if !id.is_empty()
        )
}

pub(crate) fn phone_may_send(method: &Method, path: &str, scope: &str) -> bool {
    scope == "mobile:standard" && is_send_execute(method, path)
}

#[cfg(test)]
mod tests {
    use super::phone_may_send;
    use http::Method;

    #[test]
    fn only_the_send_of_one_approval_is_open_to_a_standard_phone() {
        let path = "/api/connectors/slack-1/send-execute";
        assert!(phone_may_send(&Method::POST, path, "mobile:standard"));
        for scope in ["mobile:readonly", "qa:node", "mobile", ""] {
            assert!(!phone_may_send(&Method::POST, path, scope), "{scope}");
        }
        for method in [Method::PUT, Method::DELETE, Method::PATCH] {
            assert!(
                !phone_may_send(&method, path, "mobile:standard"),
                "{method}"
            );
        }
        for path in [
            "/api/connectors/send-execute",
            "/api/connectors//send-execute",
            "/api/connectors/slack-1/send-execute/",
            "/api/connectors/slack-1/send-execute/x",
            "/api/connectors/slack-1/x/send-execute",
            "/api/connectors/slack-1/send-request",
            "/api/channels/connectors/slack-1/send-execute",
        ] {
            assert!(
                !phone_may_send(&Method::POST, path, "mobile:standard"),
                "{path}"
            );
        }
    }
}
