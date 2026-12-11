//! The token endpoint's reply, read into an access token.
//!
//! The input is a status (two bytes, little-endian) and the reply's body. A token is read only from
//! status 200 and a body that holds both fields Google documents.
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
            let Some(Value::String(access_token)) = fields.get("access_token") else {
                panic!("a token was read from a body without one");
            };
            assert!(!access_token.is_empty(), "an empty token was read");
            assert_eq!(&token, access_token, "the token came back changed");
            assert_eq!(fields.get("expires_in").and_then(Value::as_u64), Some(expires_in));
        }
        Err(error) => {
            let readable = status == 200
                && matches!(serde_json::from_slice::<Value>(body), Ok(Value::Object(ref fields)) if {
                    let token = matches!(fields.get("access_token"), Some(Value::String(token)) if !token.is_empty());
                    token && fields.get("expires_in").and_then(Value::as_u64).is_some()
                });
            assert!(!readable, "a token was refused that is one: {error}");
        }
    }
});
