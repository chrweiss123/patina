// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests: a fake AI server on 127.0.0.1 (a port of the system's choosing), never the real
//! network. It speaks just enough of both APIs, streamed: Ollama (`POST /api/chat` as lines of
//! JSON, `GET /api/tags`, `POST /api/embed` with a [`vector`] per input) and OpenAI
//! (`POST /v1/chat/completions` as server-sent events, `GET /v1/models`), and a BookStack
//! wiki's `POST /api/pages` for the upload of documents. One thread answers one connection at
//! a time; dropping the server stops it.
//!
//! The answer is [`Server::set_reply`]'s text, sent in pieces of a few characters. With
//! [`Server::hold`] the server sends the first piece and then waits until released (or the
//! client goes away): a request that is cancelled meanwhile.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Runs `jobs` the chat or the agent started, as their threads would, and feeds the messages
/// they produced to the app.
pub fn run_jobs(app: &mut crate::App, jobs: Vec<crate::modules::ai::chat_app::Job>) {
    for job in jobs {
        let mut messages = Vec::new();
        job(&mut |message| messages.push(message));
        for message in messages {
            let _ = app.update(message);
        }
    }
}

/// Runs the work the chat started until none is left.
pub fn run_all(app: &mut crate::App) {
    for _ in 0..20 {
        let jobs = std::mem::take(&mut app.ai.jobs);
        if jobs.is_empty() {
            return;
        }
        run_jobs(app, jobs);
    }
    panic!("the work never ends");
}

/// A request as the server got it (header names in lower case).
#[derive(Clone, Debug)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Default)]
struct Shared {
    reply: Mutex<String>,
    seen: Mutex<Vec<Seen>>,
    connections: AtomicUsize,
    hold: AtomicBool,
    stop: AtomicBool,
}

/// The length of the fake embeddings.
pub const DIMS: usize = 16;

/// The fake embedding of `text`: its words (lower case, split at what is not a letter or
/// digit) counted into [`DIMS`] buckets by a fixed hash, so texts that share words are close.
pub fn vector(text: &str) -> Vec<f32> {
    let mut vector = vec![0.0; DIMS];
    for word in text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        let hash = word.bytes().fold(2_166_136_261_u32, |hash, b| {
            (hash ^ u32::from(b)).wrapping_mul(16_777_619)
        });
        vector[hash as usize % DIMS] += 1.0;
    }
    vector
}

pub struct Server {
    port: u16,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        listener.set_nonblocking(true).expect("non-blocking");
        let port = listener.local_addr().expect("its address").port();
        let shared = Arc::new(Shared::default());
        *shared.reply.lock().unwrap() = "Hello from the fake server.".into();
        let state = shared.clone();
        let thread = std::thread::spawn(move || {
            while !state.stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        state.connections.fetch_add(1, Ordering::Relaxed);
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        answer(stream, &state);
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        });
        Server {
            port,
            shared,
            thread: Some(thread),
        }
    }

    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn set_reply(&self, text: &str) {
        *self.shared.reply.lock().unwrap() = text.to_owned();
    }

    /// After the first piece the answer waits (until [`Server::release`]).
    pub fn hold(&self) {
        self.shared.hold.store(true, Ordering::Relaxed);
    }

    pub fn release(&self) {
        self.shared.hold.store(false, Ordering::Relaxed);
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.shared.seen.lock().unwrap().clone()
    }

    /// Connections accepted so far.
    pub fn connections(&self) -> usize {
        self.shared.connections.load(Ordering::Relaxed)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.hold.store(false, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn read_request(stream: &TcpStream) -> Option<Seen> {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first).ok()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':')?;
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
    }
    let length: usize = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length.min(4 << 20)];
    reader.read_exact(&mut body).ok()?;
    Some(Seen {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn answer(mut stream: TcpStream, state: &Shared) {
    let Some(seen) = read_request(&stream) else {
        return;
    };
    state.seen.lock().unwrap().push(seen.clone());
    let reply = state.reply.lock().unwrap().clone();
    let pieces: Vec<String> = reply
        .chars()
        .collect::<Vec<_>>()
        .chunks(5)
        .map(|chunk| chunk.iter().collect())
        .collect();
    let json = |value: serde_json::Value| value.to_string();
    let (content_type, lines): (&str, Vec<String>) = match (
        seen.method.as_str(),
        seen.path.as_str(),
    ) {
        ("GET", "/api/tags") => (
            "application/json",
            vec![json(
                serde_json::json!({"models": [{"name": "llama3:8b"}, {"name": "qwen2.5:7b"}]}),
            )],
        ),
        ("GET", "/v1/models") => (
            "application/json",
            vec![json(
                serde_json::json!({"data": [{"id": "gpt-test"}, {"id": "gpt-mini"}]}),
            )],
        ),
        ("POST", "/api/embed") => {
            let body: serde_json::Value = serde_json::from_str(&seen.body).unwrap_or_default();
            let embeddings: Vec<Vec<f32>> = body["input"]
                .as_array()
                .map(|inputs| {
                    inputs
                        .iter()
                        .map(|input| vector(input.as_str().unwrap_or_default()))
                        .collect()
                })
                .unwrap_or_default();
            (
                "application/json",
                vec![json(serde_json::json!({"embeddings": embeddings}))],
            )
        }
        ("POST", "/api/chat") => {
            let mut lines: Vec<String> = pieces
                .iter()
                .map(|piece| {
                    json(serde_json::json!({"message": {"role": "assistant", "content": piece}, "done": false}))
                        + "\n"
                })
                .collect();
            lines.push(json(serde_json::json!({"done": true})) + "\n");
            ("application/x-ndjson", lines)
        }
        ("POST", "/v1/chat/completions") => {
            let mut lines: Vec<String> = pieces
                .iter()
                .map(|piece| {
                    format!(
                        "data: {}\n\n",
                        json(serde_json::json!({"choices": [{"delta": {"content": piece}}]}))
                    )
                })
                .collect();
            lines.push("data: [DONE]\n\n".into());
            ("text/event-stream", lines)
        }
        // A BookStack wiki's new page (the upload of `docs_app.rs`).
        ("POST", "/api/pages") => (
            "application/json",
            vec![json(
                serde_json::json!({"id": 42, "slug": "restart-nginx", "book_slug": "ops"}),
            )],
        ),
        // A Confluence site's new page (`docs_confluence.rs`); the `base` it names is ignored.
        ("POST", "/rest/api/content") => (
            "application/json",
            vec![json(serde_json::json!({
                "id": "98765",
                "_links": {
                    "webui": "/spaces/OPS/pages/98765/Restart+nginx",
                    "base": "https://elsewhere.example.org/wiki"
                }
            }))],
        ),
        _ => {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return;
        }
    };
    let head =
        format!("HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n");
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    for (index, line) in lines.iter().enumerate() {
        if stream.write_all(line.as_bytes()).is_err() || stream.flush().is_err() {
            return;
        }
        if index == 0 {
            while state.hold.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}
