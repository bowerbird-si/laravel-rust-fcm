//! Helpers for testing code that sends push notifications. PHP has none: its tests mock the `Messaging`
//! contract.
//!
//! Each test's application has its own service, so a fake never reaches another test. A fake installs only
//! in the testing environment, `APP_ENV=testing`: a fake sends nothing, so one left in place would lose
//! every notification. It needs no credentials and makes no request.
//!
//! ```no_run
//! use laravel::notification;
//! use laravel_rust_fcm::testing::{self, Failure};
//! # use laravel_rust_fcm::{DeviceTokens, FcmChannel, FcmMessage, Receives};
//! # pub struct User;
//! # impl Receives<FcmChannel> for User {
//! #     fn route(&self) -> Option<DeviceTokens> { Some(DeviceTokens::one("a-device-token")) }
//! # }
//! # pub struct SignedUp;
//! # impl laravel::notification::Notification<User> for SignedUp { type Channels = FcmChannel; }
//! # impl laravel::notification::ToChannel<FcmChannel, User> for SignedUp {
//! #     fn message(&self, _: &User) -> laravel::Result<FcmMessage> {
//! #         Ok(FcmMessage::new())
//! #     }
//! # }
//! # async fn example(user: &User) -> laravel::Result<()> {
//! let fake = testing::fake().await?;
//!
//! notification::to(user).send(SignedUp).await?;
//!
//! fake.assert_sent_times(1);
//! # Ok(())
//! # }
//! ```

use std::sync::{Arc, Mutex};

use laravel::config::app::Environment;
use laravel_rust_fcm_core::{
    Error, FcmMessage, MessageTarget, MulticastSendReport, SendError, SendErrorKind, SendReport, TargetKind,
    payload, to_token, to_topic,
};
use serde_json::{Value, json};

use crate::channel::NotificationFailed;
use crate::service::Fcm;

/// What the fake makes FCM answer for one target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Failure {
    /// FCM does not know the token: the app was unregistered, as FCM says with `404` and the reason
    /// `UNREGISTERED`. It is one to drop.
    NotFound,
    /// FCM calls the token invalid.
    InvalidToken,
    /// The token belongs to another Firebase project.
    SenderIdMismatch,
    /// The quota is used up, and FCM asks to wait half a minute.
    QuotaExceeded,
    /// FCM is unavailable, and asks to wait two minutes.
    Unavailable,
}

impl Failure {
    /// The failure as the port reports it, as FCM's reply says it.
    fn error(self) -> SendError {
        let unregistered = json!({
            "error": {
                "code": 404,
                "message": "Requested entity was not found.",
                "status": "NOT_FOUND",
                "details": [{ "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError", "errorCode": "UNREGISTERED" }],
            }
        });
        let nothing = Value::Array(Vec::new());
        let (kind, message, errors, retry_after) = match self {
            Self::NotFound => (
                SendErrorKind::NotFound,
                "Requested entity was not found.",
                unregistered,
                None,
            ),
            Self::InvalidToken => (
                SendErrorKind::InvalidMessage,
                "The registration token is not a valid FCM registration token.",
                nothing,
                None,
            ),
            Self::SenderIdMismatch => (
                SendErrorKind::SenderIdMismatch,
                "SenderId mismatch",
                nothing,
                None,
            ),
            Self::QuotaExceeded => (SendErrorKind::QuotaExceeded, "Quota exceeded.", nothing, Some(30)),
            Self::Unavailable => (
                SendErrorKind::ServerUnavailable,
                "The service is currently unavailable.",
                nothing,
                Some(120),
            ),
        };

        SendError::new(kind, message)
            .with_errors(errors)
            .with_retry_after(retry_after.map(std::time::Duration::from_secs))
    }
}

/// A message the fake was asked to send, as it would have gone on the wire.
#[derive(Debug, Clone, PartialEq)]
pub struct SentMessage {
    /// The sender it goes through: `default`, or the name a message picks with `FcmMessage::using_client`.
    pub sender: String,
    /// Where it goes: the device token, the topic or the condition.
    pub target: MessageTarget,
    /// The message as FCM would have received it.
    pub message: Value,
    /// Whether FCM was only asked whether it would take it.
    pub validate_only: bool,
}

/// What the fake was told and what it was asked, shared by the service and the channels.
#[derive(Debug, Clone, Default)]
pub(crate) struct FakeState {
    record: Arc<Mutex<Record>>,
}

#[derive(Debug, Default)]
struct Record {
    failures: Vec<(MessageTarget, Failure)>,
    sent: Vec<SentMessage>,
}

impl FakeState {
    /// Forgets every failure it was told, and every message it was asked to send.
    pub(crate) fn clear(&self) {
        if let Ok(mut record) = self.record.lock() {
            *record = Record::default();
        }
    }

    pub(crate) fn fail(&self, kind: TargetKind, value: &str, failure: Failure) {
        if let Ok(mut record) = self.record.lock() {
            record
                .failures
                .push((MessageTarget::new(kind, value.to_owned()), failure));
        }
    }

    pub(crate) fn sent(&self) -> Vec<SentMessage> {
        self.record
            .lock()
            .map(|record| record.sent.clone())
            .unwrap_or_default()
    }

    /// [`FcmChannel::send`](laravel_rust_fcm::FcmChannel): a message per token, and an event per failure.
    pub(crate) async fn multicast(
        &self,
        sender: Option<&str>,
        message: &FcmMessage,
        tokens: &[String],
    ) -> laravel::Result<()> {
        let report = self.ask(sender, message, tokens, false)?;
        let failures: Vec<SendReport> = report.failures().cloned().collect();
        for failure in failures {
            NotificationFailed::for_tokens(&failure).dispatch().await?;
        }

        Ok(())
    }

    /// [`FcmTopicChannel::send`](laravel_rust_fcm::FcmTopicChannel): one message, and an event when FCM
    /// refuses it. The message names the topic.
    pub(crate) async fn to_topic(
        &self,
        sender: Option<&str>,
        message: &FcmMessage,
        topic: &str,
    ) -> laravel::Result<()> {
        // What the channel sends: the route's topic, and no other target the message names.
        let payload = to_topic(&payload(message)?, topic);
        let target = MessageTarget::topic(topic);
        let failure = self.remember(sender.unwrap_or("default"), target.clone(), payload, false);
        if let Some(failure) = failure {
            NotificationFailed::for_topic(target, failure.error())
                .dispatch()
                .await?;
        }

        Ok(())
    }

    /// [`Fcm::send_multicast`](crate::Fcm::send_multicast) and what stands under it: a report per token,
    /// with the failure the test scripted for that token.
    pub(crate) fn ask(
        &self,
        sender: Option<&str>,
        message: &FcmMessage,
        tokens: &[String],
        validate_only: bool,
    ) -> Result<MulticastSendReport, Error> {
        let payload = payload(message)?;
        let sender = sender.unwrap_or("default").to_owned();
        let mut reports = Vec::new();
        for token in tokens.iter().filter(|token| !token.is_empty()) {
            let message = to_token(&payload, token)?;
            let target = MessageTarget::token(token);
            let failure = self.remember(&sender, target.clone(), message, validate_only);
            reports.push(match failure {
                Some(failure) => SendReport::failure(target, failure.error()),
                None => SendReport::success(
                    target,
                    json!({ "name": format!("projects/synthetic/messages/{}", reports.len() + 1) }),
                ),
            });
        }
        if reports.is_empty() {
            return Err(Error::NoRegistrationTokens);
        }

        Ok(MulticastSendReport::from_items(reports))
    }

    /// [`Fcm::send`](crate::Fcm::send) and [`Fcm::validate`](crate::Fcm::validate): one message to its
    /// own target.
    pub(crate) fn ask_one(
        &self,
        sender: Option<&str>,
        message: &FcmMessage,
        validate_only: bool,
    ) -> Result<Value, Error> {
        let payload = payload(message)?;
        let target = laravel_rust_fcm_core::target_of(&payload);
        if target.kind() == TargetKind::Unknown {
            return Err(Error::MissingTarget);
        }

        match self.remember(sender.unwrap_or("default"), target, payload, validate_only) {
            Some(failure) => Err(Error::Messaging(failure.error())),
            None => Ok(json!({ "name": "projects/synthetic/messages/1" })),
        }
    }

    /// Writes the message down, and gives the failure scripted for its target.
    fn remember(
        &self,
        sender: &str,
        target: MessageTarget,
        message: Value,
        validate_only: bool,
    ) -> Option<Failure> {
        self.record.lock().ok().and_then(|mut record| {
            let failure = record
                .failures
                .iter()
                .find(|(named, _)| named == &target)
                .map(|(_, failure)| *failure);
            record.sent.push(SentMessage {
                sender: sender.to_owned(),
                target,
                message,
                validate_only,
            });

            failure
        })
    }
}

/// A handle to the fake installed on an application's senders.
///
/// It is not removed when the handle is dropped: each test's application has its own senders.
#[derive(Debug, Clone)]
pub struct FcmFake {
    fcm: Fcm,
}

impl FcmFake {
    /// Makes FCM answer this failure for every message to this device token. The channel then dispatches
    /// a [`NotificationFailed`] for it, as it does for a real failure.
    pub fn fail_token(&self, token: &str, failure: Failure) -> &Self {
        self.fail(TargetKind::Token, token, failure)
    }

    /// Makes FCM answer this failure for every message to this topic.
    pub fn fail_topic(&self, topic: &str, failure: Failure) -> &Self {
        self.fail(TargetKind::Topic, topic, failure)
    }

    /// Forgets every failure and every message, as a fresh fake stands.
    pub fn reset(&self) -> &Self {
        if let Some(state) = self.state() {
            state.clear();
        }
        self
    }

    /// The messages the fake was asked to send, in order.
    #[must_use]
    pub fn sent(&self) -> Vec<SentMessage> {
        self.state().map(|state| state.sent()).unwrap_or_default()
    }

    /// The messages the fake was asked to send to this device token, as FCM would have received them.
    #[must_use]
    pub fn sent_to(&self, token: &str) -> Vec<Value> {
        self.sent_to_target(TargetKind::Token, token)
    }

    /// The messages the fake was asked to send to this topic, as FCM would have received them.
    #[must_use]
    pub fn sent_to_topic(&self, topic: &str) -> Vec<Value> {
        self.sent_to_target(TargetKind::Topic, topic)
    }

    /// Panics unless the fake was asked to send exactly `count` messages.
    #[track_caller]
    pub fn assert_sent_times(&self, count: usize) -> &Self {
        let sent = self.sent();
        assert_eq!(
            sent.len(),
            count,
            "expected the fake to send {count} message(s), got {}: {:?}",
            sent.len(),
            sent
        );
        self
    }

    /// Panics unless the fake was not asked to send anything.
    #[track_caller]
    pub fn assert_nothing_sent(&self) -> &Self {
        self.assert_sent_times(0)
    }

    /// Panics unless at least one message went to this device token, and one of them is `message` as
    /// FCM would have received it.
    #[track_caller]
    pub fn assert_sent_to(&self, token: &str, message: &Value) -> &Self {
        assert_with(self.sent_to(token), token, |sent| sent == message);
        self
    }

    /// Panics unless the last message to this device token has `notification.title` set to `title`.
    #[track_caller]
    pub fn assert_sent_title(&self, token: &str, title: &str) -> &Self {
        assert_last(self.sent_to(token), token, |sent| {
            sent["notification"]["title"] == title
        });
        self
    }

    fn sent_to_target(&self, kind: TargetKind, value: &str) -> Vec<Value> {
        self.sent()
            .into_iter()
            .filter(|sent| sent.target.kind() == kind && sent.target.value() == value)
            .map(|sent| sent.message)
            .collect()
    }

    fn fail(&self, kind: TargetKind, value: &str, failure: Failure) -> &Self {
        if let Some(state) = self.state() {
            state.fail(kind, value, failure);
        }
        self
    }

    fn state(&self) -> Option<FakeState> {
        self.fcm.fake()
    }
}

#[track_caller]
fn assert_with(sent: Vec<Value>, target: &str, check: impl Fn(&Value) -> bool) {
    assert!(
        sent.iter().any(check),
        "expected a message to {target} that passes the check, got {} message(s): {sent:?}",
        sent.len()
    );
}

#[track_caller]
fn assert_last(sent: Vec<Value>, target: &str, check: impl Fn(&Value) -> bool) {
    assert!(
        sent.last().is_some_and(check),
        "expected the last message to {target} to pass the check, got {} message(s): {sent:?}",
        sent.len()
    );
}

/// Installs a fake on this application's senders: nothing is sent to FCM, and every message is recorded.
/// It needs no credentials.
///
/// It refuses outside the testing environment (`APP_ENV=testing`): a fake sends nothing, so one left in
/// a route would lose every notification. A name that is merely not `production`, such as a misspelt one,
/// does not take a fake either.
///
/// # Errors
///
/// The senders cannot be resolved, or the application does not run in the testing environment.
pub async fn fake() -> laravel::Result<FcmFake> {
    let fcm = (*laravel::resolve::<Fcm>().await?).clone();
    if !matches!(laravel::config().app.env, Environment::Testing) {
        return Err(laravel::abort_with(
            500,
            "the FCM fake can only be installed in the testing environment (APP_ENV=testing)",
        ));
    }
    fcm.set_fake(Some(FakeState::default()));

    Ok(FcmFake { fcm })
}

/// Removes the fake, so messages go to FCM again.
///
/// # Errors
///
/// The senders cannot be resolved.
pub async fn restore() -> laravel::Result<()> {
    let fcm = (*laravel::resolve::<Fcm>().await?).clone();
    fcm.set_fake(None);

    Ok(())
}
