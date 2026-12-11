//! A local server that stands in for FCM and for the token endpoint.
//!
//! The package sends its requests on an HTTP client of its own, which the framework's HTTP fake cannot
//! see. These tests give it a real server on loopback instead: scripted reply by reply, and every request
//! that arrives read back.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde_json::{Value, json};

/// The path the token endpoint is given on the server.
const TOKEN_PATH: &str = "/token";

/// The path FCM's API is given on the server: `{endpoint}projects/{project}/messages:send`.
const SEND_SUFFIX: &str = "/messages:send";

/// What the server answers one request with.
#[derive(Debug, Clone)]
pub struct Step {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// Whether the connection is closed once the reply's head is sent, as a network failure does.
    drop: bool,
}

impl Step {
    /// A reply with a status and a JSON body.
    #[must_use]
    pub fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.to_string().into_bytes(),
            drop: false,
        }
    }

    /// A reply with a status and a raw body.
    #[must_use]
    pub fn body(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
            drop: false,
        }
    }

    /// A reply whose connection closes before its body arrives: no reply, as when the network fails.
    #[must_use]
    pub fn dropped() -> Self {
        Self {
            status: 200,
            headers: Vec::new(),
            body: Vec::new(),
            drop: true,
        }
    }

    /// The same reply with one more header.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    fn into_response(self) -> Response {
        if self.drop {
            let stream = futures_util::stream::once(async {
                Err::<&'static [u8], std::io::Error>(std::io::Error::other("the connection broke"))
            });

            return Response::new(Body::from_stream(stream));
        }
        let mut headers = HeaderMap::new();
        for (name, value) in self.headers {
            if let (Ok(name), Ok(value)) = (HeaderName::try_from(name), value.parse()) {
                headers.insert(name, value);
            }
        }

        (
            StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            headers,
            self.body,
        )
            .into_response()
    }
}

/// A request that arrived, as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The method.
    pub method: String,
    /// The path and query.
    pub path: String,
    /// The headers, with lowercase names.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl Request {
    /// The first value of a header, by its lowercase name.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.as_str())
    }

    /// The body as JSON.
    ///
    /// # Panics
    ///
    /// When the body is not JSON.
    #[must_use]
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("the body is JSON")
    }

    /// The project of the send, from the path `…/projects/{project}/messages:send`.
    #[must_use]
    pub fn project(&self) -> Option<&str> {
        let (_, rest) = self.path.split_once("/projects/")?;
        let (project, _) = rest.split_once(SEND_SUFFIX)?;

        Some(project)
    }
}

#[derive(Debug, Default)]
struct Record {
    requests: Vec<Request>,
    fcm: VecDeque<Step>,
    token: VecDeque<Step>,
    /// A reply for every send to one target, by the token or the topic in the request's body.
    targets: Vec<(String, Step)>,
}

/// The server, on loopback, answering what was scripted.
#[derive(Debug, Clone)]
pub struct Server {
    /// Where it listens, as `http://127.0.0.1:PORT`.
    pub origin: String,
    record: Arc<Mutex<Record>>,
}

impl Server {
    /// Starts a server on loopback. FCM's API answers with these replies, in order; a request after
    /// the last one gets the last one again. The token endpoint gives a token, unless
    /// [`token_replies`](Self::token_replies) scripts its answers.
    pub async fn start(fcm: Vec<Step>) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a loopback listener");
        let address: SocketAddr = listener.local_addr().expect("an address");
        let record = Arc::new(Mutex::new(Record {
            requests: Vec::new(),
            fcm: fcm.into(),
            token: VecDeque::new(),
            targets: Vec::new(),
        }));
        let router = Router::new()
            .route(TOKEN_PATH, post(answer))
            .fallback(answer)
            .with_state(Arc::clone(&record));
        tokio::spawn(async move {
            // It runs until the test's runtime ends.
            let _ = axum::serve(listener, router).await;
        });

        Self {
            origin: format!("http://{address}"),
            record,
        }
    }

    /// The same server, with these replies from the token endpoint, in order; the last one is
    /// repeated.
    #[must_use]
    pub fn token_replies(self, replies: Vec<Step>) -> Self {
        self.record.lock().expect("the record is not poisoned").token = replies.into();
        self
    }

    /// The same server, answering every send to `target` (the device token or the topic in the
    /// request's body) with this reply, whatever the order of the requests. Requests go out several
    /// at a time, so a reply cannot be bound to a place in a queue.
    #[must_use]
    pub fn answers_for(self, target: &str, step: Step) -> Self {
        self.record
            .lock()
            .expect("the record is not poisoned")
            .targets
            .push((target.to_owned(), step));
        self
    }

    /// FCM's API on this server, for `FcmConfig::endpoint`.
    #[must_use]
    pub fn endpoint(&self) -> String {
        format!("{}/v1/", self.origin)
    }

    /// The token endpoint on this server, for `FcmConfig::token_endpoint`.
    #[must_use]
    pub fn token_endpoint(&self) -> String {
        format!("{}{TOKEN_PATH}", self.origin)
    }

    /// Every request that arrived, in order.
    #[must_use]
    pub fn requests(&self) -> Vec<Request> {
        self.record
            .lock()
            .expect("the record is not poisoned")
            .requests
            .clone()
    }

    /// The requests that came to FCM's API, in order.
    #[must_use]
    pub fn fcm_requests(&self) -> Vec<Request> {
        self.requests()
            .into_iter()
            .filter(|request| request.path.ends_with(SEND_SUFFIX))
            .collect()
    }

    /// The requests that came to the token endpoint, in order.
    #[must_use]
    pub fn token_requests(&self) -> Vec<Request> {
        self.requests()
            .into_iter()
            .filter(|request| request.path == TOKEN_PATH)
            .collect()
    }
}

/// The token endpoint's reply of the oracle.
#[must_use]
pub fn token_step() -> Step {
    Step::json(
        200,
        json!({
            "access_token": "synthetic-access-token",
            "token_type": "Bearer",
            "expires_in": 3600,
        }),
    )
}

/// FCM's reply to a message it took, as the oracle scripts it.
#[must_use]
pub fn taken() -> Step {
    Step::json(
        200,
        json!({ "name": "projects/conformance-synthetic-project/messages/1234567890" }),
    )
}

async fn answer(State(record): State<Arc<Mutex<Record>>>, request: axum::extract::Request) -> Response {
    let (parts, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, 1024 * 1024).await.unwrap_or_default();
    let path = parts.uri.path().to_owned();
    // Where the message goes, when the body is a send.
    let target = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|body| body["message"].as_object().cloned())
        .and_then(|message| {
            ["token", "topic", "condition"]
                .iter()
                .find_map(|name| message.get(*name).and_then(Value::as_str))
                .map(str::to_owned)
        });
    let step = {
        let mut record = record.lock().expect("the record is not poisoned");
        record.requests.push(Request {
            method: parts.method.to_string(),
            path: path.clone(),
            headers: parts
                .headers
                .iter()
                .map(|(name, value)| {
                    (
                        name.as_str().to_owned(),
                        value.to_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect(),
            body: bytes.to_vec(),
        });
        if path != TOKEN_PATH
            && let Some(target) = &target
            && let Some((_, step)) = record.targets.iter().find(|(named, _)| named == target)
        {
            return step.clone().into_response();
        }
        let (queue, default) = if path == TOKEN_PATH {
            (&mut record.token, Some(token_step()))
        } else {
            (&mut record.fcm, None)
        };
        if queue.len() > 1 {
            queue.pop_front()
        } else {
            queue.front().cloned().or(default)
        }
    };

    step.unwrap_or_else(|| Step::body(599, "the test scripted no reply for this request"))
        .into_response()
}
