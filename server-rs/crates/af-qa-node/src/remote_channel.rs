use std::fs;
use std::path::Path;
use std::sync::atomic::{Ordering, compiler_fence};

use af_protocol::{REMOTE_P256_PUBKEY_LEN, REMOTE_X25519_KEY_LEN, validate_remote_identifier};
use af_remote_secure::{HostPin, IdentityKeypair, IdentityPublicKey, NoiseStaticKeypair};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::client::{ClientError, QaNodeClient};
use crate::config::validate_desk_url;
use crate::hybrid_runtime::HybridTrustStore;
use crate::remote_transport::{
    EncryptedRemoteChannel, RemoteHandshakeChallenge, RemoteHandshakeHello,
    VerifiedLocalQaNodeSession,
};
use crate::transport::TransportFuture;

pub const ENCRYPTED_REMOTE_HANDSHAKE_PATH: &str = "/v1/encrypted-remote/handshake";
pub const ENCRYPTED_REMOTE_CONTROL_PATH: &str = "/v1/encrypted-remote/control";
pub const ENCRYPTED_REMOTE_FRAMES_PATH: &str = "/v1/encrypted-remote/frames";

const MAX_IDENTITY_FILE_BYTES: u64 = 16 * 1024;
const MAX_CONTROL_RESPONSE_BYTES: usize = 64 * 1024;
const MAX_CONTROL_REQUEST_BYTES: usize = 64 * 1024;

struct ScopedZeroVec(Vec<u8>);

impl ScopedZeroVec {
    fn as_slice(&self) -> &[u8] {
        &self.0
    }

    fn len(&self) -> usize {
        self.0.len()
    }
}

impl Drop for ScopedZeroVec {
    fn drop(&mut self) {
        self.0.fill(0);
        compiler_fence(Ordering::SeqCst);
    }
}

fn clear_string(s: &mut String) {
    s.replace_range(.., "");
    compiler_fence(Ordering::SeqCst);
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemoteIdentityFile {
    device_id: String,
    device_key_epoch: u64,
    permission_epoch: u64,
    device_identity_pkcs8_hex: String,
    device_noise_private_hex: String,
    device_noise_public_hex: String,
    host_id: String,
    host_key_epoch: u64,
    host_identity_pubkey_hex: String,
    host_noise_pubkey_hex: String,
}

impl Drop for RemoteIdentityFile {
    fn drop(&mut self) {
        clear_string(&mut self.device_identity_pkcs8_hex);
        clear_string(&mut self.device_noise_private_hex);
        clear_string(&mut self.device_noise_public_hex);
        clear_string(&mut self.host_identity_pubkey_hex);
        clear_string(&mut self.host_noise_pubkey_hex);
    }
}

fn decode_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_hex_secret(raw: &str, code: &'static str) -> Result<ScopedZeroVec, ClientError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.len().is_multiple_of(2) {
        return Err(ClientError::Forbidden {
            code: code.to_string(),
            message: "invalid hex encoding in remote identity file".to_string(),
        });
    }
    let mut out = Vec::with_capacity(trimmed.len() / 2);
    for pair in trimmed.as_bytes().chunks_exact(2) {
        let (Some(hi), Some(lo)) = (decode_hex_nibble(pair[0]), decode_hex_nibble(pair[1])) else {
            out.fill(0);
            compiler_fence(Ordering::SeqCst);
            return Err(ClientError::Forbidden {
                code: code.to_string(),
                message: "invalid hex character in remote identity file".to_string(),
            });
        };
        out.push((hi << 4) | lo);
    }
    Ok(ScopedZeroVec(out))
}

fn decode_fixed_hex<const N: usize>(raw: &str, code: &'static str) -> Result<[u8; N], ClientError> {
    let bytes = decode_hex_secret(raw, code)?;
    if bytes.len() != N {
        return Err(ClientError::Forbidden {
            code: code.to_string(),
            message: "unexpected key length in remote identity file".to_string(),
        });
    }
    let mut out = [0u8; N];
    out.copy_from_slice(bytes.as_slice());
    Ok(out)
}

fn decode_pubkey_hex(raw: &str, code: &'static str) -> Result<IdentityPublicKey, ClientError> {
    let bytes = decode_fixed_hex::<REMOTE_P256_PUBKEY_LEN>(raw, code)?;
    IdentityPublicKey::from_bytes(&bytes).map_err(|_| ClientError::Forbidden {
        code: code.to_string(),
        message: "invalid p256 public key in remote identity file".to_string(),
    })
}

pub fn load_remote_identity_file(
    path: &Path,
    store: &HybridTrustStore,
    verified: &VerifiedLocalQaNodeSession,
) -> Result<crate::remote_transport::EncryptedRemoteIdentity, ClientError> {
    let meta = fs::symlink_metadata(path).map_err(|_| ClientError::Forbidden {
        code: "remote_identity_unreadable".to_string(),
        message: "failed to inspect remote identity file".to_string(),
    })?;
    if !meta.file_type().is_file() {
        return Err(ClientError::Forbidden {
            code: "remote_identity_invalid_type".to_string(),
            message: "remote identity file must be a regular non-symlink file".to_string(),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(ClientError::Forbidden {
                code: "remote_identity_insecure_permissions".to_string(),
                message: "remote identity file permissions must be 0600".to_string(),
            });
        }
    }
    if meta.len() > MAX_IDENTITY_FILE_BYTES {
        return Err(ClientError::Forbidden {
            code: "remote_identity_too_large".to_string(),
            message: "remote identity file exceeds maximum size".to_string(),
        });
    }
    let mut raw = fs::read_to_string(path).map_err(|_| ClientError::Forbidden {
        code: "remote_identity_unreadable".to_string(),
        message: "failed to read remote identity file".to_string(),
    })?;
    let parsed_res: Result<RemoteIdentityFile, _> = serde_json::from_str(&raw);
    clear_string(&mut raw);
    let parsed = parsed_res.map_err(|_| ClientError::Forbidden {
        code: "remote_identity_invalid_format".to_string(),
        message: "failed to parse remote identity file".to_string(),
    })?;

    validate_remote_identifier(&parsed.device_id, "deviceId").map_err(|_| {
        ClientError::Forbidden {
            code: "remote_identity_invalid_device".to_string(),
            message: "invalid deviceId in remote identity file".to_string(),
        }
    })?;
    validate_remote_identifier(&parsed.host_id, "hostId").map_err(|_| ClientError::Forbidden {
        code: "remote_identity_invalid_host".to_string(),
        message: "invalid hostId in remote identity file".to_string(),
    })?;
    if parsed.device_key_epoch < 1 || parsed.permission_epoch < 1 || parsed.host_key_epoch < 1 {
        return Err(ClientError::Forbidden {
            code: "remote_identity_invalid_epoch".to_string(),
            message: "remote identity epochs must be >= 1".to_string(),
        });
    }
    if parsed.device_id != verified.node_id() {
        return Err(ClientError::Forbidden {
            code: "node_id_mismatch".to_string(),
            message: "remote identity deviceId does not match verified node_id".to_string(),
        });
    }
    if parsed.host_id != verified.coordinator_host_id() {
        return Err(ClientError::Forbidden {
            code: "coordinator_host_mismatch".to_string(),
            message: "remote identity hostId does not match coordinator host id".to_string(),
        });
    }
    if parsed.host_key_epoch != verified.host_key_epoch() {
        return Err(ClientError::Forbidden {
            code: "host_key_epoch_mismatch".to_string(),
            message: "remote identity hostKeyEpoch does not match trust store".to_string(),
        });
    }

    let trusted_node = store
        .approved_nodes
        .iter()
        .find(|entry| entry.node_id == verified.node_id())
        .ok_or_else(|| ClientError::Forbidden {
            code: "device_not_approved".to_string(),
            message: "node_id is not present in approvedNodes".to_string(),
        })?;
    let expected_node_pk = decode_pubkey_hex(&trusted_node.public_key_hex, "trust_store_invalid")?;
    let expected_host_pk = decode_pubkey_hex(
        &store.coordinator_host.public_key_hex,
        "trust_store_invalid",
    )?;

    let pkcs8 = decode_hex_secret(
        &parsed.device_identity_pkcs8_hex,
        "remote_identity_invalid_key",
    )?;
    let identity_keypair =
        IdentityKeypair::from_pkcs8(pkcs8.as_slice()).map_err(|_| ClientError::Forbidden {
            code: "remote_identity_invalid_key".to_string(),
            message: "invalid device identity pkcs8 key".to_string(),
        })?;
    drop(pkcs8);

    if !identity_keypair.public_key().ct_eq(&expected_node_pk) {
        return Err(ClientError::Forbidden {
            code: "device_key_mismatch".to_string(),
            message: "device identity key does not match trust store approved node key".to_string(),
        });
    }

    let mut noise_priv = decode_fixed_hex::<REMOTE_X25519_KEY_LEN>(
        &parsed.device_noise_private_hex,
        "remote_identity_invalid_key",
    )?;
    let noise_pub = decode_fixed_hex::<REMOTE_X25519_KEY_LEN>(
        &parsed.device_noise_public_hex,
        "remote_identity_invalid_key",
    )?;
    let noise_keypair_res = NoiseStaticKeypair::from_parts(noise_priv, noise_pub);
    noise_priv.fill(0);
    compiler_fence(Ordering::SeqCst);
    let noise_keypair = noise_keypair_res.map_err(|_| ClientError::Forbidden {
        code: "remote_identity_invalid_key".to_string(),
        message: "invalid device noise static keypair".to_string(),
    })?;

    let host_identity_pubkey = decode_pubkey_hex(
        &parsed.host_identity_pubkey_hex,
        "remote_identity_invalid_key",
    )?;
    if !host_identity_pubkey.ct_eq(&expected_host_pk) {
        return Err(ClientError::Forbidden {
            code: "host_key_mismatch".to_string(),
            message: "pinned host identity key does not match trust store coordinator key"
                .to_string(),
        });
    }
    let host_noise_pubkey = decode_fixed_hex::<REMOTE_X25519_KEY_LEN>(
        &parsed.host_noise_pubkey_hex,
        "remote_identity_invalid_key",
    )?;
    if host_noise_pubkey.iter().all(|&b| b == 0) {
        return Err(ClientError::Forbidden {
            code: "remote_identity_invalid_key".to_string(),
            message: "pinned host noise public key must not be zero".to_string(),
        });
    }
    let host_pin = HostPin::new(
        parsed.host_id.clone(),
        parsed.host_key_epoch,
        host_identity_pubkey,
        host_noise_pubkey,
    )
    .map_err(|_| ClientError::Forbidden {
        code: "host_key_mismatch".to_string(),
        message: "failed to construct pinned host key".to_string(),
    })?;

    Ok(crate::remote_transport::EncryptedRemoteIdentity {
        device_id: parsed.device_id.clone(),
        device_key_epoch: parsed.device_key_epoch,
        permission_epoch: parsed.permission_epoch,
        identity_keypair,
        noise_keypair,
        host_pin,
    })
}

pub fn validate_remote_endpoint_url(raw: &str) -> Result<String, ClientError> {
    let normalized =
        validate_desk_url(raw).map_err(|err| ClientError::InvalidUrl(err.to_string()))?;
    let parsed = Url::parse(&normalized).map_err(|err| ClientError::InvalidUrl(err.to_string()))?;
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(ClientError::InvalidUrl(
            "remote endpoint must not include query string or fragment".to_string(),
        ));
    }
    Ok(normalized)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ControlRequest<'a> {
    connection_id: &'a str,
    ciphertext: &'a [u8],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ControlResponse {
    ciphertext: Vec<u8>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FramesRequest<'a> {
    connection_id: &'a str,
    frames: &'a [Vec<u8>],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FramesResponse {
    frames: Vec<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct HttpEncryptedRemoteChannel {
    client: QaNodeClient,
}

impl HttpEncryptedRemoteChannel {
    pub fn new(endpoint_url: &str) -> Result<Self, ClientError> {
        let normalized = validate_remote_endpoint_url(endpoint_url)?;
        let client = QaNodeClient::new(&normalized, None)?;
        Ok(Self { client })
    }

    async fn post_json<Req: Serialize, Resp: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        req: &Req,
    ) -> Result<Resp, ClientError> {
        let body = serde_json::to_vec(req)
            .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
        let (status, raw) = self
            .client
            .send_raw("POST", path, Some("application/json"), body, &[])
            .await?;
        let val = self.client.decode_json_status(status, &raw, &[])?;
        serde_json::from_value(val).map_err(|err| ClientError::InvalidResponse(err.to_string()))
    }
}

impl EncryptedRemoteChannel for HttpEncryptedRemoteChannel {
    fn open_handshake<'a>(
        &'a self,
        hello: RemoteHandshakeHello,
    ) -> TransportFuture<'a, RemoteHandshakeChallenge> {
        Box::pin(async move {
            self.post_json(ENCRYPTED_REMOTE_HANDSHAKE_PATH, &hello)
                .await
        })
    }

    fn send_control<'a>(
        &'a self,
        connection_id: &'a str,
        ciphertext: Vec<u8>,
    ) -> TransportFuture<'a, Vec<u8>> {
        Box::pin(async move {
            validate_remote_identifier(connection_id, "connectionId")
                .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
            if ciphertext.is_empty() || ciphertext.len() > MAX_CONTROL_REQUEST_BYTES {
                return Err(ClientError::InvalidParameter(
                    "control ciphertext length out of bounds".to_string(),
                ));
            }
            let req = ControlRequest {
                connection_id,
                ciphertext: &ciphertext,
            };
            let resp: ControlResponse = self.post_json(ENCRYPTED_REMOTE_CONTROL_PATH, &req).await?;
            if resp.ciphertext.is_empty() || resp.ciphertext.len() > MAX_CONTROL_RESPONSE_BYTES {
                return Err(ClientError::InvalidResponse(
                    "control response ciphertext length out of bounds".to_string(),
                ));
            }
            Ok(resp.ciphertext)
        })
    }

    fn exchange_encrypted_frames<'a>(
        &'a self,
        connection_id: &'a str,
        request_frames: Vec<Vec<u8>>,
    ) -> TransportFuture<'a, Vec<Vec<u8>>> {
        Box::pin(async move {
            validate_remote_identifier(connection_id, "connectionId")
                .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
            if request_frames.is_empty() {
                return Err(ClientError::InvalidParameter(
                    "encrypted frame batch must not be empty".to_string(),
                ));
            }
            let req = FramesRequest {
                connection_id,
                frames: &request_frames,
            };
            let resp: FramesResponse = self.post_json(ENCRYPTED_REMOTE_FRAMES_PATH, &req).await?;
            if resp.frames.is_empty() {
                return Err(ClientError::InvalidResponse(
                    "encrypted response frame batch must not be empty".to_string(),
                ));
            }
            Ok(resp.frames)
        })
    }
}
