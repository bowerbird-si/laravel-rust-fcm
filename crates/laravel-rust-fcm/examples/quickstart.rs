//! Quick start: the README shows this program, and CI builds and runs it.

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

    // What FCM receives: PHP's `FcmMessage::toArray()`, with the two APNs fields the PHP pipeline adds.
    println!("{}", message.to_json()?);

    Ok(())
}
