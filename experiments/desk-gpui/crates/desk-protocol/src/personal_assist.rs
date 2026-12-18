use crate::{DeskClient, DeskError, SessionGate, client::decode_json_response};
use reqwest::{Method, RequestBuilder, StatusCode};
use serde::Deserialize;
use serde_json::json;

mod drafts;

pub use drafts::{PersonalDraft, PersonalDraftError};

pub const EXAMPLE_LIMIT: usize = 10;
pub const EXAMPLE_CHARS: usize = 1000;

#[derive(Clone, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Identity {
    account_id: String,
    device_id: String,
}

impl Identity {
    fn valid(&self) -> bool {
        [&self.account_id, &self.device_id].iter().all(|id| {
            (1..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
        })
    }
}

#[derive(Clone)]
struct Binding {
    gate: SessionGate,
    cycle: u64,
}

impl Binding {
    fn capture(gate: &SessionGate) -> Self {
        Self {
            gate: gate.clone(),
            cycle: gate.connection_cycle(),
        }
    }

    fn check(&self, client: &DeskClient) -> Result<(), DeskError> {
        if self.gate.same_connection(client.gate())
            && !client.is_session_revoked()
            && self.cycle == client.gate().connection_cycle()
        {
            Ok(())
        } else {
            Err(DeskError::SessionRevoked)
        }
    }

    async fn request<T: serde::de::DeserializeOwned>(
        &self,
        client: &DeskClient,
        request: RequestBuilder,
    ) -> Result<T, DeskError> {
        self.check(client)?;
        let result = read(request).await;
        self.check(client)?;
        result
    }
}

#[derive(Clone)]
pub struct PersonalStyle {
    binding: Binding,
    identity: Identity,
    count: usize,
    example_ids: Option<Vec<String>>,
}

impl PersonalStyle {
    pub fn count(&self) -> usize {
        self.count
    }

    pub fn same_owner(&self, other: &Self) -> bool {
        self.identity == other.identity
    }

    pub fn same_examples(&self, other: &Self) -> bool {
        self.same_owner(other)
            && self.example_ids.is_some()
            && self.example_ids == other.example_ids
    }
}

fn comparable_ids(examples: &[Example]) -> Option<Vec<String>> {
    let mut ids: Vec<String> = examples
        .iter()
        .map(|item| item.example_id.clone())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    (ids.len() == examples.len() && ids.iter().all(|id| drafts::valid_request_id(id)))
        .then_some(ids)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Example {
    account_id: String,
    #[serde(default)]
    example_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Style {
    account_id: String,
    style_active: bool,
    examples: Vec<Example>,
}

impl Style {
    fn bind(self, identity: Identity, binding: Binding) -> Result<PersonalStyle, DeskError> {
        if !identity.valid()
            || self.account_id != identity.account_id
            || self.style_active == self.examples.is_empty()
            || self.examples.len() > EXAMPLE_LIMIT
            || self
                .examples
                .iter()
                .any(|item| item.account_id != identity.account_id)
        {
            return Err(DeskError::SessionRevoked);
        }
        Ok(PersonalStyle {
            binding,
            identity,
            count: self.examples.len(),
            example_ids: comparable_ids(&self.examples),
        })
    }
}

pub fn valid_example(text: &str) -> bool {
    (1..=EXAMPLE_CHARS).contains(&text.trim().chars().count())
        && !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
}

fn access_lost(status: StatusCode) -> bool {
    matches!(status.as_u16(), 401 | 403 | 503)
}

async fn read<T: serde::de::DeserializeOwned>(request: RequestBuilder) -> Result<T, DeskError> {
    let response = request
        .send()
        .await
        .map_err(|_| DeskError::Transport("personal assist".into()))?;
    if access_lost(response.status()) {
        return Err(DeskError::SessionRevoked);
    }
    decode_json_response(response)
        .await
        .map_err(|_| DeskError::Protocol("personal assist".into()))
}

impl DeskClient {
    async fn personal_context(&self, binding: &Binding) -> Result<Identity, DeskError> {
        let url = self.config().http_url("api/personal-assist/context")?;
        let identity: Identity = binding
            .request(self, self.authorized_request(Method::GET, url)?)
            .await?;
        if !identity.valid() || self.is_session_revoked() {
            return Err(DeskError::SessionRevoked);
        }
        Ok(identity)
    }

    async fn style_for(
        &self,
        identity: Identity,
        binding: Binding,
    ) -> Result<PersonalStyle, DeskError> {
        let mut url = self.config().http_url("api/personal-assist/style")?;
        url.query_pairs_mut()
            .append_pair("accountId", &identity.account_id);
        let response: Style = binding
            .request(self, self.authorized_request(Method::GET, url)?)
            .await?;
        if self.personal_context(&binding).await? != identity {
            return Err(DeskError::SessionRevoked);
        }
        response.bind(identity, binding)
    }

    pub async fn personal_style(&self) -> Result<PersonalStyle, DeskError> {
        let binding = Binding::capture(self.gate());
        self.style_for(self.personal_context(&binding).await?, binding)
            .await
    }

    pub async fn save_personal_example(
        &self,
        style: &PersonalStyle,
        text: &str,
    ) -> Result<PersonalStyle, DeskError> {
        #[derive(Deserialize)]
        struct Saved {
            example: Example,
        }
        if !valid_example(text) || style.count >= EXAMPLE_LIMIT {
            return Err(DeskError::InvalidConfig("personal example".into()));
        }
        let identity = self.personal_context(&style.binding).await?;
        if identity != style.identity {
            return Err(DeskError::SessionRevoked);
        }
        let url = self
            .config()
            .http_url("api/personal-assist/style/examples")?;
        let saved: Saved = style
            .binding
            .request(
                self,
                self.authorized_request(Method::POST, url)?
                    .json(&json!({"accountId":identity.account_id, "text":text.trim()})),
            )
            .await?;
        if saved.example.account_id != identity.account_id {
            return Err(DeskError::SessionRevoked);
        }
        self.style_for(identity, style.binding.clone()).await
    }

    pub async fn revoke_personal_style(
        &self,
        style: &PersonalStyle,
    ) -> Result<PersonalStyle, DeskError> {
        #[derive(Deserialize)]
        struct Revoked {
            revoked: bool,
        }
        let identity = self.personal_context(&style.binding).await?;
        if identity != style.identity {
            return Err(DeskError::SessionRevoked);
        }
        let url = self.config().http_url("api/personal-assist/style/revoke")?;
        let result: Revoked = style
            .binding
            .request(
                self,
                self.authorized_request(Method::POST, url)?
                    .json(&json!({"accountId":identity.account_id})),
            )
            .await?;
        if self.personal_context(&style.binding).await? != identity {
            return Err(DeskError::SessionRevoked);
        }
        if !result.revoked {
            return Err(DeskError::Protocol("personal style revoke".into()));
        }
        Ok(PersonalStyle {
            identity,
            count: 0,
            example_ids: Some(Vec::new()),
            binding: style.binding.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bound_examples_are_accepted() {
        for (owner, item, device, ok) in [
            ("a", "a", "d", true),
            ("a", "b", "d", false),
            ("b", "a", "d", false),
            ("a", "a", "", false),
        ] {
            let style = Style {
                account_id: owner.into(),
                style_active: true,
                examples: vec![Example {
                    account_id: item.into(),
                    example_id: "e".into(),
                }],
            };
            assert_eq!(
                style
                    .bind(
                        Identity {
                            account_id: "a".into(),
                            device_id: device.into()
                        },
                        Binding::capture(&SessionGate::open())
                    )
                    .is_ok(),
                ok
            );
        }
    }

    fn bound(device: &str, examples: serde_json::Value) -> PersonalStyle {
        let active = examples.as_array().is_some_and(|items| !items.is_empty());
        let reply = json!({"accountId":"a", "styleActive":active, "examples":examples});
        let style: Style = serde_json::from_value(reply).unwrap();
        let identity = Identity {
            account_id: "a".into(),
            device_id: device.into(),
        };
        style
            .bind(identity, Binding::capture(&SessionGate::open()))
            .unwrap()
    }

    fn with_ids(device: &str, ids: &[&str]) -> PersonalStyle {
        let examples: Vec<_> = ids
            .iter()
            .map(|id| json!({"accountId":"a", "exampleId":id}))
            .collect();
        bound(device, json!(examples))
    }

    #[test]
    fn examples_match_by_owner_and_id_set_regardless_of_order() {
        let known = with_ids("d", &["e1", "e2"]);
        assert!(known.same_examples(&with_ids("d", &["e2", "e1"])));
        assert!(!known.same_examples(&with_ids("d", &["e1", "e3"])));
        assert!(!known.same_examples(&with_ids("d", &["e1"])));
        assert!(!known.same_examples(&with_ids("other", &["e1", "e2"])));
        assert!(with_ids("d", &[]).same_examples(&with_ids("d", &[])));
    }

    #[test]
    fn unusable_example_ids_are_accepted_but_never_match() {
        for examples in [
            json!([{"accountId":"a"}, {"accountId":"a"}]),
            json!([{"accountId":"a","exampleId":"e1"}, {"accountId":"a"}]),
            json!([{"accountId":"a","exampleId":"e1"}, {"accountId":"a","exampleId":"e1"}]),
            json!([{"accountId":"a","exampleId":"e1"}, {"accountId":"a","exampleId":"e 2"}]),
        ] {
            let style = bound("d", examples);
            assert_eq!(style.count(), 2);
            assert!(!style.same_examples(&style.clone()));
            assert!(!style.same_examples(&with_ids("d", &["e1", "e2"])));
            assert!(!with_ids("d", &["e1", "e2"]).same_examples(&style));
        }
    }

    #[tokio::test]
    async fn reconnect_before_poll_rejects_both_mutations_without_sending() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client =
            DeskClient::new(crate::DeskConfig::new(url, "test-personal-style").unwrap()).unwrap();
        let style = PersonalStyle {
            binding: Binding::capture(client.gate()),
            identity: Identity {
                account_id: "a".into(),
                device_id: "d".into(),
            },
            count: 1,
            example_ids: Some(vec!["e".into()]),
        };
        let save = client.save_personal_example(&style, "예문");
        let revoke = client.revoke_personal_style(&style);
        client.gate().advance_connection_cycle();
        tokio::select! {
            result = async { tokio::join!(save, revoke) } => {
                assert!(matches!(result.0, Err(DeskError::SessionRevoked)));
                assert!(matches!(result.1, Err(DeskError::SessionRevoked)));
            }
            _ = listener.accept() => panic!("stale connection issued a request"),
        }
    }

    #[test]
    fn validates_characters_before_sending() {
        assert!(valid_example(&"가".repeat(1000)));
        assert!(!valid_example(&"가".repeat(1001)));
        assert!(!valid_example("  \t "));
        assert!(!valid_example("가\0"));
    }

    #[tokio::test]
    async fn save_and_revoke_use_current_device_and_only_explicit_text() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client =
            DeskClient::new(crate::DeskConfig::new(url, "test-personal-style").unwrap()).unwrap();
        let server = tokio::spawn(async move {
            let context = json!({"accountId":"a", "deviceId":"d"});
            let list = "style?accountId=a";
            let none = serde_json::Value::Null;
            for (path, expected, reply) in [
                ("context", none.clone(), context.clone()),
                (
                    list,
                    none.clone(),
                    json!({"accountId":"a","styleActive":false,"examples":[]}),
                ),
                ("context", none.clone(), context.clone()),
                (
                    "context",
                    none.clone(),
                    json!({"accountId":"a","deviceId":"other"}),
                ),
                ("context", none.clone(), context.clone()),
                (
                    "style/examples",
                    json!({"accountId":"a","text":"예문"}),
                    json!({"example":{"accountId":"a"}}),
                ),
                (
                    list,
                    none.clone(),
                    json!({"accountId":"a","styleActive":true,"examples":[{"accountId":"a"}]}),
                ),
                ("context", none.clone(), context.clone()),
                ("context", none.clone(), context.clone()),
                (
                    "style/revoke",
                    json!({"accountId":"a"}),
                    json!({"revoked":true,"deletedCount":1}),
                ),
                ("context", none.clone(), context.clone()),
                ("context", none.clone(), context),
                (
                    list,
                    none.clone(),
                    json!({"accountId":"a","styleActive":false,"examples":[]}),
                ),
                ("context", none, json!({"accountId":"b","deviceId":"d"})),
            ] {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                let method = if expected.is_null() { "GET" } else { "POST" };
                assert!(line.starts_with(&format!("{method} /api/personal-assist/{path} ")));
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
                if expected.is_null() {
                    assert_eq!(len, 0);
                } else {
                    let mut body = vec![0; len];
                    stream.read_exact(&mut body).await.unwrap();
                    assert_eq!(
                        serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                        expected
                    );
                }
                let payload = reply.to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                stream
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            }
        });
        let style = client.personal_style().await.unwrap();
        assert_eq!(style.count(), 0);
        assert!(matches!(
            client.save_personal_example(&style, "이전 입력").await,
            Err(DeskError::SessionRevoked)
        ));
        let saved = client
            .save_personal_example(&style, " 예문 ")
            .await
            .unwrap();
        assert_eq!(saved.count(), 1);
        assert_eq!(
            client.revoke_personal_style(&saved).await.unwrap().count(),
            0
        );
        assert!(matches!(
            client.personal_style().await,
            Err(DeskError::SessionRevoked)
        ));
        server.await.unwrap();
    }
}
