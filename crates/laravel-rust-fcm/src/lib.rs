//! Rust port of laravel-notification-channels/fcm: firebase Cloud Messaging push notifications: a message builder and two notification channels that send through FCM HTTP v1 and report failed tokens.
//!
//! Upstream: <https://github.com/laravel-notification-channels/fcm>
//!
//! ```
//! assert_eq!(laravel_rust_fcm::version(), env!("CARGO_PKG_VERSION"));
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// The version of this crate.
///
/// ```
/// assert!(!laravel_rust_fcm::version().is_empty());
/// ```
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
