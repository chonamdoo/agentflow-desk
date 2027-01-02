use crate::{
    client::ClientError,
    hybrid_runtime::{
        HybridTrustStore, decode_hex, load_trust_store, parse_pubkey_hex, verify_private_file,
    },
    remote_transport::{
        EncryptedRemoteChannel, EncryptedRemoteIdentity, EncryptedRemoteTransport,
        EncryptedRemoteTransportConfig, QaSigningKey, REMOTE_QA_AUTH_TTL_MS,
        REMOTE_QA_RPC_MAX_BYTES, ReceiveFrame, RemoteHandshakeChallenge, RemoteHandshakeHello,
        VerifiedLocalQaNodeSession, verify_hybrid_trust_store_for_qa_node,
    },
    transport::TransportFuture,
};
use af_protocol::{REMOTE_OUTER_FRAME_MAX_BYTES, RedactedArray, RedactedBytes};
use af_remote_relay::{ClientAuthOk, ClientHello, ClientTicket, RELAY_SUBPROTOCOL, RelayChallenge};
use af_remote_secure::{HostPin, IdentityPublicKey, NoiseStaticKeypair};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    io::Read,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpStream, sync::Mutex, time::timeout};
use tokio_tungstenite::{
    WebSocketStream, client_async_with_config,
    tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig},
};

type Socket = WebSocketStream<TcpStream>;
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Credentials {
    relay_addr: SocketAddr,
    host_id: String,
    host_key_epoch: u64,
    host_noise_public: [u8; 32],
    device_id: String,
    device_key_epoch: u64,
    permission_epoch: u64,
    noise_private: [u8; 32],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    protocol_version: u8,
    connection_id: String,
    msg2_hex: String,
    session_id_hex: String,
    challenge_hex: String,
    next_session_generation: u64,
}

fn denied() -> ClientError {
    ClientError::Forbidden {
        code: "qa_remote_not_approved".into(),
        message: "Remote QA credentials or approval are missing, expired or changed".into(),
    }
}

fn disconnected<T>(_: T) -> ClientError {
    ClientError::Transport("QA relay unavailable or invalid response".into())
}

fn read_private<T: DeserializeOwned>(path: &Path) -> Result<T, ClientError> {
    verify_private_file(path).map_err(|_| denied())?;
    let file = std::fs::File::open(path).map_err(|_| denied())?;
    let mut raw = Vec::new();
    file.take(65537)
        .read_to_end(&mut raw)
        .map_err(|_| denied())?;
    if raw.len() > 65536 {
        raw.fill(0);
        return Err(denied());
    }
    let value = serde_json::from_slice(&raw).map_err(|_| denied());
    raw.fill(0);
    value
}

pub(crate) async fn sign_auth(
    node_id: &str,
    public_key: &IdentityPublicKey,
    message: &[u8],
) -> Result<Vec<u8>, ClientError> {
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;
    if !cfg!(target_os = "macos") {
        return Err(denied());
    }
    let input = serde_json::to_vec(&serde_json::json!({
        "tag":format!("af-qa-node.{node_id}").as_bytes(),
        "message":message,
        "publicKey":public_key.as_bytes().as_slice()
    }))
    .map_err(|_| denied())?;
    let output = timeout(Duration::from_secs(20), async {
        let mut child = tokio::process::Command::new("/usr/bin/swift")
            .env_clear()
            .current_dir("/")
            .args(["-e", include_str!("sign_qa_auth.swift")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| denied())?;
        child
            .stdin
            .take()
            .ok_or_else(denied)?
            .write_all(&input)
            .await
            .map_err(|_| denied())?;
        child.wait_with_output().await.map_err(|_| denied())
    })
    .await
    .map_err(|_| denied())??;
    if !output.status.success() {
        return Err(denied());
    }
    public_key
        .verify(message, &output.stdout)
        .map_err(|_| denied())?;
    Ok(output.stdout)
}

pub fn load_relay(
    dir: &Path,
    store: HybridTrustStore,
    session: &VerifiedLocalQaNodeSession,
) -> Result<(QaRelay, EncryptedRemoteIdentity), ClientError> {
    if &verify_hybrid_trust_store_for_qa_node(
        &store,
        session.node_id(),
        session.coordinator_host_id(),
        &[session.expected_project_id().to_owned()],
    )? != session
    {
        return Err(denied());
    }
    let mut keys: Credentials = read_private(&dir.join("qa-relay.json"))?;
    let noise_keypair = NoiseStaticKeypair::from_private(keys.noise_private);
    keys.noise_private.fill(0);
    let node = store
        .approved_nodes
        .iter()
        .find(|n| n.node_id == keys.device_id)
        .ok_or_else(denied)?;
    if keys.host_id != session.coordinator_host_id()
        || keys.host_key_epoch != session.host_key_epoch()
        || keys.device_id != session.node_id()
        || keys.device_key_epoch == 0
        || keys.permission_epoch == 0
    {
        return Err(denied());
    }
    let public_key = parse_pubkey_hex(&node.public_key_hex, "node").map_err(|_| denied())?;
    let signing_key = QaSigningKey::SecureEnclave {
        node_id: keys.device_id.clone(),
        public_key,
    };
    let roots = store.resolve_trust_roots().map_err(|_| denied())?;
    let host_pin = HostPin::new(
        keys.host_id.clone(),
        keys.host_key_epoch,
        roots.coordinator_host.public_key,
        keys.host_noise_public,
    )
    .map_err(|_| denied())?;
    let identity = EncryptedRemoteIdentity {
        device_id: keys.device_id,
        device_key_epoch: keys.device_key_epoch,
        permission_epoch: keys.permission_epoch,
        signing_key,
        noise_keypair: noise_keypair.map_err(|_| denied())?,
        host_pin,
    };
    let channel = QaRelay::new(keys.relay_addr, dir, store)?;
    Ok((channel, identity))
}

pub struct QaRelay {
    addr: SocketAddr,
    dir: PathBuf,
    store: HybridTrustStore,
    socket: Mutex<Option<(String, Socket)>>,
}

impl QaRelay {
    pub fn into_transport(
        self,
        identity: EncryptedRemoteIdentity,
    ) -> EncryptedRemoteTransport<Self> {
        let config = EncryptedRemoteTransportConfig::opt_in(
            self.store.coordinator_host.coordinator_host_id.clone(),
        );
        EncryptedRemoteTransport::new(identity, config, Arc::new(self))
    }

    fn new(addr: SocketAddr, dir: &Path, mut store: HybridTrustStore) -> Result<Self, ClientError> {
        if !addr.ip().is_loopback() || addr.port() == 0 {
            return Err(denied());
        }
        store
            .approved_nodes
            .retain(|entry| entry.node_id == store.local_node_id);
        Ok(Self {
            addr,
            dir: dir.to_owned(),
            store,
            socket: Mutex::new(None),
        })
    }

    fn check_approval(&self) -> Result<(), ClientError> {
        let mut current = load_trust_store(&self.dir).map_err(|_| denied())?;
        current
            .approved_nodes
            .retain(|entry| entry.node_id == self.store.local_node_id);
        if current != self.store {
            return Err(denied());
        }
        Ok(())
    }

    async fn connect(
        &self,
        hello: RemoteHandshakeHello,
    ) -> Result<RemoteHandshakeChallenge, ClientError> {
        self.check_approval()?;
        let mut slot = self.socket.lock().await;
        *slot = None;
        let ticket: ClientTicket = read_private(&self.dir.join("qa-relay-ticket.json"))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(disconnected)?;
        if ticket.host_id != self.store.coordinator_host.coordinator_host_id
            || ticket.session_slot != self.store.auth_session.auth_session_id
            || ticket.expires_at_unix_secs <= now.as_secs()
        {
            return Err(denied());
        }
        let mut req = format!("ws://{}/v1/relay/client", self.addr)
            .into_client_request()
            .map_err(disconnected)?;
        req.headers_mut().insert(
            http::header::SEC_WEBSOCKET_PROTOCOL,
            http::HeaderValue::from_static(RELAY_SUBPROTOCOL),
        );
        let cfg = WebSocketConfig::default()
            .max_message_size(Some(REMOTE_OUTER_FRAME_MAX_BYTES))
            .max_frame_size(Some(REMOTE_OUTER_FRAME_MAX_BYTES));
        let (mut ws, resp) = client_async_with_config(
            req,
            TcpStream::connect(self.addr).await.map_err(disconnected)?,
            Some(cfg),
        )
        .await
        .map_err(disconnected)?;
        if resp
            .headers()
            .get(http::header::SEC_WEBSOCKET_PROTOCOL)
            .and_then(|h| h.to_str().ok())
            != Some(RELAY_SUBPROTOCOL)
        {
            return Err(denied());
        }
        let challenge: RelayChallenge = read_text(&mut ws).await?;
        if challenge.protocol != RELAY_SUBPROTOCOL
            || challenge.role != "client"
            || challenge.expires_at_unix_secs <= now.as_secs()
            || challenge.nonce.is_empty()
        {
            return Err(denied());
        }
        let auth = ClientHello {
            host_id: ticket.host_id.clone(),
            session_slot: ticket.session_slot.clone(),
            client_conn_id: uuid::Uuid::new_v4().to_string(),
            ticket: Some(ticket),
        };
        ws.send(Message::Text(
            serde_json::to_string(&auth).map_err(disconnected)?.into(),
        ))
        .await
        .map_err(disconnected)?;
        let ok: ClientAuthOk = read_text(&mut ws).await?;
        if ok.status != "ok" {
            return Err(denied());
        }
        ws.send(Message::Binary(hello.msg1.as_slice().to_vec().into()))
            .await
            .map_err(disconnected)?;
        let reply: Reply =
            serde_json::from_slice(&read_binary(&mut ws).await?).map_err(disconnected)?;
        let challenge = RemoteHandshakeChallenge {
            protocol_version: reply.protocol_version,
            connection_id: reply.connection_id,
            msg2: RedactedBytes(decode_hex(&reply.msg2_hex, "msg2").map_err(disconnected)?),
            session_id: RedactedArray(
                decode_hex(&reply.session_id_hex, "session")
                    .map_err(disconnected)?
                    .try_into()
                    .map_err(disconnected)?,
            ),
            challenge: RedactedArray(
                decode_hex(&reply.challenge_hex, "challenge")
                    .map_err(disconnected)?
                    .try_into()
                    .map_err(disconnected)?,
            ),
            session_generation: reply.next_session_generation,
            expires_at_ms: (now.as_millis() as u64).saturating_add(REMOTE_QA_AUTH_TTL_MS),
        };
        *slot = Some((challenge.connection_id.clone(), ws));
        Ok(challenge)
    }
}

async fn read_text<T: DeserializeOwned>(ws: &mut Socket) -> Result<T, ClientError> {
    match ws.next().await {
        Some(Ok(Message::Text(text))) => serde_json::from_str(&text).map_err(disconnected),
        _ => Err(disconnected(())),
    }
}

async fn read_binary(ws: &mut Socket) -> Result<Vec<u8>, ClientError> {
    loop {
        match ws.next().await {
            Some(Ok(Message::Binary(data))) => return Ok(data.to_vec()),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            _ => return Err(disconnected(())),
        }
    }
}

fn active<'a>(
    slot: &'a mut Option<(String, Socket)>,
    id: &str,
) -> Result<&'a mut Socket, ClientError> {
    slot.as_mut()
        .filter(|(current, _)| current == id)
        .map(|(_, ws)| ws)
        .ok_or_else(|| disconnected(()))
}

impl EncryptedRemoteChannel for QaRelay {
    fn open_handshake<'a>(
        &'a self,
        hello: RemoteHandshakeHello,
    ) -> TransportFuture<'a, RemoteHandshakeChallenge> {
        Box::pin(async move {
            timeout(TIMEOUT, self.connect(hello))
                .await
                .map_err(disconnected)?
        })
    }
    fn send_control<'a>(
        &'a self,
        id: &'a str,
        ciphertext: Vec<u8>,
    ) -> TransportFuture<'a, Vec<u8>> {
        Box::pin(async move {
            timeout(TIMEOUT, async {
                self.check_approval()?;
                let mut slot = self.socket.lock().await;
                let ws = active(&mut slot, id)?;
                ws.send(Message::Binary(ciphertext.into()))
                    .await
                    .map_err(disconnected)?;
                read_binary(ws).await
            })
            .await
            .map_err(disconnected)?
        })
    }
    fn exchange_encrypted_frames<'a>(
        &'a self,
        id: &'a str,
        request: Vec<Vec<u8>>,
        receive: &'a mut ReceiveFrame<'a>,
    ) -> TransportFuture<'a, ()> {
        Box::pin(async move {
            timeout(TIMEOUT, async {
                self.check_approval()?;
                let mut slot = self.socket.lock().await;
                let ws = active(&mut slot, id)?;
                for frame in request {
                    ws.send(Message::Binary(frame.into()))
                        .await
                        .map_err(disconnected)?;
                }

                let mut remaining = REMOTE_QA_RPC_MAX_BYTES + REMOTE_OUTER_FRAME_MAX_BYTES;
                loop {
                    let raw = read_binary(ws).await?;
                    remaining = remaining
                        .checked_sub(raw.len())
                        .ok_or_else(|| disconnected(()))?;
                    if receive(&raw)? {
                        return Ok(());
                    }
                }
            })
            .await
            .map_err(disconnected)?
        })
    }
}
