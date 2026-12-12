//! The client: a message prepared the way PHP's pipeline prepares it, posted to FCM HTTP v1, and its reply
//! read into a report.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::future::join_all;
use serde_json::{Map, Value};
use url::{Host, Url};

use crate::apns::{set_content_available, set_push_type};
use crate::credentials::ServiceAccount;
use crate::error::Error;
use crate::message::FcmMessage;
use crate::report::{
    MessageTarget, MulticastSendReport, SendError, SendErrorKind, SendReport, TargetKind, has_reason,
    names_reason, quotes_token,
};
use crate::token::{TokenCache, assertion};
use crate::transport::{HttpRequest, HttpResponse, Transport, TransportError};
use crate::{
    CONCURRENT_REQUESTS, FCM_ENDPOINT, MAX_RESPONSE_BYTES, MAX_TOKEN_LIFETIME, TOKEN_ENDPOINT,
    TOKENS_PER_REQUEST,
};

/// The moment, in seconds since the Unix epoch. A client reads it through a function, so a test can freeze it.
type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The status FCM answers when it refuses the access token a request carried.
const UNAUTHORIZED: u16 = 401;

/// The longest access token the client puts in a header.
const MAX_TOKEN_LENGTH: usize = 4 * 1024;

/// Where the client sends: FCM's API and the token endpoint.
///
/// Both default to Google's addresses. Another address must be `https`, or `http` on a loopback address
/// written as an address, so a local server can stand in for Google in a test. The client posts a bearer
/// token to each, so nowhere else is allowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    fcm: String,
    token: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            fcm: FCM_ENDPOINT.into(),
            token: TOKEN_ENDPOINT.into(),
        }
    }
}

impl Endpoints {
    /// Google's addresses.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The API every send is posted to: `{fcm}projects/{project}/messages:send`.
    #[must_use]
    pub fn fcm(&self) -> &str {
        &self.fcm
    }

    /// Where the assertion is exchanged for an access token.
    #[must_use]
    pub fn token(&self) -> &str {
        &self.token
    }

    /// FCM's API at another address, with or without its last `/`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidEndpoint`] when the address is not one a bearer token may be posted to.
    pub fn with_fcm(self, endpoint: impl AsRef<str>) -> Result<Self, Error> {
        let mut fcm = check(endpoint.as_ref())?;
        if !fcm.ends_with('/') {
            fcm.push('/');
        }

        Ok(Self { fcm, ..self })
    }

    /// The token endpoint at another address.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidEndpoint`] when the address is not one an assertion may be posted to.
    pub fn with_token(self, endpoint: impl AsRef<str>) -> Result<Self, Error> {
        Ok(Self {
            token: check(endpoint.as_ref())?,
            ..self
        })
    }
}

/// Whether an endpoint is `http` on a loopback IP address written as an address: `127.0.0.1` or `::1`.
/// Only a local server standing in for FCM uses it. A name is not enough: `localhost` is resolved by the
/// system, and a wrong resolution would send the secret somewhere else.
#[must_use]
pub fn is_loopback_endpoint(endpoint: &str) -> bool {
    url::Url::parse(endpoint).is_ok_and(|url| {
        url.scheme() == "http"
            && match url.host() {
                Some(Host::Domain(_)) | None => false,
                Some(Host::Ipv4(ip)) => ip.is_loopback(),
                Some(Host::Ipv6(ip)) => ip.is_loopback(),
            }
    })
}

/// `https` anywhere, or `http` on a loopback address written as an address.
fn check(endpoint: &str) -> Result<String, Error> {
    // The address is never in the error: one that is refused may hold a password or a query.
    let invalid = |what: &'static str| Error::InvalidEndpoint(what);
    let Ok(url) = Url::parse(endpoint) else {
        return Err(invalid("it is not a URL"));
    };
    // No user or password in the address, and nothing after the path: both would be sent along.
    if url.host_str().is_none() {
        return Err(invalid("it has no host"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("it has a user or a password"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid("it has a query or a fragment"));
    }
    if url.scheme() != "https" && !is_loopback_endpoint(endpoint) {
        return Err(invalid(
            "it is neither `https` nor `http` on a loopback address written as one",
        ));
    }

    Ok(url.to_string())
}

/// Sends messages through FCM's HTTP v1 API for one service account. PHP: `Kreait\Firebase\Contract\Messaging`,
/// with the access token `google/auth` fetches for it.
///
/// The client makes one request per target, whatever the number of tokens, as the PHP pipeline does: FCM
/// HTTP v1 has no batch request. Each request carries the message as PHP prepares it, with the two APNs
/// fields that make iOS show a notification or deliver data silently.
///
/// A failure FCM reports for one target stays in the report of that target, and never fails a
/// [`send_multicast`](Self::send_multicast). An [`Error`] is for what went wrong before FCM could answer.
pub struct Client<T> {
    transport: T,
    credentials: ServiceAccount,
    endpoints: Endpoints,
    clock: Clock,
    token: TokenCache,
}

impl<T> Client<T> {
    /// The client of this account, sending to Google.
    #[must_use]
    pub fn new(transport: T, credentials: ServiceAccount) -> Self {
        Self::with_endpoints(transport, credentials, Endpoints::default())
    }

    /// The client of this account, sending to these endpoints.
    #[must_use]
    pub fn with_endpoints(transport: T, credentials: ServiceAccount, endpoints: Endpoints) -> Self {
        Self {
            transport,
            credentials,
            endpoints,
            clock: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs())
            }),
            token: TokenCache::new(),
        }
    }

    /// FCM's API at another address, such as a local server's in a test. [`Endpoints::with_fcm`] says which
    /// addresses are allowed.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidEndpoint`].
    pub fn with_fcm_endpoint(self, endpoint: impl AsRef<str>) -> Result<Self, Error> {
        Ok(Self {
            endpoints: self.endpoints.with_fcm(endpoint)?,
            ..self
        })
    }

    /// The token endpoint at another address.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidEndpoint`].
    pub fn with_token_endpoint(self, endpoint: impl AsRef<str>) -> Result<Self, Error> {
        Ok(Self {
            endpoints: self.endpoints.with_token(endpoint)?,
            ..self
        })
    }

    /// Reads the time from this function, in seconds since the Unix epoch. A test freezes the clock with it.
    #[must_use]
    pub fn with_clock(self, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        Self {
            clock: Arc::new(clock),
            ..self
        }
    }

    /// The project the messages are sent from.
    #[must_use]
    pub fn project_id(&self) -> &str {
        self.credentials.project_id()
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }
}

impl<T> std::fmt::Debug for Client<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The token and the key are not shown.
        f.debug_struct("Client")
            .field("project", &self.project_id())
            .field("endpoints", &self.endpoints)
            .finish_non_exhaustive()
    }
}

impl<T: Transport> Client<T> {
    /// Sends the message to its target: the `token`, the `topic` or the `condition` it names. PHP:
    /// `Messaging::send()`, which returns FCM's reply and throws the failure of the target.
    ///
    /// What comes back is FCM's reply. When it quoted the access token, none of it does: what comes
    /// back then is the package's own object, `{"withheld": "the reply quoted the access token"}`.
    ///
    /// # Errors
    ///
    /// [`Error::MissingTarget`] when the message names none of the three; what the message cannot be prepared
    /// with, such as [`Error::ReservedDataKey`], before anything is sent; [`Error::Messaging`] when FCM
    /// refused the message or never got it; [`Error::InvalidResponse`] when the reply could not be read.
    pub async fn send(&self, message: &FcmMessage) -> Result<Value, Error> {
        self.send_or_validate(message, false).await
    }

    /// Asks FCM whether it would take the message, without sending it. PHP: `Messaging::validate()`.
    ///
    /// # Errors
    ///
    /// What [`send`](Self::send) returns.
    pub async fn validate(&self, message: &FcmMessage) -> Result<Value, Error> {
        self.send_or_validate(message, true).await
    }

    /// Sends the message to every device token, one request per token, and reports on each in the order of
    /// the tokens. The message's own `token`, `topic` and `condition` are left out of every request: the
    /// token is the target. A token that is empty is left out. PHP: `Messaging::sendMulticast()`.
    ///
    /// # Errors
    ///
    /// [`Error::NoRegistrationTokens`] when no token is left, and what a message cannot be prepared with,
    /// before anything is sent.
    pub async fn send_multicast<I, S>(
        &self,
        message: &FcmMessage,
        tokens: I,
    ) -> Result<MulticastSendReport, Error>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let tokens: Vec<String> = tokens
            .into_iter()
            .map(|token| token.as_ref().to_owned())
            .filter(|token| !token.is_empty())
            .collect();
        if tokens.is_empty() {
            return Err(Error::NoRegistrationTokens);
        }

        // PHP sends the tokens in chunks of `TOKENS_PER_REQUEST`, and prepares every message of a chunk
        // before it sends any of them.
        let message = message.to_value()?;
        let mut reports = Vec::with_capacity(tokens.len());
        for round in tokens.chunks(TOKENS_PER_REQUEST) {
            let requests = round
                .iter()
                .map(|token| Ok((to_token(&message, token)?, MessageTarget::token(token))))
                .collect::<Result<Vec<_>, Error>>()?;
            reports.extend(self.deliver(&requests, false, self.now()).await?);
        }

        Ok(MulticastSendReport::from_items(reports))
    }

    /// Sends every message to its own target, one request each, and reports on each in the order of the
    /// messages. A message with no target is sent as it stands, and FCM refuses it. PHP: `Messaging::sendAll()`.
    ///
    /// # Errors
    ///
    /// What a message cannot be prepared with, before anything is sent.
    pub async fn send_all(&self, messages: &[FcmMessage]) -> Result<MulticastSendReport, Error> {
        let requests = messages
            .iter()
            .map(|message| {
                let payload = payload(message)?;
                let target = target_of(&payload);

                Ok((payload, target))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let reports = self.deliver(&requests, false, self.now()).await?;

        Ok(MulticastSendReport::from_items(reports))
    }

    /// The access token every request carries, fetched once and reused until it is about to expire.
    ///
    /// # Errors
    ///
    /// [`Error::TokenRequest`] when the token endpoint refused, [`Error::InvalidResponse`] when its reply
    /// could not be read, and [`Error::Messaging`] when it could not be reached.
    pub async fn access_token(&self) -> Result<String, Error> {
        if let Some(token) = self.token.get(self.now()) {
            return Ok(token.to_string());
        }

        let (request, assertion) = self.token_request()?;
        let reply = match self.transport.send(request).await {
            Ok(reply) => reply,
            Err(error) => {
                // The transport's words may quote the assertion they carried.
                let mut failure = SendError::connection(unreachable(&error));
                failure.without(&[&assertion]);

                return Err(Error::Messaging(failure));
            }
        };
        // What the endpoint says may quote the assertion back.
        let (token, expires_in) = read_token(reply.status, &reply.body, &[&assertion])?;
        self.token
            .set(token.clone(), self.now().saturating_add(expires_in));

        Ok(token)
    }

    async fn send_or_validate(&self, message: &FcmMessage, validate_only: bool) -> Result<Value, Error> {
        let payload = payload(message)?;
        let target = target_of(&payload);
        if target.kind() == TargetKind::Unknown {
            return Err(Error::MissingTarget);
        }

        one(self
            .deliver(&[(payload, target)], validate_only, self.now())
            .await?)
    }

    /// Sends the message to this topic, whatever target the message names: [`to_topic`] leaves the
    /// message's `token` and `condition` out and names the topic, so a custom option of the message
    /// cannot send it anywhere else. `FcmTopicChannel` of `laravel-rust-fcm` sends this way for a
    /// notifiable that is routed to a topic. PHP: `FcmTopicChannel::send()`, which sets the topic and
    /// calls `Messaging::send()`.
    ///
    /// # Errors
    ///
    /// What [`send`](Self::send) returns.
    pub async fn send_to_topic(&self, message: &FcmMessage, topic: &str) -> Result<Value, Error> {
        let payload = to_topic(&payload(message)?, topic);

        one(self
            .deliver(&[(payload, MessageTarget::topic(topic))], false, self.now())
            .await?)
    }

    /// Posts the requests, [`CONCURRENT_REQUESTS`] at a time, and reads each reply into its report.
    ///
    /// A reply that cannot be read fails the whole send, as the exception PHP throws for it does.
    async fn deliver(
        &self,
        requests: &[(Value, MessageTarget)],
        validate_only: bool,
        now: u64,
    ) -> Result<Vec<SendReport>, Error> {
        let mut reports = Vec::with_capacity(requests.len());
        for batch in requests.chunks(CONCURRENT_REQUESTS) {
            let token = match self.access_token().await {
                Ok(token) => token,
                Err(error) => {
                    // No token means no request. Every target left in this round fails the way PHP's
                    // reports do when its middleware could not fetch a token: with an authentication
                    // error. The next round asks for a token again.
                    let failure = SendError::new(
                        SendErrorKind::AuthenticationError,
                        format!("Unable to fetch an access token: {error}"),
                    );
                    reports.extend(
                        requests[reports.len()..]
                            .iter()
                            .map(|(_, target)| SendReport::failure(target.clone(), failure.clone())),
                    );
                    break;
                }
            };
            let mut sent = self.post(batch, &token, validate_only).await?;
            let next = self
                .again_after_a_refused_token(batch, &token, validate_only, &mut sent)
                .await?;
            // A failure's text quotes what FCM said, and FCM may have quoted a token back.
            let secrets = [token.as_str(), next.as_deref().unwrap_or(&token)];
            for ((_, target), reply) in batch.iter().zip(sent) {
                reports.push(settle(target.clone(), reply, &secrets, now)?);
            }
        }

        Ok(reports)
    }

    /// FCM answers [`UNAUTHORIZED`] when it refuses the access token a request carried: one that expired
    /// early, or that was revoked. The token is forgotten and asked for again. When the endpoint gives
    /// another one, each request that got the refusal is sent once more with it: FCM took nothing from
    /// the first attempt, so no message is delivered twice, and a request is on the wire at most twice.
    /// When it gives the same token again, or none, the request is not repeated and the refusal is
    /// reported.
    ///
    /// A `401` for the Apple or the web push credentials is not about the token ([`refuses_token`]):
    /// the token stays and the refusal is reported. A token FCM refuses again on the second attempt is
    /// forgotten too, and its refusal is reported. The package cannot tell a token the endpoint gives
    /// again from a new one: the next send carries it.
    async fn again_after_a_refused_token(
        &self,
        batch: &[(Value, MessageTarget)],
        token: &str,
        validate_only: bool,
        sent: &mut [Result<HttpResponse, TransportError>],
    ) -> Result<Option<String>, Error> {
        let refused: Vec<usize> = sent
            .iter()
            .enumerate()
            .filter(|(_, reply)| matches!(reply, Ok(reply) if refuses_token(reply)))
            .map(|(index, _)| index)
            .collect();
        if refused.is_empty() {
            return Ok(None);
        }

        self.token.invalidate(token);
        let Ok(next) = self.access_token().await else {
            return Ok(None);
        };
        if next == token {
            // The endpoint stands by the token FCM refused: it is not kept.
            self.token.invalidate(&next);

            return Ok(None);
        }
        let again = refused
            .iter()
            .map(|&index| batch[index].clone())
            .collect::<Vec<_>>();
        let answers = self.post(&again, &next, validate_only).await?;
        let refused_again = answers
            .iter()
            .any(|answer| matches!(answer, Ok(reply) if refuses_token(reply)));
        for (index, answer) in refused.into_iter().zip(answers) {
            sent[index] = answer;
        }
        if refused_again {
            self.token.invalidate(&next);
        }

        Ok(Some(next))
    }

    async fn post(
        &self,
        batch: &[(Value, MessageTarget)],
        token: &str,
        validate_only: bool,
    ) -> Result<Vec<Result<HttpResponse, TransportError>>, Error> {
        let requests = batch
            .iter()
            .map(|(payload, _)| self.request(token, payload, validate_only))
            .collect::<Result<Vec<_>, Error>>()?;

        Ok(join_all(requests.into_iter().map(|request| self.transport.send(request))).await)
    }

    /// The request PHP's `RequestFactory::createRequest()` makes. The project id was checked when the
    /// credentials were read, so the URL is built from it as it stands.
    fn request(&self, token: &str, payload: &Value, validate_only: bool) -> Result<HttpRequest, Error> {
        let mut body = Map::new();
        body.insert("message".into(), payload.clone());
        if validate_only {
            body.insert("validate_only".into(), Value::Bool(true));
        }
        let body = serde_json::to_vec(&Value::Object(body)).map_err(|_| Error::NotWritable)?;
        let url = format!(
            "{}projects/{}/messages:send",
            self.endpoints.fcm(),
            self.project_id()
        );

        Ok(HttpRequest::post(url, "application/json; charset=UTF-8", body)
            .header("accept", "application/json, text/plain;q=0.9")
            .bearer(token))
    }

    /// The request `google/auth` makes for a token, with the assertion it carries.
    fn token_request(&self) -> Result<(HttpRequest, String), Error> {
        let assertion = assertion(&self.credentials, self.endpoints.token(), self.now())?;
        let body = format!(
            "grant_type={}&assertion={}",
            form_encode("urn:ietf:params:oauth:grant-type:jwt-bearer"),
            form_encode(&assertion)
        );

        Ok((
            HttpRequest::post(
                self.endpoints.token().to_owned(),
                "application/x-www-form-urlencoded",
                body.into_bytes(),
            )
            .header("cache-control", "no-store"),
            assertion,
        ))
    }
}

/// Checks a message the way the PHP pipeline refuses one, before anything is sent: `custom()` is an
/// object, the sections of `apns` are objects, every value of `data` is a string, and no key of `data` is
/// reserved.
///
/// In PHP the same message is an exception out of the channel's `send()`. The channels of
/// `laravel-rust-fcm` run this check while the notification is built, so it fails before anything is
/// queued or sent.
///
/// # Errors
///
/// [`Error::NotAnObject`], [`Error::NotAStringMap`], [`Error::ReservedDataKey`] or
/// [`Error::ReservedDataPrefix`], naming what is wrong.
pub fn validate(message: &FcmMessage) -> Result<(), Error> {
    payload(message).map(|_| ())
}

/// The message as FCM receives it: [`FcmMessage::to_value`], then the two APNs changes of the PHP
/// pipeline. It is what goes on the wire under `message`. PHP: `Messaging::makeMessage()`.
///
/// # Errors
///
/// What [`validate`](validate) returns.
pub fn payload(message: &FcmMessage) -> Result<Value, Error> {
    prepare(message)
}

/// A message with every target left out and this device token as the only one, at the end, then
/// prepared. It is what a multicast sends for the token. PHP: `Messaging::withChangedTarget()`, then
/// `Messaging::makeMessage()`.
///
/// # Errors
///
/// What [`payload`](payload) returns.
pub fn to_token(message: &Value, token: &str) -> Result<Value, Error> {
    let mut payload = with_target(message, token);
    processors(&mut payload)?;

    Ok(payload)
}

/// The message with this topic as its only target: `token`, `condition` and `fid` are left out, and a
/// `topic` the message names gives way to this one where it stands. PHP's `withChangedTarget()`, which
/// it runs for a device token. The topic channel of `laravel-rust-fcm` runs this after the message was
/// written, for the topic a notifiable is routed to: no other target the message's options name is
/// left for the wire. What FCM makes of a message that names several is FCM's, and not asked.
#[must_use]
pub fn to_topic(message: &Value, topic: &str) -> Value {
    let mut fields = message.as_object().cloned().unwrap_or_default();
    fields.remove("token");
    fields.remove("condition");
    fields.remove("fid");
    fields.insert("topic".into(), Value::String(topic.to_owned()));

    Value::Object(fields)
}

/// The message as FCM receives it: [`FcmMessage::to_value`], then the two APNs changes of the PHP pipeline.
fn prepare(message: &FcmMessage) -> Result<Value, Error> {
    let mut payload = message.to_value()?;
    processors(&mut payload)?;

    Ok(payload)
}

/// PHP: `SetApnsPushTypeIfNeeded`, then `SetApnsContentAvailableIfNeeded`.
fn processors(payload: &mut Value) -> Result<(), Error> {
    if let Value::Object(fields) = payload {
        set_push_type(fields)?;
        set_content_available(fields)?;
    }

    Ok(())
}

/// The message with every target left out and this token as the only one, at the end. PHP:
/// `Messaging::withChangedTarget()`.
fn with_target(message: &Value, token: &str) -> Value {
    let empty = Map::new();
    // The other keys stay where they are, as they do for PHP's `unset()`.
    let mut fields: Map<String, Value> = message
        .as_object()
        .unwrap_or(&empty)
        .iter()
        .filter(|(name, _)| !matches!(name.as_str(), "condition" | "token" | "topic" | "fid"))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    fields.insert("token".into(), Value::String(token.into()));

    Value::Object(fields)
}

/// Where a message goes: its `condition`, else its `token`, else its `topic`, and nowhere
/// ([`TargetKind::Unknown`]) when it names none of them. PHP: `Messaging::getTarget()`.
#[must_use]
pub fn target_of(payload: &Value) -> MessageTarget {
    let named = |name: &str, kind| match payload.get(name) {
        Some(Value::String(text)) if !text.is_empty() => Some(MessageTarget::new(kind, text.clone())),
        _ => None,
    };

    named("condition", TargetKind::Condition)
        .or_else(|| named("token", TargetKind::Token))
        .or_else(|| named("topic", TargetKind::Topic))
        .unwrap_or_else(|| MessageTarget::new(TargetKind::Unknown, "unknown"))
}

/// The report of the one request a [`Client::send`] made, as what it returns.
fn one(reports: Vec<SendReport>) -> Result<Value, Error> {
    let Some(report) = reports.into_iter().next() else {
        return Err(Error::InvalidResponse("FCM", "no report was made"));
    };
    match report.into_parts() {
        (_, _, Some(error)) => Err(Error::Messaging(error)),
        (_, result, None) => Ok(result.unwrap_or_else(|| Value::Object(Map::new()))),
    }
}

/// One reply into its report. PHP: the `fulfilled` and `rejected` handlers of `Messaging::sendAll()`, and
/// `MessagingApiExceptionConverter::convertResponse()`.
///
/// `secrets` are the access tokens the requests carried: a failure's text quotes what FCM said, and FCM
/// may have quoted a token back.
fn settle(
    target: MessageTarget,
    reply: Result<HttpResponse, TransportError>,
    secrets: &[&str],
    now: u64,
) -> Result<SendReport, Error> {
    let reply = match reply {
        Ok(reply) => reply,
        Err(error) => {
            // The transport's words may quote what the request carried.
            let mut failure = SendError::connection(unreachable(&error));
            failure.without(secrets);

            return Ok(SendReport::failure(target, failure));
        }
    };
    // Read a `3xx` as a failure. The adapter follows no redirect.
    if (200..300).contains(&reply.status) {
        let result = read_reply(reply.status, &reply.body)?;
        // What FCM sent back may quote the token. Then none of it is given back: FCM's own reply to a
        // send is a name, and one that echoes the token is not FCM's.
        if quotes_token(&result, secrets) {
            return Ok(SendReport::withheld(target));
        }

        return Ok(SendReport::success(target, result));
    }

    let mut failure = SendError::from_reply(reply.status, &reply, now);
    failure.without(secrets);

    Ok(SendReport::failure(target, failure))
}

/// Whether FCM's reply refuses the access token a request carried: `401`, and not for the Apple or the
/// web push credentials, which FCM answers `401` for as well with the reason `THIRD_PARTY_AUTH_ERROR`.
/// That one is not about the token, which stays.
///
/// A body past the size cap is not read: the `401` is taken for a refusal of the token, so the token
/// is forgotten and asked for again. The request that got it goes once more only when the endpoint
/// gives another token.
///
/// A caller that carries its own requests asks the token endpoint again when this holds.
#[must_use]
pub fn refuses_token(reply: &HttpResponse) -> bool {
    if reply.status != UNAUTHORIZED {
        return false;
    }
    if reply.body.len() > MAX_RESPONSE_BYTES {
        return true;
    }

    !serde_json::from_slice::<Value>(&reply.body)
        .ok()
        .is_some_and(|error| has_reason(&error, "THIRD_PARTY_AUTH_ERROR"))
}

impl SendError {
    /// The failure FCM reported in a reply, by the status it answered with and what the reply says.
    /// PHP: `MessagingApiExceptionConverter::convertResponse()`.
    ///
    /// `now` is the moment the reply arrived, in seconds since the Unix epoch: it is where a
    /// `Retry-After` date counts from. A client that carries its own requests reads FCM's failures
    /// with this, and a send's reply with [`read_reply`].
    #[must_use]
    pub fn from_reply(status: u16, reply: &HttpResponse, now: u64) -> Self {
        fcm_error(status, reply, now)
    }
}

/// Reads the reply to a send FCM took: a `2xx` status and a body that is one JSON object, or
/// a list, as PHP takes one for the other. PHP: the `fulfilled` handler of `Messaging::sendAll()`.
///
/// A failure is not read here: [`SendError::from_reply`] reads it.
///
/// # Errors
///
/// [`Error::InvalidResponse`] when the status is not a `2xx`, the reply is longer than
/// [`MAX_RESPONSE_BYTES`], or the body is not one JSON object.
pub fn read_reply(status: u16, body: &[u8]) -> Result<Value, Error> {
    if !(200..300).contains(&status) {
        return Err(Error::InvalidResponse(
            "FCM",
            "the reply does not say FCM took the message",
        ));
    }
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(Error::InvalidResponse("FCM", "the reply is longer than 64 KiB"));
    }

    match serde_json::from_slice::<Value>(body) {
        Ok(value @ (Value::Object(_) | Value::Array(_))) => Ok(value),
        _ => Err(Error::InvalidResponse("FCM", "the reply is not a JSON object")),
    }
}

/// The failure FCM reported, by the status it answered with. PHP:
/// `MessagingApiExceptionConverter::convertResponse()`.
fn fcm_error(status: u16, reply: &HttpResponse, now: u64) -> SendError {
    // A reply past the cap was not read to its end, so its text says nothing and is not quoted.
    let oversize = reply.body.len() > MAX_RESPONSE_BYTES;
    let json = if oversize {
        None
    } else {
        serde_json::from_slice::<Value>(&reply.body).ok()
    };
    let text = if !oversize {
        std::str::from_utf8(&reply.body).ok()
    } else {
        None
    };
    let whole = || {
        if oversize {
            String::from("the reply is longer than 64 KiB")
        } else {
            text.unwrap_or("the reply is not UTF-8").to_owned()
        }
    };
    // The reason: `error.message` when it is a string, else `error` when it is one, else the whole body.
    let message = match json.as_ref().and_then(Value::as_object) {
        Some(object) => match object.get("error") {
            Some(Value::String(error)) => error.clone(),
            Some(Value::Object(error)) => match error.get("message") {
                Some(Value::String(message)) => message.clone(),
                _ => whole(),
            },
            _ => whole(),
        },
        None => whole(),
    };
    let errors = json.unwrap_or_else(|| Value::Array(Vec::new()));
    let retry_after = || retry_after(reply.header("retry-after"), now);
    let temporary = "The server encountered a temporary error and could not complete your request.";

    let gateway = status == 502 && !is_json(reply);
    let (kind, message, retry_after) = match status {
        400 => (SendErrorKind::InvalidMessage, message, None),
        401 => (SendErrorKind::AuthenticationError, message, None),
        403 if sender_id_mismatch(&errors, &message) => (SendErrorKind::SenderIdMismatch, message, None),
        403 => (SendErrorKind::AuthenticationError, message, None),
        404 => (SendErrorKind::NotFound, message, None),
        429 => (SendErrorKind::QuotaExceeded, message, retry_after()),
        500 => (SendErrorKind::ServerError, message, None),
        // An HTML page from a gateway says nothing; PHP puts its own sentence in the message, and asks to
        // wait thirty seconds when the page does not say how long.
        502 if gateway => (
            SendErrorKind::ServerUnavailable,
            temporary.to_owned(),
            retry_after().or_else(|| Some(Duration::from_secs(30))),
        ),
        502 | 503 => (SendErrorKind::ServerUnavailable, message, retry_after()),
        _ => (SendErrorKind::MessagingError, message, None),
    };

    let failure = SendError::new(kind, message)
        .with_errors(errors)
        .with_retry_after(retry_after);
    if !oversize && !gateway && text.is_none() {
        // PHP's invalid-token heuristic operates on bytes, even when the body cannot be displayed.
        failure.with_original_message(&reply.body)
    } else {
        failure
    }
}

/// PHP: `MessagingApiExceptionConverter::isSenderIdMismatch()`.
fn sender_id_mismatch(errors: &Value, message: &str) -> bool {
    let in_details = names_reason(errors, "SENDER_ID_MISMATCH");

    in_details || message.to_lowercase() == "senderid mismatch"
}

fn is_json(reply: &HttpResponse) -> bool {
    reply
        .header("content-type")
        .is_some_and(|value| value.to_ascii_lowercase().contains("json"))
}

/// `Retry-After`, counted from `now`: a number of seconds, or an HTTP date. PHP:
/// `MessagingApiExceptionConverter::getRetryAfter()`, which throws a value it cannot read away.
fn retry_after(value: Option<&str>, now: u64) -> Option<Duration> {
    let value = value?;
    // A number too large for a `Duration` is not a wait anyone meant.
    if let Ok(seconds) = value.trim().parse::<f64>()
        && seconds.is_finite()
        && seconds >= 0.0
    {
        return Duration::try_from_secs_f64(seconds).ok();
    }

    http_date(value).map(|then| Duration::from_secs(then.saturating_sub(now)))
}

/// An HTTP date in the form RFC 9110 asks for, `Thu, 01 Jan 2026 00:02:00 GMT`, as seconds since the epoch.
fn http_date(value: &str) -> Option<u64> {
    let mut parts = value.split_whitespace();
    let day_name = parts.next()?;
    let day: i64 = parts.next()?.parse().ok()?;
    let month = match parts.next()?.to_ascii_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    let year: i64 = parts.next()?.parse().ok()?;
    let mut time = parts.next()?.split(':');
    let hour: u64 = time.next()?.parse().ok()?;
    let minute: u64 = time.next()?.parse().ok()?;
    let second: u64 = time.next()?.parse().ok()?;
    if time.next().is_some() || !day_name.ends_with(',') || !parts.next()?.eq_ignore_ascii_case("gmt") {
        return None;
    }
    // Outside these the arithmetic below could overflow, and no HTTP date says so.
    if !(1_970..=9_999).contains(&year) || !(1..=31).contains(&day) {
        return None;
    }

    let seconds = u64::try_from(days_from_civil(year, month, u32::try_from(day).ok()?))
        .ok()?
        .checked_mul(86_400)?
        .checked_add(hour.checked_mul(3_600)?)?
        .checked_add(minute.checked_mul(60)?)?
        .checked_add(second)?;

    Some(seconds)
}

/// The days from the Unix epoch to a date: Howard Hinnant's `days_from_civil`.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i64::from(if month > 2 { month - 3 } else { month + 9 });
    let day_of_year = (153 * month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;

    era * 146_097 + day_of_era - 719_468
}

/// Reads the token endpoint's reply: the access token, and how many seconds it lives.
///
/// A client that carries its own requests reads the reply with this.
///
/// # Errors
///
/// [`Error::TokenRequest`] when the endpoint refused, and [`Error::InvalidResponse`] when its reply
/// could not be read.
pub fn read_token_reply(status: u16, body: &[u8]) -> Result<(String, u64), Error> {
    read_token(status, body, &[])
}

/// The token endpoint's reply: the access token, and how many seconds it lives. `secrets` are left out
/// of what the endpoint is quoted as saying.
fn read_token(status: u16, body: &[u8], secrets: &[&str]) -> Result<(String, u64), Error> {
    let invalid = |what: &'static str| Error::InvalidResponse("the token endpoint", what);
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(invalid("the reply is longer than 64 KiB"));
    }
    let json = serde_json::from_slice::<Value>(body).ok();
    // The endpoint's words, with every secret left out and no more than a line kept: a reply can say
    // anything.
    let quote = |text: &str| {
        let mut text = text.to_owned();
        for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
            if text.contains(secret) {
                text = text.replace(secret, "[not shown]");
            }
        }
        text.chars()
            .map(|character| {
                if character.is_control() || matches!(character, '\u{2028}' | '\u{2029}') {
                    ' '
                } else {
                    character
                }
            })
            .take(300)
            .collect::<String>()
    };
    if status != 200 {
        let (error, description) = match json.as_ref().and_then(Value::as_object) {
            Some(object) => (
                text_of(object, "error").map_or_else(|| "an error".to_owned(), quote),
                text_of(object, "error_description")
                    .map_or_else(String::new, |description| format!(" ({})", quote(description))),
            ),
            None => (format!("HTTP {status}"), String::new()),
        };

        return Err(Error::TokenRequest {
            status,
            error,
            description,
        });
    }
    let Some(object) = json.as_ref().and_then(Value::as_object) else {
        return Err(invalid("the reply is not a JSON object"));
    };
    let Some(access_token) = text_of(object, "access_token").filter(|token| is_bearer_token(token)) else {
        return Err(invalid("the reply has no access token a request can carry"));
    };
    let Some(expires_in) = object.get("expires_in").and_then(Value::as_u64) else {
        return Err(invalid("the reply has no expiry"));
    };

    // However long the endpoint says the token lives, it is kept for at most [`MAX_TOKEN_LIFETIME`]. A
    // token is worth an hour, and one that was not good would else be held until FCM refused it.
    Ok((
        access_token.to_owned(),
        expires_in.min(MAX_TOKEN_LIFETIME.as_secs()),
    ))
}

/// Whether a token can be the value of an `Authorization: Bearer` header, as RFC 6750 writes it: ASCII
/// letters, digits and `-._~+/`, then any number of `=`, and no longer than [`MAX_TOKEN_LENGTH`]. Any
/// other character is not a bearer token, and a control character would break the request that carried it.
fn is_bearer_token(token: &str) -> bool {
    let body = token.trim_end_matches('=');

    !body.is_empty()
        && token.len() <= MAX_TOKEN_LENGTH
        && body.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'+' | b'/')
        })
}

fn text_of<'a>(object: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    object.get(name).and_then(Value::as_str)
}

/// `application/x-www-form-urlencoded`: every byte but the unreserved characters of RFC 3986 is
/// percent-encoded.
fn form_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write as _;

            let _ = write!(encoded, "%{byte:02X}");
        }
    }

    encoded
}

/// What to say of a request that never got a reply. PHP prefixes the transport's message the same way.
fn unreachable(error: &TransportError) -> String {
    format!("Unable to connect to the API: {error}")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use std::time::Duration;

    use crate::{Error, MAX_RESPONSE_BYTES, SendError, SendErrorKind};

    use super::{check, days_from_civil, http_date, retry_after, target_of};

    #[test]
    fn an_endpoint_is_https_or_http_on_loopback() {
        for good in [
            "https://fcm.googleapis.com/v1/",
            "https://example.com",
            "http://127.0.0.1:8080/v1",
            "http://[::1]:8080/token",
            "http://127.0.0.2/x",
        ] {
            assert!(check(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "http://example.com/v1",
            "http://localhost:8080/v1",
            "http://192.168.1.2/v1",
            "ftp://127.0.0.1/x",
            "fcm.googleapis.com/v1/",
            "https://example.com/v1?x=1",
            "https://example.com/v1#x",
            "https://user:pw@example.com/v1",
        ] {
            assert!(check(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn retry_after_is_seconds_or_a_date() {
        let now = 1_767_225_600;
        assert_eq!(
            retry_after(Some("30"), now),
            Some(std::time::Duration::from_secs(30))
        );
        assert_eq!(
            retry_after(Some(" 45 "), now),
            Some(std::time::Duration::from_secs(45))
        );
        assert_eq!(
            retry_after(Some("Thu, 01 Jan 2026 00:02:00 GMT"), now),
            Some(std::time::Duration::from_secs(120))
        );
        assert_eq!(
            retry_after(Some("Wed, 31 Dec 2025 23:59:00 GMT"), now),
            Some(std::time::Duration::ZERO)
        );
        // Nothing of these overflows, whatever the header says.
        assert_eq!(retry_after(Some("1e300"), now), None);
        // A large number of seconds is a long wait, and not an overflow.
        let _ = retry_after(Some("9223372036854775807"), now);
        assert_eq!(
            retry_after(Some("Thu, 01 Jan 99999999999999999999 00:02:00 GMT"), now),
            None
        );
        assert_eq!(
            retry_after(Some("Thu, 01 Jan 2026 99999999999999999999:02:00 GMT"), now),
            None
        );
        assert_eq!(retry_after(Some("Thu, 01 Jan 2026 00:02:00:00 GMT"), now), None);
        assert_eq!(retry_after(Some("Thu, 32 Jan 2026 00:02:00 GMT"), now), None);
        for none in [
            "soon",
            "-5",
            "",
            "nan",
            "Thu, 01 Jan 2026 00:02:00 CET",
            "Thu, 01 Jan 2026",
        ] {
            assert_eq!(retry_after(Some(none), now), None, "{none}");
        }
        assert_eq!(retry_after(None, now), None);
    }

    #[test]
    fn the_days_match_the_calendar() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2026, 1, 1), 20_454);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(http_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784_111_777));
    }

    #[test]
    fn a_reply_is_read_and_a_failure_is_made_from_its_own() {
        use crate::transport::HttpResponse;

        let now = 1_767_225_600;
        assert_eq!(
            super::read_reply(200, br#"{"name":"projects/p/messages/1"}"#).expect("a reply"),
            json!({"name": "projects/p/messages/1"})
        );
        for status in [302, 500] {
            assert_eq!(
                super::read_reply(status, br#"{"name":"projects/p/messages/1"}"#),
                Err(Error::InvalidResponse(
                    "FCM",
                    "the reply does not say FCM took the message"
                ))
            );
        }
        assert_eq!(
            super::read_reply(200, b"not json"),
            Err(Error::InvalidResponse("FCM", "the reply is not a JSON object"))
        );
        assert_eq!(
            super::read_reply(200, &vec![b' '; MAX_RESPONSE_BYTES + 1]),
            Err(Error::InvalidResponse("FCM", "the reply is longer than 64 KiB"))
        );

        let refused = HttpResponse::new(
            429,
            r#"{"error":{"code":429,"message":"Quota exceeded.","status":"RESOURCE_EXHAUSTED"}}"#,
        )
        .with_header("retry-after", "30");
        let error = SendError::from_reply(429, &refused, now);
        assert_eq!(error.kind(), SendErrorKind::QuotaExceeded);
        assert_eq!(error.message(), "Quota exceeded.");
        assert_eq!(error.retry_after(), Some(Duration::from_secs(30)));
        assert_eq!(
            super::read_token_reply(
                200,
                br#"{"access_token":"synthetic","expires_in":3600,"token_type":"Bearer"}"#
            )
            .expect("a token"),
            ("synthetic".to_owned(), 3_600)
        );
        assert!(super::read_token_reply(500, b"").is_err());
    }

    #[test]
    fn the_target_is_the_condition_then_the_token_then_the_topic() {
        let all = json!({"condition": "'a' in topics", "token": "t", "topic": "p"});
        assert_eq!(target_of(&all).kind(), super::TargetKind::Condition);
        assert_eq!(
            target_of(&json!({"token": "t", "topic": "p"})).kind(),
            super::TargetKind::Token
        );
        assert_eq!(target_of(&json!({"topic": "p"})).kind(), super::TargetKind::Topic);
        assert_eq!(
            target_of(&json!({"topic": ""})).kind(),
            super::TargetKind::Unknown
        );
        assert_eq!(target_of(&json!({"token": 5})).kind(), super::TargetKind::Unknown);
    }
}
