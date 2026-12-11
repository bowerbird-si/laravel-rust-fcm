# Getting started

This page adds laravel-rust-fcm to a Laravel for Rust application and sends a first push notification: the key, the provider, a notifiable and its notification.

## What you need

- A Laravel for Rust application on `laravel-rust` 0.3.
- A Firebase project with its device registrations, and a service-account key file of that project: a JSON file Google gives you in the console. The package reads the key, and nothing else of the project.
- A way to store each user's device token. The app on the device gets one from Firebase and sends it to you; the package only sends to the tokens a notifiable gives.

## Install

Before the first release, install from the repository:

```toml
[dependencies]
laravel-rust-fcm = { git = "https://github.com/bowerbird-si/laravel-rust-fcm" }
```

Programs that need no framework can use `laravel-rust-fcm-core` alone; see [Messages](messages.md#without-a-framework).

## The key

Put the path of the key file in `.env`:

```dotenv
FCM_CREDENTIALS=/etc/laravel/service-account.json
```

The key is a secret. The package reads it when the sender is made and keeps it in memory; it never logs it and never shows it in an error. See [Security](security.md).

## Register the provider

In `src/app.rs`, add the provider:

```rust
use laravel::Application;
use laravel_rust_fcm::FcmServiceProvider;

fn main() {
    let _builder = laravel::Application::configure().with_providers(|providers| {
        providers.add(FcmServiceProvider::new());
    });
}
```

In production the application does not start without a usable key. Elsewhere it starts, and a send fails with the reason.

## A notifiable with a device token

A notifiable receives push notifications on the device tokens it gives. Return `None` to skip the channel for that notifiable:

```rust
use laravel_rust_fcm::{DeviceTokens, FcmChannel, Receives};

pub struct User {
    /// The user's id, which the notification's data carries.
    pub id: i64,
    /// The token of the app on the user's device.
    pub fcm_token: String,
}

/// The user receives push notifications on their device.
impl Receives<FcmChannel> for User {
    fn route(&self) -> Option<DeviceTokens> {
        Some(DeviceTokens::one(self.fcm_token.clone()))
    }
}
```

A user with several devices gives several: `DeviceTokens::many(["token-of-the-phone", "token-of-the-tablet"])`.

## A notification

A notification is a struct that owns its data, with an `impl` block marked `#[notification]`. The method marked `#[via(FcmChannel)]` builds the message for the channel:

```rust
use laravel::notification;
use laravel_rust_fcm::{FcmChannel, FcmMessage, Notification as FcmNotification};

/// The event of the account being activated.
pub struct AccountActivated;

#[notification]
impl AccountActivated {
    /// The push notification: what the device shows, and the data the app reads.
    #[via(FcmChannel)]
    fn fcm(&self, user: &User) -> FcmMessage {
        FcmMessage::new()
            .notification(
                FcmNotification::new()
                    .title("Account Activated")
                    .body("Your account has been activated."),
            )
            .data([("user_id", user.id.to_string())])
    }
}
```

[Messages](messages.md) shows what else a message holds.

## Send it

Send now, or queue it for a worker:

```rust
use laravel::notification;
use crate::notifications::AccountActivated;

async fn activate(user: &User) -> laravel::Result<&'static str> {
    // Waits until every token has its answer: FCM's, or a failure that says why nothing was sent to it.
    notification::to(user).send(AccountActivated).await?;

    Ok("Activated")
}

async fn activate_later(user: &User) -> laravel::Result<()> {
    // A queue worker sends it. A refusal of a token is an event there too, which the queue does not retry.
    notification::to(user).queue(AccountActivated).await?;

    Ok(())
}
```

The second function needs a queue connection; see the framework's queues guide. The first is what the example application does.

What happens then:

1. The message is checked. A message FCM would refuse, such as one with a reserved key in its data, fails now, before anything is sent.
2. The access token is fetched once and reused for about an hour.
3. One request goes to FCM for each device token, sixteen at a time.
4. A token FCM refuses does not fail the send. It dispatches a `NotificationFailed` event; see [Forget expired tokens](cookbook.md#forget-expired-tokens). So does a token nothing was sent to, when the access token could not be had.

## Next

- [Cookbook](cookbook.md): failed tokens, topics, other senders, sending from code.
- [Configuration](configuration.md): every setting.
- [Testing](testing.md): send nothing in a test.
