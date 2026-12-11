//! What PHP's arrays mean in JSON.

use serde_json::{Map, Value};

/// Whether `array_filter()` drops a value: `null`, `false`, `0`, `0.0`, `''`, `'0'` and an empty array. PHP has
/// one type for lists and for maps, so an empty object counts as an empty array.
pub(crate) fn is_falsy(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => true,
        Value::Bool(true) => false,
        Value::Number(number) => {
            number.as_i64() == Some(0) || number.as_u64() == Some(0) || number.as_f64() == Some(0.0)
        }
        Value::String(text) => text.is_empty() || text == "0",
        Value::Array(items) => items.is_empty(),
        Value::Object(map) => map.is_empty(),
    }
}

/// The value as the map PHP works with. A list is a map whose keys are the indexes, as PHP gives them.
pub(crate) fn as_map(value: &Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map.clone(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item.clone()))
            .collect(),
        _ => Map::new(),
    }
}

/// The value as PHP's `json_encode` writes the map: a list when the keys are `0` to `n - 1` in order, an
/// object otherwise, and `[]` when there is nothing left.
pub(crate) fn php_encode(map: Map<String, Value>) -> Value {
    if map
        .iter()
        .enumerate()
        .all(|(index, (key, _))| key == &index.to_string())
    {
        Value::Array(map.into_values().collect())
    } else {
        Value::Object(map)
    }
}

/// Whether `ApnsConfig::toArray()` drops the value: `null` or an empty array.
pub(crate) fn is_empty_array(value: &Value) -> bool {
    value.is_null()
        || matches!(value, Value::Array(items) if items.is_empty())
        || matches!(value, Value::Object(map) if map.is_empty())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn falsy_is_what_array_filter_drops() {
        for falsy in [
            json!(null),
            json!(false),
            json!(0),
            json!(0.0),
            json!(-0.0),
            json!(""),
            json!("0"),
            json!([]),
            json!({}),
        ] {
            assert!(super::is_falsy(&falsy), "{falsy}");
        }
        for truthy in [
            json!(true),
            json!(1),
            json!(-1),
            json!(0.5),
            json!("0.0"),
            json!(" "),
            json!([0]),
            json!({"a": false}),
        ] {
            assert!(!super::is_falsy(&truthy), "{truthy}");
        }
    }

    #[test]
    fn a_map_with_index_keys_is_a_list() {
        let list = super::as_map(&json!(["a", "b"]));
        assert_eq!(super::php_encode(list), json!(["a", "b"]));
        assert_eq!(super::php_encode(super::as_map(&json!({}))), json!([]));
        assert_eq!(
            super::php_encode(super::as_map(&json!({"1": "b", "a": 1}))),
            json!({"1": "b", "a": 1})
        );
    }
}
