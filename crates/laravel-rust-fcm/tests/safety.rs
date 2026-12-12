//! What keeps a send from going wrong: the route a notifiable names is where the message goes, a `404`
//! is read for what it says, and the fake fails a target and no other.

// Test code: it may unwrap.
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![allow(
    dead_code,
    reason = "each test file shares one support module and uses part of it"
)]

mod support;

use std::panic::{AssertUnwindSafe, catch_unwind};

use laravel::event::fake as event_fake;
use laravel::notification::Channel;
use laravel_rust_fcm::{
    DeviceTokens, Fcm, FcmChannel, FcmMessage, FcmTopicChannel, MessageTarget, Notification,
    NotificationFailed, TopicRoute,
    testing::{self, Failure},
};
use serde_json::json;
use support::{Server, Step, app, app_without_server, taken};

/// A message whose custom options name two targets of their own.
fn with_other_targets() -> FcmMessage {
    FcmMessage::new()
        .notification(Notification::new().title("title"))
        .custom(json!({ "token": "another-device", "condition": "'a' in topics", "fid": "an-installation" }))
}

/// The Rust wire payload has only the route's topic. PHP's wire payload can carry
/// the topic alongside targets supplied through the custom options.
#[tokio::test]
async fn the_topic_a_notifiable_is_routed_to_wins_over_the_message() {
    let server = Server::start(vec![taken()]).await;
    let application = app(&server, &[]);
    application
        .scope(async || {
            <FcmTopicChannel as Channel>::send(TopicRoute::Named("news".to_owned()), with_other_targets())
                .await
                .expect("sent");

            let requests = server.fcm_requests();
            assert_eq!(requests.len(), 1);
            let message = requests[0].json()["message"].clone();
            assert_eq!(message["topic"], "news");
            assert!(
                message.get("token").is_none()
                    && message.get("condition").is_none()
                    && message.get("fid").is_none(),
                "{message}"
            );
            assert_eq!(message["notification"]["title"], "title");
        })
        .await;

    // The fake records what would have gone on the wire, and names the same target.
    let application = app_without_server(&[]);
    application
        .scope(async || {
            let fake = testing::fake().await.expect("a fake");
            <FcmTopicChannel as Channel>::send(TopicRoute::Named("news".to_owned()), with_other_targets())
                .await
                .expect("sent");

            let sent = fake.sent();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].target, MessageTarget::topic("news"));
            assert_eq!(sent[0].message["topic"], "news");
            assert!(sent[0].message.get("token").is_none());
        })
        .await;
}

/// PHP's `FcmTopicChannel::send()` returns `null` for a model whose message names no topic: nothing is
/// sent and no failure is reported. The fixture `topic-channel:send:model-without-topic` records it.
#[tokio::test]
async fn a_model_whose_message_names_no_topic_is_sent_to_nothing() {
    let server = Server::start(vec![taken()]).await;
    let application = app(&server, &[]);
    application
        .scope(async || {
            let events = event_fake();
            let message = FcmMessage::new().notification(Notification::new().title("title"));
            <FcmTopicChannel as Channel>::send(TopicRoute::FromMessage, message)
                .await
                .expect("nothing to send is not a failure");

            assert!(server.fcm_requests().is_empty());
            assert!(server.token_requests().is_empty());
            assert!(events.dispatched::<NotificationFailed>().is_empty());
        })
        .await;
}

/// PHP's rule takes any `404` for an unknown token. A gateway or a wrong project answers `404` too, so
/// a token is dropped only when FCM said it is not registered.
#[tokio::test]
async fn a_token_is_dropped_only_when_fcm_said_it_is_not_registered() {
    let not_found = json!({
        "error": {
            "code": 404,
            "message": "Requested entity was not found.",
            "status": "NOT_FOUND",
        }
    });
    let mut unregistered = not_found.clone();
    unregistered["error"]["details"] = json!([
        { "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError", "errorCode": "UNREGISTERED" }
    ]);
    let server = Server::start(vec![Step::json(404, not_found)])
        .await
        .answers_for("gone", Step::json(404, unregistered))
        .answers_for("kept", taken());
    let application = app(&server, &[]);
    application
        .scope(async || {
            let events = event_fake();
            let fcm = (*laravel::resolve::<Fcm>().await.expect("the service")).clone();
            let message = FcmMessage::new().notification(Notification::new().title("title"));

            let report = fcm
                .send_multicast(&message, ["gone", "lost", "kept"])
                .await
                .expect("a report");

            assert_eq!(report.unknown_tokens(), ["gone", "lost"], "PHP's rule");
            assert_eq!(
                report.unregistered_tokens(),
                ["gone"],
                "what FCM said of the token"
            );

            // The channel makes an event of each failure, as an application's listener gets them.
            <FcmChannel as Channel>::send(
                DeviceTokens::from(vec!["gone".to_owned(), "lost".to_owned(), "kept".to_owned()]),
                message.clone(),
            )
            .await
            .expect("a failure of one token does not fail the send");

            let dispatched = events.dispatched::<NotificationFailed>();
            assert_eq!(dispatched.len(), 2, "one event per failure");
            let of = |token: &str| {
                dispatched
                    .iter()
                    .find(|event| event.token() == Some(token))
                    .cloned()
                    .unwrap_or_else(|| panic!("no event for {token}"))
            };
            let gone = of("gone");
            assert!(gone.is_unknown_token());
            assert!(gone.is_unregistered_token());
            let lost = of("lost");
            assert!(lost.is_unknown_token());
            assert!(
                !lost.is_unregistered_token(),
                "a `404` that does not speak of the token is not one to drop"
            );
        })
        .await;
}

/// A failure the fake is told of is for the kind of target it was told for.
#[tokio::test]
async fn the_fake_fails_a_token_and_not_a_topic_of_the_same_name() {
    let application = app_without_server(&[]);
    application
        .scope(async || {
            let fake = testing::fake().await.expect("a fake");
            fake.fail_token("same-name", Failure::NotFound);
            fake.fail_topic("news", Failure::Unavailable);
            let events = event_fake();
            let message = FcmMessage::new().notification(Notification::new().title("title"));

            <FcmTopicChannel as Channel>::send(TopicRoute::Named("same-name".to_owned()), message.clone())
                .await
                .expect("sent");
            assert!(
                events.dispatched::<NotificationFailed>().is_empty(),
                "the failure was told for a device token"
            );
            assert!(fake.sent_to_topic("same-name")[0].get("token").is_none());

            let fcm = laravel::resolve::<Fcm>().await.expect("the service");
            let failure = fcm
                .send(&message.clone().token("same-name"))
                .await
                .expect_err("the device token was scripted to fail");
            let Some(laravel_rust_fcm::Error::Messaging(failure)) =
                failure.downcast_ref::<laravel_rust_fcm::Error>()
            else {
                panic!("expected a messaging failure");
            };
            assert_eq!(failure.errors()["error"]["status"], "NOT_FOUND");

            <FcmTopicChannel as Channel>::send(TopicRoute::Named("news".to_owned()), message.clone())
                .await
                .expect("a failure of a topic send is an event");
            let dispatched = events.dispatched::<NotificationFailed>();
            assert_eq!(dispatched.len(), 1);
            assert_eq!(dispatched[0].topic(), Some("news"));
            assert!(!dispatched[0].is_unknown_token());
        })
        .await;
}

/// `assert_sent_title` goes by the last message to the token, as it says.
#[tokio::test]
async fn assert_sent_title_goes_by_the_last_message() {
    let application = app_without_server(&[]);
    application
        .scope(async || {
            let fake = testing::fake().await.expect("a fake");
            let fcm = (*laravel::resolve::<Fcm>().await.expect("the service")).clone();
            let to = |title: &str| {
                FcmMessage::new()
                    .token("a-device-token")
                    .notification(Notification::new().title(title))
            };

            fcm.send(&to("first")).await.expect("sent");
            fcm.send(&to("last")).await.expect("sent");

            fake.assert_sent_title("a-device-token", "last");
            let first = catch_unwind(AssertUnwindSafe(|| {
                fake.assert_sent_title("a-device-token", "first");
            }));
            assert!(first.is_err(), "the first title is not the last message's");
        })
        .await;
}

/// A token FCM refused is forgotten, and the request goes once more with the next one.
#[tokio::test]
async fn a_refused_token_costs_one_request_and_not_the_sender() {
    let refused = Step::json(
        401,
        json!({ "error": { "code": 401, "message": "Request had invalid authentication credentials.", "status": "UNAUTHENTICATED" } }),
    );
    let first = Step::json(
        200,
        json!({ "access_token": "synthetic-first", "expires_in": 3600 }),
    );
    let next = Step::json(
        200,
        json!({ "access_token": "synthetic-next", "expires_in": 3600 }),
    );
    let server = Server::start(vec![refused, taken()])
        .await
        .token_replies(vec![first, next]);
    let application = app(&server, &[]);
    application
        .scope(async || {
            let fcm = (*laravel::resolve::<Fcm>().await.expect("the service")).clone();
            let message = FcmMessage::new()
                .token("a-device-token")
                .notification(Notification::new().title("title"));

            fcm.send(&message).await.expect("sent with the next token");

            let requests = server.fcm_requests();
            let bearers: Vec<&str> = requests
                .iter()
                .map(|request| request.header("authorization").expect("the token"))
                .collect();
            assert_eq!(bearers, ["Bearer synthetic-first", "Bearer synthetic-next"]);
            assert_eq!(server.token_requests().len(), 2);

            // The next send keeps the token that was good.
            fcm.send(&message).await.expect("sent");
            let requests = server.fcm_requests();
            assert_eq!(requests.len(), 3);
            assert_eq!(requests[2].header("authorization"), Some("Bearer synthetic-next"));
            assert_eq!(server.token_requests().len(), 2);
        })
        .await;
}

/// What FCM says may quote the token back. A failure does not repeat it.
#[tokio::test]
async fn a_failure_does_not_repeat_the_token() {
    let server = Server::start(vec![Step::json(
        400,
        json!({ "error": { "code": 400, "message": "The token Bearer synthetic-access-token is not allowed", "status": "INVALID_ARGUMENT" } }),
    )])
    .await;
    let application = app(&server, &[]);
    application
        .scope(async || {
            let fcm = (*laravel::resolve::<Fcm>().await.expect("the service")).clone();
            let message = FcmMessage::new()
                .token("a-device-token")
                .notification(Notification::new().title("title"));

            let report = fcm
                .send_multicast(&message, ["a-device-token"])
                .await
                .expect("a report");
            let error = report.items()[0].error().expect("a failure");

            assert_eq!(error.message(), "The token Bearer [not shown] is not allowed");
            assert!(
                !format!("{error:?}").contains("synthetic-access-token"),
                "{error:?}"
            );
            assert!(
                !format!("{report:?}").contains("synthetic-access-token"),
                "{report:?}"
            );
        })
        .await;
}
