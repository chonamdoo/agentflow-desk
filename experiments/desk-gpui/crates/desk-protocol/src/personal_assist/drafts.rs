use super::{Binding, Identity, PersonalStyle, Style, access_lost, valid_example};
use crate::{DeskClient, DeskError};
use reqwest::{Method, RequestBuilder};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const MODEL_REQUEST_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PersonalDraftError {
    AccessLost,
    Cancelled,
    Rejected,
    Refused(String),
    InvalidReply,
    Unconfirmed,
}

impl From<DeskError> for PersonalDraftError {
    fn from(error: DeskError) -> Self {
        match error {
            DeskError::SessionRevoked => Self::AccessLost,
            _ => Self::Unconfirmed,
        }
    }
}

#[derive(Clone)]
pub struct PersonalDraft {
    binding: Binding,
    identity: Identity,
    request_id: String,
    body: String,
}

impl PersonalDraft {
    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub fn body(&self) -> &str {
        &self.body
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreatedReply {
    request_id: String,
    draft: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StyledReply {
    request_id: String,
    styled_draft: String,
}

pub(super) fn valid_request_id(id: &str) -> bool {
    !matches!(id, "." | "..")
        && (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

fn failure(status: u16, bytes: &[u8]) -> PersonalDraftError {
    let code = serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|body| body["error"]["code"].as_str().map(str::to_owned));
    match code {
        Some(code) if code.starts_with("draft_") || code.starts_with("style_facts_") => {
            PersonalDraftError::Refused(code)
        }
        _ if matches!(status, 400 | 422) => PersonalDraftError::Rejected,
        Some(code) if code.starts_with("style_") => PersonalDraftError::Refused(code),
        _ => PersonalDraftError::Unconfirmed,
    }
}

async fn send<T: DeserializeOwned>(
    client: &DeskClient,
    binding: &Binding,
    request: RequestBuilder,
) -> Result<T, PersonalDraftError> {
    binding.check(client)?;
    let result = async {
        let response = request
            .send()
            .await
            .map_err(|_| PersonalDraftError::Unconfirmed)?;
        let status = response.status();
        if access_lost(status) {
            return Err(PersonalDraftError::AccessLost);
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|_| PersonalDraftError::Unconfirmed)?;
        if !status.is_success() {
            return Err(failure(status.as_u16(), &bytes));
        }
        serde_json::from_slice(&bytes).map_err(|_| PersonalDraftError::InvalidReply)
    }
    .await;
    binding.check(client)?;
    result
}

impl DeskClient {
    async fn verify_draft_owner(
        &self,
        binding: &Binding,
        identity: &Identity,
    ) -> Result<(), PersonalDraftError> {
        let url = self.config().http_url("api/personal-assist/context")?;
        let current: Identity =
            send(self, binding, self.authorized_request(Method::GET, url)?).await?;
        if current == *identity {
            Ok(())
        } else {
            Err(PersonalDraftError::AccessLost)
        }
    }

    async fn settle_draft_result<T>(
        &self,
        binding: &Binding,
        identity: &Identity,
        result: Result<T, PersonalDraftError>,
    ) -> Result<T, PersonalDraftError> {
        if matches!(result, Err(PersonalDraftError::AccessLost)) {
            return result;
        }
        match self.verify_draft_owner(binding, identity).await {
            Err(PersonalDraftError::AccessLost) => Err(PersonalDraftError::AccessLost),
            Err(uncertain) => result.and(Err(uncertain)),
            Ok(()) => result,
        }
    }

    async fn draft_examples(
        &self,
        binding: &Binding,
        identity: &Identity,
    ) -> Result<Vec<String>, PersonalDraftError> {
        let mut url = self.config().http_url("api/personal-assist/style")?;
        url.query_pairs_mut()
            .append_pair("accountId", &identity.account_id);
        let style: Style = send(self, binding, self.authorized_request(Method::GET, url)?).await?;
        let mut ids: Vec<String> = style
            .examples
            .iter()
            .map(|item| item.example_id.clone())
            .collect();
        style.bind(identity.clone(), binding.clone())?;
        if !ids.iter().all(|id| valid_request_id(id)) {
            return Err(PersonalDraftError::InvalidReply);
        }
        ids.sort_unstable();
        Ok(ids)
    }

    pub async fn create_personal_draft(
        &self,
        style: &PersonalStyle,
        client_request_id: &str,
        input: &str,
    ) -> Result<PersonalDraft, PersonalDraftError> {
        if !valid_example(input) {
            return Err(PersonalDraftError::Rejected);
        }
        self.verify_draft_owner(&style.binding, &style.identity)
            .await?;
        let url = self.config().http_url("api/personal-assist/drafts")?;
        let reply: Result<CreatedReply, _> = send(
            self,
            &style.binding,
            self.authorized_request(Method::POST, url)?
                .timeout(MODEL_REQUEST_TIMEOUT)
                .json(&json!({"clientRequestId":client_request_id, "input":input})),
        )
        .await;
        let reply = self
            .settle_draft_result(&style.binding, &style.identity, reply)
            .await?;
        if !valid_request_id(&reply.request_id) || reply.draft.trim().is_empty() {
            return Err(PersonalDraftError::InvalidReply);
        }
        Ok(PersonalDraft {
            binding: style.binding.clone(),
            identity: style.identity.clone(),
            request_id: reply.request_id,
            body: reply.draft,
        })
    }

    pub async fn apply_personal_style(
        &self,
        draft: &PersonalDraft,
        cancelled: &AtomicBool,
    ) -> Result<String, PersonalDraftError> {
        let before = self.draft_examples(&draft.binding, &draft.identity).await?;
        self.verify_draft_owner(&draft.binding, &draft.identity)
            .await?;
        let url = self.config().http_url(&format!(
            "api/personal-assist/drafts/{}/apply-style",
            draft.request_id
        ))?;
        let request = self
            .authorized_request(Method::POST, url)?
            .timeout(MODEL_REQUEST_TIMEOUT)
            .json(&json!({}));
        if cancelled.load(Ordering::SeqCst) {
            return Err(PersonalDraftError::Cancelled);
        }
        let reply: Result<StyledReply, _> = send(self, &draft.binding, request).await;
        let result = match reply {
            Err(error) => Err(error),
            Ok(reply)
                if reply.request_id != draft.request_id
                    || reply.styled_draft.trim().is_empty()
                    || reply.styled_draft == draft.body =>
            {
                Err(PersonalDraftError::InvalidReply)
            }
            Ok(reply) => match self.draft_examples(&draft.binding, &draft.identity).await {
                Ok(after) if after == before => Ok(reply.styled_draft),
                Ok(_) => Err(PersonalDraftError::Refused("style_changed".into())),
                Err(PersonalDraftError::AccessLost) => Err(PersonalDraftError::AccessLost),
                Err(_) => Err(PersonalDraftError::Unconfirmed),
            },
        };
        self.settle_draft_result(&draft.binding, &draft.identity, result)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    type Step = (&'static str, Value, u16, Value);

    async fn serve(steps: Vec<Step>) -> (DeskClient, tokio::task::JoinHandle<()>) {
        serve_with(steps, |_, _| ()).await
    }

    async fn serve_with(
        steps: Vec<Step>,
        before_reply: impl Fn(usize, &crate::SessionGate) + Send + 'static,
    ) -> (DeskClient, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client =
            DeskClient::new(crate::DeskConfig::new(url, "test-personal-draft").unwrap()).unwrap();
        let gate = client.gate().clone();
        let server = tokio::spawn(async move {
            for (index, (path, expected, status, reply)) in steps.into_iter().enumerate() {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let method = if expected.is_null() { "GET" } else { "POST" };
                assert!(
                    line.starts_with(&format!("{method} /api/personal-assist/{path} ")),
                    "{line}"
                );
                let mut len = 0;
                loop {
                    line.clear();
                    assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse::<usize>().unwrap();
                    }
                }
                if !expected.is_null() {
                    let mut body = vec![0; len];
                    stream.read_exact(&mut body).await.unwrap();
                    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), expected);
                }
                before_reply(index, &gate);
                let payload = reply.to_string();
                let declared = payload.len() + if reply.is_null() { 64 } else { 0 };
                let response = format!(
                    "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {declared}\r\nConnection: close\r\n\r\n{payload}"
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
        });
        (client, server)
    }

    fn identity() -> Identity {
        Identity {
            account_id: "a".into(),
            device_id: "d".into(),
        }
    }

    fn draft(client: &DeskClient) -> PersonalDraft {
        PersonalDraft {
            binding: Binding::capture(client.gate()),
            identity: identity(),
            request_id: "r:1".into(),
            body: "감사합니다".into(),
        }
    }

    fn context(device: &str) -> Step {
        (
            "context",
            Value::Null,
            200,
            json!({"accountId":"a","deviceId":device}),
        )
    }

    fn examples(id: &str) -> Step {
        (
            "style?accountId=a",
            Value::Null,
            200,
            json!({"accountId":"a","styleActive":true,"examples":[{"accountId":"a","exampleId":id}]}),
        )
    }

    fn apply(status: u16, reply: Value) -> Step {
        ("drafts/r:1/apply-style", json!({}), status, reply)
    }

    fn styled() -> Step {
        apply(200, json!({"requestId":"r:1","styledDraft":"고맙습니다"}))
    }

    #[tokio::test]
    async fn creation_sends_only_the_request_key_and_input() {
        let (client, server) = serve(vec![
            context("d"),
            (
                "drafts",
                json!({"clientRequestId":"key","input":"감사 인사"}),
                200,
                json!({"requestId":"r:1","draft":"감사합니다"}),
            ),
            context("d"),
        ])
        .await;
        let style = PersonalStyle {
            binding: Binding::capture(client.gate()),
            identity: identity(),
            count: 0,
            example_ids: Some(Vec::new()),
        };
        assert_eq!(
            client
                .create_personal_draft(&style, "key", "  ")
                .await
                .err(),
            Some(PersonalDraftError::Rejected)
        );
        let created = client
            .create_personal_draft(&style, "key", "감사 인사")
            .await
            .unwrap();
        assert_eq!(
            (created.request_id(), created.body()),
            ("r:1", "감사합니다")
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn apply_accepts_only_an_unchanged_owner_and_example_set() {
        for (steps, expected) in [
            (
                vec![
                    examples("e1"),
                    context("d"),
                    styled(),
                    examples("e1"),
                    context("d"),
                ],
                Ok("고맙습니다".to_owned()),
            ),
            (
                vec![
                    examples("e1"),
                    context("d"),
                    styled(),
                    examples("e2"),
                    context("d"),
                ],
                Err(PersonalDraftError::Refused("style_changed".into())),
            ),
            (
                vec![
                    examples("e1"),
                    context("d"),
                    styled(),
                    examples("e1"),
                    context("other"),
                ],
                Err(PersonalDraftError::AccessLost),
            ),
            (
                vec![examples("e1"), context("other")],
                Err(PersonalDraftError::AccessLost),
            ),
            (
                vec![
                    examples("e1"),
                    context("d"),
                    apply(422, json!({"error":{"code":"style_facts_unverified"}})),
                    context("d"),
                ],
                Err(PersonalDraftError::Refused("style_facts_unverified".into())),
            ),
            (
                vec![
                    examples("e1"),
                    context("d"),
                    apply(200, json!({"requestId":"other","styledDraft":"고맙습니다"})),
                    context("d"),
                ],
                Err(PersonalDraftError::InvalidReply),
            ),
        ] {
            let (client, server) = serve(steps).await;
            assert_eq!(apply_once(&client).await, expected);
            server.await.unwrap();
        }
    }

    async fn apply_once(client: &DeskClient) -> Result<String, PersonalDraftError> {
        client
            .apply_personal_style(&draft(client), &AtomicBool::new(false))
            .await
    }

    #[tokio::test]
    async fn cancellation_while_checking_access_never_posts() {
        for cancel_at in [0, 1] {
            let cancelled = std::sync::Arc::new(AtomicBool::new(false));
            let flag = cancelled.clone();
            let (client, server) =
                serve_with(vec![examples("e1"), context("d")], move |index, _| {
                    if index == cancel_at {
                        flag.store(true, Ordering::SeqCst);
                    }
                })
                .await;
            assert_eq!(
                client
                    .apply_personal_style(&draft(&client), &cancelled)
                    .await,
                Err(PersonalDraftError::Cancelled)
            );
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn revoke_while_checking_access_never_posts() {
        let (client, server) = serve_with(vec![examples("e1"), context("d")], |index, gate| {
            if index == 1 {
                gate.revoke();
            }
        })
        .await;
        assert_eq!(
            apply_once(&client).await,
            Err(PersonalDraftError::AccessLost)
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn terminal_refusals_survive_an_uncertain_ownership_check() {
        let refusal = || apply(422, json!({"error":{"code":"style_facts_unverified"}}));
        let unreadable = || ("context", Value::Null, 200, Value::Null);
        for (last, reply, expected) in [
            (
                unreadable(),
                refusal(),
                PersonalDraftError::Refused("style_facts_unverified".into()),
            ),
            (
                ("context", Value::Null, 500, json!({})),
                refusal(),
                PersonalDraftError::Refused("style_facts_unverified".into()),
            ),
            (context("other"), refusal(), PersonalDraftError::AccessLost),
            (
                ("context", Value::Null, 403, Value::Null),
                refusal(),
                PersonalDraftError::AccessLost,
            ),
        ] {
            let (client, server) = serve(vec![examples("e1"), context("d"), reply, last]).await;
            assert_eq!(apply_once(&client).await, Err(expected));
            server.await.unwrap();
        }

        let (client, server) = serve(vec![
            examples("e1"),
            context("d"),
            styled(),
            examples("e1"),
            unreadable(),
        ])
        .await;
        assert_eq!(
            apply_once(&client).await,
            Err(PersonalDraftError::Unconfirmed)
        );
        server.await.unwrap();

        let (client, server) = serve(vec![
            context("d"),
            (
                "drafts",
                json!({"clientRequestId":"key","input":"감사 인사"}),
                422,
                json!({"error":{"code":"draft_failed"}}),
            ),
            unreadable(),
        ])
        .await;
        let style = PersonalStyle {
            binding: Binding::capture(client.gate()),
            identity: identity(),
            count: 0,
            example_ids: Some(Vec::new()),
        };
        assert_eq!(
            client
                .create_personal_draft(&style, "key", "감사 인사")
                .await
                .err(),
            Some(PersonalDraftError::Refused("draft_failed".into()))
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn explicit_access_loss_wins_over_a_truncated_body() {
        for status in [401, 403, 503] {
            for steps in [
                vec![("style?accountId=a", Value::Null, status, Value::Null)],
                vec![examples("e1"), context("d"), apply(status, Value::Null)],
            ] {
                let (client, server) = serve(steps).await;
                assert_eq!(
                    apply_once(&client).await,
                    Err(PersonalDraftError::AccessLost)
                );
                server.await.unwrap();
            }
            let (client, server) = serve(vec![("context", Value::Null, status, Value::Null)]).await;
            assert!(matches!(
                client.personal_style().await,
                Err(DeskError::SessionRevoked)
            ));
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn reconnect_prevents_a_stale_draft_from_sending() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client =
            DeskClient::new(crate::DeskConfig::new(url, "test-personal-draft").unwrap()).unwrap();
        let stale = draft(&client);
        client.gate().advance_connection_cycle();
        let cancelled = AtomicBool::new(false);
        tokio::select! {
            result = client.apply_personal_style(&stale, &cancelled) => {
                assert_eq!(result, Err(PersonalDraftError::AccessLost));
            }
            _ = listener.accept() => panic!("stale draft issued a request"),
        }
    }

    #[test]
    fn failures_separate_rejection_refusal_and_unknown_results() {
        let body = |code: &str| json!({"error":{"code":code}}).to_string();
        assert_eq!(
            failure(400, body("secret_detected").as_bytes()),
            PersonalDraftError::Rejected
        );
        assert_eq!(
            failure(422, body("style_example_too_long").as_bytes()),
            PersonalDraftError::Rejected
        );
        assert_eq!(
            failure(409, body("style_pending").as_bytes()),
            PersonalDraftError::Refused("style_pending".into())
        );
        assert_eq!(failure(500, b"broken"), PersonalDraftError::Unconfirmed);
    }
}
