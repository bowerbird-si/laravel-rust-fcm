//! The PHP fixtures, replayed against the port. Every case names its id when it fails.

// Test code: it may unwrap.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::collections::HashSet;

use laravel_rust_fcm_core::{
    Client, Error, FCM_SCOPE, FcmMessage, MulticastSendReport, SendErrorKind, SendReport, TargetKind,
};
use serde_json::{Map, Value, json};
use support::{
    Carrier, DIFFERENCES, ERRORS, MESSAGE, NOTIFICATION, Script, TOKEN, TOKEN_URL, WIRE, equivalent,
    error_summary, expected, group, message, own_headers, reply, taken, token_list, tokens,
};

const MANIFEST: &str = include_str!("../../../conformance/fixtures/manifest.json");

/// `message.json`: `FcmMessage::toArray()`, its key order and what it leaves out.
#[test]
fn messages_match_php() {
    let differences: Value = serde_json::from_str(DIFFERENCES).expect("the differences are JSON");
    let mut replayed = 0;
    for case in group(MESSAGE) {
        replayed += 1;
        let expected = expected(&case, &differences);
        let message = message(&case.input);
        match (message, expected.get("throws")) {
            // PHP throws before it has a message, on an input the port cannot hold.
            (None, Some(_)) => {}
            (None, None) => panic!("{}: PHP writes a message the port cannot build", case.id),
            (Some(message), Some(throws)) => {
                assert!(
                    message.to_json().is_err(),
                    "{}: PHP throws {} and the port wrote a message",
                    case.id,
                    throws["class"].as_str().unwrap_or_default()
                );
            }
            (Some(message), None) => {
                let written = message
                    .to_json()
                    .unwrap_or_else(|error| panic!("{}: {error}", case.id));
                assert_json(
                    &case.id,
                    "toArray()",
                    expected["to_array"].as_str().unwrap_or_default(),
                    &written,
                );
                // `jsonSerialize()` is the same array, so `json_encode()` wrote the same JSON.
                assert_eq!(
                    case.output["json_encode"].as_str().expect("json_encode"),
                    case.output["to_array"].as_str().expect("toArray")
                );
            }
        }
    }
    assert_eq!(replayed, 44);
}

/// `notification.json`: `Notification::toArray()`.
#[test]
fn notifications_match_php() {
    let mut replayed = 0;
    for case in group(NOTIFICATION) {
        replayed += 1;
        // PHP's `title()`, `body()` and `image()` take `null` to empty a field: each call is applied
        // as PHP applies it, with `clear` for a `null`.
        let mut notification = laravel_rust_fcm_core::Notification::new();
        for (name, value) in case.input["create"].as_object().into_iter().flatten() {
            notification = set_notification(notification, name, value);
        }
        for call in case.input["calls"].as_array().into_iter().flatten() {
            notification = set_notification(
                notification,
                call[0].as_str().expect("a call names a method"),
                &call[1],
            );
        }
        let written = notification.to_value().to_string();

        assert_json(
            &case.id,
            "toArray()",
            case.output["to_array"].as_str().unwrap_or_default(),
            &written,
        );
    }
    assert_eq!(replayed, 13);
}

/// One constructor argument or fluent call: the field is set to its text, or emptied.
fn set_notification(
    notification: laravel_rust_fcm_core::Notification,
    name: &str,
    value: &Value,
) -> laravel_rust_fcm_core::Notification {
    use laravel_rust_fcm_core::NotificationField;

    let field = match name {
        "title" => NotificationField::Title,
        "body" => NotificationField::Body,
        "image" => NotificationField::Image,
        other => panic!("a case names the notification argument {other:?}"),
    };
    let Some(text) = value.as_str() else {
        return notification.clear(field);
    };
    match name {
        "title" => notification.title(text),
        "body" => notification.body(text),
        // The name was checked above.
        _ => notification.image(text),
    }
}

/// `wire.json`: the request the PHP pipeline puts on the wire, per message shape and target.
#[tokio::test]
async fn the_wire_format_matches_php() {
    let differences: Value = serde_json::from_str(DIFFERENCES).expect("the differences are JSON");
    let mut replayed = 0;
    for case in group(WIRE) {
        replayed += 1;
        let expected = expected(&case, &differences);
        let script = Script::new(vec![taken()]);
        let client = script.client();
        let message = message(&case.input["message"]);
        let outcome = match case.input["op"].as_str().expect("an operation") {
            "send" => send(&client, message.as_ref()).await,
            "validate" => client.validate(message.as_ref().expect("a message")).await,
            "send_multicast" => match &message {
                Some(message) => client
                    .send_multicast(message, tokens(&case.input["tokens"]))
                    .await
                    .map(|report| summary(&report)),
                None => Ok(Value::Null),
            },
            other => panic!("{}: a case names the operation {other:?}", case.id),
        };

        if let Some(throws) = expected.get("throws") {
            match &outcome {
                Err(error) => assert!(
                    php_threw(throws, error),
                    "{}: PHP threw {} and the port failed another way: {error}",
                    case.id,
                    throws["class"].as_str().unwrap_or_default()
                ),
                Ok(_) if message.is_none() => {}
                Ok(_) => panic!("{}: PHP throws and the port sent the message", case.id),
            }
        } else {
            let outcome = outcome.unwrap_or_else(|error| panic!("{}: the port failed: {error}", case.id));
            // A send has FCM's reply, and a multicast its report.
            assert!(
                equivalent(&expected["result"], &outcome),
                "{}: FCM's reply",
                case.id
            );
        }
        assert_wire(&case.id, &expected, &script);
    }
    assert_eq!(replayed, 50);
}

async fn send(client: &Client<Carrier>, message: Option<&FcmMessage>) -> Result<Value, Error> {
    match message {
        Some(message) => client.send(message).await,
        None => Ok(Value::Null),
    }
}

/// Whether the port refused the message for the reason PHP threw.
fn php_threw(throws: &Value, error: &Error) -> bool {
    let class = throws["class"]
        .as_str()
        .unwrap_or_default()
        .rsplit('\\')
        .next()
        .unwrap_or_default();
    let message = throws["message"].as_str().unwrap_or_default();
    let reserved = " and can not be used as a key in FCM data payloads";

    match error {
        Error::MissingTarget => {
            class == "InvalidArgument" && message == "The given message is missing a target"
        }
        Error::NoRegistrationTokens => {
            class == "InvalidArgument" && message == "No registration tokens provided"
        }
        Error::ReservedDataKey { key } => {
            class == "InvalidArgumentException" && message == format!("'{key}' is a reserved word{reserved}")
        }
        Error::ReservedDataPrefix { prefix } => {
            class == "InvalidArgumentException"
                && message == format!("'{prefix}' is a reserved prefix{reserved}")
        }
        // The port names the field, where PHP's message is a `TypeError` on the value it was given.
        Error::NotAnObject(_) | Error::NotAStringMap(_) => class == "TypeError",
        _ => false,
    }
}

/// `errors.json`: what a reply from FCM becomes, one status and body at a time.
#[tokio::test]
async fn fcm_failures_match_php() {
    let differences: Value = serde_json::from_str(DIFFERENCES).expect("the differences are JSON");
    let mut replayed = 0;
    for case in group(ERRORS) {
        let operation = case.input["op"].as_str().expect("an operation");
        if !matches!(operation, "send" | "send_multicast") {
            continue;
        }
        replayed += 1;
        let expected = expected(&case, &differences);
        let scripted = match case.input["replies"].as_array() {
            Some(replies) => replies.iter().map(reply).collect(),
            None => vec![reply(&case.input["reply"])],
        };
        let script = Script::new(scripted);
        let client = script.client();
        let message = message(&case.input["message"]).expect("the case has a message");
        let outcome = match operation {
            "send" => client.send(&message).await,
            _ => client
                .send_multicast(&message, tokens(&case.input["tokens"]))
                .await
                .map(|report| json!({"report": summary(&report)})),
        };

        if let Some(throws) = expected.get("throws") {
            let error = outcome.expect_err(&format!("{}: PHP throws", case.id));
            if case.input["reply"].get("request_error").is_some() {
                // A request that broke off has no reply, as one that could not connect has none. The port
                // has one kind for both, where PHP has two classes.
                assert!(
                    matches!(&error, Error::Messaging(error) if error.kind() == SendErrorKind::ApiConnectionFailed
                        && error.message() == format!("Unable to connect to the API: {}", throws["message"].as_str().unwrap_or_default())),
                    "{}: {error}",
                    case.id
                );
            } else if throws["class"]
                .as_str()
                .unwrap_or_default()
                .starts_with("Kreait\\Firebase\\Exception\\Messaging\\")
            {
                let Error::Messaging(error) = &error else {
                    panic!(
                        "{}: PHP throws a messaging exception and the port failed with {error}",
                        case.id
                    )
                };
                assert!(
                    equivalent(throws, &error_summary(error)),
                    "{}: the port saw another failure\nPHP:  {throws}\nport: {}",
                    case.id,
                    error_summary(error)
                );
            } else {
                // A reply PHP cannot read is an exception that escapes its channel, and an error here.
                assert!(!matches!(error, Error::Messaging(_)), "{}: {error}", case.id);
            }
        } else {
            let outcome = outcome.unwrap_or_else(|error| panic!("{}: the port failed: {error}", case.id));
            assert!(
                equivalent(&expected["outcome"], &outcome),
                "{}: the port saw another outcome\nPHP:  {}\nport: {outcome}",
                case.id,
                expected["outcome"]
            );
        }
        let requests = script.fcm_requests().len();
        assert_eq!(requests, count(&expected["requests"]), "{}: requests", case.id);
        assert_eq!(
            script.token_requests(),
            count(&expected["token_requests"]),
            "{}: token requests",
            case.id
        );
    }
    assert_eq!(replayed, 32);
}

fn count(value: &Value) -> usize {
    usize::try_from(value.as_u64().expect("a count")).expect("a count")
}

/// `token.json`: the request `google/auth` makes for an access token, and the assertion it signs.
#[tokio::test]
async fn the_token_request_matches_google_auth() {
    for case in group(TOKEN) {
        let script = Script::new(Vec::new());
        if let Some(step) = case.input.get("reply") {
            *script.token.lock().expect("the record is not poisoned") = Some(reply(step));
        }
        let token = script.client().access_token().await;
        let requests = script.requests.lock().expect("the record is not poisoned");
        let request = &requests[0];

        match case.id.as_str() {
            "token:request" => {
                assert_eq!(token.expect("a token"), "synthetic-access-token");
                let (grant_type, assertion) = form(&request.body);
                assert_eq!(
                    grant_type,
                    case.output["request"]["grant_type"]
                        .as_str()
                        .expect("a grant type")
                );
                // The same key, the same moment, the same claims: RS256 is deterministic, so the assertion
                // is the one `google/auth` signed.
                assert_eq!(
                    assertion,
                    case.output["request"]["assertion"]
                        .as_str()
                        .expect("an assertion")
                );
            }
            "token:request-with-the-sdk-scopes" => {
                let (grant_type, assertion) = form(&request.body);
                assert_eq!(grant_type, "urn:ietf:params:oauth:grant-type:jwt-bearer");
                let sdk = jwt_claims(
                    case.output["request"]["assertion"]
                        .as_str()
                        .expect("an assertion"),
                );
                let port = jwt_claims(&assertion);
                let sdk_scopes = text(sdk.get("scope").expect("the SDK asks for scopes"));
                assert!(
                    sdk_scopes.split(' ').any(|scope| scope == FCM_SCOPE),
                    "{sdk_scopes}"
                );
                assert_eq!(
                    text(port.get("scope").expect("the port asks for a scope")),
                    FCM_SCOPE
                );
                let strip = |mut claims: Map<String, Value>| {
                    claims.remove("scope");
                    claims
                };
                assert_eq!(strip(sdk), strip(port), "the other claims are the SDK's");
            }
            "token:error-reply" => assert_eq!(
                token.err(),
                Some(Error::TokenRequest {
                    status: 400,
                    error: "invalid_grant".to_owned(),
                    description: " (Invalid JWT Signature.)".to_owned(),
                })
            ),
            "token:empty-reply" => assert!(
                matches!(token.err(), Some(Error::InvalidResponse("the token endpoint", _))),
                "an empty reply is not a token"
            ),
            other => panic!("a case has no check: {other}"),
        }
        assert_eq!(request.url, TOKEN_URL);
        assert_eq!(
            request.headers,
            [
                (
                    "content-type".to_owned(),
                    "application/x-www-form-urlencoded".to_owned()
                ),
                ("cache-control".to_owned(), "no-store".to_owned()),
            ]
        );
    }
}

fn text(value: &Value) -> String {
    value.as_str().expect("text").to_owned()
}

/// The values of the two fields of the form body: `grant_type` and `assertion`.
fn form(body: &[u8]) -> (String, String) {
    let body = std::str::from_utf8(body).expect("the form is UTF-8");
    let mut fields = body.split('&').map(|field| {
        let (_, value) = field.split_once('=').expect("a field");
        unescape(value)
    });
    let grant_type = fields.next().expect("grant_type");
    let assertion = fields.next().expect("assertion");
    assert!(fields.next().is_none(), "there is no third field");

    (grant_type, assertion)
}

/// `application/x-www-form-urlencoded`: a plus is a space, and `%XX` a byte.
fn unescape(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' => {
                let byte = u8::from_str_radix(&value[index + 1..index + 3], 16).expect("a percent escape");
                out.push(byte);
                index += 3;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }

    String::from_utf8(out).expect("a value")
}

/// The claims of a JWT, without its signature.
fn jwt_claims(jwt: &str) -> Map<String, Value> {
    let claims = jwt.split('.').nth(1).expect("a JWT");
    let decoded = base64_url_decode(claims);

    serde_json::from_slice(&decoded).expect("the claims are JSON")
}

fn base64_url_decode(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        let value = ALPHABET.iter().position(|item| *item == byte).expect("base64url") as u32;
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buffer >> bits) & 0xff).expect("a byte"));
        }
    }

    out
}

/// The report as the oracle summarises it: the counts, the first success, every failure with its index, and
/// its three lists of tokens.
fn summary(report: &MulticastSendReport) -> Value {
    let mut first_success = Value::Null;
    let mut failed = Vec::new();
    for (index, item) in report.items().iter().enumerate() {
        if item.is_failure() {
            failed.push(item_summary(index, item));
        } else if first_success.is_null() {
            first_success = item_summary(index, item);
        }
    }

    json!({
        "count": report.count(),
        "successes": report.successes().count(),
        "failures": report.failures().count(),
        "has_failures": report.has_failures(),
        "first_success": first_success,
        "failed": failed,
        "valid_tokens": token_list(&report.valid_tokens()),
        "unknown_tokens": token_list(&report.unknown_tokens()),
        "invalid_tokens": token_list(&report.invalid_tokens()),
    })
}

fn item_summary(index: usize, item: &SendReport) -> Value {
    json!({
        "index": index,
        "target": {"type": target_name(item.target().kind()), "value": item.target().value()},
        "success": item.is_success(),
        "result": item.result(),
        "error": item.error().map(error_summary),
        "target_was_invalid": item.target_was_invalid(),
        "message_was_invalid": item.message_was_invalid(),
        "sent_to_unknown_token": item.was_sent_to_unknown_token(),
    })
}

fn target_name(kind: TargetKind) -> &'static str {
    match kind {
        TargetKind::Token => "token",
        TargetKind::Topic => "topic",
        TargetKind::Condition => "condition",
        TargetKind::Unknown => "unknown",
        _ => "another kind",
    }
}

/// Whether the requests were the ones PHP made: the count, the URL, the package's own headers, and the body
/// read as JSON with its keys in order.
fn assert_wire(id: &str, expected: &Value, script: &Script) {
    let made = script.fcm_requests();
    let php = expected["requests"].as_array().expect("requests");
    assert_eq!(made.len(), php.len(), "{id}: requests");
    for (made, php) in made.iter().zip(php) {
        assert_eq!(made.url, php["url"].as_str().expect("a URL"), "{id}: the URL");
        // The length of a body the port writes differently is different too.
        let headers: Map<String, Value> = php["headers"]
            .as_object()
            .expect("headers")
            .iter()
            .filter(|(name, _)| name.as_str() != "content-length")
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        assert!(
            equivalent(&Value::Object(headers.clone()), &Value::Object(own_headers(made))),
            "{id}: the headers\nPHP:  {}\nport: {} ({:?})",
            Value::Object(headers.clone()),
            Value::Object(own_headers(made)),
            made.headers
        );
        assert_json(
            id,
            "body",
            php["body"].as_str().expect("a body"),
            &String::from_utf8_lossy(&made.body),
        );
    }
    assert_eq!(
        script.token_requests(),
        count(&expected["token_requests"]),
        "{id}: token requests"
    );
}

/// Two JSON texts say the same thing for the fixtures: the same keys in the same order and the same values,
/// with an empty list and an empty object standing for each other.
fn assert_json(id: &str, what: &str, php: &str, port: &str) {
    let read = |text: &str, whose: &str| {
        serde_json::from_str::<Value>(text)
            .unwrap_or_else(|error| panic!("{id}: {whose} {what} is JSON: {error}"))
    };
    let php = read(php, "PHP's");
    let port = read(port, "the port's");
    assert!(
        equivalent(&php, &port),
        "{id}: the {what} differ\nPHP:  {php}\nport: {port}"
    );
}

/// Every case of every group is here once, as many as the manifest counts, and the differences name cases
/// that exist.
#[test]
fn every_fixture_case_is_counted_once() {
    let manifest: Value = serde_json::from_str(MANIFEST).expect("the manifest is JSON");
    let groups = [
        ("message.json", MESSAGE),
        ("notification.json", NOTIFICATION),
        ("wire.json", WIRE),
        ("errors.json", ERRORS),
        ("token.json", TOKEN),
    ];
    let mut ids = HashSet::new();
    let mut total = 0;
    for (name, fixture) in groups {
        let cases = group(fixture);
        assert_eq!(cases.len(), count(&manifest["groups"][name]), "{name}");
        for case in &cases {
            assert!(ids.insert(case.id.clone()), "{} is in two cases", case.id);
        }
        total += cases.len();
    }
    // `channel.json` and `topic-channel.json` are replayed by `laravel-rust-fcm`.
    let channels = ["channel.json", "topic-channel.json"]
        .iter()
        .map(|name| count(&manifest["groups"][name]))
        .sum::<usize>();
    assert_eq!(total + channels, count(&manifest["cases"]));

    let differences: Value = serde_json::from_str(DIFFERENCES).expect("the differences are JSON");
    for (id, _) in differences["cases"].as_object().expect("cases") {
        assert!(
            ids.contains(id),
            "a difference names a case that does not exist: {id}"
        );
    }
}
