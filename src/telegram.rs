//! A minimal Telegram Bot API client: just the calls Screench needs.
//!
//! The bot token is part of every request URL, so every error message is
//! passed through `redact` before it can reach the log or the screen.

use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

const API: &str = "https://api.telegram.org";
/// Bot API limit for files sent with sendDocument.
pub const MAX_DOCUMENT_BYTES: usize = 50 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Telegram answered, with an error.
    Api {
        code: u16,
        description: String,
        retry_after: Option<u64>,
    },
    /// The request didn't complete: DNS, TLS, connection, timeout.
    Network(String),
    /// The answer wasn't what the Bot API documents.
    Protocol(String),
}

impl Error {
    /// Worth trying again later: connectivity problems, rate limits and
    /// server errors. Bad tokens, blocked bots or bad requests are not.
    pub fn is_retryable(&self) -> bool {
        match self {
            Error::Network(_) => true,
            Error::Api { code, .. } => *code == 429 || *code >= 500,
            Error::Protocol(_) => false,
        }
    }

    /// How long Telegram asked us to wait, when it did.
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Error::Api {
                retry_after: Some(s),
                ..
            } => Some(Duration::from_secs(*s)),
            _ => None,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Api {
                code, description, ..
            } => write!(f, "Telegram: {description} ({code})"),
            Error::Network(msg) => write!(f, "can't reach Telegram: {msg}"),
            Error::Protocol(msg) => write!(f, "unexpected answer from Telegram: {msg}"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Deserialize)]
struct Reply<T> {
    ok: bool,
    result: Option<T>,
    description: Option<String>,
    error_code: Option<u16>,
    parameters: Option<ReplyParameters>,
}

#[derive(Deserialize)]
struct ReplyParameters {
    retry_after: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct User {
    pub first_name: String,
    pub username: Option<String>,
}

impl User {
    /// `@username` for bots (they always have one), else the first name.
    pub fn handle(&self) -> String {
        match &self.username {
            Some(u) => format!("@{u}"),
            None => self.first_name.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Update {
    pub update_id: i64,
    pub message: Option<Message>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Message {
    pub chat: Chat,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Chat {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: String,
    pub first_name: Option<String>,
    pub username: Option<String>,
}

impl Chat {
    pub fn display_name(&self) -> String {
        match (&self.first_name, &self.username) {
            (Some(name), _) => name.clone(),
            (None, Some(u)) => format!("@{u}"),
            (None, None) => format!("chat {}", self.id),
        }
    }
}

/// The first `/start` sent to the bot in a private chat, if any.
/// Groups and channels are ignored: Screench only sends to private chats.
pub fn find_private_start(updates: &[Update]) -> Option<Chat> {
    updates.iter().find_map(|u| {
        let m = u.message.as_ref()?;
        let is_start = m.text.as_deref().is_some_and(|t| {
            let cmd = t.split_whitespace().next().unwrap_or("");
            cmd == "/start" || cmd.starts_with("/start@")
        });
        (is_start && m.chat.kind == "private").then(|| m.chat.clone())
    })
}

/// A multipart/form-data body with text fields and one file.
fn multipart(
    boundary: &str,
    fields: &[(&str, &str)],
    file_field: &str,
    file_name: &str,
    data: &[u8],
) -> Vec<u8> {
    // Header values can't carry quotes or line breaks.
    let file_name: String = file_name
        .chars()
        .filter(|c| !matches!(c, '"' | '\r' | '\n'))
        .collect();
    let mut body = Vec::with_capacity(data.len() + 512);
    for (name, value) in fields {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{file_field}\"; \
             filename=\"{file_name}\"\r\nContent-Type: image/png\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// A boundary string that doesn't occur in `data`.
fn boundary_for(data: &[u8]) -> String {
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    (0u32..)
        .map(|n| format!("screench-{seed:x}-{n}"))
        .find(|b| !data.windows(b.len()).any(|w| w == b.as_bytes()))
        .expect("some boundary is free")
}

pub struct Bot {
    token: String,
    agent: ureq::Agent,
}

impl Bot {
    pub fn new(token: &str) -> Bot {
        let config = ureq::Agent::config_builder()
            // Windows' own TLS and certificate store, so corporate and
            // antivirus certificates keep working.
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            // Telegram explains errors in the body; read it instead of failing.
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            // Long polling waits up to 10 s for an answer; uploads can be slow.
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_recv_body(Some(Duration::from_secs(30)))
            .build();
        Bot {
            token: token.trim().to_string(),
            agent: config.into(),
        }
    }

    fn url(&self, method: &str) -> String {
        format!("{API}/bot{}/{method}", self.token)
    }

    fn redact(&self, text: String) -> String {
        if self.token.is_empty() {
            text
        } else {
            text.replace(&self.token, "<token>")
        }
    }

    fn reply<T: DeserializeOwned>(
        &self,
        response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<T, Error> {
        let mut response = response.map_err(|e| Error::Network(self.redact(e.to_string())))?;
        let status = response.status().as_u16();
        let reply: Reply<T> = response
            .body_mut()
            .read_json()
            .map_err(|e| Error::Protocol(self.redact(format!("HTTP {status}: {e}"))))?;
        match (reply.ok, reply.result) {
            (true, Some(result)) => Ok(result),
            _ => Err(Error::Api {
                code: reply.error_code.unwrap_or(status),
                description: self
                    .redact(reply.description.unwrap_or_else(|| "no description".into())),
                retry_after: reply.parameters.and_then(|p| p.retry_after),
            }),
        }
    }

    fn call<T: DeserializeOwned>(&self, method: &str, args: serde_json::Value) -> Result<T, Error> {
        self.reply(self.agent.post(&self.url(method)).send_json(args))
    }

    /// The bot itself; doubles as a token check.
    pub fn get_me(&self) -> Result<User, Error> {
        self.call("getMe", json!({}))
    }

    /// Messages sent to the bot since `offset`, waiting up to `wait_secs`.
    pub fn get_updates(&self, offset: i64, wait_secs: u32) -> Result<Vec<Update>, Error> {
        self.call(
            "getUpdates",
            json!({ "offset": offset, "timeout": wait_secs, "allowed_updates": ["message"] }),
        )
    }

    /// Without sound: shots are routine, not alerts.
    pub fn send_message(&self, chat_id: i64, text: &str) -> Result<(), Error> {
        self.call::<serde_json::Value>(
            "sendMessage",
            json!({ "chat_id": chat_id, "text": text, "disable_notification": true }),
        )
        .map(drop)
    }

    /// Send a PNG as a file (lossless; no recompression as with photos).
    pub fn send_document(&self, chat_id: i64, file_name: &str, png: &[u8]) -> Result<(), Error> {
        if png.len() > MAX_DOCUMENT_BYTES {
            return Err(Error::Api {
                code: 413,
                description: format!(
                    "file is {} MB; Telegram accepts at most {} MB",
                    png.len() / (1024 * 1024),
                    MAX_DOCUMENT_BYTES / (1024 * 1024)
                ),
                retry_after: None,
            });
        }
        let boundary = boundary_for(png);
        let chat = chat_id.to_string();
        let body = multipart(
            &boundary,
            &[("chat_id", &chat), ("disable_notification", "true")],
            "document",
            file_name,
            png,
        );
        self.reply::<serde_json::Value>(
            self.agent
                .post(&self.url("sendDocument"))
                .content_type(format!("multipart/form-data; boundary={boundary}"))
                .send(&body[..]),
        )
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(id: i64, chat_kind: &str, text: &str) -> Update {
        serde_json::from_value(json!({
            "update_id": id,
            "message": { "chat": { "id": 100 + id, "type": chat_kind, "first_name": "Ann" }, "text": text }
        }))
        .unwrap()
    }

    #[test]
    fn finds_start_only_in_private_chats() {
        let updates = [
            update(1, "group", "/start"),
            update(2, "private", "hello"),
            update(3, "private", "/start"),
        ];
        assert_eq!(find_private_start(&updates).unwrap().id, 103);
        assert!(find_private_start(&updates[..2]).is_none());
        assert!(find_private_start(&[update(4, "private", "/start@my_bot")]).is_some());
        assert!(find_private_start(&[update(5, "private", "/starting")]).is_none());
    }

    #[test]
    fn multipart_layout() {
        let body = multipart("XX", &[("chat_id", "42")], "document", "a\"b.png", b"PNG");
        let text = String::from_utf8(body).unwrap();
        assert_eq!(
            text,
            "--XX\r\nContent-Disposition: form-data; name=\"chat_id\"\r\n\r\n42\r\n\
             --XX\r\nContent-Disposition: form-data; name=\"document\"; filename=\"ab.png\"\r\n\
             Content-Type: image/png\r\n\r\nPNG\r\n--XX--\r\n"
        );
    }

    #[test]
    fn boundary_avoids_data() {
        let b = boundary_for(b"abc");
        assert!(b.starts_with("screench-"));
        let data = format!("xx{b}yy");
        assert_ne!(boundary_for(data.as_bytes()), b);
    }

    #[test]
    fn token_is_redacted() {
        let bot = Bot::new(" 123:SECRET ");
        assert_eq!(
            bot.redact("https://api.telegram.org/bot123:SECRET/getMe failed".into()),
            "https://api.telegram.org/bot<token>/getMe failed"
        );
    }

    #[test]
    fn retry_classification() {
        let api = |code, retry_after| Error::Api {
            code,
            description: String::new(),
            retry_after,
        };
        assert!(api(429, Some(7)).is_retryable());
        assert_eq!(
            api(429, Some(7)).retry_after(),
            Some(Duration::from_secs(7))
        );
        assert!(api(502, None).is_retryable());
        assert!(Error::Network("timeout".into()).is_retryable());
        assert!(!api(401, None).is_retryable());
        assert!(!api(403, None).is_retryable());
        assert!(!api(400, None).is_retryable());
    }

    /// Talks to the real Bot API: `./scripts/test.sh -- --ignored`.
    #[test]
    #[ignore = "needs network"]
    fn live_api_rejects_a_fake_token() {
        let bot = Bot::new("123456:FAKE-token-for-screench-tests");
        for err in [
            bot.get_me().unwrap_err(),
            bot.send_document(1, "a.png", b"not really a png")
                .unwrap_err(),
        ] {
            assert!(
                matches!(
                    err,
                    Error::Api {
                        code: 401 | 404,
                        ..
                    }
                ),
                "expected an API rejection, got {err:?}"
            );
            assert!(!err.is_retryable());
            assert!(!err.to_string().contains("FAKE"), "token leaked: {err}");
        }
    }

    #[test]
    fn oversized_documents_rejected_locally() {
        let bot = Bot::new("1:x");
        let err = bot
            .send_document(1, "big.png", &vec![0; MAX_DOCUMENT_BYTES + 1])
            .unwrap_err();
        assert!(!err.is_retryable());
    }
}
