use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::{Host, Url};

use crate::agy_routing::{is_forbidden_lookup_ip, validate_readonly_web_url};
use crate::factory::ports::PortFuture;

const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

pub trait HealthPort: Send + Sync {
    fn status<'a>(&'a self, address: &'a str) -> PortFuture<'a, Result<u16, String>>;
}

pub struct HttpsHealth;

impl HealthPort for HttpsHealth {
    fn status<'a>(&'a self, address: &'a str) -> PortFuture<'a, Result<u16, String>> {
        Box::pin(async move {
            tokio::time::timeout(CHECK_TIMEOUT, check(address, system_lookup))
                .await
                .unwrap_or_else(|_| Err("health check timed out".to_string()))
        })
    }
}

pub(crate) fn health_address(raw: &str) -> Result<Url, String> {
    let url = validate_readonly_web_url(raw)?;
    if url.scheme() == "https" {
        Ok(url)
    } else {
        Err("Only https URLs are allowed".to_string())
    }
}

struct PinnedAddress(IpAddr);

impl Resolve for PinnedAddress {
    fn resolve(&self, _name: Name) -> Resolving {
        let pinned: Addrs = Box::new(std::iter::once(SocketAddr::new(self.0, 0)));
        Box::pin(std::future::ready(Ok(pinned)))
    }
}

async fn system_lookup(name: String, port: u16) -> io::Result<Vec<IpAddr>> {
    let found = tokio::net::lookup_host((name.as_str(), port)).await?;
    Ok(found.map(|address| address.ip()).collect())
}

async fn check<L, F>(address: &str, lookup: L) -> Result<u16, String>
where
    L: FnOnce(String, u16) -> F,
    F: Future<Output = io::Result<Vec<IpAddr>>>,
{
    let url = health_address(address)?;
    let found = match url.host() {
        Some(Host::Ipv4(ip)) => vec![IpAddr::V4(ip)],
        Some(Host::Ipv6(ip)) => vec![IpAddr::V6(ip)],
        Some(Host::Domain(name)) => {
            let port = url.port_or_known_default().unwrap_or(443);
            lookup(name.to_string(), port)
                .await
                .map_err(|_| "health check could not find the host".to_string())?
        }
        None => Vec::new(),
    };
    answer(&url, public_ip(&found)?).await
}

fn public_ip(found: &[IpAddr]) -> Result<IpAddr, String> {
    if found.iter().any(|ip| is_forbidden_lookup_ip(*ip)) {
        return Err("health check refused a private address".to_string());
    }
    found
        .first()
        .copied()
        .ok_or_else(|| "health check could not find the host".to_string())
}

async fn answer(url: &Url, ip: IpAddr) -> Result<u16, String> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .dns_resolver(Arc::new(PinnedAddress(ip)))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .map_err(|_| "health check could not start".to_string())?;
    let response = client
        .get(url.clone())
        .send()
        .await
        .map_err(|_| "health check got no answer".to_string())?;
    Ok(response.status().as_u16())
}

#[cfg(any(test, feature = "test-support"))]
mod fakes {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::HealthPort;
    use crate::factory::ports::PortFuture;

    type Hook = Box<dyn FnMut() + Send>;

    #[derive(Default)]
    struct FakeState {
        answer: Option<u16>,
        calls: Vec<String>,
        hook: Option<Hook>,
    }

    #[derive(Default)]
    pub struct FakeHealth {
        state: Mutex<FakeState>,
    }

    impl FakeHealth {
        fn state(&self) -> MutexGuard<'_, FakeState> {
            self.state.lock().unwrap_or_else(PoisonError::into_inner)
        }

        pub fn set_answer(&self, answer: Option<u16>) {
            self.state().answer = answer;
        }

        pub fn on_call(&self, hook: impl FnMut() + Send + 'static) {
            self.state().hook = Some(Box::new(hook));
        }

        pub fn calls(&self) -> Vec<String> {
            self.state().calls.clone()
        }

        pub fn clear_calls(&self) {
            self.state().calls.clear();
        }
    }

    impl HealthPort for FakeHealth {
        fn status<'a>(&'a self, address: &'a str) -> PortFuture<'a, Result<u16, String>> {
            Box::pin(async move {
                let mut state = self.state();
                state.calls.push(address.to_string());
                if let Some(hook) = state.hook.as_mut() {
                    hook();
                }
                state.answer.ok_or_else(|| "no answer".to_string())
            })
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use fakes::FakeHealth;

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::net::Ipv4Addr;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[test]
    fn only_a_public_https_address_can_be_registered() {
        for address in [
            "https://shop.example.com/health",
            "https://shop.example.com:8443/health?full=1",
            "https://93.184.215.14/health",
        ] {
            assert!(health_address(address).is_ok(), "{address}");
        }
        for address in [
            "",
            "shop.example.com/health",
            "http://shop.example.com/health",
            "https://user:secret@shop.example.com/health",
            "https://localhost/health",
            "https://shop.local/health",
            "https://shop.tail1234.ts.net/health",
            "https://127.0.0.1/health",
            "https://10.0.0.5/health",
            "https://169.254.169.254/latest/meta-data",
            "https://100.64.0.1/health",
            "https://[::1]/health",
            "https://[fd00::1]/health",
            "https://[::ffff:192.168.0.1]/health",
        ] {
            assert!(health_address(address).is_err(), "{address}");
        }
    }

    #[tokio::test]
    async fn every_check_finds_the_host_again_and_refuses_a_private_answer() {
        let public = IpAddr::V4(Ipv4Addr::new(93, 184, 215, 14));
        let private = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5));
        assert_eq!(public_ip(&[public]), Ok(public));
        assert!(public_ip(&[public, private]).is_err());
        let lookups = Cell::new(0);
        for found in [vec![private], vec![public, private], Vec::new()] {
            let answer = check("https://shop.example.com/health", |name, port| {
                assert_eq!((name.as_str(), port), ("shop.example.com", 443));
                lookups.set(lookups.get() + 1);
                std::future::ready(Ok(found.clone()))
            })
            .await;
            assert!(answer.is_err(), "{found:?}");
        }
        assert_eq!(lookups.get(), 3);
    }

    #[tokio::test]
    async fn a_redirect_is_reported_and_never_followed() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("listener");
        let port = listener.local_addr().expect("address").port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("request");
            let mut request = vec![0_u8; 1_024];
            let read = stream.read(&mut request).await.expect("read");
            let reply = format!(
                "HTTP/1.1 302 Found\r\nlocation: http://shop.example.test:{port}/next\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            );
            stream.write_all(reply.as_bytes()).await.expect("reply");
            drop(stream);
            let again = tokio::time::timeout(Duration::from_millis(300), listener.accept()).await;
            (
                String::from_utf8_lossy(&request[..read]).to_string(),
                again.is_ok(),
            )
        });
        let url = Url::parse(&format!("http://shop.example.test:{port}/health")).expect("url");
        let answered = answer(&url, IpAddr::V4(Ipv4Addr::LOCALHOST)).await;
        assert_eq!(answered, Ok(302));
        let (request, asked_again) = server.await.expect("server");
        assert!(request.starts_with("GET /health HTTP/1.1\r\n"), "{request}");
        assert!(!asked_again);
    }
}
