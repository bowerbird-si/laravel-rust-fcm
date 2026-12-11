//! Carrying the client's requests on an HTTP client of this package's own.

use std::time::Duration;

use laravel::http::client::reqwest;
use laravel_rust_fcm_core::{HttpRequest, HttpResponse, MAX_RESPONSE_BYTES, Transport, TransportError};

use crate::config::{ConfigError, FcmConfig};

/// Carries the client's requests to FCM and to the token endpoint.
///
/// It is this package's own, so nothing of the application's HTTP client applies to it: no hook, no
/// fake and no setting can see the request, which carries the access token. A request is never
/// redirected, and one attempt is one request on the wire: the framework's queue retries a failed
/// delivery, and this crate alone decides what is sent.
pub struct FcmTransport {
    http: reqwest::Client,
    timeout: Duration,
}

impl FcmTransport {
    pub(crate) fn new(config: &FcmConfig, loopback: bool) -> Result<Self, ConfigError> {
        install_tls_provider();
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(*config.connect_timeout);
        // A loopback endpoint is a local server standing in for FCM. A proxy the environment names
        // would come between the two, and read the request.
        if loopback {
            builder = builder.no_proxy();
        }
        let http = builder.build().map_err(|error| {
            ConfigError::new(format!(
                "the HTTP client of the FCM sender could not be built: {error}"
            ))
        })?;

        Ok(Self {
            http,
            timeout: *config.timeout,
        })
    }

    async fn post(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let mut send = self.http.post(&request.url);
        for (name, value) in &request.headers {
            send = send.header(name, value);
        }
        let mut response = send
            .body(request.body)
            .timeout(self.timeout)
            .send()
            .await
            .map_err(transport_error)?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.as_str().to_owned(), value.to_owned()))
            })
            .collect();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
            if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                // One byte over the cap is enough for the client to refuse the reply. No more of it
                // is read: what is left may be far larger than the cap.
                body.resize(MAX_RESPONSE_BYTES + 1, 0);
                break;
            }
            body.extend_from_slice(&chunk);
        }

        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

/// The transport's own words, without the chain of causes under them: the first message names the
/// failure and the address, and nothing of a header or a body.
fn transport_error(error: reqwest::Error) -> TransportError {
    if error.is_timeout() {
        TransportError::Timeout(error.to_string())
    } else {
        TransportError::Connect(error.to_string())
    }
}

/// Makes sure the process has a TLS crypto provider, as Laravel does when it creates an application.
///
/// The framework's reqwest comes without one, and building any client without it panics, for a plain
/// `http` address as much as for `https`. A client made by hand, before or without an application,
/// would meet that. The provider is the framework's own, and it is installed only when the process
/// has none, so one the application chose first stays.
fn install_tls_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        // Another thread may have installed one in between. Then this call is not needed, and its
        // refusal is not an error.
        //
        // rustls deprecates `ring` for having no post-quantum algorithms. It is the provider the
        // framework installs, and a process should keep to one TLS stack.
        #[allow(deprecated, reason = "the provider the framework installs")]
        let provider = rustls::crypto::ring::default_provider();
        let _ = provider.install_default();
    }
}

impl Transport for FcmTransport {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        self.post(request).await
    }
}
