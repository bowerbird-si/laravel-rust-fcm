//! The client on its own: what the fixtures do not show, because PHP's process ends with one request.

// Test code: it may unwrap.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use laravel_rust_fcm_core::{
    CONCURRENT_REQUESTS, Client, Error, FcmMessage, Notification, SendErrorKind, TOKENS_PER_REQUEST,
    TargetKind,
};
use support::{Carrier, Reply, Script, TOKEN_URL, service_account};

/// A message FCM takes.
fn alert() -> FcmMessage {
    FcmMessage::new()
        .token("token")
        .notification(Notification::new().title("title"))
}

/// A client on the script, reading the time from a cell the test moves.
fn frozen_client(script: &Arc<Script>, now: Arc<Mutex<u64>>) -> Client<Carrier> {
    let endpoints = laravel_rust_fcm_core::Endpoints::new()
        .with_token(TOKEN_URL)
        .expect("a test endpoint");
    Client::with_endpoints(Carrier(Arc::clone(script)), service_account(), endpoints)
        .with_clock(move || *now.lock().expect("the clock is not poisoned"))
}

#[tokio::test]
async fn the_access_token_is_fetched_once_and_reused() {
    let script = Script::new(vec![support::taken()]);
    let now = Arc::new(Mutex::new(1_000_000));
    let client = frozen_client(&script, Arc::clone(&now));
    let message = alert();

    client.send(&message).await.expect("sent");
    client.send(&message).await.expect("sent");
    client.send_multicast(&message, ["a", "b"]).await.expect("sent");

    assert_eq!(script.token_requests(), 1, "one token for every send");
    assert_eq!(script.fcm_requests().len(), 4);
    let tokens = script
        .fcm_requests()
        .iter()
        .map(|request| request.headers.clone())
        .collect::<Vec<_>>();
    assert!(tokens.iter().all(|headers| headers.contains(&(
        "authorization".to_owned(),
        "Bearer synthetic-access-token".to_owned()
    ))));
}

#[tokio::test]
async fn the_access_token_is_asked_for_again_before_it_expires() {
    let script = Script::new(vec![support::taken()]);
    let now = Arc::new(Mutex::new(1_000_000));
    let client = frozen_client(&script, Arc::clone(&now));
    let message = alert();

    client.send(&message).await.expect("sent");
    // The token lives an hour. A minute before it ends, the next send asks again.
    *now.lock().expect("the clock is not poisoned") = 1_000_000 + 3_600 - 61;
    client.send(&message).await.expect("sent");
    assert_eq!(script.token_requests(), 1, "the token was still good");

    *now.lock().expect("the clock is not poisoned") = 1_000_000 + 3_600 - 60;
    client.send(&message).await.expect("sent");
    assert_eq!(script.token_requests(), 2, "the token was nearly expired");

    let assertions = script
        .requests
        .lock()
        .expect("the record is not poisoned")
        .iter()
        .filter(|request| request.url == TOKEN_URL)
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect::<Vec<_>>();
    assert_eq!(assertions.len(), 2);
    assert_ne!(
        assertions[0], assertions[1],
        "a later token is asked for with a later assertion"
    );
}

#[tokio::test]
async fn a_multicast_keeps_the_order_of_the_tokens_however_long_each_takes() {
    let script = Script::slow(vec![support::taken()], Duration::from_millis(20));
    let now = Arc::new(Mutex::new(1_000_000));
    let client = frozen_client(&script, Arc::clone(&now));
    let tokens = (0..CONCURRENT_REQUESTS * 2 + 3)
        .map(|index| format!("token-{index:03}"))
        .collect::<Vec<_>>();

    let report = client.send_multicast(&alert(), &tokens).await.expect("sent");

    assert_eq!(report.count(), tokens.len());
    let sent_to = report
        .items()
        .iter()
        .map(|item| item.target().value().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(sent_to, tokens, "a report per token, in the order of the tokens");
    assert!(report.successes().count() == tokens.len());
    let busiest = script.busiest.load(Ordering::SeqCst);
    assert!(busiest > 1, "the requests are in flight together");
    assert!(
        busiest <= CONCURRENT_REQUESTS,
        "{busiest} requests were in flight"
    );
    assert_eq!(script.token_requests(), 1);
}

#[tokio::test]
async fn more_tokens_than_one_round_take_another_round_and_the_same_token() {
    let script = Script::new(vec![support::taken()]);
    let now = Arc::new(Mutex::new(1_000_000));
    let client = frozen_client(&script, Arc::clone(&now));
    let tokens = (0..TOKENS_PER_REQUEST + 1)
        .map(|index| index.to_string())
        .collect::<Vec<_>>();

    let report = client.send_multicast(&alert(), &tokens).await.expect("sent");

    assert_eq!(report.count(), TOKENS_PER_REQUEST + 1);
    assert_eq!(script.fcm_requests().len(), TOKENS_PER_REQUEST + 1);
    assert_eq!(script.token_requests(), 1);
    // An empty token is no target.
    let report = client
        .send_multicast(&alert(), ["", "kept", ""])
        .await
        .expect("sent");
    assert_eq!(report.valid_tokens(), ["kept"]);
    assert_eq!(
        client.send_multicast(&alert(), ["", ""]).await.err(),
        Some(Error::NoRegistrationTokens)
    );
}

#[tokio::test]
async fn a_request_that_never_gets_a_reply_is_a_failure_in_the_report() {
    let script = Script::new(vec![Reply::Failure(
        laravel_rust_fcm_core::TransportError::Connect("connection refused".to_owned()),
    )]);
    let now = Arc::new(Mutex::new(1_000_000));
    let client = frozen_client(&script, now);

    let report = client
        .send_multicast(&alert(), ["a", "b"])
        .await
        .expect("a report");

    assert!(report.has_failures());
    for item in report.items() {
        let error = item.error().expect("a failure");
        assert_eq!(error.kind(), SendErrorKind::ApiConnectionFailed);
        assert_eq!(
            error.message(),
            "Unable to connect to the API: connection refused"
        );
        assert_eq!(item.result(), None);
    }
    // One send for one target throws the failure, as PHP's `send()` throws.
    let error = client.send(&alert()).await.expect_err("a failure");
    let Error::Messaging(error) = error else {
        panic!("the failure is the report's")
    };
    assert_eq!(error.kind(), SendErrorKind::ApiConnectionFailed);
}

#[tokio::test]
async fn a_refused_token_fails_every_target_and_sends_nothing() {
    let script = Script::new(vec![support::taken()]);
    *script.token.lock().expect("the record is not poisoned") =
        Some(Reply::Response(laravel_rust_fcm_core::HttpResponse::new(
            400,
            r#"{"error":"invalid_grant","error_description":"Invalid JWT Signature."}"#,
        )));
    let now = Arc::new(Mutex::new(1_000_000));
    let client = frozen_client(&script, now);

    let report = client
        .send_multicast(&alert(), ["a", "b", "c"])
        .await
        .expect("a report");

    assert!(script.fcm_requests().is_empty(), "no token, no request");
    assert_eq!(report.failures().count(), 3);
    let error = report.items()[0].error().expect("a failure");
    assert_eq!(error.kind(), SendErrorKind::AuthenticationError);
    assert_eq!(
        error.message(),
        "Unable to fetch an access token: the token endpoint answered 400: invalid_grant (Invalid JWT Signature.)"
    );
    assert_eq!(
        client.send(&alert()).await.err(),
        Some(Error::Messaging(error.clone()))
    );
    assert_eq!(
        client.access_token().await.err(),
        Some(Error::TokenRequest {
            status: 400,
            error: "invalid_grant".to_owned(),
            description: " (Invalid JWT Signature.)".to_owned(),
        })
    );
}

#[tokio::test]
async fn a_reply_that_cannot_be_read_fails_the_send() {
    for (body, what) in [
        ("not json", "the reply is not a JSON object"),
        ("", "the reply is not a JSON object"),
        ("\"a string\"", "the reply is not a JSON object"),
        ("42", "the reply is not a JSON object"),
    ] {
        let script = Script::new(vec![Reply::Response(laravel_rust_fcm_core::HttpResponse::new(
            200, body,
        ))]);
        let now = Arc::new(Mutex::new(1_000_000));
        let client = frozen_client(&script, now);

        assert_eq!(
            client.send(&alert()).await.err(),
            Some(Error::InvalidResponse("FCM", what)),
            "{body:?}"
        );
    }

    let long = " ".repeat(laravel_rust_fcm_core::MAX_RESPONSE_BYTES + 1);
    let script = Script::new(vec![Reply::Response(laravel_rust_fcm_core::HttpResponse::new(
        200, long,
    ))]);
    let now = Arc::new(Mutex::new(1_000_000));
    let client = frozen_client(&script, now);
    assert_eq!(
        client.send(&alert()).await.err(),
        Some(Error::InvalidResponse("FCM", "the reply is longer than 64 KiB"))
    );

    // A reply the token endpoint gives that is not a token.
    let script = Script::new(Vec::new());
    *script.token.lock().expect("the record is not poisoned") = Some(Reply::Response(
        laravel_rust_fcm_core::HttpResponse::new(200, r#"{"access_token":"t"}"#),
    ));
    let now = Arc::new(Mutex::new(1_000_000));
    let client = frozen_client(&script, now);
    assert_eq!(
        client.access_token().await.err(),
        Some(Error::InvalidResponse(
            "the token endpoint",
            "the reply has no expiry"
        ))
    );
}

#[tokio::test]
async fn send_all_sends_each_message_to_its_own_target() {
    let script = Script::new(vec![support::taken()]);
    let now = Arc::new(Mutex::new(1_000_000));
    let client = frozen_client(&script, now);
    let messages = [
        FcmMessage::new()
            .token("a")
            .notification(Notification::new().title("a")),
        FcmMessage::new()
            .topic("news")
            .notification(Notification::new().title("b")),
        FcmMessage::new()
            .condition("'a' in topics")
            .notification(Notification::new().title("c")),
        FcmMessage::new().notification(Notification::new().title("no target")),
    ];

    let report = client.send_all(&messages).await.expect("a report");

    assert_eq!(report.count(), 4);
    let targets = report
        .items()
        .iter()
        .map(|item| (item.target().kind(), item.target().value().to_owned()))
        .collect::<Vec<_>>();
    assert_eq!(
        targets,
        [
            (TargetKind::Token, "a".to_owned()),
            (TargetKind::Topic, "news".to_owned()),
            (TargetKind::Condition, "'a' in topics".to_owned()),
            (TargetKind::Unknown, "unknown".to_owned()),
        ]
    );
    let bodies = script
        .fcm_requests()
        .iter()
        .map(|request| String::from_utf8_lossy(&request.body).to_string())
        .collect::<Vec<_>>();
    assert!(bodies[0].contains(r#""token":"a""#));
    assert!(bodies[1].contains(r#""topic":"news""#));
    assert!(bodies[2].contains(r#""condition":"'a' in topics""#));
    assert!(!bodies[3].contains("\"token\"") && !bodies[3].contains("\"topic\""));

    // `send()` refuses a message with no target before anything is sent.
    let sent = script.fcm_requests().len();
    assert_eq!(client.send(&messages[3]).await.err(), Some(Error::MissingTarget));
    assert_eq!(script.fcm_requests().len(), sent);
}

#[test]
fn an_endpoint_a_secret_may_not_be_posted_to_is_refused() {
    for endpoint in [
        "http://fcm.googleapis.com/v1/",
        "http://localhost:8080/v1",
        "https://user:pw@example.com/v1",
        "https://example.com/v1?x=1",
        "not a url",
    ] {
        let error = Client::new(Carrier(Arc::new(Script::default())), service_account())
            .with_fcm_endpoint(endpoint)
            .expect_err("a refused endpoint");
        assert_eq!(error, Error::InvalidEndpoint(endpoint.to_owned()), "{endpoint}");
        assert!(
            Client::new(Carrier(Arc::new(Script::default())), service_account())
                .with_token_endpoint(endpoint)
                .is_err(),
            "{endpoint}"
        );
    }
    let endpoints = laravel_rust_fcm_core::Endpoints::new()
        .with_fcm("http://127.0.0.1:8080/v1")
        .expect("loopback");
    assert_eq!(endpoints.fcm(), "http://127.0.0.1:8080/v1/");
    assert_eq!(endpoints.token(), "https://oauth2.googleapis.com/token");
}
