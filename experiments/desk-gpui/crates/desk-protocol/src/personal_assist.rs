use crate::{DeskClient, DeskError, client::decode_json_response};
use reqwest::{Method, RequestBuilder};
use serde::Deserialize;
use serde_json::json;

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
pub struct PersonalStyle {
    identity: Identity,
    count: usize,
}

impl PersonalStyle {
    pub fn count(&self) -> usize {
        self.count
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Example {
    account_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Style {
    account_id: String,
    style_active: bool,
    examples: Vec<Example>,
}

impl Style {
    fn bind(self, identity: Identity) -> Result<PersonalStyle, DeskError> {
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
            identity,
            count: self.examples.len(),
        })
    }
}

pub fn valid_example(text: &str) -> bool {
    (1..=EXAMPLE_CHARS).contains(&text.trim().chars().count())
        && !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
}

async fn read<T: serde::de::DeserializeOwned>(request: RequestBuilder) -> Result<T, DeskError> {
    let response = request
        .send()
        .await
        .map_err(|_| DeskError::Transport("personal assist".into()))?;
    decode_json_response(response)
        .await
        .map_err(|_| DeskError::Protocol("personal assist".into()))
}

impl DeskClient {
    async fn personal_context(&self) -> Result<Identity, DeskError> {
        let url = self.config().http_url("api/personal-assist/context")?;
        let cycle = self.gate().connection_cycle();
        let identity: Identity = read(self.authorized_request(Method::GET, url)?)
            .await
            .map_err(|_| DeskError::SessionRevoked)?;
        if cycle != self.gate().connection_cycle() {
            return Err(DeskError::SessionRevoked);
        }
        if !identity.valid() || self.is_session_revoked() {
            return Err(DeskError::SessionRevoked);
        }
        Ok(identity)
    }

    async fn style_for(&self, identity: Identity) -> Result<PersonalStyle, DeskError> {
        let mut url = self.config().http_url("api/personal-assist/style")?;
        url.query_pairs_mut()
            .append_pair("accountId", &identity.account_id);
        let response: Style = read(self.authorized_request(Method::GET, url)?).await?;
        response.bind(identity)
    }

    pub async fn personal_style(&self) -> Result<PersonalStyle, DeskError> {
        self.style_for(self.personal_context().await?).await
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
        let identity = self.personal_context().await?;
        if identity != style.identity {
            return Err(DeskError::SessionRevoked);
        }
        let url = self
            .config()
            .http_url("api/personal-assist/style/examples")?;
        let saved: Saved = read(
            self.authorized_request(Method::POST, url)?
                .json(&json!({"accountId":identity.account_id, "text":text.trim()})),
        )
        .await?;
        if saved.example.account_id != identity.account_id {
            return Err(DeskError::SessionRevoked);
        }
        self.style_for(identity).await
    }

    pub async fn revoke_personal_style(
        &self,
        style: &PersonalStyle,
    ) -> Result<PersonalStyle, DeskError> {
        #[derive(Deserialize)]
        struct Revoked {
            revoked: bool,
        }
        let identity = self.personal_context().await?;
        if identity != style.identity {
            return Err(DeskError::SessionRevoked);
        }
        let url = self.config().http_url("api/personal-assist/style/revoke")?;
        let result: Revoked = read(
            self.authorized_request(Method::POST, url)?
                .json(&json!({"accountId":identity.account_id})),
        )
        .await?;
        if !result.revoked {
            return Err(DeskError::Protocol("personal style revoke".into()));
        }
        Ok(PersonalStyle { identity, count: 0 })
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
                }],
            };
            assert_eq!(
                style
                    .bind(Identity {
                        account_id: "a".into(),
                        device_id: device.into()
                    })
                    .is_ok(),
                ok
            );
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
                ("context", none, context),
                (
                    "style/revoke",
                    json!({"accountId":"a"}),
                    json!({"revoked":true,"deletedCount":1}),
                ),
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
        server.await.unwrap();
    }
}
