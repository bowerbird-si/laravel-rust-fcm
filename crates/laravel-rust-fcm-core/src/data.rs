//! The keys of a message's data.

use serde_json::{Map, Value};

use crate::Error;

/// The words FCM reserves as keys of `data`. PHP: `MessageData::$reservedWords`.
const RESERVED_WORDS: [&str; 2] = ["from", "message_type"];

/// The prefixes FCM reserves for keys of `data`. PHP: `MessageData::$reservedPrefixes`.
const RESERVED_PREFIXES: [&str; 2] = ["google", "gcm"];

/// The data of a message, checked as PHP's `MessageData::fromArray()` checks it: every value is a string,
/// and no key is a reserved word or starts with a reserved prefix, whatever its case. A JSON list is
/// refused: FCM takes a map, and PHP fails on the list with a `TypeError`.
///
/// Data that is not an object reads as no data, as it does in PHP.
pub(crate) fn validate(payload: &Map<String, Value>) -> Result<Map<String, Value>, Error> {
    let Some(value) = payload.get("data") else {
        return Ok(Map::new());
    };
    let Value::Object(data) = value else {
        return if matches!(value, Value::Array(_)) {
            Err(Error::NotAnObject("data"))
        } else {
            Ok(Map::new())
        };
    };
    for (key, item) in data {
        if !item.is_string() {
            return Err(Error::NotAStringMap("data"));
        }
        let lower = key.to_lowercase();
        if RESERVED_WORDS.contains(&lower.as_str()) {
            return Err(Error::ReservedDataKey { key: key.clone() });
        }
        if let Some(prefix) = RESERVED_PREFIXES
            .iter()
            .find(|prefix| lower.starts_with(**prefix))
        {
            return Err(Error::ReservedDataPrefix { prefix });
        }
    }

    Ok(data.clone())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn the_reserved_words_and_prefixes_are_refused_whatever_their_case() {
        let data =
            |value| super::validate(&serde_json::from_value(json!({ "data": value })).expect("an object"));

        assert_eq!(
            data(json!({ "From": "x" })),
            Err(crate::Error::ReservedDataKey { key: "From".into() })
        );
        assert_eq!(
            data(json!({ "gcm.x": "1" })),
            Err(crate::Error::ReservedDataPrefix { prefix: "gcm" })
        );
        assert_eq!(data(json!({ "a": 1 })), Err(crate::Error::NotAStringMap("data")));
        assert!(data(json!({ "xgoogle": "1", "from-here": "2", "notification": "3" })).is_ok());
        assert!(data(json!("plain")).expect("not data").is_empty());
        assert_eq!(data(json!(["a"])), Err(crate::Error::NotAnObject("data")));
    }
}
