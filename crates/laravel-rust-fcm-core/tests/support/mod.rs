//! What the conformance tests share: the fixtures, the synthetic service account, and a transport that
//! records each request and answers what a case scripts.

// Each test binary uses another part of this module, and it is test code: it may unwrap.
#![allow(dead_code)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use laravel_rust_fcm_core::{
    Client, Endpoints, FcmMessage, HttpRequest, HttpResponse, MessageField, Notification, ServiceAccount,
    Transport, TransportError,
};
use serde_json::{Map, Value};

pub const MESSAGE: &str = include_str!("../../../../conformance/fixtures/message.json");
pub const NOTIFICATION: &str = include_str!("../../../../conformance/fixtures/notification.json");
pub const WIRE: &str = include_str!("../../../../conformance/fixtures/wire.json");
pub const ERRORS: &str = include_str!("../../../../conformance/fixtures/errors.json");
pub const TOKEN: &str = include_str!("../../../../conformance/fixtures/token.json");
pub const DIFFERENCES: &str = include_str!("../../../../conformance/fixtures/differences.json");

const ACCOUNT: &str = include_str!("../../../../conformance/cases/service-account.json");
const KEY: &str = include_str!("../../../../conformance/cases/synthetic-rsa-key.pem");
const FREEZE: &str = include_str!("../../../../conformance/php/freeze-time.php");

/// Where the tests send the assertion. No request leaves the process: the transport is a script.
pub const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

/// The moment `google/auth` was frozen at, in `conformance/php/freeze-time.php`.
pub fn frozen_time() -> u64 {
    let start = FREEZE.find("FROZEN_TIME = ").expect("the frozen time is named") + "FROZEN_TIME = ".len();
    let digits = FREEZE[start..].bytes().take_while(u8::is_ascii_digit).count();
    FREEZE[start..start + digits]
        .parse()
        .expect("the frozen time is a number")
}

/// The synthetic service account, as the oracle joins it from its two files.
pub fn service_account() -> ServiceAccount {
    let Ok(Value::Object(mut fields)) = serde_json::from_str::<Value>(ACCOUNT) else {
        panic!("the service account is a JSON object");
    };
    fields.insert("private_key".into(), Value::String(KEY.trim().to_owned()));

    ServiceAccount::from_json(&Value::Object(fields).to_string()).expect("the synthetic key reads")
}

/// The cases of one fixture group.
pub fn group(fixture: &'static str) -> Vec<Case> {
    let Value::Object(document) = serde_json::from_str(fixture).expect("a fixture is JSON") else {
        panic!("a fixture is an object");
    };

    document["cases"]
        .as_array()
        .expect("a fixture has cases")
        .iter()
        .map(|case| Case {
            id: case["id"].as_str().expect("a case has an id").to_owned(),
            input: case["in"].clone(),
            output: case["out"].clone(),
        })
        .collect()
}

/// One case of a fixture.
pub struct Case {
    pub id: String,
    pub input: Value,
    pub output: Value,
}

/// PHP's output for a case, with what `differences.json` holds for it laid over: a field of `out` replaces
/// the field of the output, and `null` takes the field away.
pub fn expected(case: &Case, differences: &Value) -> Value {
    let mut output = case.output.clone();
    let Value::Object(fields) = &mut output else {
        return output;
    };
    if let Some(own) = differences["cases"][&case.id]["out"].as_object() {
        for (field, value) in own {
            if value.is_null() {
                fields.remove(field);
            } else {
                fields.insert(field.clone(), value.clone());
            }
        }
    }

    output
}

/// The message a case describes: `create` holds the named constructor arguments and `calls` the fluent
/// calls, each applied as PHP applies it. `None` when PHP throws on it before it has a message: a data
/// value that is not a string, a string that is not UTF-8, or a notification that is not one.
pub fn message(spec: &Value) -> Option<FcmMessage> {
    let mut message = FcmMessage::new();
    for (method, value) in spec["create"].as_object().into_iter().flatten() {
        message = apply(message, method, value)?;
    }
    for call in spec["calls"].as_array().into_iter().flatten() {
        message = apply(
            message,
            call[0].as_str().expect("a call names a method"),
            call.get(1).expect("a call has one argument"),
        )?;
    }

    Some(message)
}

/// One constructor argument or fluent call.
fn apply(message: FcmMessage, method: &str, value: &Value) -> Option<FcmMessage> {
    // PHP's setters take `null` to empty a field: the port's `clear` is what does that here. A `null`
    // given to `custom()` is kept, as PHP keeps it and then fails to write the message.
    if value.is_null() {
        return Some(match method {
            "custom" => message.custom(Value::Null),
            "name" => message.clear(MessageField::Name),
            "token" => message.clear(MessageField::Token),
            "topic" => message.clear(MessageField::Topic),
            "condition" => message.clear(MessageField::Condition),
            "data" => message.clear(MessageField::Data),
            "android" => message.clear(MessageField::Android),
            "ios" => message.clear(MessageField::Ios),
            // PHP's `notification()` takes no `null`: it throws before it has a message.
            "notification" => return None,
            other => panic!("a case empties {other:?}"),
        });
    }
    Some(match method {
        "name" => message.name(text(value)?),
        "token" => message.token(text(value)?),
        "topic" => message.topic(text(value)?),
        "condition" => message.condition(text(value)?),
        "data" => message.data(pairs(value)?),
        "custom" => message.custom(value.clone()),
        "android" => message.android(resolve(value)?),
        "ios" => message.ios(resolve(value)?),
        "notification" => message.notification(notification(value.get("$notification")?)?),
        other => panic!("a case names the call {other:?}"),
    })
}

/// The notification a case describes by named arguments.
pub fn notification(arguments: &Value) -> Option<Notification> {
    let mut notification = Notification::new();
    for (name, value) in arguments.as_object().into_iter().flatten() {
        // `null` leaves the field out, as it does in PHP.
        let Some(text) = text(value) else {
            continue;
        };
        notification = match name.as_str() {
            "title" => notification.title(text),
            "body" => notification.body(text),
            "image" => notification.image(text),
            other => panic!("a case names the notification argument {other:?}"),
        };
    }

    Some(notification)
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn pairs(value: &Value) -> Option<Vec<(String, String)>> {
    // PHP has one type for lists and for maps: its empty array is `[]` in JSON, and keys that are whole
    // numbers come back as a list. Both are the map the port writes.
    let Value::Object(pairs) = value else {
        let items = value.as_array()?;
        return Some(
            items
                .iter()
                .enumerate()
                .map(|(index, value)| (index.to_string(), value.as_str().expect("a string").to_owned()))
                .collect(),
        );
    };

    pairs
        .iter()
        .map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
        .collect()
}

/// `{"$binary_hex": "..."}` is a string the port cannot hold.
fn resolve(value: &Value) -> Option<Value> {
    (!value
        .as_object()
        .is_some_and(|map| map.contains_key("$binary_hex")))
    .then(|| value.clone())
}

/// The tokens of a case: a list, or `{"$tokens": 500}` for `token-0001` to `token-0500`.
pub fn tokens(spec: &Value) -> Vec<String> {
    match spec {
        Value::Array(tokens) => tokens
            .iter()
            .map(|token| token.as_str().expect("a token").to_owned())
            .collect(),
        Value::Object(tokens) if tokens.contains_key("$tokens") => {
            (1..=tokens["$tokens"].as_u64().expect("a count"))
                .map(|index| format!("token-{index:04}"))
                .collect()
        }
        _ => panic!("a case names its tokens"),
    }
}

/// Whether two JSON values say the same thing for the fixtures: the same keys in the same order, the same
/// numbers, and an empty list where the other has an empty object, as PHP writes both as `[]`.
pub fn equivalent(php: &Value, port: &Value) -> bool {
    let empty = |value: &Value| {
        matches!(value, Value::Array(items) if items.is_empty())
            || matches!(value, Value::Object(fields) if fields.is_empty())
    };
    match (php, port) {
        (Value::Object(php), Value::Object(port)) => {
            php.len() == port.len()
                && php
                    .iter()
                    .zip(port)
                    .all(|((php_key, php), (port_key, port))| php_key == port_key && equivalent(php, port))
        }
        (Value::Array(php), Value::Array(port)) => {
            php.len() == port.len() && php.iter().zip(port).all(|(php, port)| equivalent(php, port))
        }
        _ if empty(php) && empty(port) => true,
        _ => php == port,
    }
}

/// `token_list()` of the oracle: a short list as it is, a long one as its length and its two ends.
pub fn token_list(tokens: &[&str]) -> Value {
    if tokens.len() <= 10 {
        return Value::Array(
            tokens
                .iter()
                .map(|token| Value::String((*token).to_owned()))
                .collect(),
        );
    }

    serde_json::json!({
        "count": tokens.len(),
        "first": tokens[0],
        "last": tokens[tokens.len() - 1],
    })
}

/// The script as a transport: the client owns a handle to the script the test reads.
pub struct Carrier(pub Arc<Script>);

impl Transport for Carrier {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        self.0.send(request).await
    }
}

/// What a scripted request is answered with.
#[derive(Debug, Clone)]
pub enum Reply {
    /// A reply.
    Response(HttpResponse),
    /// No reply: the transport failed.
    Failure(TransportError),
}

/// Records every request and answers what was scripted: one reply for every request to FCM, in order, and
/// the last one again when there are more requests than replies. The token endpoint gets a token unless a
/// test scripts another reply.
#[derive(Debug, Default)]
pub struct Script {
    /// Every request, in the order they were made.
    pub requests: Mutex<Vec<HttpRequest>>,
    /// The replies to requests for FCM.
    pub replies: Mutex<VecDeque<Reply>>,
    /// The reply of the token endpoint, when it is not a token.
    pub token: Mutex<Option<Reply>>,
    /// How long every request takes.
    pub delay: Duration,
    /// The most requests that were in flight at once.
    pub busiest: AtomicUsize,
    in_flight: AtomicUsize,
}

impl Script {
    pub fn new(replies: Vec<Reply>) -> Arc<Self> {
        Arc::new(Self {
            replies: Mutex::new(replies.into()),
            ..Self::default()
        })
    }

    /// A client on this script, at the frozen moment.
    pub fn client(self: &Arc<Self>) -> Client<Carrier> {
        let endpoints = Endpoints::new().with_token(TOKEN_URL).expect("a test endpoint");
        Client::with_endpoints(Carrier(Arc::clone(self)), service_account(), endpoints)
            .with_clock(frozen_time)
    }

    /// The same script, where every request takes this long.
    pub fn slow(replies: Vec<Reply>, delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            replies: Mutex::new(replies.into()),
            delay,
            ..Self::default()
        })
    }

    /// The requests that went to FCM.
    pub fn fcm_requests(&self) -> Vec<HttpRequest> {
        self.requests
            .lock()
            .expect("the record is not poisoned")
            .iter()
            .filter(|request| !request.url.starts_with(TOKEN_URL))
            .cloned()
            .collect()
    }

    /// How many requests went to the token endpoint.
    pub fn token_requests(&self) -> usize {
        self.requests
            .lock()
            .expect("the record is not poisoned")
            .iter()
            .filter(|request| request.url.starts_with(TOKEN_URL))
            .count()
    }

    fn answer(&self, request: &HttpRequest) -> Reply {
        if request.url.starts_with(TOKEN_URL) {
            return self
                .token
                .lock()
                .expect("the record is not poisoned")
                .clone()
                .unwrap_or_else(|| Reply::Response(token_reply()));
        }
        let mut replies = self.replies.lock().expect("the record is not poisoned");
        if replies.len() > 1 {
            replies.pop_front().expect("the queue is not empty")
        } else {
            replies.front().cloned().expect("a reply is scripted")
        }
    }
}

/// The token endpoint's reply of the oracle.
pub fn token_reply() -> HttpResponse {
    HttpResponse::new(
        200,
        serde_json::json!({
            "access_token": "synthetic-access-token",
            "scope": laravel_rust_fcm_core::FCM_SCOPE,
            "token_type": "Bearer",
            "expires_in": 3600,
        })
        .to_string(),
    )
}

/// FCM's reply to a message it took, as the oracle scripts it for `wire.json`.
pub fn taken() -> Reply {
    Reply::Response(HttpResponse::new(
        200,
        r#"{"name":"projects/conformance-synthetic-project/messages/1234567890"}"#,
    ))
}

/// The reply a case scripts: a status with headers and a body, or a transport failure.
pub fn reply(step: &Value) -> Reply {
    if let Some(error) = step["network_error"].as_str() {
        return Reply::Failure(TransportError::Connect(error.to_owned()));
    }
    if let Some(error) = step["request_error"].as_str() {
        return Reply::Failure(TransportError::Connect(error.to_owned()));
    }
    let mut response = HttpResponse::new(
        u16::try_from(step["status"].as_u64().expect("a status")).expect("a status"),
        step["body"].as_str().unwrap_or_default(),
    );
    for (name, value) in step["headers"].as_object().into_iter().flatten() {
        response = response.with_header(name, value.as_str().expect("a header value"));
    }

    Reply::Response(response)
}

/// The name of the `Kreait\Firebase\Exception\Messaging` class a kind is.
pub fn class_name(kind: laravel_rust_fcm_core::SendErrorKind) -> &'static str {
    use laravel_rust_fcm_core::SendErrorKind as Kind;

    match kind {
        Kind::InvalidArgument => "InvalidArgument",
        Kind::InvalidMessage => "InvalidMessage",
        Kind::AuthenticationError => "AuthenticationError",
        Kind::SenderIdMismatch => "SenderIdMismatch",
        Kind::NotFound => "NotFound",
        Kind::QuotaExceeded => "QuotaExceeded",
        Kind::ServerError => "ServerError",
        Kind::ServerUnavailable => "ServerUnavailable",
        Kind::MessagingError => "MessagingError",
        Kind::ApiConnectionFailed => "ApiConnectionFailed",
        _ => "another kind",
    }
}

/// `{"error": {"class": "Kreait\\...\\NotFound", "message": "…", "errors": …, "retry_after_seconds": …}}`,
/// as the oracle writes a messaging exception.
pub fn error_summary(error: &laravel_rust_fcm_core::SendError) -> Value {
    serde_json::json!({
        "class": format!("Kreait\\Firebase\\Exception\\Messaging\\{}", class_name(error.kind())),
        "message": error.message(),
        "errors": error.errors(),
        "retry_after_seconds": error.retry_after().map(|after| after.as_secs()),
    })
}

/// The headers of a request that are the package's own.
pub fn own_headers(request: &HttpRequest) -> Map<String, Value> {
    request
        .headers
        .iter()
        .filter(|(name, _)| {
            matches!(
                name.as_str(),
                "content-type" | "accept" | "authorization" | "cache-control"
            )
        })
        .map(|(name, value)| (name.clone(), Value::String(value.clone())))
        .collect()
}

impl Transport for Script {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let in_flight = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.busiest.fetch_max(in_flight, Ordering::SeqCst);
        self.requests
            .lock()
            .expect("the record is not poisoned")
            .push(request.clone());
        let answer = self.answer(&request);
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
        self.in_flight.fetch_sub(1, Ordering::SeqCst);

        match answer {
            Reply::Response(response) => Ok(response),
            Reply::Failure(error) => Err(error),
        }
    }
}
