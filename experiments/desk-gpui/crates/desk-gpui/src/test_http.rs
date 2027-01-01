use desk_protocol::{DeskClient, DeskConfig};
use serde_json::Value;
use std::io::ErrorKind;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

pub(crate) struct Server {
    listener: TcpListener,
    pub(crate) client: DeskClient,
}

impl Server {
    pub(crate) async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client =
            DeskClient::new(DeskConfig::new(url.as_str(), "t".repeat(32)).unwrap()).unwrap();
        Self { listener, client }
    }

    pub(crate) async fn request(&self, method: &str, path: &str) -> (TcpStream, Vec<u8>) {
        let (socket, request, body) = self.read_request().await;
        assert_eq!(request, format!("{method} {path} HTTP/1.1"));
        (socket, body)
    }

    pub(crate) async fn read_request(&self) -> (TcpStream, String, Vec<u8>) {
        let (mut socket, _) = self.listener.accept().await.unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        let request = line.trim_end().to_owned();
        let mut len = None;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some((header, value)) = line.split_once(':')
                && header.eq_ignore_ascii_case("content-length")
            {
                len = Some(value.trim().parse().unwrap());
            }
        }
        let mut bytes = vec![0; len.unwrap_or(0)];
        reader.read_exact(&mut bytes).await.unwrap();
        (socket, request, bytes)
    }

    pub(crate) async fn post(&self, path: &str) -> (TcpStream, Value) {
        let (socket, bytes) = self.request("POST", path).await;
        (socket, serde_json::from_slice(&bytes).unwrap())
    }

    pub(crate) fn no_more(self) {
        assert_eq!(
            self.listener
                .into_std()
                .unwrap()
                .accept()
                .unwrap_err()
                .kind(),
            ErrorKind::WouldBlock
        );
    }
}

pub(crate) async fn respond(mut socket: TcpStream, status: &str, json: &str) {
    socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{json}", json.len()).as_bytes()).await.unwrap();
}
