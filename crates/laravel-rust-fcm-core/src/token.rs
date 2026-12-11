//! The assertion the client signs, and the access token it is exchanged for.

use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rsa::Pkcs1v15Sign;
use rsa::sha2::{Digest, Sha256};
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use crate::{Error, FCM_SCOPE, ISSUED_AT_SKEW, REFRESH_MARGIN, ServiceAccount, TOKEN_LIFETIME};

/// The assertion `google/auth` signs for the account: a JWT whose header is `{"typ": "JWT", "alg": "RS256"}`
/// with `kid` when the key file has a `private_key_id`, and whose claims are `iss`, `exp`, `iat`, `aud` and
/// `scope`, in that order. RS256 is deterministic, so the same account, audience and moment give the same
/// assertion.
pub(crate) fn assertion(account: &ServiceAccount, audience: &str, now: u64) -> Result<String, Error> {
    let mut header = Map::new();
    header.insert("typ".into(), Value::String("JWT".into()));
    header.insert("alg".into(), Value::String("RS256".into()));
    if let Some(kid) = account.private_key_id() {
        header.insert("kid".into(), Value::String(kid.into()));
    }
    let mut claims = Map::new();
    claims.insert("iss".into(), Value::String(account.client_email().into()));
    claims.insert(
        "exp".into(),
        Value::from(now.saturating_add(TOKEN_LIFETIME.as_secs())),
    );
    claims.insert(
        "iat".into(),
        Value::from(now.saturating_sub(ISSUED_AT_SKEW.as_secs())),
    );
    claims.insert("aud".into(), Value::String(audience.into()));
    claims.insert("scope".into(), Value::String(FCM_SCOPE.into()));
    let write = |value: Value| serde_json::to_string(&value).map_err(|_| Error::NotWritable);

    let signing_input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(write(Value::Object(header))?),
        URL_SAFE_NO_PAD.encode(write(Value::Object(claims))?)
    );
    let signature = account
        .key()
        .sign(
            Pkcs1v15Sign::new::<Sha256>(),
            &Sha256::digest(signing_input.as_bytes()),
        )
        .map_err(|_| Error::InvalidCredentials("its `private_key` can not sign"))?;

    Ok(format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(signature)))
}

/// The access token the client holds until it is about to expire.
struct Cached {
    access_token: Zeroizing<String>,
    expires_at: u64,
}

/// One access token per client, read by every send and replaced when it is nearly expired.
///
/// A send looks in the cache before each round of requests, and only a send that finds no usable token asks
/// the token endpoint. Two sends that start at the same moment can both find it empty and both ask; the
/// endpoint answers both and each keeps what it got.
pub(crate) struct TokenCache(Mutex<Option<Cached>>);

impl TokenCache {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// The token, when the one held still has more than [`REFRESH_MARGIN`] to live at `now`.
    pub(crate) fn get(&self, now: u64) -> Option<Zeroizing<String>> {
        // A lock that cannot be taken is treated as an empty cache, so the token is asked for again.
        self.0
            .lock()
            .ok()?
            .as_ref()
            .filter(|cached| now.saturating_add(REFRESH_MARGIN.as_secs()) < cached.expires_at)
            .map(|cached| cached.access_token.clone())
    }

    pub(crate) fn set(&self, access_token: String, expires_at: u64) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(Cached {
                access_token: Zeroizing::new(access_token),
                expires_at,
            });
        }
    }

    /// Forgets the token when it is the one held: FCM refused it, so the next request asks for another.
    /// A newer token another send kept stays.
    pub(crate) fn invalidate(&self, refused: &str) {
        if let Ok(mut slot) = self.0.lock()
            && slot
                .as_ref()
                .is_some_and(|cached| cached.access_token.as_str() == refused)
        {
            *slot = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::TokenCache;

    #[test]
    fn a_token_is_kept_until_it_is_nearly_expired() {
        let cache = TokenCache::new();
        assert!(cache.get(1_000).is_none());

        cache.set("synthetic".into(), 1_000 + 3_600);
        assert_eq!(
            cache.get(1_000).as_ref().map(|token| token.as_str()),
            Some("synthetic")
        );
        assert!(cache.get(1_000 + 3_600 - 61).is_some());
        assert!(cache.get(1_000 + 3_600 - 60).is_none(), "the margin has started");
        assert_eq!(super::super::REFRESH_MARGIN, Duration::from_secs(60));
    }

    #[test]
    fn a_refused_token_is_forgotten_and_a_newer_one_stays() {
        let cache = TokenCache::new();
        cache.set("first".into(), 1_000 + 3_600);

        cache.invalidate("another");
        assert!(
            cache.get(1_000).is_some(),
            "another token was not the one refused"
        );

        cache.invalidate("first");
        assert!(cache.get(1_000).is_none(), "the refused token is not used again");

        cache.set("second".into(), 1_000 + 3_600);
        cache.invalidate("first");
        assert_eq!(
            cache.get(1_000).as_ref().map(|token| token.as_str()),
            Some("second")
        );
    }
}
