use std::collections::BTreeMap;
use std::path::Path;

use futures_util::{SinkExt, StreamExt};
use rusqlite::{Connection, OpenFlags, types::Value as SqlValue};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::{Duration, Instant, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use crate::sandbox::{SANDBOX_TOKEN, validate_loopback_url};
use crate::schema::{DbAssert, is_valid_sql_ident};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    Assertion(String),
    Harness(String),
}

impl CheckError {
    pub fn into_message(self) -> String {
        match self {
            Self::Assertion(msg) | Self::Harness(msg) => msg,
        }
    }
}

pub struct WsClientPool {
    clients: BTreeMap<String, mpsc::UnboundedReceiver<Value>>,
    tasks: BTreeMap<String, tokio::task::JoinHandle<()>>,
}

async fn connect_one(
    port: u16,
    name: &str,
    from_seq: Option<i64>,
) -> Result<(mpsc::UnboundedReceiver<Value>, tokio::task::JoinHandle<()>), String> {
    let url = format!("ws://127.0.0.1:{port}/ws");
    validate_loopback_url(&url).map_err(|e| format!("ws url: {e:?}"))?;
    let auth = format!("Bearer {SANDBOX_TOKEN}");
    let mut req = url
        .as_str()
        .into_client_request()
        .map_err(|e| e.to_string())?;
    req.headers_mut()
        .insert("authorization", auth.parse().map_err(|_| "bad auth")?);
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .map_err(|e| format!("ws {name}: {e}"))?;
    let hello = timeout(Duration::from_secs(3), ws.next())
        .await
        .map_err(|_| format!("ws hello timeout {name}"))?
        .ok_or_else(|| format!("ws closed {name}"))?
        .map_err(|e| format!("ws hello err {name}: {e}"))?;
    let val: Value = serde_json::from_str(hello.to_text().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if val["type"] != "hello" {
        return Err(format!("expected ws hello for {name}, got {val}"));
    }
    if let Some(seq) = from_seq {
        let sub = json!({ "type": "subscribe", "fromSeq": seq }).to_string();
        ws.send(Message::Text(sub.into()))
            .await
            .map_err(|e| format!("ws subscribe {name}: {e}"))?;
    }
    let (tx, rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        while let Some(Ok(frame)) = ws.next().await {
            let Ok(t) = frame.to_text() else { continue };
            let Ok(v) = serde_json::from_str::<Value>(t) else {
                continue;
            };
            if v["type"] == "events"
                && let Some(arr) = v["events"].as_array()
            {
                for ev in arr {
                    let _ = tx.send(ev.clone());
                }
            } else {
                let _ = tx.send(v);
            }
        }
    });
    Ok((rx, task))
}

impl WsClientPool {
    pub async fn connect_all(port: u16, names: &[String]) -> Result<Self, String> {
        let (mut clients, mut tasks) = (BTreeMap::new(), BTreeMap::new());
        for name in names {
            let (rx, task) = connect_one(port, name, None).await?;
            clients.insert(name.clone(), rx);
            tasks.insert(name.clone(), task);
        }
        Ok(Self { clients, tasks })
    }

    pub fn disconnect(&mut self, client: &str) {
        self.clients.remove(client);
        if let Some(t) = self.tasks.remove(client) {
            t.abort();
        }
    }

    pub async fn reconnect(
        &mut self,
        port: u16,
        client: &str,
        from_seq: Option<i64>,
    ) -> Result<(), String> {
        self.disconnect(client);
        let (rx, task) = connect_one(port, client, from_seq).await?;
        self.clients.insert(client.to_string(), rx);
        self.tasks.insert(client.to_string(), task);
        Ok(())
    }

    pub async fn reconnect_all(&mut self, port: u16) -> Result<(), String> {
        let names: Vec<String> = self.clients.keys().cloned().collect();
        for name in names {
            self.reconnect(port, &name, None).await?;
        }
        Ok(())
    }

    pub fn drain(&mut self) {
        for rx in self.clients.values_mut() {
            while rx.try_recv().is_ok() {}
        }
    }

    pub async fn wait_for_event(
        &mut self,
        client: &str,
        event: &str,
        ms: u64,
        payload_eq: &BTreeMap<String, Value>,
    ) -> Result<Value, String> {
        self.wait_for_event_classified(client, event, ms, payload_eq)
            .await
            .map_err(CheckError::into_message)
    }

    pub async fn wait_for_event_classified(
        &mut self,
        client: &str,
        event: &str,
        ms: u64,
        payload_eq: &BTreeMap<String, Value>,
    ) -> Result<Value, CheckError> {
        let rx = self
            .clients
            .get_mut(client)
            .ok_or_else(|| CheckError::Harness(format!("ws '{client}' missing")))?;
        let deadline = Instant::now() + Duration::from_millis(ms);
        loop {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(CheckError::Assertion(format!(
                    "ws '{client}' timeout '{event}' ({ms}ms)"
                )));
            }
            match timeout(rem, rx.recv()).await {
                Ok(Some(ev)) if ev["type"].as_str() == Some(event) => {
                    let ok = payload_eq.iter().all(|(k, want)| {
                        let root = if ev["payload"].is_null() {
                            &ev
                        } else {
                            &ev["payload"]
                        };
                        let got = if k.starts_with('/') {
                            root.pointer(k)
                        } else {
                            root.get(k)
                        };
                        got == Some(want)
                    });
                    if ok {
                        return Ok(ev);
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => return Err(CheckError::Harness(format!("ws '{client}' closed"))),
                Err(_) => {
                    return Err(CheckError::Assertion(format!(
                        "ws '{client}' timeout '{event}'"
                    )));
                }
            }
        }
    }
}

impl Drop for WsClientPool {
    fn drop(&mut self) {
        for t in self.tasks.values() {
            t.abort();
        }
    }
}

pub fn check_db_assert(db_path: &Path, assert: &DbAssert) -> Result<u64, String> {
    check_db_assert_classified(db_path, assert).map_err(CheckError::into_message)
}

pub fn check_db_assert_classified(db_path: &Path, assert: &DbAssert) -> Result<u64, CheckError> {
    if !is_valid_sql_ident(&assert.table) {
        return Err(CheckError::Harness(format!(
            "invalid table '{}'",
            assert.table
        )));
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(db_path, flags)
        .map_err(|e| CheckError::Harness(format!("open db: {e}")))?;
    let mut sql = format!("SELECT COUNT(*) FROM \"{}\"", assert.table);
    let mut params: Vec<SqlValue> = Vec::new();
    if !assert.where_eq.is_empty() {
        sql.push_str(" WHERE ");
        for (idx, (col, val)) in assert.where_eq.iter().enumerate() {
            if !is_valid_sql_ident(col) {
                return Err(CheckError::Harness(format!("invalid column '{col}'")));
            }
            if idx > 0 {
                sql.push_str(" AND ");
            }
            let sv = match val {
                Value::Null => {
                    sql.push_str(&format!("\"{col}\" IS NULL"));
                    continue;
                }
                Value::Bool(b) => SqlValue::Integer(i64::from(*b)),
                Value::Number(n) => n
                    .as_i64()
                    .map(SqlValue::Integer)
                    .or_else(|| n.as_f64().map(SqlValue::Real))
                    .ok_or_else(|| CheckError::Harness("bad num".into()))?,
                Value::String(s) => SqlValue::Text(s.clone()),
                _ => {
                    return Err(CheckError::Harness(format!(
                        "unsupported dbAssert value: {val}"
                    )));
                }
            };
            params.push(sv);
            sql.push_str(&format!("\"{col}\" = ?{}", params.len()));
        }
    }
    let iter = rusqlite::params_from_iter(params.iter());
    let row = conn
        .query_row(&sql, iter, |r| r.get::<_, i64>(0))
        .map_err(|e| CheckError::Harness(format!("{sql}: {e}")))?;
    let count = u64::try_from(row).unwrap_or(0);
    let (tbl, min) = (&assert.table, assert.min_rows);
    if count < min {
        return Err(CheckError::Assertion(format!(
            "db '{tbl}' expected >= {min}, got {count}"
        )));
    }
    if let Some(max) = assert.max_rows
        && count > max
    {
        return Err(CheckError::Assertion(format!(
            "db '{tbl}' expected <= {max}, got {count}"
        )));
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn ws_closed_and_missing_client_map_to_harness_while_timeout_maps_to_assertion() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let srv = tokio::spawn(async move {
            let (stream1, _) = listener.accept().await.expect("acc1");
            let mut ws1 = tokio_tungstenite::accept_async(stream1).await.expect("hs1");
            ws1.send(Message::Text(r#"{"type":"hello"}"#.into()))
                .await
                .expect("hello1");
            drop(ws1);

            let (stream2, _) = listener.accept().await.expect("acc2");
            let mut ws2 = tokio_tungstenite::accept_async(stream2).await.expect("hs2");
            ws2.send(Message::Text(r#"{"type":"hello"}"#.into()))
                .await
                .expect("hello2");
            tokio::time::sleep(Duration::from_millis(400)).await;
            drop(ws2);
        });

        let mut pool = WsClientPool::connect_all(port, &["dropper".into(), "silent".into()])
            .await
            .expect("connect");

        let closed_err = pool
            .wait_for_event_classified("dropper", "any.event", 1000, &BTreeMap::new())
            .await
            .expect_err("closed ws must fail");
        assert!(
            matches!(closed_err, CheckError::Harness(ref m) if m.contains("closed")),
            "{closed_err:?}"
        );

        let missing_err = pool
            .wait_for_event_classified("ghost", "any.event", 100, &BTreeMap::new())
            .await
            .expect_err("missing client must fail");
        assert!(
            matches!(missing_err, CheckError::Harness(ref m) if m.contains("missing")),
            "{missing_err:?}"
        );

        let timeout_err = pool
            .wait_for_event_classified("silent", "never.arrives", 80, &BTreeMap::new())
            .await
            .expect_err("timeout must fail");
        assert!(
            matches!(timeout_err, CheckError::Assertion(ref m) if m.contains("timeout")),
            "{timeout_err:?}"
        );

        let _ = srv.await;
    }
}
