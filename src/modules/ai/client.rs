// SPDX-License-Identifier: GPL-3.0-or-later
//! The HTTP client of the AI assistant: sends an [`Approved`] request (nothing else) to Ollama or
//! an OpenAI-compatible API and reads the answer, streamed, as it comes.
//!
//! Blocking: call it on a background thread. HTTPS with the system's trusted certificates, or
//! plain HTTP to this computer (the gate allows nothing else); no redirects, no cookies, a proxy
//! from the environment only for HTTPS, a cap on everything read. A request can be cancelled
//! while the answer streams in (checked between the pieces); a request still waiting for the
//! provider's first byte ends with its timeout, its answer is then dropped.
//!
//! The API key goes into the `Authorization` header and nowhere else; an error text of the
//! provider that repeats it has it replaced by `***`.

use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use serde_json::{json, Value};
use ureq::tls::RootCerts;

use super::gate::{Approved, Purpose};
use super::provider::{valid_model, Kind};
use crate::plugin::secret::Token;
use crate::updater::{tls_config, Timeouts};

/// The most read of one answer (raw bytes, with the JSON around the text).
pub const MAX_RAW: u64 = 4 << 20;
/// The most text kept of one answer; the rest is cut off.
pub const MAX_TEXT: usize = 256 << 10;
/// The longest line of a streamed answer.
const MAX_LINE: usize = 256 << 10;
/// At most this many models are listed.
pub const MAX_MODELS: usize = 500;
/// The most numbers in one embedding vector.
pub const MAX_DIMS: usize = 8192;
/// The longest error text shown.
const MAX_ERROR_CHARS: usize = 200;

const CHAT_TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(10),
    // A local model may take long to load before its first word.
    read: Duration::from_secs(180),
    total: Duration::from_secs(600),
};
const EMBED_TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(10),
    // The model may have to be loaded first.
    read: Duration::from_secs(120),
    total: Duration::from_secs(300),
};
const MODEL_TIMEOUTS: Timeouts = Timeouts {
    connect: Duration::from_secs(10),
    read: Duration::from_secs(20),
    total: Duration::from_secs(30),
};

/// Who wrote a message of a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    System,
    User,
    Assistant,
}

impl Role {
    fn id(self) -> &'static str {
        match self {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

/// One message of a chat as it is sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

/// What came back.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// The text of a chat answer; `cut`: longer than [`MAX_TEXT`].
    Text { text: String, cut: bool },
    /// The provider's models, sorted.
    Models(Vec<String>),
    /// One vector per text sent, in the same order, all of the same length.
    Embeddings(Vec<Vec<f32>>),
}

// The numbers of embeddings are finite (`read_embeddings` refuses others), so equality is total.
impl Eq for Answer {}

/// Why a request failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiError {
    /// No connection (name not found, refused, unreachable).
    Connect,
    Timeout,
    /// The certificate was not accepted.
    Tls,
    /// The provider answered with an error status (and maybe a text of its own).
    Status(u16, String),
    /// The answer is not what the API returns.
    BadReply,
    /// The answer is larger than Patina reads.
    TooLarge,
    /// The user cancelled it.
    Cancelled,
    Other(String),
}

impl AiError {
    pub fn message(&self) -> String {
        match self {
            AiError::Connect => {
                crate::modules::ai::t("the-ai-provider-could-not-be-reached").to_owned()
            }
            AiError::Timeout => {
                crate::modules::ai::t("the-ai-provider-did-not-answer-in-time").to_owned()
            }
            AiError::Tls => {
                crate::modules::ai::t("the-ai-provider-s-certificate-was-not-accepted").to_owned()
            }
            AiError::Status(status, text) if text.is_empty() => crate::modules::ai::ta(
                "the-ai-provider-answered-with-error-status",
                &[("status", &status.to_string())],
            ),
            AiError::Status(status, text) => crate::modules::ai::ta(
                "the-ai-provider-answered-with-error-status-2",
                &[("status", &status.to_string()), ("text", text)],
            ),
            AiError::BadReply => {
                crate::modules::ai::t("the-ai-provider-s-answer-could-not-be-read").to_owned()
            }
            AiError::TooLarge => {
                crate::modules::ai::t("the-ai-provider-s-answer-is-too-large").to_owned()
            }
            AiError::Cancelled => crate::modules::ai::t("cancelled").to_owned(),
            AiError::Other(text) => {
                crate::modules::ai::ta("the-request-failed-error", &[("error", text)])
            }
        }
    }

    /// The word in the request log.
    pub fn id(&self) -> &'static str {
        match self {
            AiError::Connect => "unreachable",
            AiError::Timeout => "timeout",
            AiError::Tls => "tls",
            AiError::Status(..) => "error-status",
            AiError::BadReply => "bad-reply",
            AiError::TooLarge => "too-large",
            AiError::Cancelled => "cancelled",
            AiError::Other(_) => "failed",
        }
    }
}

/// The result of one request with the bytes it moved (bodies only), for the request log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exchange {
    pub result: Result<Answer, AiError>,
    pub sent: u64,
    pub received: u64,
}

/// The JSON body of a chat request.
pub fn chat_body(model: &str, messages: &[ChatMessage]) -> String {
    let messages: Vec<Value> = messages
        .iter()
        .map(|message| json!({"role": message.role.id(), "content": message.content}))
        .collect();
    json!({"model": model, "messages": messages, "stream": true}).to_string()
}

/// The JSON body of an embedding request.
pub fn embed_body(model: &str, messages: &[ChatMessage]) -> String {
    let input: Vec<&str> = messages
        .iter()
        .map(|message| message.content.as_str())
        .collect();
    json!({"model": model, "input": input}).to_string()
}

/// The URL of `path` of the API at `base`: Ollama's paths start at the server, an OpenAI base
/// without a path gets `/v1`.
fn api_url(kind: Kind, base: &str, purpose: Purpose) -> String {
    match (kind, purpose) {
        (Kind::Ollama, Purpose::Chat | Purpose::Docs | Purpose::Agent) => {
            format!("{base}/api/chat")
        }
        (Kind::Ollama, Purpose::Models) => format!("{base}/api/tags"),
        (Kind::Ollama, Purpose::Embed) => format!("{base}/api/embed"),
        (Kind::OpenAi, purpose) => {
            let has_path = !crate::urlhost::split(base)
                .tail
                .trim_matches('/')
                .is_empty();
            let root = if has_path {
                base.to_owned()
            } else {
                format!("{base}/v1")
            };
            match purpose {
                Purpose::Chat | Purpose::Docs | Purpose::Agent => {
                    format!("{root}/chat/completions")
                }
                Purpose::Models => format!("{root}/models"),
                Purpose::Embed => format!("{root}/embeddings"),
            }
        }
    }
}

fn roots() -> RootCerts {
    static ROOTS: OnceLock<RootCerts> = OnceLock::new();
    ROOTS
        .get_or_init(|| crate::plugin_net::system_roots().unwrap_or(RootCerts::WebPki))
        .clone()
}

pub(super) fn agent(secure: bool, timeouts: Timeouts) -> ureq::Agent {
    let builder = ureq::Agent::config_builder()
        .tls_config(tls_config(roots()))
        .https_only(secure)
        // Plain HTTP only goes to this computer: never through a proxy. Tests use no proxy.
        .proxy(if secure && !cfg!(test) {
            ureq::Proxy::try_from_env()
        } else {
            None
        })
        .max_redirects(0)
        .save_redirect_history(false)
        .http_status_as_error(false);
    timeouts
        .apply(builder)
        .user_agent(format!("patina/{} ai", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent()
}

fn transport_error(error: &ureq::Error) -> AiError {
    use std::io::ErrorKind;
    match error {
        ureq::Error::Timeout(_) => AiError::Timeout,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => AiError::Tls,
        ureq::Error::Io(io)
            if io
                .get_ref()
                .is_some_and(|inner| inner.is::<rustls::Error>()) =>
        {
            AiError::Tls
        }
        ureq::Error::Io(io) if io.kind() == ErrorKind::TimedOut => AiError::Timeout,
        ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::ConnectProxyFailed(_) => AiError::Connect,
        ureq::Error::Io(io)
            if matches!(
                io.kind(),
                ErrorKind::ConnectionRefused
                    | ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::NotConnected
                    | ErrorKind::HostUnreachable
                    | ErrorKind::NetworkUnreachable
            ) =>
        {
            AiError::Connect
        }
        ureq::Error::BodyExceedsLimit(_) | ureq::Error::LargeResponseHeader(..) => {
            AiError::TooLarge
        }
        other => AiError::Other(other.to_string()),
    }
}

/// A text of the provider as it may be shown: one line, without hidden characters, short, and
/// without the key.
fn shown_text(text: &str, key: Option<&Token>) -> String {
    let text = match key {
        Some(key) => text.replace(key.expose(), "***"),
        None => text.to_owned(),
    };
    crate::cleantext::one_line_max(&text, MAX_ERROR_CHARS)
}

/// The error text in a JSON error body (`{"error": "…"}` or `{"error": {"message": "…"}}`).
fn error_text(value: &Value) -> Option<&str> {
    let error = value.get("error")?;
    error
        .as_str()
        .or_else(|| error.get("message").and_then(Value::as_str))
}

/// Sends `approved` and reads the answer; the text of a chat answer goes to `on_text` piece by
/// piece as it streams in. `cancel` ends the reading when set.
pub fn execute(
    approved: &Approved,
    key: Option<&Token>,
    cancel: &AtomicBool,
    on_text: &mut dyn FnMut(&str),
) -> Exchange {
    let request = approved.request();
    let endpoint = approved.endpoint();
    let kind = request.provider.kind;
    let url = api_url(kind, &endpoint.base, request.purpose);
    let auth = key.map(|key| format!("Bearer {}", key.expose()));
    let (result, sent) = match request.purpose {
        Purpose::Chat | Purpose::Docs | Purpose::Agent => {
            let body = chat_body(&request.provider.model, &request.messages);
            let mut call = agent(endpoint.secure, CHAT_TIMEOUTS)
                .post(&url)
                .header("Content-Type", "application/json")
                .header(
                    "Accept",
                    "application/x-ndjson, text/event-stream, application/json",
                );
            if let Some(auth) = &auth {
                call = call.header("Authorization", auth);
            }
            (call.send(body.as_bytes()), body.len() as u64)
        }
        Purpose::Embed => {
            let body = embed_body(&request.provider.model, &request.messages);
            let mut call = agent(endpoint.secure, EMBED_TIMEOUTS)
                .post(&url)
                .header("Content-Type", "application/json")
                .header("Accept", "application/json");
            if let Some(auth) = &auth {
                call = call.header("Authorization", auth);
            }
            (call.send(body.as_bytes()), body.len() as u64)
        }
        Purpose::Models => {
            let mut call = agent(endpoint.secure, MODEL_TIMEOUTS)
                .get(&url)
                .header("Accept", "application/json");
            if let Some(auth) = &auth {
                call = call.header("Authorization", auth);
            }
            (call.call(), 0)
        }
    };
    let mut response = match result {
        Ok(response) => response,
        Err(error) => {
            return Exchange {
                result: Err(transport_error(&error)),
                sent,
                received: 0,
            }
        }
    };
    let status = response.status().as_u16();
    let mut counted = Counted {
        inner: response.body_mut().with_config().limit(MAX_RAW).reader(),
        read: 0,
    };
    let result = if status != 200 {
        let mut body = Vec::new();
        let _ = (&mut counted).take(16 << 10).read_to_end(&mut body);
        let text = serde_json::from_slice::<Value>(&body)
            .ok()
            .and_then(|value| error_text(&value).map(|text| shown_text(text, key)))
            .unwrap_or_default();
        Err(AiError::Status(status, text))
    } else {
        match request.purpose {
            Purpose::Chat | Purpose::Docs | Purpose::Agent => {
                read_chat(kind, &mut counted, cancel, on_text, key)
            }
            Purpose::Models => read_models(kind, &mut counted),
            Purpose::Embed => read_embeddings(&mut counted, request.messages.len()),
        }
    };
    Exchange {
        result,
        sent,
        received: counted.read,
    }
}

/// A reader that counts what it read.
struct Counted<R> {
    inner: R,
    read: u64,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read += n as u64;
        Ok(n)
    }
}

fn read_error(error: &std::io::Error) -> AiError {
    match error.kind() {
        std::io::ErrorKind::TimedOut => AiError::Timeout,
        _ if error.to_string().contains("limit") => AiError::TooLarge,
        _ => AiError::Connect,
    }
}

/// The next line (without its line break), at most [`MAX_LINE`] bytes (the rest of a longer
/// line is skipped); `None` at the end.
fn next_line(reader: &mut impl BufRead) -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let mut any = false;
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(any.then_some(line));
        }
        any = true;
        let (used, done) = match memchr::memchr(b'\n', buf) {
            Some(at) => (at + 1, true),
            None => (buf.len(), false),
        };
        let room = MAX_LINE.saturating_sub(line.len());
        let take = if done { used - 1 } else { used };
        line.extend_from_slice(&buf[..take.min(room)]);
        reader.consume(used);
        if done {
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(Some(line));
        }
    }
}

/// The text so far, capped.
struct Collected {
    text: String,
    cut: bool,
}

impl Collected {
    fn push(&mut self, piece: &str, on_text: &mut dyn FnMut(&str)) {
        if self.cut || piece.is_empty() {
            return;
        }
        let room = MAX_TEXT.saturating_sub(self.text.len());
        let piece = if piece.len() > room {
            self.cut = true;
            crate::cleantext::cut_bytes(piece, room)
        } else {
            piece
        };
        self.text.push_str(piece);
        on_text(piece);
    }
}

/// Reads a streamed chat answer: Ollama's lines of JSON, or OpenAI's server-sent events (or one
/// JSON body from a server that does not stream).
pub fn read_chat(
    kind: Kind,
    reader: &mut impl Read,
    cancel: &AtomicBool,
    on_text: &mut dyn FnMut(&str),
    key: Option<&Token>,
) -> Result<Answer, AiError> {
    let mut reader = BufReader::new(reader);
    let mut collected = Collected {
        text: String::new(),
        cut: false,
    };
    // Lines that are no event: a JSON body of a server that does not stream.
    let mut plain = Vec::new();
    let mut events = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(AiError::Cancelled);
        }
        // Nothing more is kept: the rest is not read.
        if collected.cut {
            break;
        }
        let line = match next_line(&mut reader) {
            Ok(Some(line)) => line,
            Ok(None) => break,
            // A streamed answer whose JSON outgrows the raw limit keeps its text, cut.
            Err(error) if read_error(&error) == AiError::TooLarge && !collected.text.is_empty() => {
                collected.cut = true;
                break;
            }
            Err(error) => return Err(read_error(&error)),
        };
        let line = String::from_utf8_lossy(&line);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match kind {
            Kind::Ollama => {
                let value: Value = serde_json::from_str(line).map_err(|_| AiError::BadReply)?;
                if let Some(text) = error_text(&value) {
                    return Err(AiError::Status(200, shown_text(text, key)));
                }
                if let Some(piece) = value.pointer("/message/content").and_then(Value::as_str) {
                    collected.push(piece, on_text);
                }
                if value.get("done").and_then(Value::as_bool) == Some(true) {
                    break;
                }
            }
            Kind::OpenAi => {
                if let Some(data) = line.strip_prefix("data:") {
                    events = true;
                    let data = data.trim();
                    if data == "[DONE]" {
                        break;
                    }
                    let value: Value = serde_json::from_str(data).map_err(|_| AiError::BadReply)?;
                    if let Some(text) = error_text(&value) {
                        return Err(AiError::Status(200, shown_text(text, key)));
                    }
                    if let Some(piece) = value
                        .pointer("/choices/0/delta/content")
                        .and_then(Value::as_str)
                    {
                        collected.push(piece, on_text);
                    }
                } else if !line.starts_with(':') && !line.starts_with("event:") && !events {
                    if plain.len() + line.len() > MAX_RAW as usize {
                        return Err(AiError::TooLarge);
                    }
                    plain.extend_from_slice(line.as_bytes());
                }
            }
        }
    }
    if !events && kind == Kind::OpenAi {
        let value: Value = serde_json::from_slice(&plain).map_err(|_| AiError::BadReply)?;
        if let Some(text) = error_text(&value) {
            return Err(AiError::Status(200, shown_text(text, key)));
        }
        let text = value
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .ok_or(AiError::BadReply)?;
        collected.push(text, on_text);
    }
    Ok(Answer::Text {
        text: collected.text,
        cut: collected.cut,
    })
}

/// Reads a model list: Ollama's `models[].name`, OpenAI's `data[].id`.
pub fn read_models(kind: Kind, reader: &mut impl Read) -> Result<Answer, AiError> {
    let mut body = Vec::new();
    reader
        .read_to_end(&mut body)
        .map_err(|error| read_error(&error))?;
    let value: Value = serde_json::from_slice(&body).map_err(|_| AiError::BadReply)?;
    let (list, field) = match kind {
        Kind::Ollama => ("models", "name"),
        Kind::OpenAi => ("data", "id"),
    };
    let entries = value
        .get(list)
        .and_then(Value::as_array)
        .ok_or(AiError::BadReply)?;
    let mut models: Vec<String> = entries
        .iter()
        .filter_map(|entry| entry.get(field).and_then(Value::as_str))
        .filter(|name| valid_model(name))
        .take(MAX_MODELS)
        .map(str::to_owned)
        .collect();
    models.sort();
    models.dedup();
    Ok(Answer::Models(models))
}

/// Reads Ollama's embeddings (`{"embeddings": [[…], …]}`): exactly `count` vectors of one
/// length (1 to [`MAX_DIMS`]) of finite numbers.
pub fn read_embeddings(reader: &mut impl Read, count: usize) -> Result<Answer, AiError> {
    let mut body = Vec::new();
    reader
        .read_to_end(&mut body)
        .map_err(|error| read_error(&error))?;
    let value: Value = serde_json::from_slice(&body).map_err(|_| AiError::BadReply)?;
    if let Some(text) = error_text(&value) {
        return Err(AiError::Status(200, shown_text(text, None)));
    }
    let lists = value
        .get("embeddings")
        .and_then(Value::as_array)
        .filter(|lists| lists.len() == count)
        .ok_or(AiError::BadReply)?;
    let mut vectors = Vec::with_capacity(count);
    for list in lists {
        let numbers = list
            .as_array()
            .filter(|numbers| (1..=MAX_DIMS).contains(&numbers.len()))
            .ok_or(AiError::BadReply)?;
        let vector: Option<Vec<f32>> = numbers
            .iter()
            .map(|number| number.as_f64().map(|n| n as f32).filter(|n| n.is_finite()))
            .collect();
        vectors.push(vector.ok_or(AiError::BadReply)?);
    }
    if vectors
        .windows(2)
        .any(|pair| pair[0].len() != pair[1].len())
    {
        return Err(AiError::BadReply);
    }
    Ok(Answer::Embeddings(vectors))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embeddings_are_read_and_checked() {
        let read = |body: &str, count| read_embeddings(&mut body.as_bytes(), count);
        assert_eq!(
            read("{\"embeddings\":[[1,0.5],[0,-2]]}", 2),
            Ok(Answer::Embeddings(vec![vec![1.0, 0.5], vec![0.0, -2.0]]))
        );
        // Too few, of different lengths, empty, not numbers.
        assert_eq!(
            read("{\"embeddings\":[[1,0.5]]}", 2),
            Err(AiError::BadReply)
        );
        assert_eq!(
            read("{\"embeddings\":[[1,0.5],[1]]}", 2),
            Err(AiError::BadReply)
        );
        assert_eq!(read("{\"embeddings\":[[]]}", 1), Err(AiError::BadReply));
        assert_eq!(
            read("{\"embeddings\":[[\"a\"]]}", 1),
            Err(AiError::BadReply)
        );
        assert_eq!(
            read("{\"embeddings\":[[1e999]]}", 1),
            Err(AiError::BadReply)
        );
        assert_eq!(
            read("{\"error\":\"model not found\"}", 1),
            Err(AiError::Status(200, "model not found".into()))
        );
        assert_eq!(
            api_url(Kind::Ollama, "http://localhost:11434", Purpose::Embed),
            "http://localhost:11434/api/embed"
        );
        let body = embed_body(
            "nomic-embed-text",
            &[ChatMessage {
                role: Role::User,
                content: "ls -la".into(),
            }],
        );
        assert_eq!(
            body,
            "{\"input\":[\"ls -la\"],\"model\":\"nomic-embed-text\"}"
        );
    }

    #[test]
    fn the_api_paths_follow_the_kind() {
        assert_eq!(
            api_url(Kind::Ollama, "http://localhost:11434", Purpose::Chat),
            "http://localhost:11434/api/chat"
        );
        assert_eq!(
            api_url(Kind::Ollama, "http://localhost:11434", Purpose::Models),
            "http://localhost:11434/api/tags"
        );
        assert_eq!(
            api_url(Kind::OpenAi, "https://api.openai.com/v1", Purpose::Chat),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            api_url(Kind::OpenAi, "http://127.0.0.1:8080", Purpose::Models),
            "http://127.0.0.1:8080/v1/models"
        );
        assert_eq!(
            api_url(
                Kind::OpenAi,
                "https://ai.example.org/openai",
                Purpose::Models
            ),
            "https://ai.example.org/openai/models"
        );
    }

    fn stream(kind: Kind, body: &str) -> (Result<Answer, AiError>, String) {
        let mut seen = String::new();
        let result = read_chat(
            kind,
            &mut body.as_bytes(),
            &AtomicBool::new(false),
            &mut |piece| seen.push_str(piece),
            None,
        );
        (result, seen)
    }

    #[test]
    fn streamed_and_whole_answers_are_read() {
        let ollama = "{\"message\":{\"role\":\"assistant\",\"content\":\"Hel\"},\"done\":false}\n\
                      {\"message\":{\"content\":\"lo\"},\"done\":false}\n{\"done\":true}\n";
        let (result, seen) = stream(Kind::Ollama, ollama);
        assert_eq!(
            result,
            Ok(Answer::Text {
                text: "Hello".into(),
                cut: false
            })
        );
        assert_eq!(seen, "Hello");
        let sse = ": comment\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\r\n\r\n\
                   data: {\"choices\":[{\"delta\":{}}]}\n\ndata: [DONE]\n\n";
        assert_eq!(
            stream(Kind::OpenAi, sse).0,
            Ok(Answer::Text {
                text: "a".into(),
                cut: false
            })
        );
        let whole = "{\"choices\":[{\"message\":{\"content\":\"whole\"}}]}";
        assert_eq!(
            stream(Kind::OpenAi, whole).0,
            Ok(Answer::Text {
                text: "whole".into(),
                cut: false
            })
        );
        assert_eq!(
            stream(Kind::Ollama, "{\"error\":\"model not found\"}\n").0,
            Err(AiError::Status(200, "model not found".into()))
        );
        assert_eq!(stream(Kind::Ollama, "not json\n").0, Err(AiError::BadReply));
        assert_eq!(stream(Kind::OpenAi, "garbage").0, Err(AiError::BadReply));
        // Cancelled before anything is read.
        let cancelled = read_chat(
            Kind::Ollama,
            &mut ollama.as_bytes(),
            &AtomicBool::new(true),
            &mut |_| {},
            None,
        );
        assert_eq!(cancelled, Err(AiError::Cancelled));
    }

    #[test]
    fn long_answers_are_cut_and_model_lists_checked() {
        let piece = "x".repeat(100_000);
        let line = format!("{{\"message\":{{\"content\":\"{piece}\"}}}}\n");
        let (result, seen) = stream(Kind::Ollama, &line.repeat(4));
        let Ok(Answer::Text { text, cut }) = result else {
            panic!("an answer");
        };
        assert!(cut);
        assert_eq!(text.len(), MAX_TEXT);
        assert_eq!(seen.len(), MAX_TEXT);
        let models = read_models(
            Kind::Ollama,
            &mut "{\"models\":[{\"name\":\"b:1\"},{\"name\":\"a\"},{\"name\":\"bad name\"},{\"name\":\"a\"}]}"
                .as_bytes(),
        );
        assert_eq!(models, Ok(Answer::Models(vec!["a".into(), "b:1".into()])));
        let models = read_models(
            Kind::OpenAi,
            &mut "{\"data\":[{\"id\":\"gpt\"}]}".as_bytes(),
        );
        assert_eq!(models, Ok(Answer::Models(vec!["gpt".into()])));
        assert_eq!(
            read_models(Kind::OpenAi, &mut "{}".as_bytes()),
            Err(AiError::BadReply)
        );
    }

    /// Ends with the error of ureq's limit on what is read, like a body over [`MAX_RAW`].
    struct OverLimit;

    impl Read for OverLimit {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(ureq::Error::BodyExceedsLimit(MAX_RAW).into_io())
        }
    }

    /// A connection that must not be read any more.
    struct NotRead;

    impl Read for NotRead {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("read after the answer was cut");
        }
    }

    #[test]
    fn a_streamed_answer_over_the_read_limit_keeps_its_text() {
        // Server-sent events carry far more JSON than text: the raw limit comes first.
        let event = "data: {\"choices\":[{\"delta\":{\"content\":\"word \"}}]}\n\n";
        let body = event.repeat(100);
        let mut seen = String::new();
        let result = read_chat(
            Kind::OpenAi,
            &mut body.as_bytes().chain(OverLimit),
            &AtomicBool::new(false),
            &mut |piece| seen.push_str(piece),
            None,
        );
        assert_eq!(
            result,
            Ok(Answer::Text {
                text: "word ".repeat(100),
                cut: true
            })
        );
        assert_eq!(seen, "word ".repeat(100));
        // Once the text is cut, nothing more is read (here: not the error behind it).
        let piece = "x".repeat(100_000);
        let line = format!("{{\"message\":{{\"content\":\"{piece}\"}}}}\n");
        let body = line.repeat(3);
        let result = read_chat(
            Kind::Ollama,
            &mut body.as_bytes().chain(NotRead),
            &AtomicBool::new(false),
            &mut |_| {},
            None,
        );
        assert!(matches!(result, Ok(Answer::Text { cut: true, .. })));
        // A body that never streamed stays an error.
        assert_eq!(
            read_chat(
                Kind::OpenAi,
                &mut "{\"choices\"".as_bytes().chain(OverLimit),
                &AtomicBool::new(false),
                &mut |_| {},
                None,
            ),
            Err(AiError::TooLarge)
        );
    }

    #[test]
    fn the_key_never_shows_in_an_error_text() {
        let key = Token::new("sk-secret-123").unwrap();
        assert_eq!(
            shown_text("bad key sk-secret-123\nagain", Some(&key)),
            "bad key *** again"
        );
        assert!(!format!("{key:?}").contains("secret"));
    }
}
