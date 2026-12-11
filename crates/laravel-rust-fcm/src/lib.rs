//! Rust port of [`laravel-notification-channels/fcm`](https://github.com/laravel-notification-channels/fcm)
//! for [Laravel for Rust](https://github.com/laravel/rust-framework): Firebase Cloud Messaging push
//! notifications, sent through FCM's HTTP v1 API by two notification channels. Community package, not
//! affiliated with Laravel.
//!
//! It covers what the PHP package does. It talks to FCM itself, where the PHP package leaves that to
//! `kreait/laravel-firebase`: it makes the service account's access token, posts one request per
//! target, and reports every token FCM refuses.
//!
//! ```
//! use laravel::Application;
//! use laravel_rust_fcm::FcmServiceProvider;
//!
//! let _builder = Application::configure().with_providers(|providers| {
//!     providers.add(FcmServiceProvider::new());
//! });
//! ```
//!
//! # Configuration
//!
//! `FCM_CREDENTIALS` is the service-account key: the file Google gave, or its JSON. It is never
//! logged, and never shown by `Debug` or an error. The rest has defaults that suit most applications;
//! see [`FcmConfig`].
//!
//! # Sending
//!
//! A notifiable gives its device tokens and receives [`FcmChannel`], or receives [`FcmTopicChannel`]
//! on a topic. The notification builds an [`FcmMessage`] for the channel. A token FCM refuses does not
//! fail the send: it dispatches a [`NotificationFailed`], as in PHP.
//!
//! # Testing
//!
//! [`testing::fake`] sends nothing and records every message.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod testing;

mod channel;
mod config;
mod provider;
mod service;
mod transport;

pub use channel::{DeviceTokens, FcmChannel, FcmTopicChannel, NotificationFailed, Topic, TopicRoute};
pub use config::{ConfigError, Credentials, FcmConfig, Sender};
pub use laravel::notification::Receives;
pub use laravel_rust_fcm_core::{
    CONCURRENT_REQUESTS, Client, Error, FCM_ENDPOINT, FCM_SCOPE, FcmMessage, MAX_RESPONSE_BYTES,
    MessageField, MessageTarget, MulticastSendReport, Notification, NotificationField, SendError,
    SendErrorKind, SendReport, TOKEN_ENDPOINT, TOKENS_PER_REQUEST, TargetKind,
};
pub use provider::FcmServiceProvider;
pub use service::{Fcm, FcmClient};
pub use transport::FcmTransport;

/// The version of this crate.
///
/// ```
/// assert!(!laravel_rust_fcm::version().is_empty());
/// ```
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}
