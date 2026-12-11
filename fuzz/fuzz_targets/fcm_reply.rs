//! FCM's reply to a send, read into a report or a failure.
//!
//! The input is a status (two bytes, little-endian), the value of the `Retry-After` header up to the
//! first line feed, and the reply's body. What is read is checked against an independent reading of
//! the same bytes, so a reply is never a failure of another status, and never a wait it did not ask for.
//! A failure is read once more with the first word of the body taken for the token: the token must be
//! gone from the failure's words and from its JSON, and nothing else may have changed.
#![no_main]

use laravel_rust_fcm_core::{
    Error, HttpResponse, MAX_RESPONSE_BYTES, SendError, SendErrorKind, quotes_token, read_reply,
    refuses_token, target_of,
};
use libfuzzer_sys::fuzz_target;
use serde_json::Value;

const NOW: u64 = 1_767_225_600;
/// The words of a failure that are the package's own. No content type comes with a reply here, so a
/// `502` is always a gateway's page.
const OWN_WORDS: [&str; 3] = [
    "the reply is longer than 64 KiB",
    "The server encountered a temporary error and could not complete your request.",
    "[not shown]",
];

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
        503 => Some(SendErrorKind::ServerUnavailable),
        403 | 502 => None,
        // A `3xx` is a failure too: the transport follows no redirect.
        300..=399 | 400..=599 => Some(SendErrorKind::MessagingError),
        _ => None,
    };
    if let Some(expected) = by_status {
        assert_eq!(kind, expected, "a failure of another status was read");
    }
    if !matches!(status, 429 | 502 | 503) {
        assert!(error.retry_after().is_none(), "a wait was read where none is asked for");
    }
    // The reply as the package reads it: nothing, past the cap.
    let json = if oversize {
        None
    } else {
        serde_json::from_slice::<Value>(body).ok()
    };
    // The failure has the body's words, or the package's own: a body past the cap was not read to its
    // end, so its text says nothing and is not quoted, and a `502` from a gateway says nothing either.
    if oversize {
        assert_eq!(
            error.message(),
            if status == 502 { OWN_WORDS[1] } else { OWN_WORDS[0] },
            "a body past the cap was quoted"
        );
        assert_eq!(error.errors(), &Value::Array(Vec::new()), "a body past the cap was parsed");
    } else if let Some(said) = said_of(json.as_ref()) {
        assert!(
            error.message() == said || (status == 502 && error.message() == OWN_WORDS[1]),
            "the failure's words are not the reply's"
        );
    }
    // Reading a failure never depends on the words matching a pattern.
    let _ = error.is_invalid_token();

    // Whether the reply refuses the access token: `401`, and not for a typed reason about the Apple or
    // the web push credentials. A body past the cap is not read, and counts as a refusal.
    let refuses = status == 401
        && (oversize || !typed_reason(json.as_ref(), "THIRD_PARTY_AUTH_ERROR"));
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
        && matches!(serde_json::from_slice::<Value>(body), Ok(Value::Object(_) | Value::Array(_)));
    match read_reply(status, body) {
        Ok(value) => {
            assert!(readable, "a reply was read from a status or a body that is not a success");
            assert_eq!(serde_json::from_slice::<Value>(body).ok(), Some(value), "the reply came back changed");
        }
        Err(_) => assert!(!readable, "a reply was refused that is one"),
    }

    // The token is taken for the first word of the body that a request can carry and that is long
    // enough not to be part of the package's own words: in plain text, in a string, in the name of a
    // member, or in a number. It must be gone from the failure's words and from its JSON, and nothing
    // else may have changed.
    if let Some(secret) = first_word(body)
        && !OWN_WORDS.iter().any(|own| own.contains(secret))
    {
        let quiet = match Error::Messaging(SendError::from_reply(status, &reply, NOW)).without(&[secret]) {
            Error::Messaging(quiet) => quiet,
            _ => unreachable!("a messaging failure stays one"),
        };
        assert!(!quiet.message().contains(secret), "the token is still in the message");
        // The name of the kind is the package's own word, and the wait is FCM's own header: either
        // can hold the token by chance.
        if !format!("{:?}", error.kind()).contains(secret)
            && !format!("{:?}", error.retry_after()).contains(secret)
        {
            assert!(!format!("{quiet:?}").contains(secret), "the token is in the failure's Debug");
        }
        assert!(
            !serde_json::to_string(quiet.errors()).is_ok_and(|written| written.contains(secret)),
            "the token is in the reply's JSON as it is written"
        );
        if !error.message().contains(secret) {
            assert_eq!(quiet.message(), error.message(), "a message without the token changed");
        }
        assert_eq!(quiet.kind(), error.kind(), "the kind changed");
        assert_eq!(quiet.retry_after(), error.retry_after(), "the wait changed");
        assert_eq!(quiet.is_invalid_token(), error.is_invalid_token(), "the invalid-token words changed");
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
    json.and_then(|value| value.pointer("/error/details"))
        .and_then(Value::as_array)
        .is_some_and(|details| {
            details.iter().any(|detail| {
                detail.get("@type").and_then(Value::as_str)
                    == Some("type.googleapis.com/google.firebase.fcm.v1.FcmError")
                    && detail.get("errorCode").and_then(Value::as_str) == Some(reason)
            })
        })
}

/// The first word of the body that a request can carry as a token, and that is long enough not to be
/// part of the package's own words by chance. Such a word never spans the marks of JSON.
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
        if end >= 8 {
            return std::str::from_utf8(&run[..end]).ok();
        }
        rest = &run[end..];
    }

    None
}

