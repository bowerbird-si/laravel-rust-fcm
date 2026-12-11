//! The `fcm` configuration section. PHP: `kreait/laravel-firebase`'s `firebase.projects.*`, which the
//! package itself never reads: it gets its client from the container.

use std::fmt;
use std::path::PathBuf;

use laravel::config::{Env, Section};
use laravel::time::ExactDuration;
use laravel_rust_fcm_core::{Endpoints, FCM_ENDPOINT, ServiceAccount, TOKEN_ENDPOINT};

/// The variable the default sender's credentials come from.
const CREDENTIALS_VARIABLE: &str = "FCM_CREDENTIALS";

/// The variable the other senders come from.
const SENDERS_VARIABLE: &str = "FCM_SENDERS";

/// The variable FCM's address comes from.
const ENDPOINT_VARIABLE: &str = "FCM_ENDPOINT";

/// The variable the token endpoint's address comes from.
const TOKEN_VARIABLE: &str = "FCM_TOKEN_ENDPOINT";

/// A service-account key: the file Google gave, or its JSON. PHP: `FIREBASE_CREDENTIALS`, which
/// `kreait/laravel-firebase` reads as a path or as the JSON itself.
///
/// The key is a secret, and so is what was given where a path belongs: it may be a key put in the
/// wrong setting. [`Debug`](fmt::Debug) shows whether a file or the JSON is given, and never what.
#[derive(Clone, Default)]
#[non_exhaustive]
pub enum Credentials {
    /// No key.
    #[default]
    Missing,
    /// The key file at this path.
    File(PathBuf),
    /// The key's JSON.
    Json(String),
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => f.write_str("Credentials::Missing"),
            Self::File(_) => f.write_str("Credentials::File([not shown])"),
            Self::Json(_) => f.write_str("Credentials::Json([not shown])"),
        }
    }
}

impl Credentials {
    /// The key file at this path.
    #[must_use]
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::File(path.into())
    }

    /// The key's JSON.
    #[must_use]
    pub fn json(json: impl Into<String>) -> Self {
        Self::Json(json.into())
    }

    /// Whether a key is given.
    #[must_use]
    pub fn is_set(&self) -> bool {
        !matches!(self, Self::Missing)
    }

    /// The service account of the key.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] when the file cannot be read or the key is not a service-account key. The message
    /// names the field that is wrong, and never holds a value of the key.
    pub fn read(&self) -> Result<ServiceAccount, ConfigError> {
        match self {
            Self::Missing => Err(ConfigError(format!("{CREDENTIALS_VARIABLE} is not set"))),
            Self::File(path) => {
                ServiceAccount::from_file(path).map_err(|error| ConfigError(error.to_string()))
            }
            Self::Json(json) => {
                ServiceAccount::from_json(json).map_err(|error| ConfigError(error.to_string()))
            }
        }
    }
}

/// Reads the credentials without ever failing to parse: the framework's typed reader reports a value it
/// cannot parse by printing it, and the value here is the key itself.
fn read_credentials(env: &Env) -> Option<Credentials> {
    let text: String = env.get(CREDENTIALS_VARIABLE)?;
    let path = PathBuf::from(&text);
    Some(if path.is_file() {
        Credentials::File(path)
    } else {
        Credentials::Json(text)
    })
}

/// A sender besides the default one, with a name a message picks with `FcmMessage::using_client()`. PHP:
/// `firebase.projects.<name>.credentials`, and a `Messaging` of that project.
#[derive(Debug, Clone)]
pub struct Sender {
    /// The name.
    pub name: String,
    /// The key it sends with.
    pub credentials: Credentials,
}

/// The package's settings, read from the environment.
///
/// ```
/// use laravel::Application;
/// use laravel_rust_fcm::FcmConfig;
///
/// let _builder = Application::configure().with_config(|config, _env| {
///     config.section_mut::<FcmConfig>().timeout = std::time::Duration::from_secs(2).into();
/// });
/// ```
#[derive(Clone, Section)]
#[non_exhaustive]
pub struct FcmConfig {
    /// The key of the default sender (`FCM_CREDENTIALS`): a service-account key file, or its JSON. It is
    /// not shown by `Debug`.
    #[env(with = read_credentials)]
    pub credentials: Credentials,
    /// The other senders (`FCM_SENDERS`), as `name=path`, separated by commas. A path, because the list is
    /// split on commas and a key's JSON has some of its own. A sender whose key is given in code goes in
    /// [`senders`](Self::senders) instead. The entries are not shown by `Debug`.
    #[env("FCM_SENDERS", separator = ",", default = Vec::new())]
    pub senders_setting: Vec<String>,
    /// The other senders whose key was given in code, with [`sender`](Self::sender).
    pub senders: Vec<Sender>,
    /// Where the messages are posted (`FCM_ENDPOINT`). The default is FCM's API. It has to be `https`,
    /// or `http` on a loopback address, so a local test server can stand in for FCM.
    #[env("FCM_ENDPOINT", default = FCM_ENDPOINT.to_owned())]
    pub endpoint: String,
    /// Where the access token is asked for (`FCM_TOKEN_ENDPOINT`). The default is Google's. The same
    /// rule as for the endpoint applies.
    #[env("FCM_TOKEN_ENDPOINT", default = TOKEN_ENDPOINT.to_owned())]
    pub token_endpoint: String,
    /// How long one request may take, connection and reply (`FCM_TIMEOUT`). The default is 30 seconds.
    #[env("FCM_TIMEOUT", seconds, default = 30)]
    pub timeout: ExactDuration,
    /// How long connecting may take (`FCM_CONNECT_TIMEOUT`). The default is 10 seconds.
    #[env("FCM_CONNECT_TIMEOUT", seconds, default = 10)]
    pub connect_timeout: ExactDuration,
}

impl fmt::Debug for FcmConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> std::fmt::Result {
        // The settings are not shown as they were given: an endpoint may hold a password, and an entry
        // of `FCM_SENDERS` the JSON of a key, put there by mistake and cut at its commas. Of those
        // entries only the number is shown: a name read from one may be a fragment of a key.
        let address = |given: &str, default: &str, variable: &str| {
            if given == default {
                "Google's address".to_owned()
            } else {
                format!("another address, from `{variable}`")
            }
        };
        f.debug_struct("FcmConfig")
            .field("credentials", &self.credentials)
            .field(
                "senders_setting",
                &format_args!("{} entries", self.senders_setting.len()),
            )
            .field(
                "senders",
                &self
                    .senders
                    .iter()
                    .map(|sender| sender.name.as_str())
                    .collect::<Vec<_>>(),
            )
            .field(
                "endpoint",
                &address(&self.endpoint, FCM_ENDPOINT, ENDPOINT_VARIABLE),
            )
            .field(
                "token_endpoint",
                &address(&self.token_endpoint, TOKEN_ENDPOINT, TOKEN_VARIABLE),
            )
            .field("timeout", &self.timeout)
            .field("connect_timeout", &self.connect_timeout)
            .finish()
    }
}

/// The name and the path an entry of `FCM_SENDERS` gives, when it is `name=path` and both are ones.
///
/// A name is up to 64 ASCII letters, digits, `-`, `_` and `.`. A path is up to 4096 bytes without a
/// brace, a quote or a control character. The JSON of a key, put in `FCM_SENDERS` by mistake, is no
/// path: it is refused there, and never repeated in an error or by [`fmt::Debug`].
fn sender_of(entry: &str) -> Option<(&str, &str)> {
    let (name, path) = entry.split_once('=')?;
    let name = name.trim();
    let path = path.trim();
    let is_name = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
    let is_path = !path.is_empty()
        && path.len() <= 4096
        && path
            .bytes()
            .all(|byte| !matches!(byte, b'{' | b'"') && !byte.is_ascii_control());

    (is_name && is_path).then_some((name, path))
}

impl FcmConfig {
    /// Adds a sender a message picks by name. PHP: another project in `firebase.projects`.
    pub fn sender(&mut self, name: impl Into<String>, credentials: Credentials) -> &mut Self {
        self.senders.push(Sender {
            name: name.into(),
            credentials,
        });
        self
    }

    /// Every other sender: the ones from `FCM_SENDERS`, then the ones added with [`sender`](Self::sender).
    /// An entry of `FCM_SENDERS` that is not `name=path` is left out, and [`validate`](Self::validate)
    /// refuses it.
    #[must_use]
    pub fn other_senders(&self) -> Vec<Sender> {
        let mut senders: Vec<Sender> = self
            .senders_setting
            .iter()
            .filter_map(|entry| {
                sender_of(entry).map(|(name, path)| Sender {
                    name: name.to_owned(),
                    credentials: Credentials::file(path),
                })
            })
            .collect();
        senders.extend(self.senders.iter().cloned());

        senders
    }

    /// The endpoints, checked.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] when one of them is not an address the client may post a secret to.
    pub fn endpoints(&self) -> Result<Endpoints, ConfigError> {
        // The core says what is wrong with the address, and never repeats it: one that is refused may
        // hold a password or a query.
        let refused = |variable: &str, error: laravel_rust_fcm_core::Error| {
            ConfigError(format!("`{variable}`: {error}"))
        };
        Endpoints::new()
            .with_fcm(&self.endpoint)
            .map_err(|error| refused(ENDPOINT_VARIABLE, error))?
            .with_token(&self.token_endpoint)
            .map_err(|error| refused(TOKEN_VARIABLE, error))
    }

    /// Checks the settings: both endpoints are `https`, or `http` on a loopback address, and both timeouts
    /// are above zero.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] naming the setting that is wrong. It never holds a key.
    pub fn validate(&self) -> Result<(), ConfigError> {
        self.endpoints()?;
        if self.timeout.is_zero() || self.connect_timeout.is_zero() {
            return Err(ConfigError(
                "fcm.timeout and fcm.connect_timeout have to be above zero".to_owned(),
            ));
        }
        let mut names: Vec<&str> = Vec::new();
        for entry in &self.senders_setting {
            // An entry that is not `name=path` to a key file is refused: an empty name or path, a name
            // that is not one, or the JSON of a key put here by mistake.
            let Some((name, _)) = sender_of(entry) else {
                return Err(ConfigError::new(format!(
                    "{SENDERS_VARIABLE} entries have to be `name=path` to a service-account key file"
                )));
            };
            if names.contains(&name) {
                return Err(ConfigError::new(format!(
                    "the sender `{name}` is named twice: in `{SENDERS_VARIABLE}` or in code, a name is used once"
                )));
            }
            names.push(name);
        }
        // A sender added in code does not replace one of the environment: two senders of one name
        // would hide one behind the other.
        for sender in &self.senders {
            if names.contains(&sender.name.as_str()) {
                return Err(ConfigError::new(format!(
                    "the sender `{}` is named twice: in `{SENDERS_VARIABLE}` or in code, a name is used once",
                    sender.name
                )));
            }
            names.push(&sender.name);
        }

        Ok(())
    }
}

/// A setting that is wrong, or a sender that could not be made. The message never holds a key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ConfigError(String);

impl ConfigError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{ConfigError, Credentials, FCM_ENDPOINT, FcmConfig, Sender, TOKEN_ENDPOINT};

    /// Settings with something in each of them that must never be shown.
    fn config() -> FcmConfig {
        FcmConfig {
            credentials: Credentials::json(r#"{"private_key": "SYNTHETIC-KEY"}"#),
            senders_setting: vec![r#"other={"private_key": "SYNTHETIC-SENDER-KEY"}"#.to_owned()],
            senders: vec![Sender {
                name: "third".to_owned(),
                credentials: Credentials::Missing,
            }],
            endpoint: "https://user:SYNTHETIC-PASSWORD@example.com/v1".to_owned(),
            token_endpoint: "https://example.com/token?SYNTHETIC-QUERY=1".to_owned(),
            timeout: Duration::from_secs(30).into(),
            connect_timeout: Duration::from_secs(10).into(),
        }
    }

    #[test]
    fn debug_shows_what_the_settings_name_and_never_what_they_hold() {
        let shown = format!("{:?}", config());

        assert!(shown.contains("Credentials::Json([not shown]"), "{shown}");
        assert!(shown.contains("senders_setting: 1 entries"), "{shown}");
        assert!(shown.contains(r#"["third"]"#), "{shown}");
        assert!(shown.contains("another address, from `FCM_ENDPOINT`"), "{shown}");
        assert!(!shown.contains("SYNTHETIC"), "{shown}");
    }

    #[test]
    fn a_key_put_in_the_senders_by_mistake_is_never_shown() {
        // The JSON of a key in `FCM_SENDERS` is cut at its commas: the fragments are entries.
        let mut config = config();
        config.senders_setting = vec![
            "europe=/etc/laravel/europe.json".to_owned(),
            r#"europe={"type":"service_account""#.to_owned(),
            "\"private_key\":\"-----BEGIN PRIVATE KEY-----\\nMIIBVAIBADANBgkq".to_owned(),
            "CwIDAQAB\\n-----END PRIVATE KEY-----\"}".to_owned(),
        ];

        let shown = format!("{config:?}");

        assert!(shown.contains("senders_setting: 4 entries"), "{shown}");
        assert!(!shown.contains("MIIB"), "{shown}");
        assert!(!shown.contains("CwIDAQAB"), "{shown}");
        assert!(!shown.contains("BEGIN PRIVATE KEY"), "{shown}");
    }

    #[test]
    fn what_is_given_where_a_path_belongs_is_not_shown_either() {
        let mut config = config();
        config.credentials = Credentials::file("SYNTHETIC-NOT-A-PATH-KEY");
        let sender = Sender {
            name: "europe".to_owned(),
            credentials: Credentials::file("SYNTHETIC-SENDER-NOT-A-PATH"),
        };

        assert_eq!(
            format!("{:?}", config.credentials),
            "Credentials::File([not shown])"
        );
        assert!(
            format!("{sender:?}").contains("Credentials::File([not shown])"),
            "{sender:?}"
        );
        config.senders = vec![sender];
        let shown = format!("{config:?}");
        assert!(shown.contains("Credentials::File([not shown])"), "{shown}");
        assert!(!shown.contains("SYNTHETIC-NOT"), "{shown}");
    }

    #[test]
    fn a_refused_endpoint_is_never_repeated() {
        let Err(refused) = config().endpoints() else {
            unreachable!("an endpoint with a password is refused")
        };

        assert!(
            refused.to_string().contains("`FCM_ENDPOINT`: the endpoint is not an address the client can post a secret to: it has a user or a password"),
            "{refused}"
        );
        assert!(!refused.to_string().contains("SYNTHETIC"), "{refused}");
        assert!(!format!("{refused:?}").contains("SYNTHETIC"), "{refused:?}");
    }

    #[test]
    fn a_sender_entry_names_one_sender_and_a_key_file() {
        let mut config = config();
        config.endpoint = FCM_ENDPOINT.to_owned();
        config.token_endpoint = TOKEN_ENDPOINT.to_owned();
        config.senders_setting = vec![
            "one=/etc/one.json".to_owned(),
            " two = /etc/two.json".to_owned(),
            "a-b_c.d=/etc/three.json".to_owned(),
        ];
        assert!(config.validate().is_ok());
        let names: Vec<String> = config
            .other_senders()
            .into_iter()
            .map(|sender| sender.name)
            .collect();
        assert_eq!(names, ["one", "two", "a-b_c.d", "third"]);

        for entry in [
            "= /etc/one.json",
            "one=",
            "one",
            "o ne=/etc/one.json",
            // The JSON of a key, put here by mistake.
            r#"europe={"type":"service_account"}"#,
        ] {
            config.senders_setting = vec![entry.to_owned()];
            let refused = match config.validate() {
                Err(error) => error.to_string(),
                Ok(()) => panic!("{entry:?} is refused"),
            };
            assert!(
                refused.contains("entries have to be `name=path`"),
                "{entry:?}: {refused}"
            );
            assert!(!refused.contains("private_key"), "{refused}");
        }

        let twice = "the sender `one` is named twice: in `FCM_SENDERS` or in code, a name is used once";
        config.senders_setting = vec![
            "one=/etc/one.json".to_owned(),
            " one = /etc/other.json".to_owned(),
        ];
        assert_eq!(config.validate(), Err(ConfigError::new(twice)));

        // A sender added in code does not replace one of the environment.
        config.senders_setting = vec!["third=/etc/three.json".to_owned()];
        assert_eq!(
            config.validate(),
            Err(ConfigError::new(twice.replace("`one`", "`third`")))
        );
    }
}
