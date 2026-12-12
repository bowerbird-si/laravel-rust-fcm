//! FCM's reply to a send, read into a report or a failure.
//!
//! The input is a little-endian status, a Retry-After line, an optional content-type line,
//! and the reply body. The oracle checks error parsing and the client's settlement of 2xx replies.
#![no_main]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use laravel_rust_fcm_core::{
    Client, Error, FcmMessage, HttpRequest, HttpResponse, MAX_RESPONSE_BYTES, SendError, SendErrorKind,
    ServiceAccount, TOKEN_ENDPOINT, Transport, TransportError, quotes_token, read_reply, read_token_reply,
    refuses_token, target_of,
};
use libfuzzer_sys::fuzz_target;
use serde_json::{Value, json};

const NOW: u64 = 1_767_225_600;
const OVER_CAP: &str = "the reply is longer than 64 KiB";
const GATEWAY: &str = "The server encountered a temporary error and could not complete your request.";
const SETTLE_TOKENS: [&str; 4] = ["true", "false", "null", "synthetic-access-token"];

fuzz_target!(|input: &[u8]| {
    let Some((status, rest)) = input.split_first_chunk::<2>() else {
        return;
    };
    let status = u16::from_le_bytes(*status);
    let (retry_after, body) = match rest.iter().position(|byte| *byte == b'\n') {
        Some(at) => (&rest[..at], &rest[at + 1..]),
        None => (&rest[..], &[][..]),
    };
    let Ok(retry_after) = std::str::from_utf8(retry_after) else {
        return;
    };
    let (content_type, body) = if let Some(header) = body.strip_prefix(b"content-type:") {
        let Some(at) = header.iter().position(|byte| *byte == b'\n') else {
            return;
        };
        let Ok(value) = std::str::from_utf8(&header[..at]) else {
            return;
        };
        (Some(value), &header[at + 1..])
    } else {
        (None, body)
    };
    let mut reply = HttpResponse::new(status, body).with_header("retry-after", retry_after);
    if let Some(value) = content_type {
        reply = reply.with_header("content-type", value);
    }
    let gateway =
        status == 502 && !content_type.is_some_and(|value| value.to_ascii_lowercase().contains("json"));
    let oversize = body.len() > MAX_RESPONSE_BYTES;

    // A failure is read from the status alone, whatever the body says.
    let error = SendError::from_reply(status, &reply, NOW);
    let kind = error.kind();
    let by_status = match status {
        400 => Some(SendErrorKind::InvalidMessage),
        401 => Some(SendErrorKind::AuthenticationError),
        404 => Some(SendErrorKind::NotFound),
        429 => Some(SendErrorKind::QuotaExceeded),
        500 => Some(SendErrorKind::ServerError),
        502 | 503 => Some(SendErrorKind::ServerUnavailable),
        403 => None,
        // A `3xx` is a failure too: the transport follows no redirect.
        300..=399 | 400..=599 => Some(SendErrorKind::MessagingError),
        _ => None,
    };
    if let Some(expected) = by_status {
        assert_eq!(kind, expected, "a failure of another status was read");
    }
    if !matches!(status, 429 | 502 | 503) {
        assert!(
            error.retry_after().is_none(),
            "a wait was read where none is asked for"
        );
    }
    // The reply as the package reads it: nothing, past the cap.
    let json = if oversize {
        None
    } else {
        serde_json::from_slice::<Value>(body).ok()
    };
    // The failure has the body's words, or the package's own: a body past the cap was not read to its
    // end, so its text says nothing and is not quoted, and a `502` from a gateway says nothing either.
    if gateway {
        assert_eq!(error.message(), GATEWAY);
        if retry_after.trim().is_empty() {
            assert_eq!(error.retry_after(), Some(Duration::from_secs(30)));
        }
    } else if oversize {
        assert_eq!(error.message(), OVER_CAP, "a body past the cap was quoted");
    } else if let Some(said) = said_of(json.as_ref()) {
        assert_eq!(error.message(), said, "the failure's words are not the reply's");
    } else {
        assert_eq!(
            error.message(),
            std::str::from_utf8(body).unwrap_or("the reply is not UTF-8")
        );
    }
    if oversize {
        assert_eq!(error.errors(), &json!([]), "a body past the cap was parsed");
    }
    // Reading a failure never depends on the words matching a pattern.
    let _ = error.is_invalid_token();

    // Whether the reply refuses the access token: `401`, and not for a typed reason about the Apple or
    // the web push credentials. A body past the cap is not read, and counts as a refusal.
    let refuses = status == 401 && (oversize || !typed_reason(json.as_ref(), "THIRD_PARTY_AUTH_ERROR"));
    assert_eq!(
        refuses_token(&reply),
        refuses,
        "the refusal of the token was read another way"
    );
    // Whether it says a device is not registered: `404`, and only for a typed reason the package read.
    let unregistered = status == 404 && typed_reason(json.as_ref(), "UNREGISTERED");
    assert_eq!(
        error.is_unregistered_token(),
        unregistered,
        "the reason was read another way"
    );

    // A send's reply is read only from a `2xx` status, as one JSON object or list within the cap.
    let readable = (200..300).contains(&status)
        && !oversize
        && matches!(
            serde_json::from_slice::<Value>(body),
            Ok(Value::Object(_) | Value::Array(_))
        );
    match read_reply(status, body) {
        Ok(value) => {
            assert!(
                readable,
                "a reply was read from a status or a body that is not a success"
            );
            assert_eq!(
                serde_json::from_slice::<Value>(body).ok(),
                Some(value),
                "the reply came back changed"
            );
        }
        Err(_) => assert!(!readable, "a reply was refused that is one"),
    }

    if (200..300).contains(&status) {
        check_settlement(reply.clone(), json.as_ref().filter(|_| readable));
    }

    if let Some(secret) = first_word(body) {
        let quiet = match Error::Messaging(error.clone()).without(&[secret]) {
            Error::Messaging(quiet) => quiet,
            _ => unreachable!("a messaging failure stays one"),
        };
        assert!(
            !quiet.message().contains(secret),
            "the token is still in the message"
        );
        assert!(
            !serde_json::to_string(quiet.errors()).is_ok_and(|written| written.contains(secret)),
            "the token is in the reply's JSON as it is written"
        );
        let message_quotes_secret = error.message().contains(secret)
            || json.as_ref().is_some_and(|value| quotes_token(value, &[secret]))
            || decoded_json_string_contains(error.message(), secret);
        if !message_quotes_secret {
            assert_eq!(
                quiet.message(),
                error.message(),
                "a message without the token changed"
            );
        }
        assert_eq!(quiet.kind(), error.kind(), "the kind changed");
        assert_eq!(quiet.retry_after(), error.retry_after(), "the wait changed");
        assert_eq!(
            quiet.is_invalid_token(),
            error.is_invalid_token(),
            "the invalid-token words changed"
        );
        assert_eq!(
            quiet.is_unregistered_token(),
            error.is_unregistered_token(),
            "the reason changed"
        );
        if let Some(value) = &json {
            // As the package writes it, and only so, can a reply spell the token: an escape's letter
            // with what follows it.
            assert_eq!(
                quotes_token(value, &[secret]),
                serde_json::to_string(value).is_ok_and(|written| written.contains(secret)),
                "a reply that quotes the token was read another way"
            );
        }
    }

    // Where a message goes, read from the reply's body as from any JSON.
    if let Some(value) = &json {
        let _ = target_of(value);
    }
});

/// What the reply says of itself: `error` when it is a string, else `error.message` when it is one.
fn said_of(json: Option<&Value>) -> Option<String> {
    json.and_then(|value| match &value["error"] {
        Value::String(error) => Some(error.clone()),
        Value::Object(error) => match error.get("message") {
            Some(Value::String(message)) => Some(message.clone()),
            _ => None,
        },
        _ => None,
    })
}

/// Whether the reply names a reason in a detail FCM types as its error.
fn typed_reason(json: Option<&Value>, reason: &str) -> bool {
    let Some(details) = json.and_then(|value| value.pointer("/error/details")) else {
        return false;
    };
    let matches = |detail: &Value| {
        detail.get("@type").and_then(Value::as_str)
            == Some("type.googleapis.com/google.firebase.fcm.v1.FcmError")
            && detail.get("errorCode").and_then(Value::as_str) == Some(reason)
    };
    match details {
        Value::Array(values) => values.iter().any(matches),
        Value::Object(fields) => fields.values().any(matches),
        _ => false,
    }
}

/// The first run of bearer-token characters accepted by the token endpoint reader.
fn first_word(body: &[u8]) -> Option<&str> {
    let mut rest = body;
    while let Some(at) = rest
        .iter()
        .position(|byte| byte.is_ascii_alphanumeric() || b"-._~+/=".contains(byte))
    {
        let run = &rest[at..];
        let end = run
            .iter()
            .position(|byte| !byte.is_ascii_alphanumeric() && !b"-._~+/=".contains(byte))
            .unwrap_or(run.len());
        if end <= 4096
            && let Ok(word) = std::str::from_utf8(&run[..end])
            && read_token_reply(200, &token_body(word)).is_ok()
        {
            return Some(word);
        }
        rest = &run[end..];
    }

    None
}

fn token_body(token: &str) -> Vec<u8> {
    json!({ "access_token": token, "expires_in": 3600 })
        .to_string()
        .into_bytes()
}

/// A scripted transport keeps fuzzing local. Cache one client per token so most inputs need
/// no RSA signing while still exercising the public send path and its private settlement logic.
#[derive(Clone)]
struct Script {
    token: &'static str,
    reply: Arc<Mutex<Option<HttpResponse>>>,
}

impl Transport for Script {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.url == TOKEN_ENDPOINT {
            return Ok(HttpResponse::new(200, token_body(self.token)));
        }
        Ok(self.reply.lock().unwrap().take().expect("a reply was scripted"))
    }
}

thread_local! {
    static CLIENTS: [(Client<Script>, Script); SETTLE_TOKENS.len()] = SETTLE_TOKENS.map(|token| {
        let key = include_str!("../../conformance/cases/synthetic-rsa-key.pem");
        let account = json!({
            "type": "service_account",
            "project_id": "synthetic",
            "client_email": "fuzzer@example.test",
            "private_key": key,
        });
        let account = ServiceAccount::from_json(&account.to_string()).expect("synthetic account");
        let script = Script { token, reply: Arc::default() };
        (Client::new(script.clone(), account).with_clock(|| NOW), script)
    });
    static RUNTIME: tokio::runtime::Runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
}

fn check_settlement(reply: HttpResponse, expected: Option<&Value>) {
    let written = expected.map(Value::to_string);
    let matching = written
        .as_ref()
        .and_then(|written| SETTLE_TOKENS.iter().position(|token| written.contains(token)));
    CLIENTS.with(|clients| {
        let (client, script) = &clients[matching.unwrap_or(0)];
        *script.reply.lock().unwrap() = Some(reply);
        let messages = [FcmMessage::new().token("device")];
        let report = RUNTIME.with(|runtime| runtime.block_on(client.send_all(&messages)));
        if let Some(expected) = expected {
            let report = report.expect("valid reply settles");
            let item = &report.items()[0];
            assert!(item.is_success());
            assert_eq!(item.is_withheld(), matching.is_some());
            if matching.is_none() {
                assert_eq!(item.result(), Some(expected));
            }
        } else {
            assert!(matches!(report, Err(Error::InvalidResponse(..))));
        }
    });
}

fn decoded_json_string_contains(text: &str, secret: &str) -> bool {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'"' {
            let mut index = at + 1;
            while index < bytes.len() {
                match bytes[index] {
                    b'"' => {
                        if let Ok(Value::String(decoded)) =
                            serde_json::from_str::<Value>(&text[at..=index])
                            && decoded.contains(secret)
                        {
                            return true;
                        }
                        at = index;
                        break;
                    }
                    b'\\' => index += 2,
                    _ => index += 1,
                }
            }
        }
        at += 1;
    }
    false
}
