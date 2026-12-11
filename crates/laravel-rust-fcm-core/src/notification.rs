//! The notification FCM shows on the device.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::json::is_falsy;

/// What FCM shows on the device: a title, a body and an image. PHP:
/// `NotificationChannels\Fcm\Resources\Notification`.
///
/// Each method takes the notification and returns it, as the fluent calls in PHP do:
///
/// ```
/// use laravel_rust_fcm_core::Notification;
///
/// let notification = Notification::new().title("Account Activated").body("Your account has been activated.");
///
/// assert_eq!(notification.to_value().to_string(), r#"{"title":"Account Activated","body":"Your account has been activated."}"#);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notification {
    title: Option<String>,
    body: Option<String>,
    image: Option<String>,
}

/// A field of a notification, for [`Notification::clear`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotificationField {
    /// `title`.
    Title,
    /// `body`.
    Body,
    /// `image`.
    Image,
}

impl Notification {
    /// A notification with nothing set. PHP: `new Notification()` and `Notification::create()`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the title. PHP: `Notification::title()`.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets the body. PHP: `Notification::body()`.
    #[must_use]
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// Sets the image. PHP: `Notification::image()`.
    #[must_use]
    pub fn image(mut self, image: impl Into<String>) -> Self {
        self.image = Some(image.into());
        self
    }

    /// Empties a field. PHP's `title()`, `body()` and `image()` take `null` for that; the setters here
    /// take a value.
    #[must_use]
    pub fn clear(mut self, field: NotificationField) -> Self {
        match field {
            NotificationField::Title => self.title = None,
            NotificationField::Body => self.body = None,
            NotificationField::Image => self.image = None,
        }
        self
    }

    /// The notification as FCM takes it: `title`, `body` and `image`, in that order, without the ones that are
    /// `null`, empty or `"0"`. PHP: `Notification::toArray()`.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut value = Map::new();
        value.insert("title".into(), option(&self.title));
        value.insert("body".into(), option(&self.body));
        value.insert("image".into(), option(&self.image));
        value.retain(|_, field| !is_falsy(field));

        Value::Object(value)
    }
}

fn option(text: &Option<String>) -> Value {
    text.as_ref()
        .map_or(Value::Null, |text| Value::String(text.clone()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::Notification;

    #[test]
    fn the_order_is_title_body_image_and_falsy_fields_are_left_out() {
        let notification = Notification::new().image("image").title("0").body("body");
        assert_eq!(notification.to_value(), json!({"body": "body", "image": "image"}));
        assert_eq!(Notification::new().to_value(), json!({}));
    }

    #[test]
    fn a_field_is_emptied_as_a_null_argument_is_in_php() {
        let notification = Notification::new()
            .title("title")
            .body("body")
            .image("image")
            .clear(super::NotificationField::Title);

        assert_eq!(notification.to_value(), json!({"body": "body", "image": "image"}));
        assert_eq!(
            notification
                .clear(super::NotificationField::Body)
                .clear(super::NotificationField::Image)
                .to_value(),
            json!({})
        );
    }

    #[test]
    fn a_stored_notification_reads_back() {
        let notification = Notification::new().title("title");
        let stored = serde_json::to_string(&notification).expect("a notification serialises");
        assert_eq!(
            serde_json::from_str::<Notification>(&stored).expect("it reads back"),
            notification
        );
    }
}
