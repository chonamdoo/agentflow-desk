use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, header, redirect};

use tokio::net::lookup_host;
use tokio::time::timeout;
use url::{Host, Url};

use crate::bot_chat_runner::BotChatRuntime;
use crate::workflow_link_target::{BLOCKED, ERROR, public, validate_url};
struct Pin(SocketAddr);
impl Resolve for Pin {
    fn resolve(&self, _: Name) -> Resolving {
        let addr = self.0;
        Box::pin(async move { Ok(Box::new(std::iter::once(addr)) as Addrs) })
    }
}

enum Hop {
    Redirect(Url),
    Status(u16),
}

fn validated_address(
    mut answers: impl Iterator<Item = SocketAddr>,
) -> Result<SocketAddr, &'static str> {
    let first = answers.next().ok_or(ERROR)?;
    if !public(first.ip()) || answers.any(|a| !public(a.ip())) {
        return Err(BLOCKED);
    }
    Ok(first)
}

async fn hop(
    _rt: &BotChatRuntime,
    url: &Url,
    guard: &impl Fn() -> Result<(), &'static str>,
) -> Result<Hop, &'static str> {
    validate_url(url)?;
    let port = url.port_or_known_default().ok_or(BLOCKED)?;
    let addr = match url.host().ok_or(BLOCKED)? {
        Host::Ipv4(ip) => SocketAddr::new(ip.into(), port),
        Host::Ipv6(ip) => SocketAddr::new(ip.into(), port),
        Host::Domain(host) => {
            #[cfg(feature = "test-support")]
            if _rt
                .state
                .env
                .test_provider_bin
                .lock()
                .is_ok_and(|bin| bin.is_some())
            {
                match host {
                    "broken.invalid" => return Ok(Hop::Status(404)),
                    "fixed.invalid" => return Ok(Hop::Status(200)),
                    "redirect.invalid" => {
                        return Ok(Hop::Redirect(
                            url.join("https://127.0.0.1/").map_err(|_| ERROR)?,
                        ));
                    }
                    "cycle.invalid" => return Ok(Hop::Redirect(url.clone())),
                    "mixed.invalid" => {
                        validated_address(
                            [
                                SocketAddr::from(([8, 8, 8, 8], port)),
                                SocketAddr::from(([10, 0, 0, 1], port)),
                            ]
                            .into_iter(),
                        )?;
                        return Ok(Hop::Status(200));
                    }
                    _ => {}
                }
            }
            validated_address(lookup_host((host, port)).await.map_err(|_| ERROR)?)?
        }
    };
    let client = Client::builder()
        .no_proxy()
        .redirect(redirect::Policy::none())
        .dns_resolver(Arc::new(Pin(addr)))
        .timeout(Duration::from_secs(4))
        .build()
        .map_err(|_| ERROR)?;
    guard()?;
    let mut resp = client.get(url.clone()).send().await.map_err(|_| ERROR)?;
    if resp.remote_addr() != Some(addr) {
        return Err(BLOCKED);
    }
    let status = resp.status().as_u16();
    if matches!(status, 301 | 302 | 303 | 307 | 308) {
        let location = resp
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .ok_or(ERROR)?;
        return Ok(Hop::Redirect(url.join(location).map_err(|_| ERROR)?));
    }
    let mut left = 1_048_576usize;
    if resp.content_length().is_some_and(|n| n > left as u64) {
        return Err(ERROR);
    }
    while let Some(bytes) = resp.chunk().await.map_err(|_| ERROR)? {
        left = left.checked_sub(bytes.len()).ok_or(ERROR)?;
    }
    Ok(Hop::Status(status))
}

pub async fn status(
    rt: &BotChatRuntime,
    raw: &str,
    guard: &impl Fn() -> Result<(), &'static str>,
) -> Result<u16, &'static str> {
    let mut url = Url::parse(&raw.replace("&amp;", "&")).map_err(|_| BLOCKED)?;
    for _ in 0..=3 {
        guard()?;
        let response = {
            let request = timeout(Duration::from_secs(4), hop(rt, &url, guard));
            tokio::pin!(request);
            loop {
                tokio::select! {
                    result = &mut request => break result.map_err(|_| ERROR)??,
                    _ = tokio::time::sleep(Duration::from_millis(150)) => guard()?,
                }
            }
        };
        match response {
            Hop::Redirect(next) => url = next,
            Hop::Status(code) => return Ok(code),
        }
    }
    Err(ERROR)
}
