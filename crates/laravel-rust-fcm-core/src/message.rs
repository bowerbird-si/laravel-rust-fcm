//! The message builder.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::Error;
use crate::json::is_falsy;
use crate::notification::Notification;

/// A message to one target: a device `token`, a `topic` or a `condition`, with a notification, data and the
/// options of each platform. PHP: `NotificationChannels\Fcm\FcmMessage`.
///
/// Each method takes the message and returns it, as the fluent calls in PHP do:
///
/// ```
/// use laravel_rust_fcm_core::{FcmMessage, Notification};
/// use serde_json::json;
///
/// let message = FcmMessage::new()
///     .name("account-activated")
///     .token("a-device-token")
///     .notification(Notification::new().title("Account Activated"))
///     .data([("data1", "value")])
///     .custom(json!({ "android": { "fcm_options": { "analytics_label": "analytics" } } }));
/// ```
///
/// # What is left out
///
/// [`to_value`](Self::to_value) keeps PHP's [`toArray()`](Self::to_value): it writes `name`, `data`, `token`,
/// `topic`, `condition` and `notification` in that order, then the custom options, and it leaves out a value
/// that PHP's `array_filter` drops: `null`, `false`, `0`, an empty string and the string `"0"`. A custom option
/// written under one of the six names replaces that field.
///
/// Serialising a message with `serde` writes its fields as they stand, which is how a queued job stores it.
/// [`to_json`](Self::to_json) writes what FCM receives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FcmMessage {
    name: Option<String>,
    token: Option<String>,
    topic: Option<String>,
    condition: Option<String>,
    data: Map<String, Value>,
    custom: Value,
    notification: Option<Notification>,
    client: Option<String>,
}

impl Default for FcmMessage {
    fn default() -> Self {
        Self {
            name: None,
            token: None,
            topic: None,
            condition: None,
            data: Map::new(),
            custom: Value::Object(Map::new()),
            notification: None,
            client: None,
        }
    }
}

/// A field of a message, for [`FcmMessage::clear`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MessageField {
    /// `name`.
    Name,
    /// `token`.
    Token,
    /// `topic`.
    Topic,
    /// `condition`.
    Condition,
    /// The data. PHP's `data(null)` throws, in `data()` itself: this one is the port's own.
    Data,
    /// `notification`. PHP's `notification()` takes no `null`: this one is the port's own.
    Notification,
    /// The Android options, `android`.
    Android,
    /// The Apple options, `apns`.
    Ios,
    /// The web push options, `webpush`.
    Webpush,
}

impl FcmMessage {
    /// A message with nothing set. PHP: `FcmMessage::create()`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the message's name. PHP: `FcmMessage::name()`. FCM documents `name` as a field of its reply
    /// and ignores one it is sent; the label analytics groups by is `fcm_options.analytics_label`.
    /// [`clear`](Self::clear) empties it again.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the device token the message goes to. PHP: `FcmMessage::token()`.
    #[must_use]
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Sets the topic the message goes to. PHP: `FcmMessage::topic()`.
    #[must_use]
    pub fn topic(mut self, topic: impl Into<String>) -> Self {
        self.topic = Some(topic.into());
        self
    }

    /// Sets the condition the message goes to, such as `"'news' in topics && 'sports' in topics"`. PHP:
    /// `FcmMessage::condition()`.
    #[must_use]
    pub fn condition(mut self, condition: impl Into<String>) -> Self {
        self.condition = Some(condition.into());
        self
    }

    /// Replaces the data, the key-value pairs the app reads. A later pair with the same key replaces the
    /// earlier one and keeps its place. PHP: `FcmMessage::data()`, which throws on a value that is not a
    /// string; here a value can only be a string.
    #[must_use]
    pub fn data<K, V>(mut self, data: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<String>,
    {
        self.data = data
            .into_iter()
            .map(|(key, value)| (key.into(), Value::String(value.into())))
            .collect();
        self
    }

    /// Replaces every custom option with this JSON object, such as `serde_json::json!({ "fcm_options":
    /// { "analytics_label": "analytics" } })`. A value that is not an object is refused when the message is
    /// written, with [`Error::NotAnObject`]. PHP: `FcmMessage::custom()`.
    #[must_use]
    pub fn custom(mut self, custom: impl Into<Value>) -> Self {
        self.custom = custom.into();
        self
    }

    /// Replaces the Android options under `android`. PHP: `FcmMessage::android()`.
    #[must_use]
    pub fn android(self, options: impl Into<Value>) -> Self {
        self.option("android", options.into())
    }

    /// Replaces the Apple options under `apns`. PHP: `FcmMessage::ios()`.
    #[must_use]
    pub fn ios(self, options: impl Into<Value>) -> Self {
        self.option("apns", options.into())
    }

    /// Replaces the web push options under `webpush`. PHP has no method for it: `custom()` with a `webpush`
    /// key.
    #[must_use]
    pub fn webpush(self, options: impl Into<Value>) -> Self {
        self.option("webpush", options.into())
    }

    /// Sets the notification FCM shows on the device. PHP: `FcmMessage::notification()`.
    #[must_use]
    pub fn notification(mut self, notification: Notification) -> Self {
        self.notification = Some(notification);
        self
    }

    /// Names the sender that sends this message in place of the application's default one. PHP:
    /// `FcmMessage::usingClient()`, which holds the client itself; a message is stored to be sent later, so
    /// it holds the sender's name. `laravel-rust-fcm` has the senders.
    #[must_use]
    pub fn using_client(mut self, client: impl Into<String>) -> Self {
        self.client = Some(client.into());
        self
    }

    /// Empties a field. PHP's `name()`, `token()`, `topic()`, `condition()`, `android()` and `ios()`
    /// take `null` for that; the setters here take a value. The other fields are the port's own way of
    /// emptying them: PHP's `notification()` and `data()` refuse `null` when they are called, and
    /// `custom(null)` when the message is written. The last two are emptied with `[]` in PHP.
    #[must_use]
    pub fn clear(mut self, field: MessageField) -> Self {
        match field {
            MessageField::Name => self.name = None,
            MessageField::Token => self.token = None,
            MessageField::Topic => self.topic = None,
            MessageField::Condition => self.condition = None,
            MessageField::Data => self.data = Map::new(),
            MessageField::Notification => self.notification = None,
            MessageField::Android => self = self.option("android", Value::Null),
            MessageField::Ios => self = self.option("apns", Value::Null),
            MessageField::Webpush => self = self.option("webpush", Value::Null),
        }
        self
    }

    /// The topic set with [`topic`](Self::topic), when there is one.
    #[must_use]
    pub fn topic_name(&self) -> Option<&str> {
        self.topic.as_deref()
    }

    /// The name set with [`using_client`](Self::using_client), when there is one.
    #[must_use]
    pub fn client_name(&self) -> Option<&str> {
        self.client.as_deref()
    }

    /// The message as PHP's `FcmMessage::toArray()` writes it, an object whose keys are in PHP's order.
    ///
    /// # Errors
    ///
    /// [`Error::NotAnObject`] when `custom()` was given a value that is not a JSON object. What
    /// `android()`, `ios()` and `webpush()` were given is written as it stands, as PHP's `custom()` writes
    /// it: the two APNs fields are then added as the PHP pipeline adds them.
    pub fn to_value(&self) -> Result<Value, Error> {
        let empty = Map::new();
        // PHP has one type for lists and for maps, so an empty list is the empty array `custom()` starts with.
        let custom = match &self.custom {
            Value::Object(custom) => custom,
            Value::Array(options) if options.is_empty() => &empty,
            _ => return Err(Error::NotAnObject("custom")),
        };
        let mut value = Map::new();
        value.insert("name".into(), optional(&self.name));
        value.insert("data".into(), Value::Object(self.data.clone()));
        value.insert("token".into(), optional(&self.token));
        value.insert("topic".into(), optional(&self.topic));
        value.insert("condition".into(), optional(&self.condition));
        value.insert(
            "notification".into(),
            self.notification
                .as_ref()
                .map_or(Value::Null, Notification::to_value),
        );
        for (key, option) in custom {
            value.insert(key.clone(), option.clone());
        }
        value.retain(|_, field| !is_falsy(field));

        Ok(Value::Object(value))
    }

    /// [`to_value`](Self::to_value) as JSON, which is what `json_encode()` writes for the message in PHP:
    /// `FcmMessage::jsonSerialize()`.
    ///
    /// # Errors
    ///
    /// What [`to_value`](Self::to_value) returns, and a message whose JSON cannot be written.
    pub fn to_json(&self) -> Result<String, Error> {
        serde_json::to_string(&self.to_value()?).map_err(|_| Error::NotWritable)
    }

    fn option(mut self, name: &str, options: Value) -> Self {
        if matches!(&self.custom, Value::Array(options) if options.is_empty()) {
            self.custom = Value::Object(Map::new());
        }
        if let Value::Object(custom) = &mut self.custom {
            custom.insert(name.into(), options);
        }
        self
    }
}

fn optional(text: &Option<String>) -> Value {
    text.as_ref()
        .map_or(Value::Null, |text| Value::String(text.clone()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{FcmMessage, MessageField};
    use crate::Error;

    #[test]
    fn the_order_is_phps_and_falsy_fields_are_left_out() {
        let message = FcmMessage::new()
            .condition("condition")
            .topic("0")
            .token("token")
            .name("")
            .data([("a", "b")])
            .android(json!({ "priority": "high" }));

        assert_eq!(
            message.to_value().expect("a valid message"),
            json!({"data": {"a": "b"}, "token": "token", "condition": "condition", "android": {"priority": "high"}})
        );
    }

    #[test]
    fn a_custom_option_replaces_the_field_of_the_same_name_in_place() {
        let message = FcmMessage::new()
            .token("first")
            .notification(crate::Notification::new().title("title"))
            .custom(json!({ "token": "second", "apns": {} }));

        assert_eq!(
            message.to_value().expect("a valid message"),
            json!({"token": "second", "notification": {"title": "title"}})
        );
    }

    #[test]
    fn a_custom_value_that_is_not_an_object_is_refused_when_the_message_is_written() {
        assert_eq!(
            FcmMessage::new().custom(json!(null)).to_value(),
            Err(Error::NotAnObject("custom"))
        );
        assert_eq!(
            FcmMessage::new()
                .custom(json!("high"))
                .android(json!({}))
                .to_value(),
            Err(Error::NotAnObject("custom"))
        );
        // An option of another shape is PHP's to send as it stands: FCM refuses it there.
        assert_eq!(
            FcmMessage::new().android(json!("high")).to_value(),
            Ok(json!({ "android": "high" }))
        );
        // `null` and an empty list are left out, as PHP's `array_filter` does.
        assert_eq!(
            FcmMessage::new().android(json!(null)).ios(json!([])).to_value(),
            Ok(json!({}))
        );
    }

    #[test]
    fn a_typed_option_goes_through_to_value() {
        #[derive(serde::Serialize)]
        struct AndroidPriority {
            priority: &'static str,
        }

        let message = FcmMessage::new()
            .token("a-device-token")
            .android(serde_json::to_value(AndroidPriority { priority: "high" }).expect("a value"));

        assert_eq!(
            message.to_value().expect("a valid message"),
            json!({"token": "a-device-token", "android": {"priority": "high"}})
        );
    }

    #[test]
    fn a_stored_message_reads_back() {
        let message = FcmMessage::new()
            .token("token")
            .using_client("europe")
            .ios(json!({ "a": 1 }));
        let stored = serde_json::to_string(&message).expect("a message serialises");
        assert_eq!(
            serde_json::from_str::<FcmMessage>(&stored).expect("it reads back"),
            message
        );
    }

    #[test]
    fn a_field_is_emptied_as_a_null_argument_is_in_php() {
        let message = FcmMessage::new()
            .name("name")
            .token("token")
            .topic("topic")
            .condition("condition")
            .data([("a", "b")])
            .notification(crate::Notification::new().title("title"))
            .android(json!({ "priority": "high" }))
            .ios(json!({ "a": 1 }))
            .webpush(json!({ "b": 2 }));

        let message = message
            .clear(MessageField::Name)
            .clear(MessageField::Topic)
            .clear(MessageField::Condition)
            .clear(MessageField::Data)
            .clear(MessageField::Android);
        assert_eq!(
            message.to_value(),
            Ok(json!({
                "token": "token",
                "notification": {"title": "title"},
                "apns": {"a": 1},
                "webpush": {"b": 2},
            }))
        );

        // An option set before is emptied too.
        let message = message.clear(MessageField::Ios).clear(MessageField::Webpush);
        assert_eq!(
            message.to_value(),
            Ok(json!({"token": "token", "notification": {"title": "title"}}))
        );
        let message = message
            .clear(MessageField::Notification)
            .clear(MessageField::Token);
        assert_eq!(message.to_value(), Ok(json!({})));
    }
}
