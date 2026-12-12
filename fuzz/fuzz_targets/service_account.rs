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
        assert_eq!(
            fields.get("type").and_then(Value::as_str),
            Some("service_account")
        );
        let project = fields
            .get("project_id")
            .and_then(Value::as_str)
            .expect("a project id");
        let bytes = project.as_bytes();
        assert!(
            (6..=30).contains(&bytes.len())
                && bytes[0].is_ascii_lowercase()
                && bytes
                    .iter()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
                && bytes[bytes.len() - 1] != b'-',
            "a project id outside Google's rule was read"
        );
        assert_eq!(account.project_id(), project, "the project came back changed");
        let email = fields
            .get("client_email")
            .and_then(Value::as_str)
            .expect("an email");
        // Compare the entire projection even when the input also put key text in the email.
        assert_eq!(
            format!("{account:?}"),
            format!(
                "ServiceAccount {{ project_id: {project:?}, client_email: {email:?}, private_key: \"[not shown]\" }}"
            ),
        );
    }
});
