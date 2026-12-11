//! FCM's reply to a send, read into a report or a failure.
//!
//! The input is a status (two bytes, little-endian), the value of the `Retry-After` header up to the
//! first line feed, and the reply's body. What is read is checked against an independent reading of
//! the same bytes, so a reply is never a failure of another status, and never a wait it did not ask for.
#![no_main]

use laravel_rust_fcm_core::{HttpResponse, SendError, SendErrorKind, read_reply, target_of};
use libfuzzer_sys::fuzz_target;
use serde_json::Value;

const NOW: u64 = 1_767_225_600;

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
    let reply = HttpResponse::new(status, body).with_header("retry-after", retry_after);

    // A failure is read from the status alone, whatever the body says.
    let error = SendError::from_reply(status, &reply, NOW);
    let kind = error.kind();
    let by_status = match status {
        400 => Some(SendErrorKind::InvalidMessage),
        401 => Some(SendErrorKind::AuthenticationError),
        404 => Some(SendErrorKind::NotFound),
        429 => Some(SendErrorKind::QuotaExceeded),
        500 => Some(SendErrorKind::ServerError),
        503 => Some(SendErrorKind::ServerUnavailable),
        403 | 502 => None,
        400..=599 => Some(SendErrorKind::MessagingError),
        _ => None,
    };
    if let Some(expected) = by_status {
        assert_eq!(kind, expected, "a failure of another status was read");
    }
    if !matches!(status, 429 | 502 | 503) {
        assert!(error.retry_after().is_none(), "a wait was read where none is asked for");
    }
    // The failure has the body's words, or FCM's own sentence for an HTML page from a gateway.
    let json = serde_json::from_slice::<Value>(body).ok();
    let said = json.as_ref().and_then(|value| match &value["error"] {
        Value::String(error) => Some(error.clone()),
        Value::Object(error) => match error.get("message") {
            Some(Value::String(message)) => Some(message.clone()),
            _ => None,
        },
        _ => None,
    });
    if let Some(said) = said {
        assert!(
            error.message() == said || (status == 502 && !reply.header("content-type").is_some_and(|value| value.contains("json"))),
            "the failure's words are not the reply's"
        );
    }
    // Reading a failure never depends on the words matching a pattern.
    let _ = error.is_invalid_token();

    // A send's reply is read only from a status under 400, as one JSON object or list.
    match read_reply(status, body) {
        Ok(value) => {
            assert!(status < 400, "a reply was read from a failure's status");
            assert!(body.len() <= laravel_rust_fcm_core::MAX_RESPONSE_BYTES, "a reply over the cap was read");
            assert!(
                matches!(serde_json::from_slice::<Value>(body), Ok(Value::Object(_) | Value::Array(_))),
                "a reply that is not an object or a list was read"
            );
            assert_eq!(serde_json::from_slice::<Value>(body).ok(), Some(value), "the reply came back changed");
        }
        Err(_) => {
            assert!(
                status >= 400
                    || body.len() > laravel_rust_fcm_core::MAX_RESPONSE_BYTES
                    || !matches!(serde_json::from_slice::<Value>(body), Ok(Value::Object(_) | Value::Array(_))),
                "a reply was refused that is one"
            );
        }
    }

    // Where a message goes, read from the reply's body as from any JSON.
    if let Some(value) = &json {
        let _ = target_of(value);
    }
});
