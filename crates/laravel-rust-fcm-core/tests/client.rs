//! The client on its own: what the fixtures do not show, because PHP's process ends with one request.

// Test code: it may unwrap.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use laravel_rust_fcm_core::{
    CONCURRENT_REQUESTS, Client, Error, FcmMessage, HttpRequest, HttpResponse, MAX_RESPONSE_BYTES,
    MAX_TOKEN_LIFETIME, Notification, SendError, SendErrorKind, TOKENS_PER_REQUEST, TargetKind, Transport,
    TransportError, read_reply, read_token_reply, refuses_token, to_token, to_topic,
};
use support::{Carrier, Reply, Script, TOKEN_URL, frozen_time, service_account};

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
    let refused = Reply::Response(HttpResponse::new(
        403,
        r#"{"error":{"code":403,"message":"Sender is not allowed","status":"PERMISSION_DENIED"}}"#,
    ));
    let script = Script::new(vec![support::taken(), refused, support::taken()]);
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

    // Each outcome is its own target's: the topic was refused, the others were taken.
    let taken = serde_json::json!({
        "name": "projects/conformance-synthetic-project/messages/1234567890"
    });
    let items = report.items();
    assert_eq!(items[0].result(), Some(&taken));
    assert_eq!(items[1].result(), None);
    assert_eq!(
        items[1].error().map(SendError::kind),
        Some(SendErrorKind::AuthenticationError)
    );
    assert_eq!(items[2].result(), Some(&taken));
    assert_eq!(items[3].result(), Some(&taken));
    assert_eq!(report.successes().count(), 3);
    assert_eq!(report.failures().count(), 1);

    // `send()` refuses a message with no target before anything is sent.
    let sent = script.fcm_requests().len();
    assert_eq!(client.send(&messages[3]).await.err(), Some(Error::MissingTarget));
    assert_eq!(script.fcm_requests().len(), sent);
}

#[test]
fn an_endpoint_a_secret_may_not_be_posted_to_is_refused() {
    let neither = "it is neither `https` nor `http` on a loopback address written as one";
    for (endpoint, what) in [
        ("http://fcm.googleapis.com/v1/", neither),
        ("http://localhost:8080/v1", neither),
        (
            "https://user:SYNTHETIC-PASSWORD@example.com/v1",
            "it has a user or a password",
        ),
        (
            "https://example.com/v1?SYNTHETIC-QUERY=1",
            "it has a query or a fragment",
        ),
        ("SYNTHETIC-NOT-A-URL", "it is not a URL"),
    ] {
        let error = Client::new(Carrier(Arc::new(Script::default())), service_account())
            .with_fcm_endpoint(endpoint)
            .expect_err("a refused endpoint");
        assert_eq!(error, Error::InvalidEndpoint(what), "{endpoint}");
        // The address is never in the error: one that is refused may hold a password or a query.
        assert!(!error.to_string().contains("SYNTHETIC"), "{error}");
        assert!(!format!("{error:?}").contains("SYNTHETIC"), "{error:?}");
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

#[test]
fn a_token_is_taken_only_when_a_request_can_carry_it() {
    let token = |body: &str| read_token_reply(200, body.as_bytes());
    let refused = Error::InvalidResponse(
        "the token endpoint",
        "the reply has no access token a request can carry",
    );
    assert_eq!(
        token(r#"{"access_token":"ya29.a_0-9.+/=","expires_in":3600}"#),
        Ok(("ya29.a_0-9.+/=".to_owned(), 3_600))
    );

    // A control character would break the header that carries the token.
    for body in [
        r#"{"access_token":"ya29.synthetic\r\nx-injected: 1","expires_in":3600}"#,
        r#"{"access_token":"has a space","expires_in":3600}"#,
        r#"{"access_token":"","expires_in":3600}"#,
        r#"{"access_token":"=","expires_in":3600}"#,
        "{\"access_token\":\"é\",\"expires_in\":3600}",
    ] {
        assert_eq!(token(body), Err(refused.clone()), "{body}");
    }
    let long = format!(
        r#"{{"access_token":"{}","expires_in":3600}}"#,
        "a".repeat(4 * 1024 + 1)
    );
    assert_eq!(token(&long), Err(refused));

    // However long the endpoint says the token lives, it is kept for at most a day.
    assert_eq!(
        token(r#"{"access_token":"ya29.synthetic","expires_in":18446744073709551615}"#),
        Ok(("ya29.synthetic".to_owned(), MAX_TOKEN_LIFETIME.as_secs()))
    );

    // A reply past the cap is not read.
    let oversize = format!(
        r#"{{"access_token":"{}","expires_in":3600}}"#,
        "a".repeat(MAX_RESPONSE_BYTES)
    );
    assert_eq!(
        token(&oversize),
        Err(Error::InvalidResponse(
            "the token endpoint",
            "the reply is longer than 64 KiB"
        ))
    );
}

#[test]
fn a_redirect_is_not_a_success_and_a_reply_past_the_cap_is_not_quoted() {
    let refused = "the reply does not say FCM took the message";
    assert_eq!(
        read_reply(302, br#"{"name":"projects/p/messages/1"}"#),
        Err(Error::InvalidResponse("FCM", refused))
    );
    assert_eq!(read_reply(200, b"{}"), Ok(serde_json::json!({})));

    let redirect = SendError::from_reply(302, &HttpResponse::new(302, r#"{"error":"moved"}"#), 0);
    assert_eq!(redirect.kind(), SendErrorKind::MessagingError);
    assert_eq!(redirect.message(), "moved");

    let oversize = SendError::from_reply(
        500,
        &HttpResponse::new(500, vec![b' '; MAX_RESPONSE_BYTES + 1]),
        0,
    );
    assert_eq!(oversize.message(), "the reply is longer than 64 KiB");
    assert_eq!(oversize.errors(), &serde_json::Value::Array(Vec::new()));
}

#[tokio::test]
async fn a_token_fcm_refuses_is_forgotten_and_the_request_goes_once_more_with_the_next() {
    let seen = Arc::new(Seen::default());
    let client = Client::new(Rotating(Arc::clone(&seen)), service_account()).with_clock(frozen_time);

    client.send(&alert()).await.expect("sent with the second token");

    let requests = seen.fcm.lock().expect("the record is not poisoned").clone();
    assert_eq!(
        requests,
        [
            ("Bearer synthetic-token-0".to_owned(), 401),
            ("Bearer synthetic-token-1".to_owned(), 200),
        ],
        "the request that got the refusal went once more, with the next token"
    );
    assert_eq!(seen.tokens.load(Ordering::SeqCst), 2);

    // The next send uses the token that was good.
    client.send(&alert()).await.expect("sent");
    let requests = seen.fcm.lock().expect("the record is not poisoned").clone();
    assert_eq!(
        requests.last(),
        Some(&("Bearer synthetic-token-1".to_owned(), 200))
    );
    assert_eq!(seen.tokens.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_failed_refresh_reports_the_original_refusal_and_never_resends() {
    let script = Script::new(vec![Reply::Response(HttpResponse::new(
        401,
        r#"{"error":{"message":"original refusal","status":"UNAUTHENTICATED"}}"#,
    ))]);
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));
    client.access_token().await.expect("the first token");
    *script.token.lock().expect("the record is not poisoned") =
        Some(Reply::Response(HttpResponse::new(503, "{}")));

    let Error::Messaging(refusal) = client.send(&alert()).await.expect_err("the send was refused") else {
        panic!("the original messaging failure is reported")
    };
    assert_eq!(refusal.kind(), SendErrorKind::AuthenticationError);
    assert_eq!(refusal.message(), "original refusal");
    assert_eq!(script.fcm_requests().len(), 1);
    assert_eq!(script.token_requests(), 2);

    assert!(matches!(
        client.access_token().await,
        Err(Error::TokenRequest { status: 503, .. })
    ));
    assert_eq!(
        script.token_requests(),
        3,
        "the refused token is no longer cached"
    );
}

#[test]
fn a_non_utf8_failure_omits_the_body_but_keeps_phps_bytewise_classification() {
    let reply = HttpResponse::new(
        400,
        b"invalid invoice for this token: synthetic-access-token\xff".as_slice(),
    );
    let failure = SendError::from_reply(400, &reply, 0);
    assert_eq!(failure.message(), "the reply is not UTF-8");
    assert_eq!(failure.errors(), &serde_json::json!([]));
    assert!(failure.is_invalid_token());
}

#[tokio::test]
async fn a_token_fcm_keeps_refusing_is_reported_and_the_next_send_asks_again() {
    let refused = || {
        Reply::Response(HttpResponse::new(
            401,
            r#"{"error":{"code":401,"message":"Request had invalid authentication credentials.","status":"UNAUTHENTICATED"}}"#,
        ))
    };
    let script = Script::new(vec![refused()]);
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));

    let error = client.send(&alert()).await.expect_err("refused");
    let Error::Messaging(error) = error else {
        panic!("the failure is the report's")
    };
    assert_eq!(error.kind(), SendErrorKind::AuthenticationError);
    // The endpoint gave the same token again, so the request was not repeated. That token is refused
    // as well, so it is not kept either: every send asks twice, once before the refusal and once after.
    assert_eq!(script.fcm_requests().len(), 1);

    client.send(&alert()).await.expect_err("refused again");
    assert_eq!(script.fcm_requests().len(), 2);
    assert_eq!(script.token_requests(), 4, "nothing of a refused token is kept");
}

#[tokio::test]
async fn a_failure_does_not_repeat_the_token_the_request_carried() {
    let script = Script::new(vec![Reply::Response(HttpResponse::new(
        400,
        r#"{"error":{"code":400,"message":"The token Bearer synthetic-access-token is not allowed","status":"INVALID_ARGUMENT","details":[{"token":"synthetic-access-token"}]}}"#,
    ))]);
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));

    let report = client.send_multicast(&alert(), ["a"]).await.expect("a report");

    let error = report.items()[0].error().expect("a failure");
    assert_eq!(error.message(), "The token Bearer [not shown] is not allowed");
    let errors = serde_json::to_string(error.errors()).expect("JSON");
    assert!(!errors.contains("synthetic-access-token"), "{errors}");
}

#[tokio::test]
async fn what_the_token_endpoint_quotes_of_the_assertion_is_not_repeated() {
    let first = Arc::new(Script::default());
    let client = frozen_client(&first, Arc::new(Mutex::new(1_000_000)));
    client.access_token().await.expect("a token");
    let body = String::from_utf8_lossy(&first.requests.lock().expect("the record is not poisoned")[0].body)
        .into_owned();
    let assertion = body.split("assertion=").nth(1).expect("the assertion").to_owned();

    let second = Arc::new(Script::default());
    *second.token.lock().expect("the record is not poisoned") = Some(Reply::Response(HttpResponse::new(
        400,
        format!(r#"{{"error":"invalid_grant","error_description":"Invalid JWT: {assertion}"}}"#),
    )));
    let client = frozen_client(&second, Arc::new(Mutex::new(1_000_000)));

    let error = client.access_token().await.expect_err("refused");
    assert_eq!(
        error,
        Error::TokenRequest {
            status: 400,
            error: "invalid_grant".to_owned(),
            description: " (Invalid JWT: [not shown])".to_owned(),
        }
    );
}

#[tokio::test]
async fn a_clock_at_the_end_of_time_does_not_panic() {
    let script = Arc::new(Script::default());
    let endpoints = laravel_rust_fcm_core::Endpoints::new()
        .with_token(TOKEN_URL)
        .expect("a test endpoint");
    let client = Client::with_endpoints(Carrier(Arc::clone(&script)), service_account(), endpoints)
        .with_clock(|| u64::MAX);

    let token = || async { client.access_token().await };
    assert_eq!(
        token().await.as_ref().map(String::as_str),
        Ok("synthetic-access-token")
    );
    // Nothing is left of the hour, so it is asked for again.
    assert_eq!(
        token().await.as_ref().map(String::as_str),
        Ok("synthetic-access-token")
    );
    assert_eq!(script.token_requests(), 2);
}

#[tokio::test]
async fn a_topic_send_goes_to_that_topic_whatever_the_message_names() {
    assert_eq!(
        to_topic(&serde_json::Value::Null, "news"),
        serde_json::json!({ "topic": "news" })
    );
    // `fid` is a target of FCM's too: it is left out as well.
    assert_eq!(
        to_topic(
            &serde_json::json!({ "fid": "an-installation", "token": "a" }),
            "news"
        ),
        serde_json::json!({ "topic": "news" })
    );
    let sent = to_token(
        &serde_json::json!({ "fid": "an-installation", "topic": "news" }),
        "a",
    )
    .expect("prepared");
    assert!(sent.get("fid").is_none() && sent.get("topic").is_none(), "{sent}");

    let script = Script::new(vec![support::taken()]);
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));
    // A message whose custom options name three other targets.
    let message = FcmMessage::new()
        .notification(Notification::new().title("title"))
        .custom(serde_json::json!({ "token": "another-device", "condition": "'a' in topics", "fid": "an-installation" }));

    client.send_to_topic(&message, "news").await.expect("sent");
    client
        .send_to_topic(
            &FcmMessage::new()
                .topic("first")
                .notification(Notification::new().title("t")),
            "news",
        )
        .await
        .expect("sent");

    let sent: Vec<serde_json::Value> = script
        .fcm_requests()
        .iter()
        .map(|request| serde_json::from_slice(&request.body).expect("JSON"))
        .collect();
    assert_eq!(sent.len(), 2);
    let first = sent[0]["message"].as_object().expect("an object");
    assert_eq!(
        first.keys().collect::<Vec<_>>(),
        ["apns", "notification", "topic"],
        "no `token` and no `condition` survives, and the topic is the route's"
    );
    assert_eq!(first["topic"], "news");
    assert_eq!(first["notification"]["title"], "title");
    // A topic the message names gives way where it stands.
    let second = sent[1]["message"].as_object().expect("an object");
    assert_eq!(
        second.keys().collect::<Vec<_>>(),
        ["topic", "notification", "apns"]
    );
    assert_eq!(second["topic"], "news");

    // A refusal comes back as the failure of the topic.
    let script = Script::new(vec![Reply::Response(HttpResponse::new(
        403,
        r#"{"error":{"code":403,"message":"SenderId mismatch","status":"PERMISSION_DENIED"}}"#,
    ))]);
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));
    let error = client.send_to_topic(&message, "news").await.expect_err("refused");
    let Error::Messaging(error) = error else {
        panic!("the failure is the report's")
    };
    assert_eq!(error.kind(), SendErrorKind::SenderIdMismatch);
}

#[tokio::test]
async fn a_401_for_the_apple_credentials_is_not_a_refused_token() {
    let refused = || {
        Reply::Response(HttpResponse::new(
            401,
            r#"{"error":{"code":401,"message":"Auth error from APNS or Web Push Service","status":"UNAUTHENTICATED","details":[{"@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError","errorCode":"THIRD_PARTY_AUTH_ERROR"}]}}"#,
        ))
    };
    let script = Script::new(vec![refused()]);
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));

    let error = client.send(&alert()).await.expect_err("refused");
    let Error::Messaging(error) = error else {
        panic!("the failure is the report's")
    };
    assert_eq!(error.kind(), SendErrorKind::AuthenticationError);
    // The token was not refused: none is asked for again, and the request is not repeated.
    assert_eq!(script.fcm_requests().len(), 1);
    assert_eq!(script.token_requests(), 1);
}

#[tokio::test]
async fn a_token_refused_again_is_reported_and_forgotten() {
    let seen = Arc::new(Seen::default());
    let client = Client::new(Refusing(Arc::clone(&seen)), service_account()).with_clock(frozen_time);

    let error = client.send(&alert()).await.expect_err("refused");
    let Error::Messaging(error) = error else {
        panic!("the failure is the report's")
    };
    assert_eq!(error.kind(), SendErrorKind::AuthenticationError);
    // Sent twice at most: once with each token.
    assert_eq!(seen.fcm.lock().expect("the record is not poisoned").len(), 2);

    // The second token was refused too: it is not kept, and the next send asks for two more.
    client.send(&alert()).await.expect_err("refused again");
    assert_eq!(seen.tokens.load(Ordering::SeqCst), 4, "no refused token is kept");
}

#[tokio::test]
async fn a_success_that_quotes_the_token_is_not_given_back() {
    let echoed = r#"{"name":"projects/synthetic/messages/1","echo":{"synthetic-access-token":"synthetic-access-token"}}"#;
    let script = Script::new(vec![Reply::Response(HttpResponse::new(200, echoed))]);
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));

    let reply = client.send(&alert()).await.expect("sent");

    // FCM's reply to a send is a name. One that echoes the token is not FCM's, and none of it is
    // returned: a member quietly renamed would look like an intact reply.
    assert_eq!(
        reply,
        serde_json::json!({ "withheld": "the reply quoted the access token" })
    );

    // A report says that it holds none of the reply, where a caller would read it as FCM's answer.
    let script = Script::new(vec![Reply::Response(HttpResponse::new(200, echoed))]);
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));
    let report = client.send_multicast(&alert(), ["a"]).await.expect("a report");
    assert!(report.items()[0].is_withheld());
}

/// A reply that says no message is quoted whole. The token is in the first of two members of one name,
/// of which parsing keeps only the last: the text is what is read for the token, not what was parsed.
#[tokio::test]
async fn a_member_named_twice_does_not_hide_the_token() {
    let quoted = r#"{"error":{"code":400},"note":"synthetic-access-token","note":"nothing"}"#;
    let script = Script::new(vec![Reply::Response(HttpResponse::new(400, quoted))]);
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));

    let report = client.send_multicast(&alert(), ["a"]).await.expect("a report");
    let error = report.items()[0].error().expect("a failure");

    assert_eq!(
        error.message(),
        r#"{"error":{"code":400},"note":"[not shown]","note":"nothing"}"#
    );
    assert!(!format!("{error:?}").contains("synthetic"), "{error:?}");
}

/// A token that starts with `t`, spelled in a reply as the `t` of `\t` and then the rest of it. A
/// success that spells it is not given back, and `Debug` of the report holds none of it.
#[tokio::test]
async fn a_success_that_spells_the_token_in_an_escape_is_not_given_back() {
    let script = Script::new(vec![Reply::Response(HttpResponse::new(
        200,
        r#"{"name":"projects/synthetic/messages/1","note":"\tabcdefghijklmnop"}"#,
    ))]);
    *script.token.lock().expect("the record is not poisoned") = Some(Reply::Response(HttpResponse::new(
        200,
        r#"{"access_token":"tabcdefghijklmnop","expires_in":3600}"#,
    )));
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));

    let report = client.send_multicast(&alert(), ["a"]).await.expect("a report");

    assert!(report.items()[0].is_withheld());
    assert!(!format!("{report:?}").contains("tabcdefghijklmnop"), "{report:?}");
}

/// The same token in the message FCM says, after a tab: `Debug` of the failure writes the message as
/// it is, and does not spell the token with the escape of the tab.
#[tokio::test]
async fn debug_of_a_failure_does_not_spell_the_token() {
    let said = r#"{"error":{"code":400,"message":"\tabcdefghijklmnop is no token"}}"#;
    let script = Script::new(vec![Reply::Response(HttpResponse::new(400, said))]);
    *script.token.lock().expect("the record is not poisoned") = Some(Reply::Response(HttpResponse::new(
        200,
        r#"{"access_token":"tabcdefghijklmnop","expires_in":3600}"#,
    )));
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));

    let error = client.send(&alert()).await.expect_err("refused");
    let Error::Messaging(failure) = &error else {
        panic!("a messaging failure, not {error}")
    };

    assert!(!format!("{error}").contains("tabcdefghijklmnop"), "{error}");
    assert!(!format!("{error:?}").contains("tabcdefghijklmnop"), "{error:?}");
    assert!(failure.message().ends_with(" is no token"));
}

#[tokio::test]
async fn what_the_transport_says_is_not_repeated_either() {
    let first = Arc::new(Script::default());
    let client = frozen_client(&first, Arc::new(Mutex::new(1_000_000)));
    client.access_token().await.expect("a token");
    let body = String::from_utf8_lossy(&first.requests.lock().expect("the record is not poisoned")[0].body)
        .into_owned();
    let assertion = body.split("assertion=").nth(1).expect("the assertion").to_owned();
    let quoting = |text: &str| Reply::Failure(TransportError::Connect(format!("the proxy saw {text}")));

    // A connection to FCM that broke: its words quote the token.
    let script = Script::new(vec![quoting("synthetic-access-token")]);
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));
    let report = client.send_multicast(&alert(), ["a"]).await.expect("a report");
    let error = report.items()[0].error().expect("a failure");
    assert_eq!(error.kind(), SendErrorKind::ApiConnectionFailed);
    assert_eq!(
        error.message(),
        "Unable to connect to the API: the proxy saw [not shown]"
    );

    // A connection to the token endpoint that broke: its words quote the assertion.
    let script = Arc::new(Script::default());
    *script.token.lock().expect("the record is not poisoned") = Some(quoting(&assertion));
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));
    let error = client.access_token().await.expect_err("no token");
    assert_eq!(
        error.to_string(),
        "Unable to connect to the API: the proxy saw [not shown]"
    );

    // The public helper does the same for a caller that carries its own requests.
    let plain = Error::Messaging(SendError::connection(format!("saw {assertion}"))).without(&[&assertion]);
    assert_eq!(plain.to_string(), "saw [not shown]");
}

#[tokio::test]
async fn a_round_is_the_500_tokens_of_the_constant() {
    let script = Script::new(vec![support::taken()]);
    let now = Arc::new(Mutex::new(1_000_000));
    let arrived = Arc::new(AtomicUsize::new(0));
    let endpoints = laravel_rust_fcm_core::Endpoints::new()
        .with_token(TOKEN_URL)
        .expect("a test endpoint");
    let client = Client::with_endpoints(
        Expiring {
            script: Arc::clone(&script),
            now: Arc::clone(&now),
            arrived,
        },
        service_account(),
        endpoints,
    )
    .with_clock(move || *now.lock().expect("the clock is not poisoned"));
    let tokens: Vec<String> = (0..TOKENS_PER_REQUEST + 1)
        .map(|index| format!("token-{index:04}"))
        .collect();

    // The token lives an hour, and the clock jumps an hour once the 500th request has arrived.
    let report = client.send_multicast(&alert(), &tokens).await.expect("sent");

    assert_eq!(report.successes().count(), tokens.len());
    assert_eq!(script.fcm_requests().len(), tokens.len());
    // The second round found the token expired, and asked for another.
    assert_eq!(script.token_requests(), 2, "a round ends after 500 requests");
}

/// The script, with a clock that jumps an hour once the 500th request to FCM has arrived.
#[derive(Clone)]
struct Expiring {
    script: Arc<Script>,
    now: Arc<Mutex<u64>>,
    arrived: Arc<AtomicUsize>,
}

impl Transport for Expiring {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        if !request.url.starts_with(TOKEN_URL)
            && self.arrived.fetch_add(1, Ordering::SeqCst) + 1 == TOKENS_PER_REQUEST
        {
            *self.now.lock().expect("the clock is not poisoned") += 3_600;
        }

        self.script.send(request).await
    }
}

/// A transport that gives a different token every time it is asked, and answers FCM with `401` always.
#[derive(Debug, Clone, Default)]
struct Refusing(Arc<Seen>);

impl Transport for Refusing {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.url == TOKEN_URL {
            let number = self.0.tokens.fetch_add(1, Ordering::SeqCst);

            return Ok(HttpResponse::new(
                200,
                format!(r#"{{"access_token":"synthetic-token-{number}","expires_in":3600}}"#),
            ));
        }
        self.0
            .fcm
            .lock()
            .expect("the record is not poisoned")
            .push((String::new(), 401));

        Ok(HttpResponse::new(
            401,
            r#"{"error":{"code":401,"message":"Request had invalid authentication credentials.","status":"UNAUTHENTICATED"}}"#,
        ))
    }
}

#[tokio::test]
async fn a_json_reply_quoted_whole_does_not_repeat_the_token_in_any_spelling() {
    // The reply is JSON and says no message, so it is quoted whole. The token is in it as a JSON
    // escape, and as itself.
    let quoted = r#"{"error":{"code":400,"details":[{"note":"synthetic\u002daccess\u002dtoken"},{"n":"synthetic-access-token"}]}}"#;
    let script = Script::new(vec![Reply::Response(HttpResponse::new(400, quoted))]);
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));

    let report = client.send_multicast(&alert(), ["a"]).await.expect("a report");
    let error = report.items()[0].error().expect("a failure");

    assert_eq!(
        error.message(),
        r#"{"error":{"code":400,"details":[{"note":"[not shown]"},{"n":"[not shown]"}]}}"#
    );
    assert!(!format!("{error:?}").contains("synthetic"), "{error:?}");
    assert!(!format!("{error:?}").contains("u002d"), "{error:?}");
}

#[tokio::test]
async fn a_token_that_spells_a_reason_does_not_hide_it() {
    let unregistered = r#"{"error":{"code":404,"message":"Requested entity was not found.","status":"NOT_FOUND","details":[{"@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError","errorCode":"UNREGISTERED"}]}}"#;
    let script = Script::new(vec![Reply::Response(HttpResponse::new(404, unregistered))]);
    let endpoints = laravel_rust_fcm_core::Endpoints::new()
        .with_token(TOKEN_URL)
        .expect("a test endpoint");
    let client = Client::with_endpoints(
        Bearing("UNREGISTERED", Arc::clone(&script)),
        service_account(),
        endpoints,
    )
    .with_clock(frozen_time);

    let report = client.send_multicast(&alert(), ["a"]).await.expect("a report");
    let error = report.items()[0].error().expect("a failure");

    // Read from the reply as it arrived.
    assert!(error.is_unregistered_token());
    // The token is left out of what is shown, though it spells the reason.
    assert!(!format!("{error:?}").contains("UNREGISTERED"), "{error:?}");
}

#[test]
fn only_a_detail_fcm_types_as_its_error_names_a_reason() {
    let failure = |details: serde_json::Value| {
        SendError::new(SendErrorKind::NotFound, "Requested entity was not found.")
            .with_errors(serde_json::json!({ "error": { "details": details } }))
    };
    let typed = serde_json::json!({
        "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError",
        "errorCode": "UNREGISTERED",
    });

    assert!(failure(serde_json::json!([typed.clone()])).is_unregistered_token());
    // Another service's detail, and a detail without a type, say nothing about the token.
    let other = serde_json::json!({
        "@type": "type.googleapis.com/google.rpc.ErrorInfo",
        "errorCode": "UNREGISTERED",
    });
    assert!(!failure(serde_json::json!([other])).is_unregistered_token());
    assert!(!failure(serde_json::json!([{ "errorCode": "UNREGISTERED" }])).is_unregistered_token());
    // A sender mismatch is never a device to drop, whatever its detail says.
    assert!(
        !SendError::new(SendErrorKind::SenderIdMismatch, "SenderId mismatch")
            .with_errors(serde_json::json!({ "error": { "details": [typed] } }))
            .is_unregistered_token()
    );
}

#[test]
fn a_refused_token_is_read_from_a_typed_reason_within_the_cap() {
    let typed = r#"{"error":{"details":[{"@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError","errorCode":"THIRD_PARTY_AUTH_ERROR"}]}}"#;
    assert!(
        !refuses_token(&HttpResponse::new(401, typed)),
        "the Apple or the web push credentials, not the token"
    );
    assert!(refuses_token(&HttpResponse::new(
        401,
        r#"{"error":{"message":"Request had invalid authentication credentials."}}"#
    )));
    // Another service's detail does not hide a refusal.
    assert!(refuses_token(&HttpResponse::new(
        401,
        r#"{"error":{"details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","errorCode":"THIRD_PARTY_AUTH_ERROR"}]}}"#
    )));
    // A body past the cap is not read, and is taken for a refusal of the token.
    let mut huge = String::from(&typed[..typed.len() - 2]);
    huge.push_str(r#","padding":""#);
    huge.push_str(&" ".repeat(MAX_RESPONSE_BYTES));
    huge.push_str("\"}}");
    assert!(
        refuses_token(&HttpResponse::new(401, huge)),
        "an unreadable 401 asks for another token"
    );
    assert!(!refuses_token(&HttpResponse::new(403, typed)));
}

#[tokio::test]
async fn a_token_endpoint_that_separates_lines_gets_one_line() {
    let script = Arc::new(Script::default());
    *script.token.lock().expect("the record is not poisoned") = Some(Reply::Response(HttpResponse::new(
        400,
        "{\"error\":\"invalid\\u2028grant\",\"error_description\":\"two\\u2029lines\"}",
    )));
    let client = frozen_client(&script, Arc::new(Mutex::new(1_000_000)));

    let error = client.access_token().await.expect_err("refused");

    assert_eq!(
        error,
        Error::TokenRequest {
            status: 400,
            error: "invalid grant".to_owned(),
            description: " (two lines)".to_owned(),
        }
    );
}

/// A transport that gives one token, always, and lets the script answer FCM.
#[derive(Clone)]
struct Bearing(&'static str, Arc<Script>);

impl Transport for Bearing {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.url == TOKEN_URL {
            return Ok(HttpResponse::new(
                200,
                format!(r#"{{"access_token":"{}","expires_in":3600}}"#, self.0),
            ));
        }

        self.1.send(request).await
    }
}

/// What the transport below saw.
#[derive(Debug, Default)]
struct Seen {
    tokens: AtomicUsize,
    fcm: Mutex<Vec<(String, u16)>>,
}

/// A transport that gives a different token every time it is asked, and answers FCM with `401` while a
/// request carries the first one.
#[derive(Debug, Clone, Default)]
struct Rotating(Arc<Seen>);

impl Transport for Rotating {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.url == TOKEN_URL {
            let number = self.0.tokens.fetch_add(1, Ordering::SeqCst);
            return Ok(HttpResponse::new(
                200,
                format!(r#"{{"access_token":"synthetic-token-{number}","expires_in":3600}}"#),
            ));
        }
        let bearer = request
            .headers
            .iter()
            .find(|(name, _)| name == "authorization")
            .map_or(String::new(), |(_, value)| value.clone());
        let status = if bearer.ends_with("synthetic-token-0") {
            401
        } else {
            200
        };
        self.0
            .fcm
            .lock()
            .expect("the record is not poisoned")
            .push((bearer, status));
        let body = match status {
            401 => {
                r#"{"error":{"code":401,"message":"Request had invalid authentication credentials.","status":"UNAUTHENTICATED"}}"#
            }
            _ => r#"{"name":"projects/conformance-synthetic-project/messages/1234567890"}"#,
        };

        Ok(HttpResponse::new(status, body))
    }
}
