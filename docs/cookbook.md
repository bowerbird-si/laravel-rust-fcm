# Cookbook

Recipes for sending push notifications with Laravel for Rust. Each one is complete, and each runs in the package's tests against a local server that stands in for FCM.

All of them start from [Getting started](getting-started.md): the provider is registered and `FCM_CREDENTIALS` is set.

## Forget expired tokens

**Goal:** stop sending to devices FCM does not know any more, and remove their tokens from your records.

A token FCM refuses does not fail the send. The channel dispatches a `NotificationFailed` event for it, and the send succeeds. The event says which token, and whether FCM said it is not registered any more.

**Setup:** a listener. Laravel discovers `#[listener]` functions in your application's library crate, so this is all it takes:

```rust
use laravel::event::{Event, listener};
use laravel_rust_fcm::NotificationFailed;

/// Forgets a device token FCM does not know any more, as the PHP README's listener does.
///
/// The event does not say which user: a device is found by its token.
#[listener]
pub async fn forget_expired_tokens(event: Event<NotificationFailed>) -> laravel::Result<()> {
    if let Some(token) = event.token()
        && event.is_unregistered_token()
    {
        // Delete the device that has this token.
        tracing::info!(token, "FCM does not know the device token any more");
    }

    Ok(())
}
```

**How it works and pitfalls:**

- `event.token()` is `Some` for a message that went to a device token. `event.topic()` is `Some` for a topic.
- `event.is_unregistered_token()` holds when FCM said the token is not registered any more: `404`, with the reason `UNREGISTERED` in the details of its error. These are the tokens to drop, and a topic is never one of them.
- `event.is_unknown_token()` is PHP's wider rule: it holds for any `404`, and for a sender mismatch. A gateway or a wrong project answers `404` for every token at once, and a sender mismatch says the token belongs to another project, where it is in order. Go by `is_unregistered_token()`.
- `event.error()` is the failure itself. A `400` means the message was wrong, not the token: `error.is_invalid_token()` tells the two apart.
- `event.channel` is `"fcm"` or `"fcm-topic"`.
- The event holds the token and not the notifiable, because Laravel for Rust hands a channel only the route and the message. Find the device by its token.
- A listener that returns an error fails the send. If the list of devices is only a cache, return `Ok(())` and log.

## Send to a topic

**Goal:** one message for everyone subscribed to a topic, with no notifiable of your own.

`Topic` is a notifiable that receives on a topic and is nothing else. It is PHP's `Notification::route(FcmTopicChannel::class, 'news')`.

**Setup:** nothing beyond the provider.

```rust
use laravel::notification;
use laravel_rust_fcm::{FcmMessage, FcmTopicChannel, Notification as FcmNotification, Topic};

/// A notification for everyone subscribed to a topic.
struct BlogCreated;

#[notification]
impl BlogCreated {
    #[via(FcmTopicChannel)]
    fn fcm(&self, _topic: &Topic) -> FcmMessage {
        FcmMessage::new().notification(FcmNotification::new().title("A new post"))
    }
}

async fn tell_readers() -> laravel::Result<()> {
    notification::to(&Topic::new("news")).send(BlogCreated).await?;

    Ok(())
}
```

**How it works and pitfalls:**

- One request goes to FCM, with the topic in the message. The topic on the notifiable replaces any topic the message names.
- A topic is not private: whoever can send to the project can send to any topic. Use topics for news that is public to all your users.
- Subscribing devices to topics is the app's job, with Firebase's SDK on the device.

## A topic of the notifiable's own

**Goal:** each notifiable has a topic, and the message names it.

A notifiable can receive on whatever topic its message names, with `TopicRoute::FromMessage`. This is PHP's model notifiable whose `toFcm()` sets the topic.

```rust
use laravel::notification;
use laravel_rust_fcm::{
    FcmMessage, FcmTopicChannel, Notification as FcmNotification, Receives, TopicRoute,
};

/// A notifiable that receives on whatever topic the message names.
struct Team {
    topic: String,
}

impl Receives<FcmTopicChannel> for Team {
    fn route(&self) -> Option<TopicRoute> {
        Some(TopicRoute::FromMessage)
    }
}

/// A notification for a team's own topic, which the message names.
struct Deployed(String);

#[notification]
impl Deployed {
    #[via(FcmTopicChannel)]
    fn fcm(&self, team: &Team) -> FcmMessage {
        FcmMessage::new()
            .topic(team.topic.clone())
            .notification(FcmNotification::new().title("Deployed"))
    }
}

async fn tell_team(team: &Team) -> laravel::Result<()> {
    notification::to(team).send(Deployed("abc123".to_owned())).await?;

    Ok(())
}
```

**How it works and pitfalls:**

- `TopicRoute::Named(topic)` names the topic on the notifiable instead, as `Topic` does. The message goes to that topic and nowhere else, whatever target its own options name.
- A message with no topic sends nothing and reports no failure, as PHP's channel returns `null`. A topic that is empty does the same.

## Send from code

**Goal:** send outside a notification, to many tokens at once, and read what came of each.

`Fcm` is the service the channels use. Resolve it, and call its client with a message.

```rust
use laravel::notification;
use laravel_rust_fcm::{Fcm, FcmMessage, Notification};

async fn remind(tokens: Vec<String>) -> laravel::Result<()> {
    let fcm = (*laravel::resolve::<Fcm>().await?).clone();
    let message = FcmMessage::new().notification(Notification::new().title("Invoice paid"));
    let report = fcm.send_multicast(&message, tokens).await?;

    // The tokens to send to again.
    let _valid = report.valid_tokens();
    // The tokens to drop: the ones FCM said are not registered any more.
    for token in report.unregistered_tokens() {
        // Delete the device that has this token.
        let _token = token;
    }

    Ok(())
}
```

**How it works and pitfalls:**

- `send_multicast` never fails for a refusal of one token: each is a report. It fails when no token is left after the empty ones are taken out.
- `fcm.send(&message)` sends to the message's own target and gives FCM's reply, or fails with the failure of that target. A reply that quotes the access token is not given back: the result is then an object that says so.
- `fcm.validate(&message)` asks FCM whether it would take the message, without sending it.
- Nothing dispatches an event here: the channels do that. Read the report instead.
- The reports come in the order of the tokens.
- `unknown_tokens()` is PHP's rule, any `404` or a sender mismatch: a gateway or a wrong project answers `404` for every token at once. Drop `unregistered_tokens()`, the devices FCM said are not registered.

## Pick another sender

**Goal:** send one message through another Firebase project.

An application can have several senders. A message names one with `using_client()`; the others go through the default sender.

**Setup:** name the sender in `.env`, with the path of that project's key:

```dotenv
FCM_CREDENTIALS=/etc/laravel/service-account.json
FCM_SENDERS=europe=/etc/laravel/europe-service-account.json
```

```rust
use laravel::notification;
use laravel_rust_fcm::{DeviceTokens, FcmChannel, FcmMessage, Notification as FcmNotification, Receives};

pub struct User {
    /// The token of the app on the user's device.
    pub fcm_token: String,
}

impl Receives<FcmChannel> for User {
    fn route(&self) -> Option<DeviceTokens> {
        Some(DeviceTokens::one(self.fcm_token.clone()))
    }
}

/// An invoice of the European project.
struct EuInvoice;

#[notification]
impl EuInvoice {
    #[via(FcmChannel)]
    fn fcm(&self, _user: &User) -> FcmMessage {
        FcmMessage::new().using_client("europe").notification(FcmNotification::new().title("Invoice"))
    }
}

async fn bill(user: &User) -> laravel::Result<()> {
    notification::to(user).send(EuInvoice).await?;

    Ok(())
}
```

**How it works and pitfalls:**

- The name is the part before `=` in `FCM_SENDERS`. A name that was never given fails the send with `no FCM sender is named …`.
- A sender whose key is added in code goes in the `fcm` section: `config.section_mut::<FcmConfig>().sender("europe", Credentials::file(path))`. See [Configuration](configuration.md#other-senders).
- Each sender has its own access token.
- A device token belongs to one project: a token registered by the European app is refused by the default one.
