use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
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

impl BrowserNetwork {
    pub async fn bind() -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let debugging_port = Arc::new(AtomicU16::new(0));
        let task = tokio::spawn(Self::serve(
            listener,
            Arc::clone(&debugging_port),
            address.port(),
        ));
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

    async fn serve(listener: TcpListener, debugging_port: Arc<AtomicU16>, proxy_port: u16) {
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                    let Ok((stream, _)) = accepted else { return };
                    let protected_ports = [proxy_port, debugging_port.load(Ordering::Relaxed)];
                    connections.spawn(proxy_connection(stream, protected_ports));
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

async fn proxy_connection(mut client: TcpStream, protected_ports: [u16; 2]) -> io::Result<()> {
    let target = tokio::time::timeout(CONNECT_TIMEOUT, async {
        authenticate(&mut client).await?;
        let result = connect_target(&mut client, protected_ports).await;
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

async fn connect_target(
    client: &mut TcpStream,
    protected_ports: [u16; 2],
) -> io::Result<TcpStream> {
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
            || (address.ip().to_canonical().is_loopback()
                && protected_ports.contains(&address.port()))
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

    async fn resolve(self, port: u16) -> io::Result<Vec<SocketAddr>> {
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
}
