//! Carrying a request to FCM and its reply back.

/// One request of the client: a `POST` with its headers and its body.
///
/// The headers carry the access token, and the body of a token request the signed assertion, so
/// [`Debug`](std::fmt::Debug) shows neither: the URL, the names of the headers and the length of the
/// body.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpRequest {
    /// The URL the request is posted to.
    pub url: String,
    /// The headers, in the order the client set them, with lowercase names. `Content-Length` is not among
    /// them: the transport adds it for the body.
    pub headers: Vec<(String, String)>,
    /// The body, encoded.
    pub body: Vec<u8>,
}

impl std::fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpRequest")
            .field("url", &self.url)
            .field(
                "headers",
                &self.headers.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            )
            .field("body", &format_args!("{} bytes", self.body.len()))
            .finish()
    }
}

impl HttpRequest {
    pub(crate) fn post(url: String, content_type: &str, body: Vec<u8>) -> Self {
        Self {
            url,
            headers: vec![("content-type".into(), content_type.into())],
            body,
        }
    }

    pub(crate) fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub(crate) fn bearer(self, token: &str) -> Self {
        self.header("authorization", format!("Bearer {token}"))
    }
}

/// One reply, read to its end.
///
/// [`Debug`](std::fmt::Debug) shows the status, the names of the headers and the length of the body:
/// the reply of the token endpoint holds the access token.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// The status code.
    pub status: u16,
    /// The headers, with lowercase names.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl std::fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field(
                "headers",
                &self.headers.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            )
            .field("body", &format_args!("{} bytes", self.body.len()))
            .finish()
    }
}

impl HttpResponse {
    /// A reply with a body, for a transport a test writes.
    #[must_use]
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
        }
    }

    /// The same reply with one more header.
    #[must_use]
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_ascii_lowercase(), value.into()));
        self
    }

    /// The first value of a header, by its lowercase name.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Why a request never got a reply.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TransportError {
    /// The host could not be reached, the connection broke, or TLS failed. The message is the transport's.
    #[error("{0}")]
    Connect(String),
    /// No reply came in time. The message is the transport's.
    #[error("{0}")]
    Timeout(String),
}

/// Carries the client's requests to FCM and to the token endpoint.
///
/// The client posts every request itself; the transport only sends what it is given and hands the reply back.
/// A reply with any status is a reply: the client reads the status. `laravel-rust-fcm` has one for the HTTP
/// client of Laravel for Rust, and a test writes its own:
///
/// ```
/// use laravel_rust_fcm_core::{HttpRequest, HttpResponse, Transport, TransportError};
///
/// #[derive(Clone, Copy)]
/// struct Refusing;
///
/// impl Transport for Refusing {
///     async fn send(&self, _request: HttpRequest) -> Result<HttpResponse, TransportError> {
///         Err(TransportError::Connect("no network in this example".into()))
///     }
/// }
/// ```
pub trait Transport: Send + Sync + 'static {
    /// Sends one request and waits for its reply.
    fn send(&self, request: HttpRequest)
    -> impl Future<Output = Result<HttpResponse, TransportError>> + Send;
}

#[cfg(test)]
mod tests {
    use super::{HttpRequest, HttpResponse};

    #[test]
    fn a_header_is_found_whatever_its_case() {
        let reply = HttpResponse::new(429, "").with_header("Retry-After", "30");
        assert_eq!(reply.header("retry-after"), Some("30"));
        assert_eq!(reply.header("Retry-After"), Some("30"));
        assert_eq!(reply.header("content-type"), None);
    }

    #[test]
    fn debug_shows_no_header_value_and_no_body() {
        let request = HttpRequest::post(
            "https://fcm.example/v1/".to_owned(),
            "application/json",
            b"{}".to_vec(),
        )
        .bearer("synthetic-access-token");
        let shown = format!("{request:?}");
        assert!(
            shown.starts_with("HttpRequest { url: \"https://fcm.example/v1/\""),
            "{shown}"
        );
        assert!(shown.contains(r#""authorization""#), "{shown}");
        assert!(shown.contains("2 bytes"), "{shown}");
        assert!(!shown.contains("synthetic-access-token"), "{shown}");

        let reply = HttpResponse::new(200, r#"{"access_token":"synthetic-access-token"}"#)
            .with_header("content-type", "application/json");
        let shown = format!("{reply:?}");
        assert!(shown.contains("status: 200"), "{shown}");
        assert!(shown.contains(r#""content-type""#), "{shown}");
        assert!(!shown.contains("synthetic-access-token"), "{shown}");
    }
}
