//! The errors of a send.

use thiserror::Error;

use crate::report::SendError;

/// Why a send did not reach FCM, or why its reply could not be read.
///
/// A failure FCM reports for one target is not here: it is the [`SendError`] of a
/// [`SendReport`](crate::SendReport), as PHP keeps it in a `MessagingException` the report holds.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum Error {
    /// The message has no `token`, `topic` or `condition`. PHP:
    /// `Kreait\Firebase\Exception\Messaging\InvalidArgument`.
    #[error("the given message is missing a target")]
    MissingTarget,
    /// No device token was given, or none was left once the empty ones were taken out. PHP:
    /// `Kreait\Firebase\Exception\Messaging\InvalidArgument`.
    #[error("no registration tokens provided")]
    NoRegistrationTokens,
    /// `custom`, or a section of `apns`, was given a value that is not a JSON object. In PHP the same
    /// message is a `TypeError`, or an error that is not caught.
    #[error("`{0}` must be a JSON object")]
    NotAnObject(&'static str),
    /// A value of `data` is not a string. In PHP the same message is a `TypeError`.
    #[error("`{0}` must hold strings only")]
    NotAStringMap(&'static str),
    /// A key of `data` is one FCM reserves. PHP:
    /// `Kreait\Firebase\Exception\InvalidArgumentException`.
    #[error("'{key}' is a reserved word and can not be used as a key in FCM data payloads")]
    ReservedDataKey {
        /// The key, as it was given.
        key: String,
    },
    /// A key of `data` starts with a prefix FCM reserves. PHP:
    /// `Kreait\Firebase\Exception\InvalidArgumentException`.
    #[error("'{prefix}' is a reserved prefix and can not be used as a key in FCM data payloads")]
    ReservedDataPrefix {
        /// The prefix: `google` or `gcm`.
        prefix: &'static str,
    },
    /// The message could not be written as JSON.
    #[error("the message could not be written as JSON")]
    NotWritable,
    /// FCM refused the message. This is the failure of the one target a
    /// [`send`](crate::Client::send) was for: PHP throws the report's `MessagingException`.
    #[error(transparent)]
    Messaging(#[from] SendError),
    /// The credentials are not a service-account key FCM can use. The message names the field and never holds
    /// a value of the key.
    #[error("the credentials are not a service-account key: {0}")]
    InvalidCredentials(&'static str),
    /// The file with the credentials could not be read. PHP:
    /// `Google\Auth\Credentials\ServiceAccountCredentials`, which fails on a file that does not exist.
    ///
    /// The path is not in the message: what a caller gave where a path belongs may be something else,
    /// such as a key put in the wrong setting.
    #[error("the credentials file could not be read")]
    CredentialsFile,
    /// The token endpoint did not give an access token.
    #[error("the token endpoint answered {status}: {error}{description}")]
    TokenRequest {
        /// The status the endpoint answered with.
        status: u16,
        /// The endpoint's `error`, or its status text when the reply is not the JSON Google documents.
        error: String,
        /// The endpoint's `error_description`, in brackets and a space before it, or nothing.
        description: String,
    },
    /// A reply was not of the shape FCM documents. In PHP the same reply is an exception that escapes the
    /// channel.
    #[error("the reply from {0} is not one FCM gives: {1}")]
    InvalidResponse(&'static str, &'static str),
    /// An endpoint the client is not allowed to post a bearer token to. The message says what is wrong
    /// with the address and never repeats it: one that was refused may hold a password or a query.
    #[error("the endpoint is not an address the client can post a secret to: {0}")]
    InvalidEndpoint(&'static str),
}

impl Error {
    /// Redacts supplied nonempty secrets from a token request error's text and from a messaging
    /// failure's message and structured reply. All other variants are returned unchanged.
    ///
    /// Non-JSON messages and token endpoint text have matching substrings replaced in place.
    /// A message quoted as JSON is redacted as text, matching both the written and decoded
    /// spellings of strings and the written spellings of scalar literals. The structured reply
    /// is redacted as parsed JSON, matching strings, member names and serialized scalar values.
    /// A matching non-string scalar becomes a string. Unaffected values retain their types, and
    /// distinct member names that redact to the same name receive unique names.
    ///
    /// The replacement is `[not shown]`, or an empty string if the replacement contains a supplied
    /// secret. Certain strings must be replaced in full when JSON escaping would spell a secret.
    /// Matching is case-sensitive and does not join separate JSON values. The failure kind, retry
    /// delay and the token classifications retain their original values.
    #[must_use]
    pub fn without(mut self, secrets: &[&str]) -> Self {
        match &mut self {
            Self::TokenRequest {
                error, description, ..
            } => {
                *error = crate::report::redact_text(error, secrets);
                *description = crate::report::redact_text(description, secrets);
            }
            Self::Messaging(failure) => failure.without(secrets),
            _ => {}
        }

        self
    }
}
