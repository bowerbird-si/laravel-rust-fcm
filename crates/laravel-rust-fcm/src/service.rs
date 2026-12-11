//! The service that sends: one client per sender, made from the configuration.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use laravel_rust_fcm_core::{Client, FcmMessage, MulticastSendReport, is_loopback_endpoint};
use serde_json::Value;

use crate::config::{ConfigError, Credentials, FcmConfig};
use crate::testing::FakeState;
use crate::transport::FcmTransport;

/// A client that carries its requests on the HTTP client of Laravel for Rust.
pub type FcmClient = Client<FcmTransport>;

/// The FCM senders of an application: the default one, and the ones a message picks by name with
/// [`FcmMessage::using_client`]. PHP: the `Messaging` binding, and the `Messaging` instances of the other
/// projects.
///
/// A channel resolves it. Code that sends outside a notification resolves it too, and asks for the
/// client of a message:
///
/// ```no_run
/// use laravel_rust_fcm::{Fcm, FcmMessage, Notification};
///
/// # async fn example() -> laravel::Result<()> {
/// let fcm = (*laravel::resolve::<Fcm>().await?).clone();
/// let message = FcmMessage::new().token("a-device-token").notification(Notification::new().title("Hello"));
///
/// fcm.send(&message).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Fcm {
    inner: Arc<Inner>,
}

struct Inner {
    default: Result<Arc<FcmClient>, ConfigError>,
    others: BTreeMap<String, Result<Arc<FcmClient>, ConfigError>>,
    fake: Mutex<Option<FakeState>>,
}

impl std::fmt::Debug for Fcm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Neither a token nor a key is shown.
        f.debug_struct("Fcm")
            .field("default", &self.inner.default.as_ref().map(|_| "ready"))
            .field("others", &self.inner.others.keys())
            .finish()
    }
}

impl Fcm {
    /// The senders of this configuration. A sender that could not be made is kept as its error, and
    /// [`client`](Self::client) gives it: an application that never sends can start without
    /// credentials, and one that sends sees why it cannot.
    ///
    /// This reads every credentials file, so it is made once, by the service provider.
    #[must_use]
    pub fn from_config(config: &FcmConfig) -> Self {
        let make = |credentials: &Credentials| build(config, credentials);
        let others = config
            .other_senders()
            .into_iter()
            .map(|sender| (sender.name, make(&sender.credentials)))
            .collect();

        Self {
            inner: Arc::new(Inner {
                default: make(&config.credentials),
                others,
                fake: Mutex::new(None),
            }),
        }
    }

    /// The client a message is sent with: the sender it names with `FcmMessage::using_client()`, or the
    /// default one when it names none.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] when no sender is configured, when the key of the sender could not be read, or
    /// when no sender has the name.
    pub fn client(&self, sender: Option<&str>) -> Result<&FcmClient, ConfigError> {
        match sender {
            None => self.inner.default.as_deref().map_err(Clone::clone),
            Some(name) => self
                .inner
                .others
                .get(name)
                .ok_or_else(|| ConfigError::new(format!("no FCM sender is named `{name}`")))?
                .as_deref()
                .map_err(Clone::clone),
        }
    }

    /// Why the default sender cannot send, when it cannot.
    #[must_use]
    pub fn config_error(&self) -> Option<&ConfigError> {
        self.inner.default.as_ref().err()
    }

    /// Checks that the default sender can send, in production.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] when there is no default sender and `production` holds. It never holds a key.
    pub fn check(&self, production: bool) -> Result<(), ConfigError> {
        if production {
            self.client(None).map(|_| ())
        } else {
            Ok(())
        }
    }

    /// [`Client::send`] through the sender the message names.
    ///
    /// # Errors
    ///
    /// What [`client`](Self::client) and [`Client::send`] return.
    pub async fn send(&self, message: &FcmMessage) -> laravel::Result<Value> {
        if let Some(fake) = self.fake() {
            return Ok(fake.ask_one(message.client_name(), message, false)?);
        }

        Ok(self.client(message.client_name())?.send(message).await?)
    }

    /// [`Client::send_multicast`] through the sender the message names.
    ///
    /// # Errors
    ///
    /// What [`client`](Self::client) and [`Client::send_multicast`] return.
    pub async fn send_multicast<S: AsRef<str>>(
        &self,
        message: &FcmMessage,
        tokens: impl IntoIterator<Item = S>,
    ) -> laravel::Result<MulticastSendReport> {
        let tokens: Vec<String> = tokens
            .into_iter()
            .map(|token| token.as_ref().to_owned())
            .collect();
        if let Some(fake) = self.fake() {
            return Ok(fake.ask(message.client_name(), message, &tokens, false)?);
        }

        Ok(self
            .client(message.client_name())?
            .send_multicast(message, tokens)
            .await?)
    }

    /// [`Client::validate`] through the sender the message names.
    ///
    /// # Errors
    ///
    /// What [`client`](Self::client) and [`Client::validate`] return.
    pub async fn validate(&self, message: &FcmMessage) -> laravel::Result<Value> {
        if let Some(fake) = self.fake() {
            return Ok(fake.ask_one(message.client_name(), message, true)?);
        }

        Ok(self.client(message.client_name())?.validate(message).await?)
    }

    pub(crate) fn set_fake(&self, state: Option<FakeState>) {
        if let Ok(mut fake) = self.inner.fake.lock() {
            *fake = state;
        }
    }

    pub(crate) fn fake(&self) -> Option<FakeState> {
        self.inner.fake.lock().ok().and_then(|fake| fake.clone())
    }
}

/// One sender's client: the key, and a transport of the package's own.
fn build(config: &FcmConfig, credentials: &Credentials) -> Result<Arc<FcmClient>, ConfigError> {
    config.validate()?;
    let endpoints = config.endpoints()?;
    let account = credentials.read()?;
    let loopback = is_loopback_endpoint(endpoints.fcm()) && is_loopback_endpoint(endpoints.token());
    let transport = FcmTransport::new(config, loopback)?;

    Ok(Arc::new(Client::with_endpoints(transport, account, endpoints)))
}
