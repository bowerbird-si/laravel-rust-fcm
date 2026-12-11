//! The PHP fixtures for the channels, replayed against the package with a local server where FCM is.
//!
//! `channel.json` and `topic-channel.json` ran PHP's channels with a client that records what it is
//! handed; `errors.json` ran them with the real pipeline and one scripted reply at a time. Every case
//! names its id when it fails.

// Test code: it may unwrap.
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![allow(
    dead_code,
    reason = "each test file shares one support module and uses part of it"
)]

//! The builder that reads a case's message, as the core crate's tests read it.
#[path = "../../laravel-rust-fcm-core/tests/support/mod.rs"]
mod core;

mod support;

use laravel::event::{EventFake, fake as event_fake};
use laravel::notification::Channel;
use laravel_rust_fcm::{
    DeviceTokens, Error, FcmChannel, FcmTopicChannel, NotificationFailed, SendErrorKind, TopicRoute,
};
use serde_json::{Value, json};
use support::{Request, Server, Step, app, cases, group, taken};

/// The clients a case can name, and the project of each.
const PROJECTS: [(&str, &str); 2] = [
    ("default", "conformance-synthetic-project"),
    ("custom", "custom-synthetic-project"),
];

/// `channel.json`: PHP's channel with a client that records what it is handed.
#[tokio::test]
async fn the_channel_matches_php() {
    let mut replayed = 0;
    for (id, input, output) in cases(&group("channel")) {
        // A client the double made throw has no counterpart on the wire. The pipeline's own throws are
        // in `errors.json`, replayed by `channel_failures_match_php`.
        if output.get("throws").is_some() {
            continue;
        }
        replayed += 1;
        let mut server = Server::start(vec![taken()]).await;
        // The failures the double was scripted for: FCM's reply to that token, by what PHP saw.
        for failed in failed_items(output) {
            let error = &failed["error"];
            server = server.answers_for(
                &text(&failed["target"]["value"]),
                reply_for_class(&text(&error["class"]), &text(&error["message"])),
            );
        }
        let application = app(&server, &[]);
        application
            .scope(async || {
                let events = event_fake();
                let message = message_of(input);
                let outcome = match device_tokens(&input["route"]) {
                    // PHP: `routeNotificationForFcm()` gives nothing, and `send()` returns `null`.
                    None => Ok(()),
                    Some(tokens) => <FcmChannel as Channel>::send(tokens, message).await,
                };

                assert_channel(&id, input, output, &outcome, &server, &events);
            })
            .await;
    }
    assert_eq!(replayed, 14);
}

/// The failed items of every report of a case, in order.
fn failed_items(output: &Value) -> Vec<Value> {
    output["reports"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|report| report["failed"].as_array().into_iter().flatten().cloned())
        .collect()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// The message of a case, with the client it names.
fn message_of(input: &Value) -> laravel_rust_fcm::FcmMessage {
    let message = core::message(&input["message"]).expect("the case has a message");
    match input["message"]["client"].as_str() {
        Some(client) => message.using_client(client),
        None => message,
    }
}

/// The route of a case: a token, an array of them, `{"$tokens": 500}`, or nothing.
fn device_tokens(route: &Value) -> Option<DeviceTokens> {
    match route {
        Value::Null => None,
        Value::String(token) => Some(DeviceTokens::one(token)),
        Value::Array(_) | Value::Object(_) => Some(DeviceTokens::many(core::tokens(route))),
        _ => panic!("a case names its route"),
    }
}

fn assert_channel(
    id: &str,
    input: &Value,
    output: &Value,
    outcome: &laravel::Result<()>,
    server: &Server,
    events: &EventFake,
) {
    let requests = server.fcm_requests();
    let dispatched = events.dispatched::<NotificationFailed>();
    // The double took a token that is empty. The pipeline refuses it, as `errors.json` shows.
    let only_empty = input["route"].as_str().is_some_and(|token| token.is_empty());
    if only_empty {
        let error = outcome.as_ref().expect_err("an empty token is no target");
        assert_eq!(
            error.downcast_ref::<Error>(),
            Some(&Error::NoRegistrationTokens),
            "{id}"
        );
        assert!(requests.is_empty(), "{id}: nothing is sent");

        return;
    }
    outcome
        .as_ref()
        .inspect_err(|error| panic!("{id}: the send failed: {error}"))
        .expect("the send succeeds");
    let _ = input;

    if output["returns"].is_null() {
        assert!(requests.is_empty(), "{id}: nothing is sent");
        assert!(dispatched.is_empty(), "{id}: no event");
        assert!(server.token_requests().is_empty(), "{id}: no token is asked for");

        return;
    }
    let calls = output["calls"].as_object().expect("the double's calls");
    for (client, project) in PROJECTS {
        // PHP's channel hands the client `TOKENS_PER_REQUEST` tokens at a time. 501 tokens make two
        // calls, and the double's record of the first says how many that is.
        let chunks: &[Value] = calls
            .get(client)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice);
        if chunks.len() > 1 {
            let first = &chunks[0]["tokens"];
            let size = first
                .as_array()
                .map_or_else(|| count(&first["count"]), |list| list.len());
            assert_eq!(laravel_rust_fcm::TOKENS_PER_REQUEST, size, "{id}: a chunk");
        }
        let theirs = tokens_of(calls.get(client).unwrap_or(&Value::Null));
        let mine: Vec<&Request> = requests
            .iter()
            .filter(|request| request.project() == Some(project))
            .collect();
        // The requests leave together, so the order on the wire is not the order of the tokens.
        let mut sent: Vec<String> = mine
            .iter()
            .map(|request| text(&request.json()["message"]["token"]))
            .collect();
        sent.sort();
        if let Some(ordered) = theirs.ordered {
            // A token that is empty is no target, where the double was handed it too.
            let mut ordered: Vec<String> = ordered.into_iter().filter(|token| !token.is_empty()).collect();
            ordered.sort();
            assert_eq!(sent, ordered, "{id}: the {client} client's tokens");
        } else {
            // A long list comes as its length and its two ends.
            assert_eq!(
                sent.len(),
                theirs.count,
                "{id}: how many tokens the {client} client sends to"
            );
            if let Some((first, last)) = theirs.ends {
                assert_eq!(
                    sent.first().map(String::as_str),
                    Some(first.as_str()),
                    "{id}: the first token"
                );
                assert_eq!(
                    sent.last().map(String::as_str),
                    Some(last.as_str()),
                    "{id}: the last token"
                );
            }
        }
        // What else the message holds is what PHP handed the double. The target is the token, and the
        // pipeline adds the APNs fields.
        let handed = calls
            .get(client)
            .and_then(|calls| calls.as_array())
            .and_then(|calls| calls.first())
            .and_then(|call| call["message"].as_object());
        if let (Some(request), Some(handed)) = (mine.first(), handed) {
            let mut wire = request.json()["message"].as_object().expect("a message").clone();
            let mut handed = handed.clone();
            for name in ["condition", "token", "topic", "apns"] {
                wire.remove(name);
            }
            for name in ["condition", "token", "topic"] {
                handed.remove(name);
            }
            let (wire, handed) = (Value::Object(wire), Value::Object(handed));
            assert!(
                core::equivalent(&handed, &wire),
                "{id}: the message\nPHP:  {handed}\nport: {wire}"
            );
        }
    }

    let failed = failed_items(output);
    assert_eq!(dispatched.len(), failed.len(), "{id}: one event per failure");
    for (php, event) in failed.iter().zip(&dispatched) {
        let report = event.report.as_ref().expect("the event carries the report");
        assert_eq!(event.channel, FcmChannel::NAME, "{id}: the channel");
        assert!(event.exception.is_none(), "{id}: no exception on this channel");
        assert_eq!(
            event.token().map(str::to_owned),
            Some(text(&php["target"]["value"])),
            "{id}: the token of the event"
        );
        let error = event.error().expect("the event carries the failure");
        assert_eq!(
            kind_name(error.kind()),
            short(&text(&php["error"]["class"])),
            "{id}: the failure"
        );
        assert_eq!(
            error.message(),
            text(&php["error"]["message"]),
            "{id}: the message of the failure"
        );
        assert_eq!(
            event.is_unknown_token(),
            php["sent_to_unknown_token"] == json!(true),
            "{id}: unknown token"
        );
        assert_eq!(
            report.target_was_invalid(),
            php["target_was_invalid"] == json!(true),
            "{id}: invalid token"
        );
    }
}

/// The tokens the double was handed, over every call of the client.
struct Tokens {
    /// How many.
    count: usize,
    /// Every one, in order, when the oracle wrote them all out.
    ordered: Option<Vec<String>>,
    /// The first and the last, when the oracle wrote a long list as its two ends.
    ends: Option<(String, String)>,
}

fn tokens_of(calls: &Value) -> Tokens {
    let mut tokens = Tokens {
        count: 0,
        ordered: Some(Vec::new()),
        ends: None,
    };
    for call in calls.as_array().into_iter().flatten() {
        let ends = call["tokens"].as_array().map_or_else(
            || (text(&call["tokens"]["first"]), text(&call["tokens"]["last"])),
            |list| {
                (
                    list.first().map_or_default(text),
                    list.last().map_or_default(text),
                )
            },
        );
        match &mut tokens.ordered {
            Some(ordered) if call["tokens"].is_array() => {
                ordered.extend(call["tokens"].as_array().into_iter().flatten().map(text));
            }
            Some(_) => {
                // A long list came before: from here on only the two ends are known.
                tokens.ordered = None;
                tokens.ends = Some(ends);
            }
            None => {
                tokens.ends = Some((
                    tokens.ends.take().map_or(ends.0.clone(), |(first, _)| first),
                    ends.1,
                ))
            }
        }
        tokens.count += call["tokens"]
            .as_array()
            .map_or_else(|| count(&call["tokens"]["count"]), |list| list.len());
    }

    tokens
}

/// FCM's reply that the port reads as the failure the double was given.
fn reply_for_class(class: &str, message: &str) -> Step {
    let (status, kind, retry_after) = match short(class).as_str() {
        "NotFound" => (404, "NOT_FOUND", None),
        "InvalidMessage" => (400, "INVALID_ARGUMENT", None),
        "AuthenticationError" => (401, "UNAUTHENTICATED", None),
        "SenderIdMismatch" => (403, "PERMISSION_DENIED", None),
        "QuotaExceeded" => (429, "RESOURCE_EXHAUSTED", Some("120")),
        "ServerError" => (500, "INTERNAL", None),
        "ServerUnavailable" => (503, "UNAVAILABLE", Some("30")),
        // A request that never gets a reply.
        "ApiConnectionFailed" => return Step::dropped(),
        _ => (409, "ABORTED", None),
    };
    // As FCM says it: a sender mismatch in the `details`, with any message.
    let mut error = json!({ "code": status, "message": message, "status": kind });
    if kind == "PERMISSION_DENIED" {
        error["details"] = json!([{ "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError", "errorCode": "SENDER_ID_MISMATCH" }]);
    }
    let step = Step::json(status, json!({ "error": error }));

    match retry_after {
        Some(seconds) => step.with_header("retry-after", seconds),
        None => step,
    }
}

fn short(class: &str) -> String {
    class.rsplit('\\').next().unwrap_or_default().to_owned()
}

fn kind_name(kind: SendErrorKind) -> String {
    use laravel_rust_fcm::SendErrorKind as Kind;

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
    .to_owned()
}

/// `topic-channel.json`: PHP's topic channel with a client that records what it is handed.
#[tokio::test]
async fn the_topic_channel_matches_php() {
    let mut replayed = 0;
    for (id, input, output) in cases(&group("topic-channel")) {
        // An exception PHP does not catch has its counterpart in `errors.json`. The double's
        // `InvalidArgument` is what the pipeline refuses before any request (`wire.json`).
        if output.get("throws").is_some()
            || input["clients"][client_of(input)]["send"][0]["throws"]["class"] == json!("InvalidArgument")
        {
            continue;
        }
        replayed += 1;
        let client = client_of(input);
        let server = Server::start(vec![reply_of(&input["clients"][client]["send"][0])]).await;
        let application = app(&server, &[]);
        application
            .scope(async || {
                let events = event_fake();
                let message = message_of(input);
                let route = topic_route(&input["notifiable"], &input["route"]);
                let outcome = match route {
                    None => Ok(()),
                    Some(route) => <FcmTopicChannel as Channel>::send(route, message).await,
                };

                assert_topic_channel(&id, input, output, &outcome, &server, &events);
            })
            .await;
    }
    assert_eq!(replayed, 21);
}

/// The client a case's message names, or the default one.
fn client_of(input: &Value) -> &'static str {
    if input["message"]["client"] == json!("custom") {
        "custom"
    } else {
        "default"
    }
}

/// The route of a topic case: an anonymous notifiable's `fcm-topic` route, or, for a model, the
/// message's own topic. `None` only where the framework would not call the channel at all: an anonymous
/// notifiable without a route for it.
fn topic_route(notifiable: &Value, route: &Value) -> Option<TopicRoute> {
    match notifiable.as_str().unwrap_or_default() {
        "anonymous" => route.as_str().map(|topic| TopicRoute::Named(topic.to_owned())),
        // A model's message names the topic, or it does not. In the latter case the channel sends
        // nothing and reports no failure, as PHP's returns `null`; it is the channel that decides, so
        // the case is not taken from it here.
        _ => Some(TopicRoute::FromMessage),
    }
}

/// What the double was scripted to answer, as FCM's reply.
fn reply_of(step: &Value) -> Step {
    match &step["throws"] {
        error if error.is_object() => reply_for_class(&text(&error["class"]), &text(&error["message"])),
        _ => Step::json(200, step["returns"].clone()),
    }
}

fn assert_topic_channel(
    id: &str,
    input: &Value,
    output: &Value,
    outcome: &laravel::Result<()>,
    server: &Server,
    events: &EventFake,
) {
    let requests = server.fcm_requests();
    let dispatched = events.dispatched::<NotificationFailed>();
    outcome
        .as_ref()
        .inspect_err(|error| panic!("{id}: the send failed: {error}"))
        .expect("the send succeeds");

    if output["returns"].is_null() && output["events"].as_array().is_none_or(Vec::is_empty) {
        assert!(requests.is_empty(), "{id}: nothing is sent");
        assert!(dispatched.is_empty(), "{id}: no event");

        return;
    }
    let client = client_of(input);
    let project = PROJECTS
        .iter()
        .find(|(name, _)| *name == client)
        .map(|(_, project)| *project)
        .expect("a client");
    assert_eq!(requests.len(), 1, "{id}: one request");
    assert_eq!(
        requests[0].project(),
        Some(project),
        "{id}: the {client} client sends"
    );
    // The route's topic replaces the message's own.
    assert_eq!(
        requests[0].json()["message"]["topic"],
        output["calls"][client][0]["message"]["topic"],
        "{id}: the topic on the wire"
    );

    let expected = output["events"].as_array().expect("events");
    assert_eq!(dispatched.len(), expected.len(), "{id}: one event per failure");
    for (php, event) in expected.iter().zip(&dispatched) {
        assert_eq!(event.channel, FcmTopicChannel::NAME, "{id}: the channel");
        assert!(event.report.is_none(), "{id}: no report on this channel");
        let exception = event.exception.as_ref().expect("the event carries the exception");
        assert_eq!(
            kind_name(exception.kind()),
            short(&text(&php["exception"]["class"])),
            "{id}: the failure"
        );
        // The double holds no HTTP reply, so its `errors()` is empty; and the words after the prefix
        // of a connection failure are the transport's own.
        if exception.kind() != SendErrorKind::ApiConnectionFailed {
            assert_eq!(
                exception.message(),
                text(&php["exception"]["message"]),
                "{id}: the message"
            );
        } else {
            assert!(
                exception.message().starts_with("Unable to connect to the API: "),
                "{id}: {}",
                exception.message()
            );
        }
        assert_eq!(
            exception.retry_after().map(|after| after.as_secs()),
            php["exception"]["retry_after_seconds"].as_u64(),
            "{id}: how long to wait"
        );
    }
}

/// `errors.json`: both channels with the real pipeline, one scripted reply at a time.
#[tokio::test]
async fn channel_failures_match_php() {
    let mut replayed = 0;
    for (id, input, output) in cases(&group("errors")) {
        let operation = input["op"].as_str().expect("an operation");
        if !matches!(operation, "channel" | "topic_channel") {
            continue;
        }
        replayed += 1;
        let steps = match input["replies"].as_array() {
            Some(replies) => replies.iter().map(reply).collect(),
            None => vec![reply(&input["reply"])],
        };
        let targets: Vec<String> = match operation {
            "channel" => device_tokens(&input["route"])
                .map(|tokens| tokens.tokens().to_vec())
                .unwrap_or_default(),
            _ => vec![text(&input["route"])],
        };
        let mut server = Server::start(steps.clone()).await;
        // A list of replies is by the index of the token, and the requests leave together.
        for (index, step) in steps.iter().enumerate() {
            if steps.len() > 1
                && let Some(target) = targets.get(index)
            {
                server = server.answers_for(target, step.clone());
            }
        }
        let application = app(&server, &[]);
        application
            .scope(async || {
                let events = event_fake();
                let message = message_of(input);
                let outcome = match operation {
                    "channel" => {
                        <FcmChannel as Channel>::send(
                            device_tokens(&input["route"]).expect("a route"),
                            message,
                        )
                        .await
                    }
                    _ => {
                        <FcmTopicChannel as Channel>::send(TopicRoute::Named(text(&input["route"])), message)
                            .await
                    }
                };
                let requests = server.fcm_requests();
                let dispatched = events.dispatched::<NotificationFailed>();

                if let Some(throws) = output.get("throws") {
                    // What PHP does not catch leaves `send()`: an error here, and nothing was sent.
                    let error = outcome.expect_err(&format!("{id}: PHP throws"));
                    let carried = error
                        .downcast_ref::<Error>()
                        .unwrap_or_else(|| panic!("{id}: the send failed with {error}"));
                    match short(&text(&throws["class"])).as_str() {
                        "InvalidArgument" => assert_eq!(carried, &Error::NoRegistrationTokens, "{id}"),
                        _ => assert_eq!(
                            carried,
                            &Error::ReservedDataKey {
                                key: "from".to_owned()
                            },
                            "{id}"
                        ),
                    }
                    assert!(requests.is_empty(), "{id}: nothing is sent");
                    assert!(dispatched.is_empty(), "{id}: no event");
                    assert!(server.token_requests().is_empty(), "{id}: no token is asked for");

                    return;
                }
                outcome.expect("the send succeeds");
                assert_eq!(requests.len(), count(&output["requests"]), "{id}: requests");
                assert_eq!(
                    server.token_requests().len(),
                    count(&output["token_requests"]),
                    "{id}: token requests"
                );

                let expected = output["events"].as_array().expect("events");
                assert_eq!(dispatched.len(), expected.len(), "{id}: one event per failure");
                for (php, event) in expected.iter().zip(&dispatched) {
                    let to_tokens = operation == "channel";
                    let error = if to_tokens {
                        &php["report"]["error"]
                    } else {
                        &php["exception"]
                    };
                    let carried = event.error().expect("the event carries the failure");
                    let channel = if to_tokens {
                        FcmChannel::NAME
                    } else {
                        FcmTopicChannel::NAME
                    };
                    assert_eq!(event.channel, channel, "{id}: the channel");
                    if to_tokens {
                        assert_eq!(
                            event.token().map(str::to_owned),
                            php["report"]["target"]["value"].as_str().map(str::to_owned),
                            "{id}: the token"
                        );
                    } else {
                        assert_eq!(
                            event.topic().map(str::to_owned),
                            input["route"].as_str().map(str::to_owned),
                            "{id}: the topic"
                        );
                    }
                    assert_eq!(
                        kind_name(carried.kind()),
                        short(&text(&error["class"])),
                        "{id}: the failure"
                    );
                    // The words after the prefix of a connection failure are the transport's own.
                    if carried.kind() == SendErrorKind::ApiConnectionFailed {
                        assert!(
                            carried.message().starts_with("Unable to connect to the API: "),
                            "{id}: the message"
                        );
                    } else {
                        assert_eq!(carried.message(), text(&error["message"]), "{id}: the message");
                    }
                    assert!(
                        core::equivalent(carried.errors(), &error["errors"]),
                        "{id}: the errors"
                    );
                    assert_eq!(
                        carried.retry_after().map(|after| after.as_secs()),
                        error["retry_after_seconds"].as_u64(),
                        "{id}: how long to wait"
                    );
                    if to_tokens {
                        let report = event.report.as_ref().expect("the report");
                        assert_eq!(
                            report.target_was_invalid(),
                            php["report"]["target_was_invalid"] == json!(true),
                            "{id}: invalid token"
                        );
                        assert_eq!(
                            report.was_sent_to_unknown_token(),
                            php["report"]["sent_to_unknown_token"] == json!(true),
                            "{id}: unknown token"
                        );
                    }
                }
            })
            .await;
    }
    assert_eq!(replayed, 9);
}

fn count(value: &Value) -> usize {
    usize::try_from(value.as_u64().expect("a count")).expect("a count")
}

/// The reply a case scripts: a status with headers and a body, or a connection that gives no reply.
fn reply(step: &Value) -> Step {
    if step.get("network_error").is_some() {
        return Step::dropped();
    }
    let mut reply = Step::body(
        u16::try_from(step["status"].as_u64().expect("a status")).expect("a status"),
        step["body"].as_str().unwrap_or_default(),
    );
    for (name, value) in step["headers"].as_object().into_iter().flatten() {
        reply = reply.with_header(name.clone(), text(value));
    }

    reply
}
