use std::collections::BTreeSet;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, lookup_host};
use tokio::task::{JoinHandle, JoinSet};

use super::policy::{allowed_hostname, allowed_ip};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CONNECTIONS: usize = 128;

pub(super) struct BrowserNetwork {
    address: SocketAddr,
    debugging_port: Arc<AtomicU16>,
    task: JoinHandle<()>,
}

#[derive(Clone)]
struct PortPolicy {
    proxy_port: u16,
    debugging_port: Arc<AtomicU16>,
    protected_ports: Arc<RwLock<BTreeSet<u16>>>,
}

impl PortPolicy {
    fn is_protected(&self, port: u16) -> bool {
        if port == 0
            || port == self.proxy_port
            || port == self.debugging_port.load(Ordering::Relaxed)
        {
            return true;
        }
        self.protected_ports
            .read()
            .map(|guard| guard.contains(&port))
            .unwrap_or(true)
    }
}

pub(super) fn insert_protected_port(ports: &RwLock<BTreeSet<u16>>, port: u16) -> bool {
    if port == 0 {
        return true;
    }
    match ports.write() {
        Ok(mut guard) => {
            guard.insert(port);
            true
        }
        Err(mut poisoned) => {
            eprintln!("qa_browser: protected_ports lock poisoned; preserving fail-closed state");
            poisoned.get_mut().insert(port);
            false
        }
    }
}

impl BrowserNetwork {
    #[cfg(test)]
    pub async fn bind() -> io::Result<Self> {
        Self::bind_with_protected_ports(Arc::new(RwLock::new(BTreeSet::new()))).await
    }

    pub async fn bind_with_protected_ports(
        protected_ports: Arc<RwLock<BTreeSet<u16>>>,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let debugging_port = Arc::new(AtomicU16::new(0));
        let policy = PortPolicy {
            proxy_port: address.port(),
            debugging_port: Arc::clone(&debugging_port),
            protected_ports: Arc::clone(&protected_ports),
        };
        let task = tokio::spawn(Self::serve(listener, policy));
        Ok(Self {
            address,
            debugging_port,
            task,
        })
    }

    pub fn proxy_argument(&self) -> String {
        format!("--proxy-server=socks5://{}", self.address)
    }

    pub fn block_debugging_port(&self, port: u16) {
        self.debugging_port.store(port, Ordering::Relaxed);
    }

    async fn serve(listener: TcpListener, policy: PortPolicy) {
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                    let Ok((stream, _)) = accepted else { return };
                    connections.spawn(proxy_connection(stream, policy.clone()));
                }
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
            }
        }
    }
}

impl Drop for BrowserNetwork {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn proxy_connection(mut client: TcpStream, policy: PortPolicy) -> io::Result<()> {
    let target = tokio::time::timeout(CONNECT_TIMEOUT, async {
        authenticate(&mut client).await?;
        let result = connect_target(&mut client, &policy).await;
        let code = match &result {
            Ok(_) => 0,
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => 2,
            Err(_) => 4,
        };
        client.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        result
    })
    .await;
    let mut target = target??;
    tokio::io::copy_bidirectional(&mut client, &mut target).await?;
    Ok(())
}

async fn authenticate(client: &mut TcpStream) -> io::Result<()> {
    if client.read_u8().await? != 5 {
        return Err(invalid_request());
    }
    let count = client.read_u8().await?;
    let mut methods = vec![0; usize::from(count)];
    client.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        client.write_all(&[5, 255]).await?;
        return Err(invalid_request());
    }
    client.write_all(&[5, 0]).await
}

async fn connect_target(client: &mut TcpStream, policy: &PortPolicy) -> io::Result<TcpStream> {
    let mut request = [0; 4];
    client.read_exact(&mut request).await?;
    let [5, 1, 0, address_kind] = request else {
        return Err(invalid_request());
    };
    let target = TargetAddress::read(client, address_kind).await?;
    let port = client.read_u16().await?;
    let addresses = target.resolve(port).await?;
    if addresses.iter().any(|address| {
        !allowed_ip(address.ip())
            || (address.ip().to_canonical().is_loopback() && policy.is_protected(address.port()))
    }) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    TcpStream::connect(addresses.as_slice()).await
}

enum TargetAddress {
    Ip(IpAddr),
    Domain(String),
}

impl TargetAddress {
    async fn read(client: &mut TcpStream, kind: u8) -> io::Result<Self> {
        match kind {
            1 => {
                let mut octets = [0; 4];
                client.read_exact(&mut octets).await?;
                Ok(Self::Ip(Ipv4Addr::from(octets).into()))
            }
            4 => {
                let mut octets = [0; 16];
                client.read_exact(&mut octets).await?;
                Ok(Self::Ip(Ipv6Addr::from(octets).into()))
            }
            3 => {
                let length = client.read_u8().await?;
                let mut bytes = vec![0; usize::from(length)];
                client.read_exact(&mut bytes).await?;
                let host = String::from_utf8(bytes).map_err(|_| invalid_request())?;
                Ok(Self::Domain(host))
            }
            _ => Err(invalid_request()),
        }
    }

    pub async fn resolve(self, port: u16) -> io::Result<Vec<SocketAddr>> {
        match self {
            Self::Ip(ip) => Ok(vec![SocketAddr::new(ip, port)]),
            Self::Domain(host) if allowed_hostname(&host) => {
                Ok(lookup_host((host.as_str(), port)).await?.collect())
            }
            Self::Domain(_) => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }
}

fn invalid_request() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn request(proxy: &BrowserNetwork, ip: [u8; 4], port: u16) -> (TcpStream, u8) {
        let mut stream = TcpStream::connect(proxy.address).await.unwrap();
        stream.write_all(&[5, 1, 0]).await.unwrap();
        let mut greeting = [0; 2];
        stream.read_exact(&mut greeting).await.unwrap();
        assert_eq!(greeting, [5, 0]);
        let [high, low] = port.to_be_bytes();
        let [a, b, c, d] = ip;
        stream
            .write_all(&[5, 1, 0, 1, a, b, c, d, high, low])
            .await
            .unwrap();
        let mut reply = [0; 10];
        stream.read_exact(&mut reply).await.unwrap();
        (stream, reply[1])
    }

    async fn request_ipv6(proxy: &BrowserNetwork, ip: [u8; 16], port: u16) -> (TcpStream, u8) {
        let mut stream = TcpStream::connect(proxy.address).await.unwrap();
        stream.write_all(&[5, 1, 0]).await.unwrap();
        let mut greeting = [0; 2];
        stream.read_exact(&mut greeting).await.unwrap();
        assert_eq!(greeting, [5, 0]);
        let mut req = Vec::with_capacity(22);
        req.extend_from_slice(&[5, 1, 0, 4]);
        req.extend_from_slice(&ip);
        req.extend_from_slice(&port.to_be_bytes());
        stream.write_all(&req).await.unwrap();
        let mut reply = [0; 10];
        stream.read_exact(&mut reply).await.unwrap();
        (stream, reply[1])
    }

    async fn request_domain(proxy: &BrowserNetwork, host: &str, port: u16) -> (TcpStream, u8) {
        let mut stream = TcpStream::connect(proxy.address).await.unwrap();
        stream.write_all(&[5, 1, 0]).await.unwrap();
        let mut greeting = [0; 2];
        stream.read_exact(&mut greeting).await.unwrap();
        assert_eq!(greeting, [5, 0]);
        let host_bytes = host.as_bytes();
        let mut req = Vec::with_capacity(7 + host_bytes.len());
        req.extend_from_slice(&[5, 1, 0, 3, u8::try_from(host_bytes.len()).unwrap()]);
        req.extend_from_slice(host_bytes);
        req.extend_from_slice(&port.to_be_bytes());
        stream.write_all(&req).await.unwrap();
        let mut reply = [0; 10];
        stream.read_exact(&mut reply).await.unwrap();
        (stream, reply[1])
    }

    #[tokio::test]
    async fn proxy_blocks_metadata_and_debugging_but_relays_local_dev_traffic() {
        let proxy = BrowserNetwork::bind().await.unwrap();
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = server.local_addr().unwrap().port();
        assert_eq!(request(&proxy, [169, 254, 169, 254], 80).await.1, 2);
        assert_eq!(
            request(&proxy, [127, 0, 0, 1], proxy.address.port())
                .await
                .1,
            2
        );

        let (mut stream, status) = request(&proxy, [127, 0, 0, 1], port).await;
        assert_eq!(status, 0);
        let (mut target, _) = server.accept().await.unwrap();
        target.write_all(b"local page").await.unwrap();
        let mut received = [0; 10];
        stream.read_exact(&mut received).await.unwrap();
        assert_eq!(&received, b"local page");

        proxy.block_debugging_port(port);
        assert_eq!(request(&proxy, [127, 0, 0, 1], port).await.1, 2);
    }

    #[tokio::test]
    async fn proxy_blocks_dynamic_protected_ports_and_ignores_zero() {
        let main_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let main_port = main_listener.local_addr().unwrap().port();
        let ssh_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let ssh_port = ssh_listener.local_addr().unwrap().port();
        let debug_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let debug_port = debug_listener.local_addr().unwrap().port();
        let dev_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let dev_port = dev_listener.local_addr().unwrap().port();

        let shared_ports = Arc::new(RwLock::new(BTreeSet::new()));
        insert_protected_port(&shared_ports, 0);
        insert_protected_port(&shared_ports, main_port);

        let proxy = BrowserNetwork::bind_with_protected_ports(Arc::clone(&shared_ports))
            .await
            .unwrap();
        proxy.block_debugging_port(debug_port);

        assert!(!shared_ports.read().unwrap().contains(&0));
        assert_eq!(request(&proxy, [127, 0, 0, 1], 0).await.1, 2);
        assert_eq!(
            request_ipv6(&proxy, Ipv6Addr::LOCALHOST.octets(), 0)
                .await
                .1,
            2
        );
        assert_eq!(request(&proxy, [127, 0, 0, 1], main_port).await.1, 2);
        assert_eq!(
            request_ipv6(&proxy, Ipv6Addr::LOCALHOST.octets(), main_port)
                .await
                .1,
            2
        );
        assert_eq!(
            request_ipv6(
                &proxy,
                Ipv4Addr::LOCALHOST.to_ipv6_mapped().octets(),
                main_port
            )
            .await
            .1,
            2
        );
        assert_eq!(request_domain(&proxy, "localhost", main_port).await.1, 2);
        assert_eq!(request(&proxy, [127, 0, 0, 1], debug_port).await.1, 2);
        assert_eq!(
            request(&proxy, [127, 0, 0, 1], proxy.address.port())
                .await
                .1,
            2
        );

        let (mut ssh_stream, ssh_status_before) = request(&proxy, [127, 0, 0, 1], ssh_port).await;
        assert_eq!(ssh_status_before, 0);
        let (mut ssh_accepted, _) = ssh_listener.accept().await.unwrap();
        ssh_accepted.write_all(b"pre").await.unwrap();
        let mut pre_buf = [0; 3];
        ssh_stream.read_exact(&mut pre_buf).await.unwrap();
        assert_eq!(&pre_buf, b"pre");

        assert!(insert_protected_port(&shared_ports, 0));
        assert!(insert_protected_port(&shared_ports, ssh_port));
        assert!(!shared_ports.read().unwrap().contains(&0));

        assert_eq!(request(&proxy, [127, 0, 0, 1], ssh_port).await.1, 2);
        assert_eq!(
            request_ipv6(&proxy, Ipv6Addr::LOCALHOST.octets(), ssh_port)
                .await
                .1,
            2
        );
        assert_eq!(
            request_ipv6(
                &proxy,
                Ipv4Addr::LOCALHOST.to_ipv6_mapped().octets(),
                ssh_port
            )
            .await
            .1,
            2
        );
        assert_eq!(request_domain(&proxy, "localhost", ssh_port).await.1, 2);
        assert_eq!(request(&proxy, [127, 0, 0, 1], main_port).await.1, 2);

        let (mut dev_stream, dev_status) = request(&proxy, [127, 0, 0, 1], dev_port).await;
        assert_eq!(dev_status, 0);
        let (mut dev_accepted, _) = dev_listener.accept().await.unwrap();
        dev_accepted.write_all(b"dev").await.unwrap();
        let mut dev_buf = [0; 3];
        dev_stream.read_exact(&mut dev_buf).await.unwrap();
        assert_eq!(&dev_buf, b"dev");
    }

    #[tokio::test]
    async fn proxy_fails_closed_when_protected_ports_lock_is_poisoned() {
        let dev_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let dev_port = dev_listener.local_addr().unwrap().port();
        let shared_ports = Arc::new(RwLock::new(BTreeSet::new()));
        let proxy = BrowserNetwork::bind_with_protected_ports(Arc::clone(&shared_ports))
            .await
            .unwrap();

        let poison_target = Arc::clone(&shared_ports);
        let handle = std::thread::spawn(move || {
            let _guard = poison_target.write().unwrap();
            panic!("poison protected_ports lock");
        });
        assert!(handle.join().is_err());
        assert!(shared_ports.is_poisoned());
        assert!(!insert_protected_port(&shared_ports, dev_port));

        assert_eq!(request(&proxy, [127, 0, 0, 1], dev_port).await.1, 2);
        assert_eq!(
            request_ipv6(&proxy, Ipv6Addr::LOCALHOST.octets(), dev_port)
                .await
                .1,
            2
        );
        assert_eq!(
            request_ipv6(
                &proxy,
                Ipv4Addr::LOCALHOST.to_ipv6_mapped().octets(),
                dev_port
            )
            .await
            .1,
            2
        );
    }
}
