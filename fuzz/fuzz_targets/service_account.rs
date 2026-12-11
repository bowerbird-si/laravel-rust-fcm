//! A service-account key file, read.
//!
//! The input is the file's text. A key is read only when it says it is a service account and its
//! project id follows Google's rule, and the project read back is the file's own.
#![no_main]

use laravel_rust_fcm_core::ServiceAccount;
use libfuzzer_sys::fuzz_target;
use serde_json::Value;

fuzz_target!(|input: &[u8]| {
    let Ok(text) = std::str::from_utf8(input) else {
        return;
    };
    let account = ServiceAccount::from_json(text);
    if let Ok(account) = &account {
        let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(text) else {
            panic!("a key was read from text that is not an object");
        };
        assert_eq!(fields.get("type").and_then(Value::as_str), Some("service_account"));
        let project = fields.get("project_id").and_then(Value::as_str).expect("a project id");
        let bytes = project.as_bytes();
        assert!(
            (6..=30).contains(&bytes.len())
                && bytes[0].is_ascii_lowercase()
                && bytes.iter().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
                && bytes[bytes.len() - 1] != b'-',
            "a project id outside Google's rule was read"
        );
        assert_eq!(account.project_id(), project, "the project came back changed");
    }
    // What is shown of a key never holds the key's own text. The account's email is shown, so a
    // file that puts the key's text in the email too is not this check's to make.
    if let Ok(account) = &account
        && let Some(Value::Object(fields)) = serde_json::from_str::<Value>(text).ok()
    {
        let key = fields.get("private_key").and_then(Value::as_str).unwrap_or_default().to_owned();
        let others: String = fields
            .iter()
            .filter(|(name, _)| name.as_str() != "private_key")
            .map(|(_, value)| value.to_string())
            .collect();
        let shown = format!("{account:?}");
        for line in key.lines().skip(1).filter(|line| line.len() > 16) {
            if others.contains(line) {
                continue;
            }
            assert!(!shown.contains(line), "the key's text is shown");
        }
    }
});
