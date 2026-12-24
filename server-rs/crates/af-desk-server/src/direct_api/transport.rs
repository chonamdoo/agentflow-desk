use std::fmt;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::direct_api_binding::DIRECT_API_HOST_NOT_ALLOWED;
use af_vault::Zeroizing;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use url::{Host, Url};

use super::types::{DirectApiError, DirectApiRuntime, DirectApiSecret};

#[cfg(all(feature = "test-support", not(debug_assertions)))]
compile_error!("feature test-support must not be enabled in release builds for direct_api");

pub(crate) const MAX_RESPONSE_BODY_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const ANTHROPIC_VERSION_HEADER: &str = "anthropic-version";
pub(crate) const ANTHROPIC_API_VERSION: &str = "2023-06-01";
pub(crate) const ANTHROPIC_API_KEY_HEADER: &str = "x-api-key";
pub(crate) const GOOGLE_API_KEY_HEADER: &str = "x-goog-api-key";

pub trait DirectApiTransportBuilder: Sized {
    fn with_timeouts(
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, DirectApiError>;
}

#[cfg(any(test, feature = "test-support"))]
pub trait LoopbackTransportBuilder: Sized {
    fn for_loopback(
        endpoint: SocketAddr,
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, DirectApiError>;
}

pub(crate) fn is_disallowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || v4.is_unspecified()
                || octets[0] == 0
                || (octets[0] == 100 && (64..=127).contains(&octets[1]))
                || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
                || (octets[0] == 198 && (18..=19).contains(&octets[1]))
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_disallowed_ip(IpAddr::V4(mapped));
            }
            let segs = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (segs[0] & 0xfe00) == 0xfc00
                || (segs[0] & 0xffc0) == 0xfe80
                || (segs[0] == 0x2001 && segs[1] == 0x0db8)
        }
    }
}

#[derive(Debug)]
struct DisallowedDnsAddress;

impl fmt::Display for DisallowedDnsAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Direct API destination resolved to a disallowed IP address")
    }
}

impl std::error::Error for DisallowedDnsAddress {}

struct PublicDnsResolver;

impl Resolve for PublicDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let resolved = tokio::net::lookup_host((host.as_str(), 0)).await.map_err(
                |_| -> Box<dyn std::error::Error + Send + Sync> {
                    Box::new(DirectApiError::transport_failed("DNS lookup failed"))
                },
            )?;
            let public_addrs: Vec<SocketAddr> = resolved
                .filter(|addr| !is_disallowed_ip(addr.ip()))
                .collect();
            if public_addrs.is_empty() {
                return Err(
                    Box::new(DisallowedDnsAddress) as Box<dyn std::error::Error + Send + Sync>
                );
            }
            let iter: Addrs = Box::new(public_addrs.into_iter());
            Ok(iter)
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ValidatedDirectApiTarget {
    runtime: DirectApiRuntime,
    url: String,
    host: String,
    path: String,
}

impl ValidatedDirectApiTarget {
    pub(crate) fn runtime(&self) -> DirectApiRuntime {
        self.runtime
    }

    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn host(&self) -> &str {
        &self.host
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn path(&self) -> &str {
        &self.path
    }
}

impl fmt::Debug for ValidatedDirectApiTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ValidatedDirectApiTarget")
            .field("runtime", &self.runtime)
            .field("host", &self.host)
            .field("path", &self.path)
            .finish()
    }
}

pub(crate) fn validate_google_model_segment(model: &str) -> Result<(), DirectApiError> {
    let trimmed = model.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("default")
        || trimmed.contains("..")
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(DirectApiError::invalid_model(
            "Invalid direct API model identifier",
        ));
    }
    Ok(())
}

pub(crate) fn is_expected_runtime_path(runtime: DirectApiRuntime, path: &str) -> bool {
    match runtime {
        DirectApiRuntime::AnthropicMessages => path == "/v1/messages",
        DirectApiRuntime::OpenaiResponses => path == "/v1/responses",
        DirectApiRuntime::GoogleGenerateContent => {
            let Some(rest) = path.strip_prefix("/v1beta/models/") else {
                return false;
            };
            let Some(model) = rest.strip_suffix(":generateContent") else {
                return false;
            };
            validate_google_model_segment(model).is_ok()
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn validate_target(
    runtime: DirectApiRuntime,
    logical_url: &str,
    allowed_hosts: &[String],
) -> Result<ValidatedDirectApiTarget, DirectApiError> {
    validate_target_inner(runtime, logical_url, allowed_hosts)
}

#[cfg(not(any(test, feature = "test-support")))]
pub(crate) fn validate_target(
    runtime: DirectApiRuntime,
    logical_url: &str,
    allowed_hosts: &[String],
) -> Result<ValidatedDirectApiTarget, DirectApiError> {
    validate_target_inner(runtime, logical_url, allowed_hosts)
}

fn validate_target_inner(
    runtime: DirectApiRuntime,
    logical_url: &str,
    allowed_hosts: &[String],
) -> Result<ValidatedDirectApiTarget, DirectApiError> {
    let pinned_host = runtime.fixed_host();
    if pinned_host.is_empty() {
        return Err(DirectApiError::new(
            DIRECT_API_HOST_NOT_ALLOWED,
            409,
            "Direct API runtime has no pinned host",
        ));
    }
    if !allowed_hosts
        .iter()
        .any(|entry| entry.eq_ignore_ascii_case(pinned_host))
    {
        return Err(DirectApiError::new(
            DIRECT_API_HOST_NOT_ALLOWED,
            409,
            format!(
                "Runtime {} host is not in httpEndpointHosts",
                runtime.as_str()
            ),
        ));
    }
    let parsed = Url::parse(logical_url).map_err(|_| {
        DirectApiError::new(
            DIRECT_API_HOST_NOT_ALLOWED,
            409,
            "Direct API destination URL is invalid",
        )
    })?;
    if parsed.scheme() != "https" {
        return Err(DirectApiError::new(
            DIRECT_API_HOST_NOT_ALLOWED,
            409,
            "Direct API destination must use HTTPS",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(DirectApiError::new(
            DIRECT_API_HOST_NOT_ALLOWED,
            409,
            "Direct API destination must not include userinfo",
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(DirectApiError::new(
            DIRECT_API_HOST_NOT_ALLOWED,
            409,
            "Direct API destination must not include query or fragment",
        ));
    }
    if parsed.port().is_some_and(|port| port != 443) {
        return Err(DirectApiError::new(
            DIRECT_API_HOST_NOT_ALLOWED,
            409,
            "Direct API destination must use default HTTPS port 443",
        ));
    }
    let host_str = match parsed.host() {
        Some(Host::Domain(domain)) => domain,
        _ => {
            return Err(DirectApiError::new(
                DIRECT_API_HOST_NOT_ALLOWED,
                409,
                "Direct API destination must use a pinned DNS hostname",
            ));
        }
    };
    if !host_str.eq_ignore_ascii_case(pinned_host) {
        return Err(DirectApiError::new(
            DIRECT_API_HOST_NOT_ALLOWED,
            409,
            "Direct API destination host does not match pinned runtime host",
        ));
    }
    let path = parsed.path().to_string();
    if !is_expected_runtime_path(runtime, &path) {
        return Err(DirectApiError::new(
            DIRECT_API_HOST_NOT_ALLOWED,
            409,
            "Direct API destination path is not allowed for runtime",
        ));
    }
    Ok(ValidatedDirectApiTarget {
        runtime,
        url: format!("https://{pinned_host}{path}"),
        host: pinned_host.to_string(),
        path,
    })
}

pub enum DirectApiAuthHeader {
    AnthropicApiKey(DirectApiSecret),
    OpenaiBearer(DirectApiSecret),
    GoogleApiKeyHeader(DirectApiSecret),
}

impl fmt::Debug for DirectApiAuthHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AnthropicApiKey(_) => f.write_str("AnthropicApiKey([REDACTED])"),
            Self::OpenaiBearer(_) => f.write_str("OpenaiBearer([REDACTED])"),
            Self::GoogleApiKeyHeader(_) => f.write_str("GoogleApiKeyHeader([REDACTED])"),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn build_auth_header(
    runtime: DirectApiRuntime,
    secret: DirectApiSecret,
) -> DirectApiAuthHeader {
    build_auth_header_inner(runtime, secret)
}

#[cfg(not(any(test, feature = "test-support")))]
pub(crate) fn build_auth_header(
    runtime: DirectApiRuntime,
    secret: DirectApiSecret,
) -> DirectApiAuthHeader {
    build_auth_header_inner(runtime, secret)
}

fn build_auth_header_inner(
    runtime: DirectApiRuntime,
    secret: DirectApiSecret,
) -> DirectApiAuthHeader {
    match runtime {
        DirectApiRuntime::AnthropicMessages => DirectApiAuthHeader::AnthropicApiKey(secret),
        DirectApiRuntime::OpenaiResponses => DirectApiAuthHeader::OpenaiBearer(secret),
        DirectApiRuntime::GoogleGenerateContent => DirectApiAuthHeader::GoogleApiKeyHeader(secret),
    }
}

pub struct DirectApiHttpRequest {
    pub target: ValidatedDirectApiTarget,
    pub auth: DirectApiAuthHeader,
    pub body: Vec<u8>,
    pub extra_headers: Vec<(&'static str, &'static str)>,
}

impl fmt::Debug for DirectApiHttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectApiHttpRequest")
            .field("target", &self.target)
            .field("auth", &self.auth)
            .field("body_len", &self.body.len())
            .finish()
    }
}

pub struct DirectApiHttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

impl fmt::Debug for DirectApiHttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectApiHttpResponse")
            .field("status", &self.status)
            .field("body_len", &self.body.len())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectApiTransportError {
    PreDispatch(DirectApiError),
    PostDispatch(DirectApiError),
}

pub type DirectApiTransportFuture<'a> = Pin<
    Box<dyn Future<Output = Result<DirectApiHttpResponse, DirectApiTransportError>> + Send + 'a>,
>;

pub trait DirectApiTransport: Send + Sync {
    fn send(&self, request: &DirectApiHttpRequest) -> DirectApiTransportFuture<'_>;
}

fn build_headers(request: &DirectApiHttpRequest) -> Result<HeaderMap, DirectApiError> {
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    for (name, value) in &request.extra_headers {
        let header_name = HeaderName::from_static(name);
        let header_value = HeaderValue::from_static(value);
        headers.insert(header_name, header_value);
    }
    match (request.target.runtime(), &request.auth) {
        (DirectApiRuntime::AnthropicMessages, DirectApiAuthHeader::AnthropicApiKey(secret)) => {
            let mut val = HeaderValue::from_str(secret.expose_for_header())
                .map_err(|_| DirectApiError::invalid_request("Invalid credential header bytes"))?;
            val.set_sensitive(true);
            headers.insert(HeaderName::from_static(ANTHROPIC_API_KEY_HEADER), val);
        }
        (DirectApiRuntime::OpenaiResponses, DirectApiAuthHeader::OpenaiBearer(secret)) => {
            let bearer = Zeroizing::new(format!("Bearer {}", secret.expose_for_header()));
            let mut val = HeaderValue::from_str(bearer.as_str())
                .map_err(|_| DirectApiError::invalid_request("Invalid credential header bytes"))?;
            val.set_sensitive(true);
            headers.insert(AUTHORIZATION, val);
        }
        (
            DirectApiRuntime::GoogleGenerateContent,
            DirectApiAuthHeader::GoogleApiKeyHeader(secret),
        ) => {
            let mut val = HeaderValue::from_str(secret.expose_for_header())
                .map_err(|_| DirectApiError::invalid_request("Invalid credential header bytes"))?;
            val.set_sensitive(true);
            headers.insert(HeaderName::from_static(GOOGLE_API_KEY_HEADER), val);
        }
        _ => {
            return Err(DirectApiError::invalid_request(
                "Auth header does not match direct API runtime",
            ));
        }
    }
    Ok(headers)
}

async fn read_bounded_response(
    mut response: reqwest::Response,
) -> Result<DirectApiHttpResponse, DirectApiTransportError> {
    let status = response.status().as_u16();
    if (300..=399).contains(&status) {
        return Err(DirectApiTransportError::PostDispatch(
            DirectApiError::redirect_forbidden(),
        ));
    }
    if response
        .content_length()
        .is_some_and(|len| len > MAX_RESPONSE_BODY_BYTES as u64)
    {
        return Err(DirectApiTransportError::PostDispatch(
            DirectApiError::invalid_response("Direct API response body exceeded size limit"),
        ));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| {
        let label = if err.is_timeout() {
            "Direct API response read timed out"
        } else {
            "Direct API response read failed"
        };
        DirectApiTransportError::PostDispatch(DirectApiError::transport_failed(label))
    })? {
        if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BODY_BYTES {
            return Err(DirectApiTransportError::PostDispatch(
                DirectApiError::invalid_response("Direct API response body exceeded size limit"),
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(DirectApiHttpResponse { status, body })
}

fn error_chain_has_disallowed_dns(err: &dyn std::error::Error) -> bool {
    let mut cur = err.source();
    while let Some(source) = cur {
        if source.downcast_ref::<DisallowedDnsAddress>().is_some() {
            return true;
        }
        cur = source.source();
    }
    false
}

fn map_send_error(err: &reqwest::Error) -> DirectApiTransportError {
    if error_chain_has_disallowed_dns(err) {
        return DirectApiTransportError::PreDispatch(DirectApiError::new(
            DIRECT_API_HOST_NOT_ALLOWED,
            409,
            "Direct API destination resolved to a disallowed IP address",
        ));
    }
    let safe_err = if err.is_timeout() {
        DirectApiError::transport_failed("Direct API request timed out")
    } else if err.is_connect() {
        DirectApiError::transport_failed("Direct API connection failed")
    } else {
        DirectApiError::transport_failed("Direct API request failed")
    };
    DirectApiTransportError::PostDispatch(safe_err)
}

fn revalidate_logical_target(target: &ValidatedDirectApiTarget) -> Result<(), DirectApiError> {
    let allowed = [target.host().to_string()];
    validate_target(target.runtime(), target.url(), &allowed).map(|_| ())
}

pub struct ReqwestDirectApiTransport {
    client: reqwest::Client,
}

impl DirectApiTransportBuilder for ReqwestDirectApiTransport {
    fn with_timeouts(
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, DirectApiError> {
        let client = reqwest::Client::builder()
            .https_only(true)
            .no_proxy()
            .dns_resolver(Arc::new(PublicDnsResolver))
            .pool_max_idle_per_host(0)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(connect_timeout)
            .timeout(request_timeout)
            .build()
            .map_err(|_| {
                DirectApiError::transport_failed("Failed to construct direct API TLS client")
            })?;
        Ok(Self { client })
    }
}

impl DirectApiTransport for ReqwestDirectApiTransport {
    fn send(&self, request: &DirectApiHttpRequest) -> DirectApiTransportFuture<'_> {
        let result = (|| {
            revalidate_logical_target(&request.target)?;
            let headers = build_headers(request)?;
            Ok((
                request.target.url().to_string(),
                headers,
                request.body.clone(),
            ))
        })();
        Box::pin(async move {
            let (url, headers, body) = result.map_err(DirectApiTransportError::PreDispatch)?;
            let response = self
                .client
                .post(&url)
                .headers(headers)
                .body(body)
                .send()
                .await
                .map_err(|err| map_send_error(&err))?;
            read_bounded_response(response).await
        })
    }
}

#[cfg(any(test, feature = "test-support"))]
pub struct LoopbackDirectApiTransport {
    endpoint: SocketAddr,
    client: reqwest::Client,
}

#[cfg(any(test, feature = "test-support"))]
impl LoopbackTransportBuilder for LoopbackDirectApiTransport {
    fn for_loopback(
        endpoint: SocketAddr,
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, DirectApiError> {
        if !endpoint.ip().is_loopback() {
            return Err(DirectApiError::new(
                DIRECT_API_HOST_NOT_ALLOWED,
                409,
                "Loopback test transport requires a loopback socket address",
            ));
        }
        let client = reqwest::Client::builder()
            .no_proxy()
            .pool_max_idle_per_host(0)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(connect_timeout)
            .timeout(request_timeout)
            .build()
            .map_err(|_| {
                DirectApiError::transport_failed("Failed to construct loopback test client")
            })?;
        Ok(Self { endpoint, client })
    }
}

#[cfg(any(test, feature = "test-support"))]
impl DirectApiTransport for LoopbackDirectApiTransport {
    fn send(&self, request: &DirectApiHttpRequest) -> DirectApiTransportFuture<'_> {
        let result = (|| {
            if !self.endpoint.ip().is_loopback() {
                return Err(DirectApiError::new(
                    DIRECT_API_HOST_NOT_ALLOWED,
                    409,
                    "Loopback test transport endpoint must remain loopback",
                ));
            }
            revalidate_logical_target(&request.target)?;
            let mut headers = build_headers(request)?;
            let host_val = HeaderValue::from_str(request.target.host()).map_err(|_| {
                DirectApiError::new(
                    DIRECT_API_HOST_NOT_ALLOWED,
                    409,
                    "Invalid logical Host header",
                )
            })?;
            headers.insert(reqwest::header::HOST, host_val);
            let url = format!("http://{}{}", self.endpoint, request.target.path());
            Ok((url, headers, request.body.clone()))
        })();
        Box::pin(async move {
            let (url, headers, body) = result.map_err(DirectApiTransportError::PreDispatch)?;
            let response = self
                .client
                .post(&url)
                .headers(headers)
                .body(body)
                .send()
                .await
                .map_err(|err| map_send_error(&err))?;
            read_bounded_response(response).await
        })
    }
}
