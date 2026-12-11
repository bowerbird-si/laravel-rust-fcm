//! The example application, run against a local server where FCM is, and the testing fake.

// Test code: it may unwrap.
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![allow(
    dead_code,
    reason = "the example is included as a module, and its main is never called"
)]

#[path = "../examples/account_activated.rs"]
mod account_activated;

mod support;

use account_activated::{AccountActivated, User, forget_expired_tokens};
use laravel::notification;
use laravel::notification::Channel;
use laravel_rust_fcm::{
    Error, FcmChannel, FcmMessage, FcmTopicChannel, Notification as FcmNotification, NotificationFailed,
    Topic,
    testing::{self, Failure},
};
use serde_json::json;
use support::{Server, Step, app, app_without_server, form, taken};

fn user(token: &str) -> User {
    User {
        id: 42,
        fcm_token: token.to_owned(),
    }
}

/// A notification whose message FCM would refuse: a reserved key in the data.
struct ReservedKey;

#[notification]
impl ReservedKey {
    #[via(FcmChannel)]
    fn fcm(&self, _user: &User) -> FcmMessage {
        FcmMessage::new().data([("from", "nobody")])
    }
}

/// A notification for everyone subscribed to a topic.
struct BlogCreated;

#[notification]
impl BlogCreated {
    #[via(FcmTopicChannel)]
    fn fcm(&self, _topic: &Topic) -> FcmMessage {
        FcmMessage::new().notification(FcmNotification::new().title("A new post"))
    }
}

/// The PHP README's flow: the user's token, the message, and the request to FCM.
#[tokio::test]
async fn a_notification_reaches_fcm_with_the_token_the_user_gives() {
    let server = Server::start(vec![taken()]).await;
    let application = app(&server, &[]);
    application
        .scope(async || {
            notification::to(&user("a-device-token"))
                .send(AccountActivated)
                .await
                .expect("sent");
        })
        .await;

    // One token, asked for with the assertion the service account signed.
    let tokens = server.token_requests();
    assert_eq!(tokens.len(), 1);
    assert_eq!(tokens[0].method, "POST");
    assert_eq!(tokens[0].path, "/token");
    assert_eq!(
        tokens[0].header("content-type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(tokens[0].header("cache-control"), Some("no-store"));
    let fields = form(&tokens[0].body);
    assert_eq!(
        fields["grant_type"],
        "urn:ietf:params:oauth:grant-type:jwt-bearer"
    );
    let assertion = fields["assertion"].as_str().expect("an assertion");
    let mut parts = assertion.split('.');
    let (header, claims, signature) = (parts.next(), parts.next(), parts.next());
    let decoded = base64_url_decode(claims.expect("a JWT with claims"));
    let claims: serde_json::Value = serde_json::from_slice(&decoded).expect("the claims are JSON");
    let header = base64_url_decode(header.expect("a JWT with a header"));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&header).expect("the header is JSON")["alg"],
        "RS256"
    );
    assert_eq!(
        claims["iss"],
        "fcm-conformance@conformance-synthetic-project.iam.gserviceaccount.com"
    );
    assert_eq!(claims["aud"], server.token_endpoint());
    assert!(signature.is_some_and(|part| !part.is_empty()), "a signature");
    assert!(parts.next().is_none(), "a JWT has three parts");

    // One request, as PHP's pipeline sends it.
    let sent = server.fcm_requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, "POST");
    assert_eq!(
        sent[0].path,
        "/v1/projects/conformance-synthetic-project/messages:send"
    );
    assert_eq!(
        sent[0].header("authorization"),
        Some("Bearer synthetic-access-token")
    );
    assert_eq!(
        sent[0].header("content-type"),
        Some("application/json; charset=UTF-8")
    );
    assert_eq!(
        sent[0].header("accept"),
        Some("application/json, text/plain;q=0.9")
    );
    assert_eq!(
        sent[0].json(),
        json!({
            "message": {
                "data": { "user_id": "42" },
                "notification": { "title": "Account Activated", "body": "Your account has been activated." },
                "token": "a-device-token",
                "apns": { "headers": { "apns-push-type": "alert" } },
            },
        })
    );
}

fn base64_url_decode(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        let value = ALPHABET.iter().position(|item| *item == byte).expect("base64url") as u32;
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buffer >> bits) & 0xff).expect("a byte"));
        }
    }

    out
}

/// A token FCM does not know does not fail the send: it dispatches an event, and the listener reads it.
#[tokio::test]
async fn a_token_fcm_does_not_know_dispatches_an_event_and_the_send_succeeds() {
    let server = Server::start(vec![taken()])
        .await
        .answers_for(
            "expired-token",
            Step::json(404, json!({ "error": { "code": 404, "message": "Requested entity was not found.", "status": "NOT_FOUND" } })),
        );
    let application = app(&server, &[]);
    application
        .scope(async || {
            let events = laravel::event::fake();

            notification::to(&user("expired-token"))
                .send(AccountActivated)
                .await
                .expect("a failed token does not fail the send");

            let dispatched = events.dispatched::<NotificationFailed>();
            assert_eq!(dispatched.len(), 1);
            let event = dispatched[0].clone();
            assert_eq!(event.channel, FcmChannel::NAME);
            assert_eq!(event.token(), Some("expired-token"));
            assert!(event.is_unknown_token());
            assert_eq!(
                event.error().map(|error| error.kind()),
                Some(laravel_rust_fcm::SendErrorKind::NotFound)
            );

            // The example's listener, on the event that was dispatched.
            application
                .listener(forget_expired_tokens, (*event).clone())
                .await
                .expect("the listener ran");
        })
        .await;
}

/// A topic notification goes to the topic the notifiable names.
#[tokio::test]
async fn a_topic_notification_goes_to_the_topic() {
    let server = Server::start(vec![taken()]).await;
    let application = app(&server, &[]);
    application
        .scope(async || {
            notification::to(&Topic::new("news"))
                .send(BlogCreated)
                .await
                .expect("sent");
        })
        .await;

    let sent = server.fcm_requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].json()["message"]["topic"], "news");
    assert_eq!(sent[0].json()["message"]["notification"]["title"], "A new post");
}

/// What FCM would refuse fails while the notification is built: nothing is queued or sent.
#[tokio::test]
async fn a_message_fcm_would_refuse_fails_before_anything_is_sent() {
    let server = Server::start(vec![taken()]).await;
    let application = app(&server, &[]);
    application
        .scope(async || {
            let error = notification::to(&user("a-device-token"))
                .send(ReservedKey)
                .await
                .expect_err("refused");
            assert_eq!(
                error.downcast_ref::<Error>(),
                Some(&Error::ReservedDataKey {
                    key: "from".to_owned()
                })
            );
        })
        .await;

    assert!(server.requests().is_empty(), "not even a token was asked for");
}

/// The fake sends nothing, needs no credentials, and dispatches the event of each failure it scripts.
#[tokio::test]
async fn the_fake_sends_nothing_and_needs_no_credentials() {
    let application = app_without_server(&[]);
    application
        .scope(async || {
            let fake = testing::fake().await.expect("a fake");
            fake.fail_token("expired-token", Failure::NotFound);
            let events = laravel::event::fake();

            notification::to(&user("expired-token")).send(AccountActivated).await.expect("sent through the fake");

            fake.assert_sent_times(1).assert_sent_title("expired-token", "Account Activated");
            let sent = fake.sent()[0].message.clone();
            assert_eq!(sent["data"]["user_id"], "42");
            assert_eq!(events.dispatched::<NotificationFailed>().len(), 1);

            // The service answers from the fake too.
            let fcm = (*laravel::resolve::<laravel_rust_fcm::Fcm>().await.expect("the service")).clone();
            let taken = fcm.send(&FcmMessage::new().token("fresh-token")).await.expect("sent through the fake");
            assert_eq!(taken["name"], "projects/synthetic/messages/1");
            let refused = fcm.send(&FcmMessage::new().token("expired-token")).await.expect_err("scripted to fail");
            assert!(
                refused.downcast_ref::<Error>().is_some_and(|error| matches!(error, Error::Messaging(error) if error.kind() == laravel_rust_fcm::SendErrorKind::NotFound)),
                "{refused}"
            );

            fake.fail_topic("news", Failure::QuotaExceeded);
            notification::to(&Topic::new("news")).send(BlogCreated).await.expect("sent through the fake");
            assert_eq!(fake.sent_to_topic("news").len(), 1);

            fake.reset().assert_nothing_sent();
            testing::restore().await.expect("restored");

            // Without the fake and without credentials, the send says why it cannot.
            let error = notification::to(&user("expired-token")).send(AccountActivated).await.expect_err("no sender");
            assert!(error.to_string().contains("FCM_CREDENTIALS is not set"), "{error}");
        })
        .await;
}
