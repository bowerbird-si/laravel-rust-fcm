# Testing

Most tests should check what your code asked FCM to send, not what FCM answered. The package has a fake for that: it sends nothing, needs no key, and records every message.

Each test's application has its own senders, so a fake never reaches another test.

## Install the fake

`testing::fake()` installs it on the application's senders. It works only in the testing environment, `APP_ENV=testing`: a fake sends nothing, so one left in a route would lose every notification.

```rust
use laravel::notification;
use laravel_rust_fcm::testing::{self, Failure};

async fn signed_up_sends_a_push(user: &User) -> laravel::Result<()> {
    let fake = testing::fake().await?;

    notification::to(user).send(SignedUp).await?;

    fake.assert_sent_times(1);

    Ok(())
}
```

The fake needs no `FCM_CREDENTIALS`. The application starts with the provider alone.

## Script a failure

A fake takes every message. To test what your code does with a token FCM refuses, script the failure for that token before sending. The channel then dispatches a `NotificationFailed` event, as it does for a real one.

```rust
use laravel::event;
use laravel::notification;
use laravel_rust_fcm::{NotificationFailed, testing::{self, Failure}};

async fn a_signed_out_user_is_forgotten(user: &User) -> laravel::Result<()> {
    let fake = testing::fake().await?;
    fake.fail_token("expired-token", Failure::NotFound);
    let events = event::fake();

    notification::to(user).send(SignedUp).await?;

    fake.assert_sent_times(1).assert_sent_title("expired-token", "Account Activated");
    events.assert_dispatched_times::<NotificationFailed>(1);

    Ok(())
}
```

The failures a fake can answer with:

| `Failure` | What FCM said |
| --- | --- |
| `NotFound` | It does not know the token: the app was unregistered, it says with `404` and `UNREGISTERED`. `is_unregistered_token()` holds. |
| `InvalidToken` | The token is not a valid one. |
| `SenderIdMismatch` | The token belongs to another project. |
| `QuotaExceeded` | The quota is used up; wait half a minute. |
| `Unavailable` | FCM is unavailable; wait two minutes. |

`fail_topic` does the same for a topic. A failure scripted for a device token holds for that token only, and one scripted for a topic for that topic.

## Read what was sent

| Method | Gives |
| --- | --- |
| `sent()` | Every message, in order: its sender, its target, the message as FCM would have received it, and whether it was only to be validated. |
| `sent_to(token)` | The messages sent to one device token. |
| `sent_to_topic(topic)` | The messages sent to one topic. |
| `assert_sent_times(count)` | Panics unless exactly `count` messages were sent. |
| `assert_nothing_sent()` | Panics unless nothing was sent. |
| `assert_sent_to(token, message)` | Panics unless that message went to that token. |
| `assert_sent_title(token, title)` | Panics unless the last message to that token has that title. |
| `reset()` | Forgets every message and every scripted failure. |

The message is what FCM would have received, with the two APNs fields added. To check a field, read it from the JSON:

```rust
use laravel_rust_fcm::testing::FcmFake;

fn says_hello(fake: &FcmFake) -> bool {
    fake.sent_to("a-device-token")
        .first()
        .is_some_and(|message| message["notification"]["title"] == "Account Activated")
}
```

## The notification fake

`notification::fake()` of the framework stops a step earlier: a channel never runs, so nothing checks the message with FCM's rules and no event is dispatched. Use it to assert on the notification itself, and the package's fake to run the channel.

## Test a listener

The framework's `event::fake()` records the events a channel dispatches without running their listeners. To run one listener on the event that was dispatched, give it to `Application::listener`:

```rust
use laravel::event;
use laravel::notification;

async fn the_listener_runs(application: &laravel::Application, user: &User) -> laravel::Result<()> {
    let fake = laravel_rust_fcm::testing::fake().await?;
    fake.fail_token("expired-token", laravel_rust_fcm::testing::Failure::NotFound);
    let events = event::fake();

    notification::to(user).send(SignedUp).await?;

    let event = events.dispatched::<laravel_rust_fcm::NotificationFailed>()[0].clone();
    application.listener(forget_expired_tokens, (*event).clone()).await?;

    Ok(())
}
```

## Against a real server

To test the requests themselves, point `FCM_ENDPOINT` and `FCM_TOKEN_ENDPOINT` at a local server on loopback, give a key, and read what arrived. The package's own tests do this; see `tests/support/server.rs` in the repository.

## Remove the fake

`testing::restore().await?` sends to FCM again. Each test has its own application, so this is rarely needed.
