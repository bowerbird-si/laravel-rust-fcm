//! The two changes the PHP pipeline makes to a message before FCM sees it.
//!
//! PHP: `Kreait\Firebase\Messaging\Processor\SetApnsPushTypeIfNeeded` and `SetApnsContentAvailableIfNeeded`,
//! with the `ApnsConfig` and `MessageData` they read the message through.

use serde_json::{Map, Value};

use crate::Error;
use crate::json::{as_map, is_empty_array, php_encode};

/// Gives a message that shows something the APNs header `apns-push-type: alert`, and a message that only
/// carries data the header `apns-push-type: background`, when the message has no such header yet. A message
/// with neither a notification nor data is left alone. PHP: `SetApnsPushTypeIfNeeded`.
pub(crate) fn set_push_type(payload: &mut Map<String, Value>) -> Result<(), Error> {
    let shows = notification_is_map(payload);
    let has_message_data = !crate::data::validate(payload)?.is_empty();
    let mut apns = Apns::read(payload)?;
    let is_alert = shows || apns.is_alert();
    let has_data = has_message_data || apns.has_data();

    if !is_alert && !has_data {
        return Ok(());
    }
    if apns.headers.contains_key("apns-push-type") {
        return Ok(());
    }
    if is_alert {
        apns.headers
            .insert("apns-push-type".into(), Value::String("alert".into()));
    } else if has_data {
        apns.headers
            .insert("apns-push-type".into(), Value::String("background".into()));
    } else {
        return Ok(());
    }
    payload.insert("apns".into(), apns.to_value());

    Ok(())
}

/// Gives a message that only carries data the APNs field `aps.content-available: 1`, which makes iOS
/// deliver it silently. A message that shows something is left alone. PHP:
/// `SetApnsContentAvailableIfNeeded`.
pub(crate) fn set_content_available(payload: &mut Map<String, Value>) -> Result<(), Error> {
    let mut apns = Apns::read(payload)?;
    if notification_is_map(payload) || apns.is_alert() {
        return Ok(());
    }
    let has_data = !crate::data::validate(payload)?.is_empty() || apns.has_data();
    if !has_data {
        return Ok(());
    }

    let mut aps = match apns.payload.get("aps") {
        None | Some(Value::Null) => Map::new(),
        Some(value @ (Value::Object(_) | Value::Array(_))) => as_map(value),
        Some(_) => return Err(Error::NotAnObject("apns.payload.aps")),
    };
    aps.insert("content-available".into(), Value::from(1));
    apns.payload.insert("aps".into(), Value::Object(aps));
    payload.insert("apns".into(), apns.to_value());

    Ok(())
}

/// Whether the message has a `notification` that is a map.
fn notification_is_map(payload: &Map<String, Value>) -> bool {
    payload
        .get("notification")
        .is_some_and(|value| matches!(value, Value::Object(_)))
}

/// The `apns` options of a message, as PHP's `ApnsConfig` reads them. PHP: `ApnsConfig::fromArray()`.
struct Apns {
    headers: Map<String, Value>,
    payload: Map<String, Value>,
    fcm_options: Map<String, Value>,
    live_activity_token: Option<Value>,
}

impl Apns {
    fn read(payload: &Map<String, Value>) -> Result<Self, Error> {
        let empty = || Self {
            headers: Map::new(),
            payload: Map::new(),
            fcm_options: Map::new(),
            live_activity_token: None,
        };
        match payload.get("apns") {
            Some(Value::Object(apns)) => Ok(Self {
                headers: section(apns, "headers", "apns.headers")?,
                payload: section(apns, "payload", "apns.payload")?,
                fcm_options: section(apns, "fcm_options", "apns.fcm_options")?,
                live_activity_token: apns
                    .get("live_activity_token")
                    .filter(|token| !token.is_null())
                    .cloned(),
            }),
            // Anything else, a list included, reads as the empty config in PHP: no key of it is a section.
            _ => Ok(empty()),
        }
    }

    /// PHP: `ApnsConfig::isAlert()`: `aps.alert`, `aps.badge` or `aps.sound` is set and not `null`.
    fn is_alert(&self) -> bool {
        self.payload.get("aps").is_some_and(|aps| {
            matches!(aps, Value::Object(aps) if ["alert", "badge", "sound"].iter().any(|field| {
                aps.get(*field).is_some_and(|value| !value.is_null())
            }))
        })
    }

    /// PHP: `ApnsConfig::data()`: the payload without `aps`, and whether anything is left.
    fn has_data(&self) -> bool {
        self.payload.keys().any(|key| key != "aps")
    }

    /// PHP: `ApnsConfig::toArray()`: `headers`, `payload`, `fcm_options` and `live_activity_token`, without
    /// a `null`, an empty array, or a section left empty.
    fn to_value(&self) -> Value {
        let section = |fields: &Map<String, Value>| {
            let kept: Map<String, Value> = fields
                .iter()
                .filter(|(_, value)| !is_empty_array(value))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            php_encode(kept)
        };
        let mut value = Map::new();
        value.insert("headers".into(), section(&self.headers));
        value.insert("payload".into(), section(&self.payload));
        value.insert("fcm_options".into(), section(&self.fcm_options));
        if let Some(token) = &self.live_activity_token {
            value.insert("live_activity_token".into(), token.clone());
        }
        value.retain(|_, field| !is_empty_array(field));

        Value::Object(value)
    }
}

/// A section of the `apns` options. PHP: `$data[$name] ?? []`, and a `TypeError` when it is not an array.
fn section(apns: &Map<String, Value>, name: &str, path: &'static str) -> Result<Map<String, Value>, Error> {
    match apns.get(name) {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(value @ (Value::Object(_) | Value::Array(_))) => Ok(as_map(value)),
        Some(_) => Err(Error::NotAnObject(path)),
    }
}
