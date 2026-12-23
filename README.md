# laravel-rust-fcm

<!-- kit:badges -->
[![CI](https://img.shields.io/github/actions/workflow/status/bowerbird-si/laravel-rust-fcm/ci.yml?branch=main&style=flat&logo=githubactions&logoColor=white&label=CI)](https://github.com/bowerbird-si/laravel-rust-fcm/actions/workflows/ci.yml) [![status: alpha](https://img.shields.io/badge/status-alpha-orange?style=flat)](#status-and-licence) [![crates.io](https://img.shields.io/crates/v/laravel-rust-fcm?style=flat&logo=rust&label=crates.io)](https://crates.io/crates/laravel-rust-fcm) [![docs.rs](https://img.shields.io/docsrs/laravel-rust-fcm?style=flat&logo=docsdotrs&label=docs.rs)](https://docs.rs/laravel-rust-fcm) [![PHP parity: full](https://img.shields.io/badge/parity-full%20%C2%B7%20194%20fixtures-brightgreen?style=flat&logo=php)](#php-parity) [![MSRV 1.99](https://img.shields.io/badge/MSRV-1.99-blue?style=flat&logo=rust)](#compatibility) [![Licence: MIT](https://img.shields.io/badge/licence-MIT-blue?style=flat)](LICENSE) [![Discord](https://img.shields.io/badge/community-Discord-5865F2?style=flat&logo=discord)](https://bowerbird.si/community)
<!-- /kit:badges -->

Rust port of [`laravel-notification-channels/fcm`](https://github.com/laravel-notification-channels/fcm): Firebase Cloud Messaging push notifications, with a message builder and two notification channels that send through FCM HTTP v1 and report failed tokens.

It comes in two crates. `laravel-rust-fcm-core` builds a message and sends it to FCM over any HTTP client, without a framework. `laravel-rust-fcm` adds the two channels of the PHP package, the configuration and a fake for tests. The tests compare the messages, the requests and the failures with fixtures that the PHP package and the SDK it sends through generate.

## Quick start

```toml
[dependencies]
laravel-rust-fcm = "0.3"
serde_json = "1"
```

```rust

use laravel_rust_fcm::{FcmMessage, Notification};
use serde_json::json;

fn main() -> Result<(), laravel_rust_fcm::Error> {
    // The PHP README's message: `FcmMessage::create()` with a notification, data and the Android
    // and Apple options.
    let message = FcmMessage::new()
        .token("a-device-token")
        .notification(
            Notification::new()
                .title("Account Activated")
                .body("Your account has been activated.")
                .image("https://example.com/url-to-image-here.png"),
        )
        .data([("data1", "value"), ("data2", "value2")])
        .android(json!({
            "notification": { "color": "#0A0A0A", "sound": "default" },
            "fcm_options": { "analytics_label": "analytics" },
        }))
        .ios(json!({
            "payload": { "aps": { "sound": "default" } },
            "fcm_options": { "analytics_label": "analytics" },
        }));

    // PHP's `FcmMessage::toArray()`. What FCM receives adds two APNs fields: `payload(&message)`.
    println!("{}", message.to_json()?);

    Ok(())
}
```

This is [`crates/laravel-rust-fcm/examples/quickstart.rs`](https://github.com/bowerbird-si/laravel-rust-fcm/blob/main/crates/laravel-rust-fcm/examples/quickstart.rs);
CI runs it.

In a Laravel for Rust application, register the provider, give a notifiable its device tokens, and
build a message for the channel:

```rust

use laravel::event::{Event, listener};
use laravel::notification;
use laravel_rust_fcm::{
    DeviceTokens, FcmChannel, FcmMessage, FcmServiceProvider, Notification as FcmNotification,
    NotificationFailed, Receives,
};

/// A user of the application, with the token of the app on their device.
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

/// Forgets a device token FCM does not know any more, as the PHP README's listener does.
///
/// The event says which token, and whether FCM said it is not registered any more. It does not say
/// which user: a device is found by its token.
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

/// Activates the account in the session, and tells the user.
async fn activate() -> laravel::Result<&'static str> {
    // The user of the session, loaded with their device token.
    let user = User {
        id: 42,
        fcm_token: "a-device-token".to_owned(),
    };

    notification::to(&user).send(AccountActivated).await?;

    Ok("Activated")
}

/// The route, in the `web` group.
pub fn routes(route: &mut laravel::routing::Router) {
    route.post("/account/activate", activate);
}

fn main() {
    let _builder = laravel::Application::configure()
        .with_providers(|providers| {
            providers.add(FcmServiceProvider::new());
        })
        .with_routing(|routing, _| {
            routing.web(routes);
        });
}
```

This is [`crates/laravel-rust-fcm/examples/account_activated.rs`](https://github.com/bowerbird-si/laravel-rust-fcm/blob/main/crates/laravel-rust-fcm/examples/account_activated.rs).
CI builds it, and its tests run the notification and its listener against a local server. To send
for real, `FCM_CREDENTIALS` has to name a service-account key; see [Installation and configuration](#installation-and-configuration).

## PHP parity

<!-- kit:parity -->
Follows [laravel-notification-channels/fcm](https://github.com/laravel-notification-channels/fcm) 6.2.0 (commit `8fd8601614b5`).

| Parity level | Abilities | Covered | Diverged | Planned | PHP fixtures | Last verified |
| --- | --- | --- | --- | --- | --- | --- |
| full | 62 | 44 | 18 | 0 | 194 | 2026-12-11 |

Fixtures are generated by PHP itself: PHP 8.5, illuminate/events 13.46.0, illuminate/notifications 13.46.0, kreait/firebase-php 8.8.0, kreait/laravel-firebase 7.3.0, laravel-notification-channels/fcm 6.2.0.

Every ability is listed in [`parity.toml`](https://github.com/bowerbird-si/laravel-rust-fcm/blob/main/parity.toml), with the tests that cover it or the reason it differs.
<!-- /kit:parity -->

## Differences from PHP

Every deliberate difference is listed here and in [`parity.toml`](https://github.com/bowerbird-si/laravel-rust-fcm/blob/main/parity.toml).

Eighteen rows differ on purpose:

- **The failure event carries the token, not the notifiable.** PHP's `NotificationFailed` holds the
  notifiable and the notification. Laravel for Rust hands a channel only the route and the message, so
  the event of this package, [`NotificationFailed`](https://github.com/bowerbird-si/laravel-rust-fcm/blob/main/docs/cookbook.md#forget-expired-tokens), holds the channel, the device token or the topic, and the failure. A listener finds the device by its token.
- **The channels return nothing.** `FcmChannel::send()` returns a collection of reports and
  `FcmTopicChannel::send()` FCM's reply; nothing reads either. The channels here return `()`.
  [`Fcm::send_multicast`](https://github.com/bowerbird-si/laravel-rust-fcm/blob/main/docs/cookbook.md#send-from-code) gives the report of every token and `Fcm::send` FCM's reply.
- **`SendReport` has no `message()`.** PHP's report holds the message it is of. The report here carries
  the target and the failure.
- **`usingClient()` names a sender.** PHP's message holds a `Messaging` object. A message is stored to
  be sent by a queue worker, so it holds the name of a sender registered in `FCM_SENDERS` or with
  `FcmConfig::sender()`.
- **The fields are private.** PHP's `FcmMessage` and `Notification` have public properties that can be
  written directly, past the check `data()` makes. Here the fluent calls set them.
- **No macros.** `FcmMessage` is `Macroable`. Here `custom()`, `android()` and `ios()` take any JSON
  object, which is what a macro ended up building.
- **No `FcmResource`.** PHP's `Notification` extends an abstract base that a resource of one's own can
  extend too. Here a typed option is a struct that serialises to a JSON object.
- **One scope.** The access token PHP's SDK asks for carries eight Google scopes. This package asks for
  `https://www.googleapis.com/auth/firebase.messaging` alone, the one sending messages needs.
- **Its own settings.** The PHP package reads none: `kreait/laravel-firebase` reads `FIREBASE_CREDENTIALS`.
  This package reads `FCM_CREDENTIALS`, `FCM_SENDERS` and the settings of its request.
- **The channels are made by the framework.** PHP's `new FcmChannel($events, $client)` takes a
  dispatcher and a client. Here `FcmServiceProvider` registers the senders and their transport; the
  channels are units the framework's notification macros name, and it gives them the event dispatcher.
- **The topic a notifiable is routed to is the only target on the wire.** PHP sets that topic on the
  message and sends the message as it stands, so a `token` or a `condition` the message's options name
  goes on the wire with it, and so does a `topic` of the options. The channel here leaves every other
  target out, `fid` with them, so one target field is on the wire and a producer of message options
  cannot send elsewhere in the project. What FCM makes of a message that names several targets is
  FCM's, and this package does not say.
- **Only a `2xx` is a success.** PHP's handler takes a `3xx` reply whose JSON body is an array for
  one. This package reports a failure and the transport follows no redirect. The status alone
  cannot establish delivery. When a successful reply quotes the access token, the report marks
  that reply with `is_withheld()` and suppresses its body.
- **A token FCM refuses is dropped from the cache.** PHP keeps the cached token after a `401`. This
  package asks for another. When the endpoint gives one, the request FCM refused goes once more with
  it: at most twice on the wire. When it gives the same token again, or none, the request is not
  repeated and no refused token is kept. The package cannot tell a token the endpoint gives again
  from a new one: the next send carries it. A `401` for the Apple or web push credentials leaves the
  shared token alone for that response. Another `401` in the batch can still invalidate it. A token
  is reused for at most a day and only when a request can carry it.
- **`sendAll` sends only.** PHP's `sendAll($messages, $validateOnly)` can ask FCM whether it would
  take each message. `Client::send_all` sends them; `validate` asks for one message at a time.
- **A minute before the token expires, not ten seconds.** PHP's `google/auth` asks again ten seconds
  before a cached token expires; this package a minute, for two clocks that do not quite agree.

Three things are shaped by Rust without being a row of their own:

- **A value of `data` can only be a string.** `FcmMessage::data()` throws on another type; here it does
  not compile.
- **A list is not a map.** PHP has one type for both, so `data([0 => 'a', 1 => 'b'])` becomes a JSON
  list, which FCM refuses. Here such keys stay object keys: `{"0":"a","1":"b"}`.
- **Sixteen requests at a time.** PHP hands the requests of a multicast to Guzzle's pool, 25 in flight
  at once by default. This package keeps sixteen in flight, in rounds of the 500 tokens of
  `FcmChannel::TOKENS_PER_REQUEST`.

[Migrating from PHP](https://github.com/bowerbird-si/laravel-rust-fcm/blob/main/docs/migrating-from-php.md) maps every call.

## Installation and configuration

Add the crate, register [`FcmServiceProvider`](https://github.com/bowerbird-si/laravel-rust-fcm/blob/main/docs/getting-started.md) in `src/app.rs`, and set:

| Variable | What | Default |
| --- | --- | --- |
| `FCM_CREDENTIALS` | The service-account key: the path of the JSON file Google gives, or the JSON itself. | none |
| `FCM_SENDERS` | Other senders a message picks by name, as `name=path`, separated by commas. | none |
| `FCM_ENDPOINT` | Where the messages are posted. | `https://fcm.googleapis.com/v1/` |
| `FCM_TOKEN_ENDPOINT` | Where the access token is asked for. | `https://oauth2.googleapis.com/token` |
| `FCM_TIMEOUT` | How long one request may take, in seconds. | `30` |
| `FCM_CONNECT_TIMEOUT` | How long connecting may take, in seconds. | `10` |

The key is a secret. It is read when the sender is made and kept in memory; it is never logged, and
never shown by `Debug` or an error. In production the application does not start without a usable key.
Elsewhere it starts, and a send fails with the reason.

The [configuration guide](https://github.com/bowerbird-si/laravel-rust-fcm/blob/main/docs/configuration.md) has the rest.

## Compatibility

<!-- kit:compatibility -->
| Crate | Framework | Lowest supported | Latest tested | MSRV |
| --- | --- | --- | --- | --- |
| `laravel-rust-fcm` | `laravel-rust` 0.5 | 0.5.0 | 0.5.0 | 1.99 |
| `laravel-rust-fcm-core` | none | — | — | 1.99 |
<!-- /kit:compatibility -->

<!-- kit:counts -->
122 tests · 194 PHP fixtures · 4 fuzz targets (counted by `kit readme`)
<!-- /kit:counts -->

<!-- kit:related -->
## Related packages

- [`laravel-go-fcm`](https://github.com/bowerbird-si/laravel-go-fcm): the Go version of this package.
<!-- /kit:related -->

## Contributing

Issues and pull requests are welcome, of any size: bug reports, failing test cases, docs fixes, new
features. Contributions written with AI coding agents are welcome too; please say what you checked. Run
`scripts/kit ci` before opening a pull request, and see [CONTRIBUTING.md](CONTRIBUTING.md). If you aren't
sure, open an issue first.

## Credits

Based on [`laravel-notification-channels/fcm`](https://github.com/laravel-notification-channels/fcm) 6.2.0,
MIT. The two APNs changes made to every message and the failure made of each reply of FCM follow
[`kreait/firebase-php`](https://github.com/kreait/firebase-php) 8.8.0, MIT, the SDK the PHP package sends
through. Their licence notices are in [NOTICE](NOTICE).

## Status and licence

Maintenance status: active. MIT licensed, see [LICENSE](LICENSE).

Community package, not affiliated with Laravel.
