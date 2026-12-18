//! A board in a test: a loopback HTTP/1.1 server that records every request and answers each connection with the
//! next answer of its script. Past the script, it records the request and never answers.

use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    /// The path and query.
    pub target: String,
    /// Lowercase names.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("a JSON body")
    }
}

pub enum Answer {
    Full {
        status: u16,
        content_type: &'static str,
        body: Vec<u8>,
    },
    /// An event stream, chunk by chunk, then its end, or with `end: false`, a dropped connection.
    Stream { chunks: Vec<String>, end: bool },
}

impl Answer {
    pub fn json(status: u16, body: Value) -> Answer {
        Answer::Full {
            status,
            content_type: "application/json",
            body: body.to_string().into_bytes(),
        }
    }
}

pub struct Server {
    pub url: String,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    /// A server whose board is mounted at `/api/board`.
    pub async fn start(script: Vec<Answer>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let url = format!("http://{}/api/board", listener.local_addr().expect("address"));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        tokio::spawn(async move {
            let mut script = script.into_iter();
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, script.next(), Arc::clone(&recorded)));
            }
        });
        Server { url, requests }
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().expect("requests").clone()
    }
}

async fn serve(mut socket: TcpStream, answer: Option<Answer>, recorded: Arc<Mutex<Vec<Request>>>) {
    let request = read_request(&mut socket).await;
    recorded.lock().expect("requests").push(request);
    match answer {
        None => std::future::pending::<()>().await,
        Some(Answer::Full {
            status,
            content_type,
            body,
        }) => {
            let head = format!(
                "HTTP/1.1 {status} Answer\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(head.as_bytes()).await.expect("head");
            socket.write_all(&body).await.expect("body");
        }
        Some(Answer::Stream { chunks, end }) => {
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n";
            socket.write_all(head.as_bytes()).await.expect("head");
            for chunk in chunks {
                let chunk = format!("{:x}\r\n{chunk}\r\n", chunk.len());
                socket.write_all(chunk.as_bytes()).await.expect("chunk");
                socket.flush().await.expect("flush");
            }
            if end {
                socket.write_all(b"0\r\n\r\n").await.expect("end");
            }
        }
    }
}

async fn read_request(socket: &mut TcpStream) -> Request {
    let mut buffer = Vec::new();
    let mut chunk = [0; 4096];
    let head_end = loop {
        if let Some(at) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        let read = socket.read(&mut chunk).await.expect("read");
        assert!(read > 0, "the connection closed before its request");
        buffer.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let method = first.next().unwrap_or_default().to_string();
    let target = first.next().unwrap_or_default().to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    let mut body = buffer[head_end + 4..].to_vec();
    while body.len() < length {
        let read = socket.read(&mut chunk).await.expect("read");
        assert!(read > 0, "the connection closed before its body");
        body.extend_from_slice(&chunk[..read]);
    }
    Request {
        method,
        target,
        headers,
        body,
    }
}
