# Messages

A message is what one device, one topic or one condition receives: the notification it shows, the data the app reads, and the options of each platform. This page shows how to build one, what FCM receives, and how to send without a framework.

## Build a message

`FcmMessage` is built with fluent calls, as the PHP package's `FcmMessage` is. This is the PHP README's example:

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

The calls, and what they set:

| Call | What it sets |
| --- | --- |
| `token(token)` | The device the message goes to. A channel sets this for you, from the notifiable's tokens. |
| `topic(topic)` | The topic the message goes to, such as `news`. |
| `condition(condition)` | A condition, such as `"'news' in topics && 'sports' in topics"`. |
| `name(name)` | The message's `name`. FCM documents it as a field of its reply and ignores one it is sent; the label analytics groups by is `fcm_options.analytics_label`. |
| `notification(Notification)` | What the device shows: `title()`, `body()` and `image()`. |
| `data(pairs)` | The key-value pairs the app reads. The values are strings. |
| `custom(object)` | Every other option at once, as a JSON object. |
| `android(object)` | The Android options, under `android`. |
| `ios(object)` | The Apple options, under `apns`. |
| `webpush(object)` | The web push options, under `webpush`. |
| `using_client(name)` | The sender that sends it, when the application has more than one. See [Pick another sender](cookbook.md#pick-another-sender). |

PHP's setters take `null` to empty a field. `clear` does that here: `message.clear(MessageField::Name)`, and `notification.clear(NotificationField::Title)` for a title, a body or an image. The data and the custom options are emptied with `clear(MessageField::Data)` and `custom(json!({}))`, as PHP's `data([])` and `custom([])` do. PHP's `data(null)` and `custom(null)` throw, and have no counterpart.

The options of `android()`, `ios()` and `webpush()` are FCM's own fields, as [Google documents them](https://firebase.google.com/docs/reference/fcm/rest/v1/projects.messages). They take a `serde_json::Value`, so a struct of your own goes through `serde_json::to_value`:

```rust
use laravel_rust_fcm::FcmMessage;
use serde::Serialize;

#[derive(Serialize)]
struct AndroidPriority {
    priority: &'static str,
}

fn message() -> Result<FcmMessage, serde_json::Error> {
    let android = serde_json::to_value(AndroidPriority { priority: "high" })?;

    Ok(FcmMessage::new().token("a-device-token").android(android))
}
```

## What FCM receives

`FcmMessage::to_json()` writes what PHP's `FcmMessage::toArray()` writes. The program above prints:

```json
{"data":{"data1":"value","data2":"value2"},"token":"a-device-token","notification":{"title":"Account Activated","body":"Your account has been activated.","image":"https://example.com/url-to-image-here.png"},"android":{"notification":{"color":"#0A0A0A","sound":"default"},"fcm_options":{"analytics_label":"analytics"}},"apns":{"payload":{"aps":{"sound":"default"}},"fcm_options":{"analytics_label":"analytics"}}}
```

Three things carry over from PHP:

- **The order of the keys.** `name`, `data`, `token`, `topic`, `condition` and `notification` come first, in that order, then the other options in the order you set them. An option set under one of the six names replaces that field where it stands.
- **What is left out.** A value PHP's `array_filter` drops is not written: `""`, `"0"`, `false`, `0` and an empty object. A title of `"0"` is not sent, as in PHP.
- **Two APNs fields are added when the message is sent.** They are not in the JSON above, because they are the SDK's and not the message's. A message that shows something gets `apns.headers.apns-push-type: alert`. A message that only carries data gets `apns.headers.apns-push-type: background` and `apns.payload.aps.content-available: 1`, which makes iOS deliver it silently. A header you set yourself is kept.

So the SDK's own pipeline sends this for an alert:

```json
{"message":{"token":"token","notification":{"title":"title","body":"body"},"apns":{"headers":{"apns-push-type":"alert"}}}}
```

and this for data alone:

```json
{"message":{"data":{"a":"b"},"token":"token","apns":{"headers":{"apns-push-type":"background"},"payload":{"aps":{"content-available":1}}}}}
```

Both are fixtures the PHP SDK generated; the tests compare the port's requests with them.

## What is refused

A message is checked while the notification is built, so a refusal fails before anything is queued or sent:

- A value of `data` that is not a string. In Rust it does not compile.
- A key of `data` that FCM reserves: `from`, `message_type`, and anything starting with `google` or `gcm`, whatever the case.
- `custom()` given something that is not a JSON object.
- A section of `apns` that is not an object: `headers`, `payload`, the `aps` inside the payload, or `fcm_options`.
- What `android()`, `ios()` and `webpush()` were given is written as it stands, as PHP's `custom()` writes it. An `apns` that is not an object is not refused: it is read as no options, and the APNs fields the pipeline adds to a message are written over it, as in PHP. A message it adds none to carries the value as it stands. Give them an object.
- A send to a message with neither a token, a topic nor a condition.

## Without a framework

`laravel-rust-fcm-core` sends the same message with no framework: it needs a service account and a transport, which is whatever carries a request for you.

```rust
use laravel_rust_fcm_core::{Client, FcmMessage, ServiceAccount};

async fn send(transport: impl laravel_rust_fcm_core::Transport) -> Result<(), laravel_rust_fcm_core::Error> {
    let account = ServiceAccount::from_file("service-account.json")?;
    let client = Client::new(transport, account);
    let message = FcmMessage::new().token("a-device-token");

    // FCM's reply for the message, an object that says the reply quoted the token, or the failure.
    let _reply = client.send(&message).await?;

    Ok(())
}
```

The client makes the access token, caches it until a minute before it expires, and posts one request per target. For many tokens, `send_multicast` gives a report per token and never fails for a refusal:

```rust
use laravel_rust_fcm_core::Client;

async fn multicast(client: &Client<impl laravel_rust_fcm_core::Transport>) {
    let message = laravel_rust_fcm_core::FcmMessage::new();
    let report = client
        .send_multicast(&message, ["a-device-token", "another-token"])
        .await
        .expect("a report");

    // Successful tokens, tokens classified as unknown by PHP's rule, and tokens FCM explicitly
    // reported as unregistered.
    let _valid = report.valid_tokens();
    let _unknown = report.unknown_tokens();
    let _unregistered = report.unregistered_tokens();
}
```

A failure FCM reported for one target is in its report, as the PHP SDK keeps it in a `MessagingException`:

| FCM's answer | `SendErrorKind` | What to do |
| --- | --- | --- |
| `400` | `InvalidMessage` | The message is wrong. The message text says which field. |
| `401`, `403` | `AuthenticationError` | The key, the project, or the permission to send. |
| `403` with a sender mismatch | `SenderIdMismatch` | FCM reported a sender mismatch through an error detail or the message. |
| `404` | `NotFound` | A device FCM said is not registered, when a detail FCM types as its error carries `UNREGISTERED`: drop it. Another `404` speaks of something else, a gateway or a wrong project. `is_unregistered_token()` tells the two apart. |
| `429` | `QuotaExceeded` | Wait for `retry_after()`, then send again. |
| `500` | `ServerError` | Send again later. |
| `502`, `503` | `ServerUnavailable` | Wait for `retry_after()`, then send again. |
| Another status | `MessagingError` | The message text is FCM's. |
| No reply | `ApiConnectionFailed` | The network. Send again later. |

A sender mismatch is recognized from an `errorCode` of `SENDER_ID_MISMATCH` in any detail of
`error.details`, or the case-insensitive message `SenderId mismatch`. A `401` with a typed FCM
`THIRD_PARTY_AUTH_ERROR` detail is exempt from invalidation for that response, while another `401`
in the batch can still invalidate the shared access token. An unreadable `Retry-After` supplies
no delay from the header. A gateway `502` defaults to 30 seconds.

A transport of your own only carries the requests: the client still reads every reply. When you post them yourself, the readers are public. `SendError::from_reply` reads a failure, `read_reply` a success, `refuses_token` says whether a `401` asks for another token, `quotes_token` whether a reply quotes the token, and `Error::without` leaves the token and the assertion out of what you show. A report whose success quoted the token says so with `is_withheld()`.

## Next

- [Cookbook](cookbook.md): the same with the channels of Laravel for Rust.
- [Migrating from PHP](migrating-from-php.md): each call of the PHP package and its equivalent.
