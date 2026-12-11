//! The two channels. PHP: `NotificationChannels\Fcm\FcmChannel` and `FcmTopicChannel`.

use laravel::event::Event;
use laravel::notification::{self, Channel, Receives};
use laravel_rust_fcm_core::{FcmMessage, MessageTarget, SendError, SendReport, TargetKind};
use serde::{Deserialize, Serialize};

use crate::service::Fcm;

/// Where a notifiable receives the messages of [`FcmChannel`]: the device tokens of the app on its
/// devices. PHP: `routeNotificationForFcm()`, which gives a token or an array of them.
///
/// A token that is empty is no target. When none is left, the send fails with
/// [`Error::NoRegistrationTokens`](laravel_rust_fcm_core::Error::NoRegistrationTokens), as PHP's does. A
/// notifiable with no token returns `None` from `route`, and the channel is skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceTokens(Vec<String>);

impl DeviceTokens {
    /// One device token. PHP: a notifiable whose `routeNotificationForFcm()` returns a string.
    #[must_use]
    pub fn one(token: impl Into<String>) -> Self {
        Self(vec![token.into()])
    }

    /// Several device tokens, one for each of the notifiable's devices. PHP: a notifiable whose
    /// `routeNotificationForFcm()` returns an array.
    #[must_use]
    pub fn many(tokens: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self(tokens.into_iter().map(Into::into).collect())
    }

    /// The tokens, as they were given.
    #[must_use]
    pub fn tokens(&self) -> &[String] {
        &self.0
    }
}

impl From<&str> for DeviceTokens {
    fn from(token: &str) -> Self {
        Self::one(token)
    }
}

impl From<String> for DeviceTokens {
    fn from(token: String) -> Self {
        Self::one(token)
    }
}

impl From<Vec<String>> for DeviceTokens {
    fn from(tokens: Vec<String>) -> Self {
        Self(tokens)
    }
}

/// Where a notifiable receives the messages of [`FcmTopicChannel`]: a topic. PHP: the `fcm-topic` route of
/// an anonymous notifiable, or the topic the message names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopicRoute {
    /// This topic, whatever the message says. PHP: `Notification::route(FcmTopicChannel::class, 'news')`.
    Named(String),
    /// The topic the message names with [`FcmMessage::topic`]. PHP: a notifiable that is not anonymous,
    /// with a message whose `toFcm()` sets the topic.
    FromMessage,
}

impl From<&str> for TopicRoute {
    fn from(topic: &str) -> Self {
        Self::Named(topic.to_owned())
    }
}

impl From<String> for TopicRoute {
    fn from(topic: String) -> Self {
        Self::Named(topic)
    }
}

/// A notifiable that receives on a topic and is nothing else. PHP:
/// `Notification::route(FcmTopicChannel::class, 'news')`, which makes an `AnonymousNotifiable`.
///
/// ```
/// use laravel::notification;
/// use laravel_rust_fcm::Topic;
///
/// struct BlogCreated;
///
/// // `notification::to(&Topic::new("news")).send(BlogCreated).await?` sends it to the topic.
/// let topic = Topic::new("news");
/// assert_eq!(topic.name(), "news");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topic(String);

impl Topic {
    /// A notifiable that receives on this topic.
    #[must_use]
    pub fn new(topic: impl Into<String>) -> Self {
        Self(topic.into())
    }

    /// The topic.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0
    }
}

impl Receives<FcmTopicChannel> for Topic {
    fn route(&self) -> Option<TopicRoute> {
        Some(TopicRoute::Named(self.0.clone()))
    }
}

/// A message FCM did not take. Dispatched once per device token that failed, and once for a topic send
/// that failed. PHP: `Illuminate\Notifications\Events\NotificationFailed`.
///
/// Laravel for Rust hands a channel the route and the message, and not the notifiable or the
/// notification, so those are not here: the event says where the message went, and a listener finds the
/// device by its token.
///
/// ```
/// use laravel::event::{Event, listener};
/// use laravel_rust_fcm::NotificationFailed;
///
/// #[listener]
/// async fn forget_expired_tokens(event: Event<NotificationFailed>) -> laravel::Result<()> {
///     if let Some(token) = event.token()
///         && event.is_unregistered_token()
///     {
///         // Delete the device that has this token.
///     }
///
///     Ok(())
/// }
/// ```
#[derive(Debug, Clone, Event)]
pub struct NotificationFailed {
    /// The channel: `FcmChannel::NAME` or `FcmTopicChannel::NAME`. PHP: `$event->channel`.
    pub channel: &'static str,
    /// Where the message went: the device token, the topic or the condition.
    pub target: MessageTarget,
    /// The report of the message, for a message sent to device tokens. PHP: `$event->data['report']`.
    pub report: Option<SendReport>,
    /// Why the send failed, for a message sent to a topic. PHP: `$event->data['exception']`.
    pub exception: Option<SendError>,
}

impl NotificationFailed {
    /// Why FCM did not take the message.
    #[must_use]
    pub fn error(&self) -> Option<&SendError> {
        self.report
            .as_ref()
            .and_then(SendReport::error)
            .or(self.exception.as_ref())
    }

    /// The device token the message went to, when it went to one.
    #[must_use]
    pub fn token(&self) -> Option<&str> {
        (self.target.kind() == TargetKind::Token).then(|| self.target.value())
    }

    /// The topic the message went to, when it went to one.
    #[must_use]
    pub fn topic(&self) -> Option<&str> {
        (self.target.kind() == TargetKind::Topic).then(|| self.target.value())
    }

    /// Whether the token is not one to send to again, by PHP's rule: FCM answered `404`, or `403` for a
    /// sender mismatch. PHP: `$report->messageWasSentToUnknownToken()`.
    ///
    /// Any `404` counts, and a gateway or a wrong project answers `404` for every token at once. A
    /// listener that drops tokens goes by [`is_unregistered_token`](Self::is_unregistered_token).
    #[must_use]
    pub fn is_unknown_token(&self) -> bool {
        self.error().is_some_and(SendError::is_unknown_token)
    }

    /// Whether FCM said the device token is not registered any more, so that it is one to drop: `404`,
    /// with the reason `UNREGISTERED` in the details of its error. A topic is never dropped.
    ///
    /// A sender mismatch is not this: the token belongs to another project, and is in order there. It
    /// is the configuration that names the wrong sender, not the device that left.
    #[must_use]
    pub fn is_unregistered_token(&self) -> bool {
        self.token().is_some() && self.error().is_some_and(SendError::is_unregistered_token)
    }

    pub(crate) fn for_tokens(report: &SendReport) -> Self {
        Self {
            channel: FcmChannel::NAME,
            target: report.target().clone(),
            report: Some(report.clone()),
            exception: None,
        }
    }

    pub(crate) fn for_topic(target: MessageTarget, exception: SendError) -> Self {
        Self {
            channel: FcmTopicChannel::NAME,
            target,
            report: None,
            exception: Some(exception),
        }
    }
}

/// Sends a notification to the device tokens of a notifiable, one request per token. PHP:
/// `NotificationChannels\Fcm\FcmChannel`.
///
/// A token FCM refuses does not fail the send: it dispatches a [`NotificationFailed`], as in PHP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FcmChannel;

#[notification::channel(name = "fcm")]
impl FcmChannel {
    /// `FcmChannel::send()`: every token gets the message, and every failure an event.
    async fn send(tokens: DeviceTokens, message: FcmMessage) -> laravel::Result<()> {
        // PHP: no token, and `send()` returns `null` without asking for a message.
        if tokens.0.is_empty() {
            return Ok(());
        }
        let fcm = laravel::resolve::<Fcm>().await?;
        if let Some(fake) = fcm.fake() {
            return fake.multicast(message.client_name(), &message, &tokens.0).await;
        }
        let report = fcm
            .client(message.client_name())?
            .send_multicast(&message, &tokens.0)
            .await?;
        let failures: Vec<SendReport> = report.failures().cloned().collect();
        for failure in failures {
            NotificationFailed::for_tokens(&failure).dispatch().await?;
        }

        Ok(())
    }

    /// What PHP throws out of `send()` for a message it cannot prepare fails here, before anything is
    /// queued or sent.
    fn check(message: &FcmMessage) -> laravel::Result<()> {
        laravel_rust_fcm_core::validate(message)?;

        Ok(())
    }
}

/// Sends a notification to a topic. PHP: `NotificationChannels\Fcm\FcmTopicChannel`.
///
/// A send FCM refuses does not fail: it dispatches a [`NotificationFailed`] and the send succeeds, as in
/// PHP, where `send()` returns `null`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FcmTopicChannel;

#[notification::channel(name = "fcm-topic")]
impl FcmTopicChannel {
    /// `FcmTopicChannel::send()`: the route's topic, or the message's own.
    async fn send(route: TopicRoute, message: FcmMessage) -> laravel::Result<()> {
        // A notifiable that is not routed to a topic goes to the topic its message names. A message
        // that names none sends nothing, as in PHP, where `send()` returns `null`.
        let topic = match &route {
            TopicRoute::Named(topic) => topic.clone(),
            TopicRoute::FromMessage => message.topic_name().unwrap_or_default().to_owned(),
        };
        // PHP: `empty($topic)`, and `send()` returns `null`. `empty()` holds for `"0"` too, and
        // `toArray()` drops a topic `"0"` besides.
        if topic.is_empty() || topic == "0" {
            return Ok(());
        }
        let fcm = laravel::resolve::<Fcm>().await?;
        // PHP: `$message->topic($topic)`.
        let message = message.topic(&topic);
        if let Some(fake) = fcm.fake() {
            return fake.to_topic(message.client_name(), &message, &topic).await;
        }
        // The route's topic wins over whatever target the message's custom options name.
        let client = fcm.client(message.client_name())?;
        match client.send_to_topic(&message, &topic).await {
            Ok(_) => Ok(()),
            Err(laravel_rust_fcm_core::Error::Messaging(exception)) => {
                NotificationFailed::for_topic(MessageTarget::topic(&topic), exception)
                    .dispatch()
                    .await
            }
            // What is not FCM's answer is an error, as the exception PHP does not catch.
            Err(error) => Err(error.into()),
        }
    }

    /// What PHP throws out of `send()` for a message it cannot prepare fails here, before anything is
    /// queued or sent.
    fn check(message: &FcmMessage) -> laravel::Result<()> {
        laravel_rust_fcm_core::validate(message)?;

        Ok(())
    }
}
