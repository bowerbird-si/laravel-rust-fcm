//! The token endpoint's reply, read into an access token.
//!
//! The input is a status (two bytes, little-endian) and the reply's body. A token is read only from
//! status 200, a body within the cap, and a token a request can carry, with the lifetime Google
//! documents, kept for at most a day.
#![no_main]

use laravel_rust_fcm_core::read_token_reply;
use libfuzzer_sys::fuzz_target;
use serde_json::Value;

fuzz_target!(|input: &[u8]| {
    let Some((status, body)) = input.split_first_chunk::<2>() else {
        return;
    };
    let status = u16::from_le_bytes(*status);

    match read_token_reply(status, body) {
        Ok((token, expires_in)) => {
            let Ok(Value::Object(fields)) = serde_json::from_slice::<Value>(body) else {
                panic!("a token was read from a body that is not an object");
            };
            assert_eq!(status, 200, "a token was read from another status");
            assert!(
                body.len() <= laravel_rust_fcm_core::MAX_RESPONSE_BYTES,
                "a token was read from a body past the cap"
            );
            let Some(Value::String(access_token)) = fields.get("access_token") else {
                panic!("a token was read from a body without one");
            };
            assert!(carries(access_token), "a token was read that a request cannot carry");
            assert_eq!(&token, access_token, "the token came back changed");
            let lifetime = fields["expires_in"].as_u64().expect("an expiry was read");
            assert_eq!(
                expires_in,
                lifetime.min(laravel_rust_fcm_core::MAX_TOKEN_LIFETIME.as_secs()),
                "the lifetime came back changed"
            );
        }
        Err(error) => {
            let readable = status == 200
                && body.len() <= laravel_rust_fcm_core::MAX_RESPONSE_BYTES
                && matches!(&serde_json::from_slice::<Value>(body), Ok(Value::Object(fields)) if {
                    matches!(fields.get("access_token"), Some(Value::String(token)) if carries(token))
                        && fields.get("expires_in").and_then(Value::as_u64).is_some()
                });
            assert!(!readable, "a token was refused that is one: {error}");
        }
    }
});

/// Whether a request can carry the token in a header: the bearer syntax of RFC 6750, and no longer
/// than a header line.
fn carries(token: &str) -> bool {
    let body = token.trim_end_matches('=');

    !body.is_empty()
        && token.len() <= 4 * 1024
        && body.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'+' | b'/')
        })
}
