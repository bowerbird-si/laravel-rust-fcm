//! The service account the client signs with.

use std::fmt;
use std::path::Path;

use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::traits::PublicKeyParts;
use serde_json::{Map, Value};

use crate::Error;

/// A service account: the project, the account's email and the private key it signs its assertion with.
/// PHP: the JSON key `kreait/laravel-firebase` reads for `FIREBASE_CREDENTIALS`, which `google/auth`'s
/// `ServiceAccountCredentials` uses.
///
/// The key is a secret. [`Debug`](fmt::Debug) never shows it, and neither does an error: a message names the
/// field that is wrong and never holds a value.
///
/// ```
/// use laravel_rust_fcm_core::{Error, ServiceAccount};
///
/// // Not a service-account key. The message says which field, and nothing of any value.
/// assert_eq!(
///     ServiceAccount::from_json(r#"{"type": "authorized_user"}"#).err(),
///     Some(Error::InvalidCredentials("its `type` is not `service_account`"))
/// );
/// ```
pub struct ServiceAccount {
    project_id: String,
    client_email: String,
    private_key_id: Option<String>,
    key: rsa::PrivateKey,
}

impl fmt::Debug for ServiceAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServiceAccount")
            .field("project_id", &self.project_id)
            .field("client_email", &self.client_email)
            .field("private_key", &"[not shown]")
            .finish()
    }
}

impl ServiceAccount {
    /// The account of a service-account key file, from its JSON.
    ///
    /// `type` must be `service_account`, and `project_id`, `client_email` and `private_key` must be there.
    /// `private_key` is the PEM text of an RSA key of at least 2048 bits. `private_key_id` becomes the `kid`
    /// of the assertion, as it does for `google/auth`. Nothing else in the file is read, `token_uri` included:
    /// the client posts its assertion to [`TOKEN_ENDPOINT`](crate::TOKEN_ENDPOINT), or to the endpoint it was
    /// given.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidCredentials`], naming the field that is wrong.
    pub fn from_json(json: &str) -> Result<Self, Error> {
        let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(json) else {
            return Err(Error::InvalidCredentials("it is not a JSON object"));
        };
        let invalid = Error::InvalidCredentials;

        if text(&fields, "type")? != Some("service_account") {
            return Err(invalid("its `type` is not `service_account`"));
        }
        let Some(project_id) = text(&fields, "project_id")? else {
            return Err(invalid("it has no `project_id`"));
        };
        if !is_project_id(project_id) {
            return Err(invalid("its `project_id` is not a project id"));
        }
        let Some(client_email) = text(&fields, "client_email")? else {
            return Err(invalid("it has no `client_email`"));
        };
        if client_email.is_empty() {
            return Err(invalid("its `client_email` is empty"));
        }
        let Some(private_key) = text(&fields, "private_key")? else {
            return Err(invalid("it has no `private_key`"));
        };

        Ok(Self {
            project_id: project_id.to_owned(),
            client_email: client_email.to_owned(),
            private_key_id: text(&fields, "private_key_id")?
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
            key: parse_key(private_key)?,
        })
    }

    /// [`from_json`](Self::from_json) on the contents of a file.
    ///
    /// # Errors
    ///
    /// [`Error::CredentialsFile`] when the file cannot be read, then what [`from_json`](Self::from_json)
    /// returns.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref();
        let json = std::fs::read_to_string(path).map_err(|_| Error::CredentialsFile {
            path: path.display().to_string(),
        })?;

        Self::from_json(&json)
    }

    /// The project the messages are sent from. It is what goes into the URL of every send, so it is checked
    /// when the account is read: six to thirty lowercase letters, digits and hyphens, starting with a letter.
    #[must_use]
    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    pub(crate) fn client_email(&self) -> &str {
        &self.client_email
    }

    pub(crate) fn private_key_id(&self) -> Option<&str> {
        self.private_key_id.as_deref()
    }

    pub(crate) fn key(&self) -> &rsa::PrivateKey {
        &self.key
    }
}

/// A field that is text, `None` when it is missing or `null`.
fn text<'a>(fields: &'a Map<String, Value>, name: &'static str) -> Result<Option<&'a str>, Error> {
    match fields.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(Error::InvalidCredentials(match name {
            "type" => "`type` is not text",
            "project_id" => "`project_id` is not text",
            "client_email" => "`client_email` is not text",
            "private_key" => "`private_key` is not text",
            _ => "`private_key_id` is not text",
        })),
    }
}

/// Google's rule for a project id: a letter, then up to twenty-nine letters, digits and hyphens, and not a
/// hyphen at the end.
fn is_project_id(project_id: &str) -> bool {
    let bytes = project_id.as_bytes();
    (6..=30).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
        && bytes[bytes.len() - 1] != b'-'
}

/// The RSA key of a PEM block: the PKCS#8 text Google writes, or a PKCS#1 one.
fn parse_key(pem: &str) -> Result<rsa::PrivateKey, Error> {
    let invalid = Error::InvalidCredentials;
    let wrong = || invalid("its `private_key` is not an RSA key");
    let key = if pem.contains("-----BEGIN PRIVATE KEY-----") {
        rsa::PrivateKey::from_pkcs8_pem(pem).map_err(|_| wrong())?
    } else if pem.contains("-----BEGIN RSA PRIVATE KEY-----") {
        rsa::PrivateKey::from_pkcs1_pem(pem).map_err(|_| wrong())?
    } else {
        return Err(invalid("its `private_key` is not a PEM key"));
    };
    if key.size() < 256 {
        return Err(invalid("its `private_key` is smaller than 2048 bits"));
    }

    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::{ServiceAccount, is_project_id};

    const KEY: &str = include_str!("../../../conformance/cases/synthetic-rsa-key.pem");

    fn json(fields: &[(&str, &str)]) -> String {
        let fields: Vec<_> = fields
            .iter()
            .map(|(name, value)| format!("{name:?}: {value:?}"))
            .collect();
        format!("{{{}}}", fields.join(","))
    }

    fn valid() -> Vec<(&'static str, &'static str)> {
        vec![
            ("type", "service_account"),
            ("project_id", "synthetic-project-123"),
            (
                "client_email",
                "fcm@synthetic-project-123.iam.gserviceaccount.com",
            ),
            ("private_key", KEY),
        ]
    }

    #[test]
    fn a_project_id_follows_googles_rule() {
        for good in ["abc123", "synthetic-project-123", "a12345", "a-b-c-d-e-f"] {
            assert!(is_project_id(good), "{good}");
        }
        for bad in [
            "",
            "abc12",
            "0abcde",
            "Capital",
            "abc-def-",
            "abc/def",
            "abc/../x",
            "abc def",
            "a1234567890123456789012345678901",
        ] {
            assert!(!is_project_id(bad), "{bad}");
        }
    }

    #[test]
    fn the_account_reads_and_says_which_field_is_wrong() {
        let account = ServiceAccount::from_json(&json(&valid())).expect("a valid key");
        assert_eq!(account.project_id(), "synthetic-project-123");

        let without = |field| {
            let mut fields = valid();
            fields.retain(|(name, _)| *name != field);
            ServiceAccount::from_json(&json(&fields))
        };
        assert_eq!(
            without("type").err(),
            Some(super::Error::InvalidCredentials(
                "its `type` is not `service_account`"
            ))
        );
        assert_eq!(
            without("project_id").err(),
            Some(super::Error::InvalidCredentials("it has no `project_id`"))
        );
        assert_eq!(
            without("client_email").err(),
            Some(super::Error::InvalidCredentials("it has no `client_email`"))
        );
        assert_eq!(
            without("private_key").err(),
            Some(super::Error::InvalidCredentials("it has no `private_key`"))
        );
        assert_eq!(
            ServiceAccount::from_json("{").err(),
            Some(super::Error::InvalidCredentials("it is not a JSON object"))
        );

        let mut fields = valid();
        fields[1] = ("project_id", "abc/../../x");
        assert_eq!(
            ServiceAccount::from_json(&json(&fields)).err(),
            Some(super::Error::InvalidCredentials(
                "its `project_id` is not a project id"
            ))
        );
    }

    #[test]
    fn the_key_never_shows() {
        let account = ServiceAccount::from_json(&json(&valid())).expect("a valid key");
        let shown = format!("{account:?}");
        assert!(shown.contains("synthetic-project-123"), "{shown}");
        assert!(!shown.contains("MII"), "{shown}");

        let mut fields = valid();
        fields[3] = ("private_key", "not a key");
        let error = ServiceAccount::from_json(&json(&fields)).expect_err("not a key");
        assert_eq!(
            error,
            super::Error::InvalidCredentials("its `private_key` is not a PEM key")
        );
        assert!(!error.to_string().contains("not a key"));
    }
}
