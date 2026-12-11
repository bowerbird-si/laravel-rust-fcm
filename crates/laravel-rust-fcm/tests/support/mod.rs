//! One Laravel application per test, with the provider registered and a local server where FCM is.
//!
//! Each test file uses part of this module, so an item one of them leaves out is not dead code, and it
//! is test code: it may unwrap.
#![allow(
    dead_code,
    unused_imports,
    reason = "each test file shares one support module and uses part of it"
)]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a test that cannot set itself up panics with the reason"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use laravel::config::Env;
use laravel::foundation::{Application, ApplicationBuilder};
use laravel_rust_fcm::{Credentials, FcmConfig, FcmServiceProvider};
use serde_json::{Map, Value};

pub mod server;

pub use server::{Request, Server, Step, taken};

/// The account file, as the oracle joins it from its two files.
const ACCOUNT: &str = include_str!("../../../../conformance/cases/service-account.json");
const KEY: &str = include_str!("../../../../conformance/cases/synthetic-rsa-key.pem");

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A file with a synthetic service-account key for `project`, readable by its owner only.
#[must_use]
pub fn credentials_file(project: &str) -> PathBuf {
    let Ok(Value::Object(mut fields)) = serde_json::from_str::<Value>(ACCOUNT) else {
        panic!("the service account is a JSON object");
    };
    fields.insert("private_key".into(), Value::String(KEY.trim().to_owned()));
    fields.insert("project_id".into(), Value::String(project.to_owned()));
    let directory = temp_dir("credentials");
    let path = directory.join(format!("{project}.json"));
    std::fs::write(&path, Value::Object(fields).to_string()).expect("a credentials file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("a private file");
    }

    path
}

fn temp_dir(what: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "laravel-rust-fcm-test-{what}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).expect("a directory");

    root
}

/// An application with the provider, the `FCM_*` variables from `vars`, and its senders posting to
/// `server`: the default sender is the oracle's synthetic account, and a sender named `custom` is
/// another synthetic account of the project `custom-synthetic-project`.
///
/// No variable reaches it from the process, so a case sees only what it sets.
#[must_use]
pub fn app(server: &Server, vars: &[(&str, &str)]) -> Application {
    app_configured(server, vars, |_| {})
}

/// [`app`](app), after `configure` has had the `fcm` section.
pub fn app_configured(
    server: &Server,
    vars: &[(&str, &str)],
    configure: impl FnOnce(&mut FcmConfig) + 'static,
) -> Application {
    let endpoint = server.endpoint();
    let token_endpoint = server.token_endpoint();
    let default = credentials_file("conformance-synthetic-project");
    let custom = credentials_file("custom-synthetic-project");
    let root = temp_dir("app");
    Application::configure()
        .replace_env(Env::from_iter([
            ("APP_BASE_PATH", root.to_string_lossy().to_string()),
            (
                "APP_KEY",
                "base64:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=".to_owned(),
            ),
            ("APP_ENV", "testing".to_owned()),
            ("FCM_CREDENTIALS", default.to_string_lossy().to_string()),
            ("FCM_SENDERS", format!("custom={}", custom.display())),
        ]))
        .with_envs(vars.iter().copied())
        .with_config(move |config, _env| {
            let section = config.section_mut::<FcmConfig>();
            section.endpoint = endpoint.clone();
            section.token_endpoint = token_endpoint.clone();
            configure(section);
        })
        .with_providers(|providers| {
            providers.add(FcmServiceProvider::new());
        })
        .create()
}

/// An application with the provider and the variables `vars`, and no server: for what happens before
/// anything is sent.
#[must_use]
pub fn app_without_server(vars: &[(&str, &str)]) -> Application {
    let root = temp_dir("app");
    Application::configure()
        .replace_env(Env::from_iter([
            ("APP_BASE_PATH", root.to_string_lossy().to_string()),
            (
                "APP_KEY",
                "base64:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=".to_owned(),
            ),
            ("APP_ENV", "testing".to_owned()),
        ]))
        .with_envs(vars.iter().copied())
        .with_providers(|providers| {
            providers.add(FcmServiceProvider::new());
        })
        .create()
}

/// The builder an application is made from, for a test that adds to the application itself.
pub fn builder() -> ApplicationBuilder {
    let root = temp_dir("app");
    Application::configure()
        .replace_env(Env::from_iter([
            ("APP_BASE_PATH", root.to_string_lossy().to_string()),
            (
                "APP_KEY",
                "base64:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=".to_owned(),
            ),
            ("APP_ENV", "testing".to_owned()),
        ]))
        .with_providers(|providers| {
            providers.add(FcmServiceProvider::new());
        })
}

/// A credentials file for `configure` to name in a variable.
#[must_use]
pub fn credentials_of(project: &str) -> Credentials {
    Credentials::file(credentials_file(project))
}

/// A fixture group of the shared fixtures.
#[must_use]
pub fn group(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/fixtures")
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));

    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Every case of a fixture group, as `(id, in, out)`.
#[must_use]
pub fn cases(group: &Value) -> Vec<(String, &Value, &Value)> {
    group["cases"]
        .as_array()
        .expect("a fixture has cases")
        .iter()
        .map(|case| {
            (
                case["id"].as_str().expect("a case has an id").to_owned(),
                &case["in"],
                &case["out"],
            )
        })
        .collect()
}

/// The fields of a form body, decoded.
#[must_use]
pub fn form(body: &[u8]) -> Map<String, Value> {
    let text = String::from_utf8_lossy(body);
    text.split('&')
        .filter_map(|field| {
            let (name, value) = field.split_once('=')?;
            let decode = |part: &str| {
                let bytes: Vec<u8> = part
                    .as_bytes()
                    .iter()
                    .copied()
                    .map(|byte| if byte == b'+' { b' ' } else { byte })
                    .collect();
                let text = String::from_utf8_lossy(&bytes).into_owned();
                let mut out = Vec::new();
                let mut rest = text.as_bytes();
                while let Some(at) = rest.iter().position(|byte| *byte == b'%') {
                    out.extend_from_slice(&rest[..at]);
                    let hex = std::str::from_utf8(&rest[at + 1..at + 3]).ok()?;
                    out.push(u8::from_str_radix(hex, 16).ok()?);
                    rest = &rest[at + 3..];
                }
                out.extend_from_slice(rest);

                String::from_utf8(out).ok()
            };

            Some((decode(name)?, Value::String(decode(value)?)))
        })
        .collect()
}
