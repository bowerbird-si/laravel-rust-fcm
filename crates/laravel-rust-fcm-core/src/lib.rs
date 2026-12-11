//! Framework-free core for `laravel-rust-fcm`, a Rust port of
//! [`laravel-notification-channels/fcm`](https://github.com/laravel-notification-channels/fcm).
//! Community package, not affiliated with Laravel.
//!
//! The package sends Firebase Cloud Messaging push notifications. This crate holds what needs no framework:
//!
//! - [`FcmMessage`] and [`Notification`] build a message. [`FcmMessage::to_json`] writes it the way PHP's
//!   `FcmMessage::toArray()` does.
//! - [`Client`] sends it through FCM's HTTP v1 API. It makes the service account's OAuth2 token itself (the
//!   JWT bearer flow, cached until the token is about to expire) and posts one request per target.
//! - [`SendReport`] and [`MulticastSendReport`] say what FCM answered for each target, with a [`SendError`] for
//!   each failure.
//!
//! The client sends through a [`Transport`], so it runs on any HTTP client and async runtime. Laravel for Rust
//! supplies one in `laravel-rust-fcm`.
//!
//! ```
//! use laravel_rust_fcm_core::{FcmMessage, Notification};
//! use serde_json::json;
//!
//! let message = FcmMessage::new()
//!     .token("a-device-token")
//!     .notification(Notification::new().title("Account Activated").body("Your account has been activated."))
//!     .data([("data1", "value")])
//!     .android(json!({ "notification": { "channel_id": "account" } }));
//!
//! assert_eq!(
//!     message.to_json()?,
//!     r#"{"data":{"data1":"value"},"token":"a-device-token","notification":{"title":"Account Activated","body":"Your account has been activated."},"android":{"notification":{"channel_id":"account"}}}"#
//! );
//! # Ok::<(), laravel_rust_fcm_core::Error>(())
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod apns;
mod client;
mod credentials;
mod data;
mod error;
mod json;
mod message;
mod notification;
mod report;
mod token;
mod transport;

pub use client::{
    Client, Endpoints, is_loopback_endpoint, payload, read_reply, read_token_reply, refuses_token, target_of,
    to_token, to_topic, validate,
};
pub use credentials::ServiceAccount;
pub use error::Error;
pub use message::{FcmMessage, MessageField};
pub use notification::{Notification, NotificationField};
pub use report::quotes_token;
pub use report::{MessageTarget, MulticastSendReport, SendError, SendErrorKind, SendReport, TargetKind};
pub use transport::{HttpRequest, HttpResponse, Transport, TransportError};

use std::time::Duration;

/// The version of this crate.
///
/// ```
/// assert!(!laravel_rust_fcm_core::version().is_empty());
/// ```
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Firebase Cloud Messaging's API: every send is a `POST` to `{FCM_ENDPOINT}projects/{project}/messages:send`.
pub const FCM_ENDPOINT: &str = "https://fcm.googleapis.com/v1/";

/// Google's OAuth2 token endpoint, where the service account's assertion is exchanged for an access token.
pub const TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";

/// The one scope a client that sends messages asks for.
pub const FCM_SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";

/// How long an access token lasts, from when it was asked for. PHP: `Google\Auth\OAuth2::DEFAULT_EXPIRY_SECONDS`.
pub const TOKEN_LIFETIME: Duration = Duration::from_secs(3600);

/// The most tokens one notification is split into rounds of. PHP: `FcmChannel::TOKENS_PER_REQUEST`.
pub const TOKENS_PER_REQUEST: usize = 500;

/// How many requests are in flight at once when a message goes to many tokens. PHP hands the requests
/// of a round to Guzzle's pool, 25 in flight at once by default; sixteen sends the 500 tokens of a
/// round in a few seconds, without opening 500 connections.
pub const CONCURRENT_REQUESTS: usize = 16;

/// How long before its `exp` an assertion says it was issued. PHP: `Google\Auth\OAuth2::DEFAULT_SKEW_SECONDS`.
pub const ISSUED_AT_SKEW: Duration = Duration::from_secs(60);

/// How long before an access token expires the next send gets a new one.
///
/// PHP's `Google\Auth\FetchAuthTokenCache` asks again ten seconds before the token expires. The port keeps a
/// minute, for the clocks of two machines that do not quite agree.
pub const REFRESH_MARGIN: Duration = Duration::from_secs(60);

/// However long the token endpoint says an access token lives, the client keeps it for no longer than
/// this. A token is worth an hour; one that was not good would else be held until FCM refused it.
pub const MAX_TOKEN_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);

/// The longest reply the client reads, in bytes. FCM's replies are a few hundred bytes.
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024;

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}
