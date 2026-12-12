//! What FCM answered for each target. PHP: `Kreait\Firebase\Messaging\SendReport` and
//! `MulticastSendReport`, and the `MessagingException` classes each failure holds.

use std::fmt;
use std::time::Duration;

use serde_json::Value;
use thiserror::Error;

/// What a message was sent to. PHP: `Kreait\Firebase\Messaging\MessageTarget`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TargetKind {
    /// A device token.
    Token,
    /// A topic.
    Topic,
    /// A condition.
    Condition,
    /// A message that names none of the three.
    Unknown,
}

/// Where a message went. PHP: `Kreait\Firebase\Messaging\MessageTarget`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MessageTarget {
    kind: TargetKind,
    value: String,
}

impl MessageTarget {
    /// A device token.
    #[must_use]
    pub fn token(value: impl Into<String>) -> Self {
        Self::new(TargetKind::Token, value)
    }

    /// A topic.
    #[must_use]
    pub fn topic(value: impl Into<String>) -> Self {
        Self::new(TargetKind::Topic, value)
    }

    /// A condition.
    #[must_use]
    pub fn condition(value: impl Into<String>) -> Self {
        Self::new(TargetKind::Condition, value)
    }

    /// A target of another kind.
    #[must_use]
    pub fn new(kind: TargetKind, value: impl Into<String>) -> Self {
        Self {
            kind,
            value: value.into(),
        }
    }

    /// Which of the three it is.
    #[must_use]
    pub fn kind(&self) -> TargetKind {
        self.kind
    }

    /// The token, the topic or the condition.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }
}

impl From<&str> for MessageTarget {
    fn from(value: &str) -> Self {
        Self::token(value)
    }
}

impl From<String> for MessageTarget {
    fn from(value: String) -> Self {
        Self::token(value)
    }
}

/// The kind of failure FCM reported. Each is the `Kreait\Firebase\Exception\Messaging` class of that name in
/// PHP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SendErrorKind {
    /// A message or a list of tokens the client refuses. PHP: `InvalidArgument`.
    InvalidArgument,
    /// FCM answered `400`. PHP: `InvalidMessage`.
    InvalidMessage,
    /// FCM answered `401`, or `403` for a reason other than a sender mismatch. PHP: `AuthenticationError`.
    AuthenticationError,
    /// FCM answered `403` and its message or details reported a sender mismatch. PHP: `SenderIdMismatch`.
    SenderIdMismatch,
    /// FCM answered `404`. It is a token FCM does not know when the reply says `UNREGISTERED`, and can
    /// be a gateway's answer too. PHP: `NotFound`.
    NotFound,
    /// FCM answered `429`. PHP: `QuotaExceeded`.
    QuotaExceeded,
    /// FCM answered `500`. PHP: `ServerError`.
    ServerError,
    /// FCM answered `502` or `503`. PHP: `ServerUnavailable`.
    ServerUnavailable,
    /// FCM answered with another status.
    MessagingError,
    /// The request never got a reply. PHP: `ApiConnectionFailed`.
    ApiConnectionFailed,
}

/// Why FCM did not take a message for one target. PHP: the `MessagingException` the `SendReport` holds.
#[derive(Clone, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct SendError {
    kind: SendErrorKind,
    message: String,
    errors: Value,
    retry_after: Option<Duration>,
    /// Read from FCM's reply as it arrived, before anything is left out of the diagnostic.
    unregistered: bool,
    /// Whether the message as it arrived calls the token invalid: the words are read then, and once.
    invalid_token: bool,
}

/// `Debug` writes the message as it is, not as a string literal: an escape could spell the token with
/// what follows it, and the message is what FCM said, which `Display` writes as it is too.
impl fmt::Debug for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendError")
            .field("kind", &self.kind)
            .field("message", &AsWritten(&self.message))
            .field("errors", &self.errors)
            .field("retry_after", &self.retry_after)
            .finish_non_exhaustive()
    }
}

/// A text for `Debug` as it is, without the escapes of a string literal.
struct AsWritten<'a>(&'a str);

impl fmt::Debug for AsWritten<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// How FCM types the detail of an error that names a reason.
const FCM_ERROR: &str = "type.googleapis.com/google.firebase.fcm.v1.FcmError";

impl SendError {
    /// A failure of this kind, with this message and nothing else. PHP: `new NotFound($message)`, and
    /// the other classes.
    #[must_use]
    pub fn new(kind: SendErrorKind, message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            kind,
            invalid_token: target_was_invalid(message.as_bytes()),
            message,
            errors: Value::Array(Vec::new()),
            retry_after: None,
            unregistered: false,
        }
    }

    /// Classifies a reply whose bytes cannot be included in the diagnostic as UTF-8.
    pub(crate) fn with_original_message(mut self, bytes: &[u8]) -> Self {
        self.invalid_token = target_was_invalid(bytes);
        self
    }

    /// The failure of a request that never got a reply. PHP: `ApiConnectionFailed`, with the transport's
    /// message.
    #[must_use]
    pub fn connection(message: impl Into<String>) -> Self {
        Self::new(SendErrorKind::ApiConnectionFailed, message)
    }

    /// Which failure it is.
    #[must_use]
    pub fn kind(&self) -> SendErrorKind {
        self.kind
    }

    /// What FCM said, or its whole reply when it said nothing it documents. PHP: `getMessage()`.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// FCM's reply as JSON, and an empty list when the reply was not JSON. PHP: `errors()`.
    ///
    /// A failure the client reports leaves the access token out of this, where FCM may have quoted
    /// it: a matching value is redacted, as is a matching member name. Unaffected values retain
    /// their JSON types, and members whose redacted names collide receive distinct names.
    #[must_use]
    pub fn errors(&self) -> &Value {
        &self.errors
    }

    /// How long FCM asked to wait before another attempt, from its `Retry-After` header. PHP:
    /// `QuotaExceeded::retryAfter()` and `ServerUnavailable::retryAfter()`, which give a moment instead.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        self.retry_after
    }

    /// Whether FCM called the token invalid, which it says in words. PHP:
    /// `SendReport::messageTargetWasInvalid()`, which matches `((not.+valid)|invalid).+token` on the message.
    ///
    /// PHP matches the message case-insensitively by bytes, even if the status or details indicate
    /// another kind of failure. For example, “invalid invoice for this token” matches. The package
    /// computes the result when it builds the failure, before redaction. Use
    /// [`Self::is_unregistered_token`] to check for a typed unregistration reason.
    #[must_use]
    pub fn is_invalid_token(&self) -> bool {
        self.invalid_token
    }

    /// Whether FCM refused the message itself, whatever the target. PHP: `SendReport::messageWasInvalid()`.
    #[must_use]
    pub fn is_invalid_message(&self) -> bool {
        self.kind == SendErrorKind::InvalidMessage
    }

    /// Whether the token is not one to send to again, by PHP's rule: FCM answered `404`, or `403` for a
    /// sender mismatch. PHP: `SendReport::messageWasSentToUnknownToken()`.
    ///
    /// Any `404` counts, and a gateway or a wrong project answers `404` for every token at once. A
    /// listener that drops tokens goes by [`is_unregistered_token`](Self::is_unregistered_token).
    #[must_use]
    pub fn is_unknown_token(&self) -> bool {
        matches!(
            self.kind,
            SendErrorKind::NotFound | SendErrorKind::SenderIdMismatch
        )
    }

    /// Whether FCM said the device token is not registered any more, so that it is one to drop: `404`,
    /// with the reason `UNREGISTERED` in a detail FCM types as its error. The reason is read there,
    /// as the reply arrived, and never in the words of the message.
    ///
    /// A sender mismatch reports only what the response said, either in its message or in an
    /// error detail of any type.
    #[must_use]
    pub fn is_unregistered_token(&self) -> bool {
        self.unregistered
    }

    /// The same failure with every secret taken out of the message and of the reply: both quote FCM,
    /// and FCM may have quoted the token back. What is left out is each secret as it was given, in one
    /// piece. A message that is JSON is read as the text it is, so that only what holds a secret
    /// changes; another has it replaced where it stands.
    pub(crate) fn without(&mut self, secrets: &[&str]) {
        // The longest first: when one is part of another, the longer is whole when it is taken out.
        let mut secrets: Vec<&str> = secrets
            .iter()
            .copied()
            .filter(|secret| !secret.is_empty())
            .collect();
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        if secrets.is_empty() {
            return;
        }
        // The message can be FCM's reply quoted whole, when the reply is JSON and says no message.
        // Every secret is read in one pass over the text: a string as it was written and as it decodes,
        // a number as it was written. Parsing the whole and writing it back would drop a member named
        // twice, change the spacing and write a number its own way, and write back in a number what a
        // pass before had taken out for another secret.
        if let Some(quiet) = quiet_text(&self.message, &secrets) {
            self.message = quiet;
        } else {
            self.message = redact_malformed_text(&self.message, &secrets);
        }
        redact(&mut self.errors, &secrets);
    }

    /// The same failure with FCM's reply as [`errors`](Self::errors) gives it.
    #[must_use]
    pub fn with_errors(mut self, errors: Value) -> Self {
        self.unregistered = self.kind == SendErrorKind::NotFound && has_reason(&errors, "UNREGISTERED");
        self.errors = errors;
        self
    }

    /// The same failure, asking to wait this long before another attempt.
    #[must_use]
    pub fn with_retry_after(mut self, retry_after: Option<Duration>) -> Self {
        self.retry_after = retry_after;
        self
    }
}

/// Whether a detail of the error in FCM's reply holds one: the details are a list, as FCM writes them,
/// or an object of details, as PHP reads either.
fn any_detail(errors: &Value, holds: impl Fn(&Value) -> bool) -> bool {
    match errors.pointer("/error/details") {
        Some(Value::Array(details)) => details.iter().any(&holds),
        Some(Value::Object(details)) => details.values().any(holds),
        _ => false,
    }
}

/// Whether FCM's reply names this reason in a detail of its error, whatever its type. PHP:
/// `MessagingApiExceptionConverter::isSenderIdMismatch()`, which reads the code from any detail.
pub(crate) fn names_reason(errors: &Value, reason: &str) -> bool {
    any_detail(errors, |detail| {
        detail.get("errorCode").and_then(Value::as_str) == Some(reason)
    })
}

/// Whether FCM's reply names this reason in a detail of its error that FCM types as its error. A
/// detail of another service does not count, and the words of the message are not read.
pub(crate) fn has_reason(errors: &Value, reason: &str) -> bool {
    any_detail(errors, |detail| {
        detail.get("@type").and_then(Value::as_str) == Some(FCM_ERROR)
            && detail.get("errorCode").and_then(Value::as_str) == Some(reason)
    })
}

const REDACTED: &str = "[not shown]";

fn marker(secrets: &[&str]) -> &'static str {
    if secrets
        .iter()
        .any(|secret| !secret.is_empty() && REDACTED.contains(secret))
    {
        ""
    } else {
        REDACTED
    }
}

/// Redact plain text, checking that the replacements do not create a match across their boundaries.
pub(crate) fn redact_text(text: &str, secrets: &[&str]) -> String {
    let replacement = marker(secrets);
    let mut quiet = text.to_owned();
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        quiet = quiet.replace(secret, replacement);
    }
    if secrets
        .iter()
        .any(|secret| !secret.is_empty() && quiet.contains(secret))
    {
        return replacement.to_owned();
    }
    quiet
}

fn hush(text: &str, secrets: &[&str]) -> String {
    let quiet = redact_text(text, secrets);
    if secrets.iter().any(|secret| spells(&quiet, secret)) {
        return marker(secrets).to_owned();
    }
    quiet
}

/// Whether the text spells the secret as it is, or as a JSON string writes it.
fn spells(text: &str, secret: &str) -> bool {
    text.contains(secret)
        || ((text.contains(['"', '\\']) || text.chars().any(char::is_control))
            && Value::String(text.to_owned()).to_string().contains(secret))
}

/// Preserve members with safe names, then assign unique bounded-length names to redacted members.
/// Use characters absent from all secrets so no suffix can reintroduce a match.
fn redact_object(fields: &mut serde_json::Map<String, Value>, secrets: &[&str]) {
    let mut renamed = Vec::new();
    for (name, mut value) in std::mem::take(fields) {
        redact(&mut value, secrets);
        if secrets.iter().any(|secret| spells(&name, secret)) {
            renamed.push((hush(&name, secrets), value));
        } else {
            fields.insert(name, value);
        }
    }
    let mut alphabet = None;
    let mut counter: usize = 0;
    for (name, value) in renamed {
        if !fields.contains_key(&name) {
            fields.insert(name, value);
            continue;
        }
        let Some((sep, zero, one)) = *alphabet.get_or_insert_with(|| {
            let mut chars = ('~'..='~')
                .chain('0'..='9')
                .chain('a'..='z')
                .chain('\u{00a1}'..=char::MAX)
                .filter(|character| {
                    !character.is_control() && !secrets.iter().any(|s| s.contains(*character))
                });
            Some((chars.next()?, chars.next()?, chars.next()?))
        }) else {
            // Fewer than three non-control Unicode characters remain outside the supplied secrets.
            continue;
        };
        let mut candidate = String::new();
        loop {
            counter += 1;
            candidate.clear();
            candidate.push_str(&name);
            candidate.push(sep);
            encode_collision_tag(counter, zero, one, &mut candidate);
            if !fields.contains_key(&candidate) {
                break;
            }
        }
        fields.insert(candidate, value);
    }
}

fn encode_collision_tag(n: usize, zero: char, one: char, out: &mut String) {
    let bits = usize::BITS - n.leading_zeros();
    for shift in (0..bits).rev() {
        out.push(if (n >> shift) & 1 == 0 { zero } else { one });
    }
}

/// Match scalar spellings in the structured diagnostic as it will actually be serialized.
fn redact(value: &mut Value, secrets: &[&str]) {
    match value {
        Value::String(text) => *text = hush(text, secrets),
        Value::Array(items) => items.iter_mut().for_each(|item| redact(item, secrets)),
        Value::Object(fields) => redact_object(fields, secrets),
        Value::Number(_) | Value::Bool(_) | Value::Null => {
            if quotes_token(value, secrets) {
                *value = Value::String(marker(secrets).to_owned());
            }
        }
    }
}

/// Whether a value spells any of the secrets: in a string as it is or as it is written back, in a
/// number, in a boolean or a null, or in the name of a member. What is looked for is each secret as it
/// was given, in one piece.
///
/// A caller that carries its own requests asks this of what it read with `read_reply`, for a send FCM
/// took: a reply that quotes the token is not FCM's, and the client gives none of it back.
#[must_use]
pub fn quotes_token(value: &Value, secrets: &[&str]) -> bool {
    let held = |text: &str| {
        secrets
            .iter()
            .any(|secret| !secret.is_empty() && spells(text, secret))
    };
    match value {
        Value::String(text) => held(text),
        Value::Number(number) => held(&number.to_string()),
        Value::Bool(flag) => held(if *flag { "true" } else { "false" }),
        Value::Null => held("null"),
        Value::Array(items) => items.iter().any(|item| quotes_token(item, secrets)),
        Value::Object(fields) => fields
            .iter()
            .any(|(name, field)| held(name) || quotes_token(field, secrets)),
    }
}

/// Fallback redaction for non-JSON or malformed JSON text. Scans the text once in linear time
/// without relying on quote pairing, checking both the raw text and JSON-unescaped text so
/// escaped tokens in malformed or truncated JSON replies are redacted and unclosed quotes
/// cannot trigger quadratic rescanning.
fn redact_malformed_text(text: &str, secrets: &[&str]) -> String {
    let replacement = marker(secrets);
    let mut max_end = vec![0usize; text.len()];
    let mut matched = false;
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        for (start, _) in text.match_indices(secret) {
            let end = start + secret.len();
            max_end[start] = max_end[start].max(end);
            matched = true;
        }
    }
    if text.contains('\\') {
        let (decoded, raw_starts, raw_ends) = unescape_json_linear(text);
        for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
            for (start, _) in decoded.match_indices(secret) {
                let end = start + secret.len();
                let raw_start = raw_starts[start];
                let raw_end = raw_ends[end - 1];
                max_end[raw_start] = max_end[raw_start].max(raw_end);
                matched = true;
            }
        }
    }
    if !matched {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut at = 0;
    while at < text.len() {
        let mut end = max_end[at];
        if end == 0 {
            at += 1;
            continue;
        }
        let mut scan = at + 1;
        while scan <= end && scan < text.len() {
            end = end.max(max_end[scan]);
            scan += 1;
        }
        out.push_str(&text[cursor..at]);
        out.push_str(replacement);
        cursor = end;
        at = end;
    }
    out.push_str(&text[cursor..]);
    if contains_any_secret(&out, secrets) {
        return replacement.to_owned();
    }
    out
}

fn contains_any_secret(text: &str, secrets: &[&str]) -> bool {
    if secrets
        .iter()
        .any(|secret| !secret.is_empty() && text.contains(secret))
    {
        return true;
    }
    if text.contains('\\') {
        let (decoded, _, _) = unescape_json_linear(text);
        return secrets
            .iter()
            .any(|secret| !secret.is_empty() && decoded.contains(secret));
    }
    false
}

/// Linearly decode JSON escape sequences in `text` without pairing quotes, tracking the raw
/// byte span `[raw_starts[i], raw_ends[i])` in `text` that produced each decoded byte `i`.
fn unescape_json_linear(text: &str) -> (String, Vec<usize>, Vec<usize>) {
    let bytes = text.as_bytes();
    let mut decoded = String::with_capacity(text.len());
    let mut raw_starts = Vec::with_capacity(text.len());
    let mut raw_ends = Vec::with_capacity(text.len());
    let mut push_mapped = |ch: char, start: usize, end: usize| {
        let mut buf = [0u8; 4];
        let encoded = ch.encode_utf8(&mut buf);
        decoded.push_str(encoded);
        for _ in 0..encoded.len() {
            raw_starts.push(start);
            raw_ends.push(end);
        }
    };

    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let escaped = match bytes[i + 1] {
                b'"' => Some(('"', 2)),
                b'\\' => Some(('\\', 2)),
                b'/' => Some(('/', 2)),
                b'b' => Some(('\u{0008}', 2)),
                b'f' => Some(('\u{000c}', 2)),
                b'n' => Some(('\n', 2)),
                b'r' => Some(('\r', 2)),
                b't' => Some(('\t', 2)),
                b'u' => decode_unicode_escape(bytes, i),
                _ => None,
            };
            if let Some((ch, consumed)) = escaped {
                push_mapped(ch, i, i + consumed);
                i += consumed;
                continue;
            }
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        let len = ch.len_utf8();
        push_mapped(ch, i, i + len);
        i += len;
    }

    (decoded, raw_starts, raw_ends)
}

fn decode_unicode_escape(bytes: &[u8], start: usize) -> Option<(char, usize)> {
    let unit = parse_hex4(bytes.get(start + 2..start + 6)?)?;
    if (0xD800..=0xDBFF).contains(&unit)
        && bytes.get(start + 6..start + 8) == Some(b"\\u")
        && let Some(low) = bytes.get(start + 8..start + 12).and_then(parse_hex4)
        && (0xDC00..=0xDFFF).contains(&low)
    {
        let code = 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
        return char::from_u32(code).map(|ch| (ch, 12));
    }
    char::from_u32(u32::from(unit)).map(|ch| (ch, 6))
}

fn parse_hex4(digits: &[u8]) -> Option<u16> {
    if digits.len() != 4 {
        return None;
    }
    let mut value: u16 = 0;
    for &byte in digits {
        let nibble = match byte {
            b'0'..=b'9' => u16::from(byte - b'0'),
            b'a'..=b'f' => u16::from(byte - b'a' + 10),
            b'A'..=b'F' => u16::from(byte - b'A' + 10),
            _ => return None,
        };
        value = (value << 4) | nibble;
    }
    Some(value)
}

/// A JSON text with every secret taken out, or `None` when the text is not JSON. A string is read as
/// it was written and as it decodes; a number, a boolean or a null as it was written, and one that
/// spells a secret becomes the string `[not shown]`. Everything else stays as it came.
fn quiet_text(text: &str, secrets: &[&str]) -> Option<String> {
    let bytes = text.as_bytes();
    let mut quiet = String::with_capacity(text.len());
    let replacement = Value::String(marker(secrets).to_owned()).to_string();
    let mute = |written: &str, quiet: &mut String| {
        if secrets.iter().any(|secret| written.contains(secret)) {
            quiet.push_str(&replacement);
        } else {
            quiet.push_str(written);
        }
    };
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                let end = string_end(bytes, at)?;
                quiet.push_str(&quiet_string(&text[at..=end], secrets)?);
                at = end + 1;
            }
            b'-' | b'0'..=b'9' => {
                let end = number_end(bytes, at);
                mute(&text[at..end], &mut quiet);
                at = end;
            }
            b't' | b'f' | b'n' => {
                let word = ["true", "false", "null"]
                    .into_iter()
                    .find(|word| text[at..].starts_with(word))?;
                mute(word, &mut quiet);
                at += word.len();
            }
            b'{' | b'}' | b'[' | b']' | b',' | b':' | b' ' | b'\t' | b'\n' | b'\r' => {
                quiet.push(bytes[at] as char);
                at += 1;
            }
            _ => return None,
        }
    }

    // The reading is of JSON's tokens and does not vouch for the structure: a token written across
    // two of them, `truetrue` for one that is so spelled, is left by it. Then the text is not one it
    // can answer for.
    (!secrets.iter().any(|secret| quiet.contains(secret))).then_some(quiet)
}

/// Where the string that starts at `at` ends: the index of its closing quote.
fn string_end(bytes: &[u8], at: usize) -> Option<usize> {
    let mut index = at + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => return Some(index),
            b'\\' => index += 2,
            _ => index += 1,
        }
    }

    None
}

/// Where the number that starts at `at` ends.
fn number_end(bytes: &[u8], at: usize) -> usize {
    let mut end = at;
    while end < bytes.len() && matches!(bytes[end], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
        end += 1;
    }

    end
}

/// A string of a JSON text, its quotes included, with every secret taken out; `None` when it is not
/// one. As it was written, the letter of an escape can start the token with what follows it: such a
/// string is `[not shown]` whole.
fn quiet_string(written: &str, secrets: &[&str]) -> Option<String> {
    if secrets
        .iter()
        .any(|secret| written[1..written.len() - 1].contains(secret))
    {
        return Some(Value::String(marker(secrets).to_owned()).to_string());
    }
    let Value::String(decoded) = serde_json::from_str(written).ok()? else {
        return None;
    };
    if !secrets.iter().any(|secret| decoded.contains(secret)) {
        return Some(written.to_owned());
    }
    Some(Value::String(hush(&decoded, secrets)).to_string())
}

/// PHP's `preg_match('/((not.+valid)|invalid).+token/i', $message)`. The expression has no `u` flag: it
/// reads bytes, `.` is one byte, inside a character too, and a new line ends what `.+` reaches. So:
/// `not`, then a byte, then `valid`, then a byte, then `token`; or `invalid`, then a byte, then `token`.
fn target_was_invalid(message: &[u8]) -> bool {
    fn before(line: &[u8], word: &[u8]) -> Option<usize> {
        line.windows(word.len())
            .position(|at| at.eq_ignore_ascii_case(word))
    }

    message.split(|&byte| byte == b'\n').any(|line| {
        let Some(token) = line.windows(5).rposition(|at| at.eq_ignore_ascii_case(b"token")) else {
            return false;
        };
        let prefix = &line[..token.saturating_sub(1)];
        before(prefix, b"invalid").is_some()
            || before(prefix, b"not")
                .and_then(|at| prefix.get(at + 4..))
                .is_some_and(|rest| before(rest, b"valid").is_some())
    })
}

/// What FCM answered for one target. PHP: `Kreait\Firebase\Messaging\SendReport`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendReport {
    target: MessageTarget,
    result: Option<Value>,
    error: Option<SendError>,
    /// FCM's reply quoted the access token, so none of it is the result.
    withheld: bool,
}

impl SendReport {
    /// A report for a message FCM took. PHP: `SendReport::success()`.
    #[must_use]
    pub fn success(target: impl Into<MessageTarget>, result: Value) -> Self {
        Self {
            target: target.into(),
            result: Some(result),
            error: None,
            withheld: false,
        }
    }

    /// A report for a message FCM took, whose reply quoted the access token: none of the reply is the
    /// result, and what is says so.
    pub(crate) fn withheld(target: impl Into<MessageTarget>) -> Self {
        Self {
            target: target.into(),
            result: Some(serde_json::json!({ "withheld": "the reply quoted the access token" })),
            error: None,
            withheld: true,
        }
    }

    /// A report for a message FCM refused, or that never reached it. PHP: `SendReport::failure()`.
    #[must_use]
    pub fn failure(target: impl Into<MessageTarget>, error: SendError) -> Self {
        Self {
            target: target.into(),
            result: None,
            error: Some(error),
            withheld: false,
        }
    }

    pub(crate) fn into_parts(self) -> (MessageTarget, Option<Value>, Option<SendError>) {
        (self.target, self.result, self.error)
    }

    /// Where the message went. PHP: `SendReport::target()`.
    #[must_use]
    pub fn target(&self) -> &MessageTarget {
        &self.target
    }

    /// Whether FCM took the message. PHP: `SendReport::isSuccess()`.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.error.is_none()
    }

    /// Whether FCM refused the message or never got it. PHP: `SendReport::isFailure()`.
    #[must_use]
    pub fn is_failure(&self) -> bool {
        self.error.is_some()
    }

    /// What FCM answered, for a message it took. PHP: `SendReport::result()`.
    ///
    /// When the reply quoted the access token, none of it is here: what is says so, and
    /// [`is_withheld`](Self::is_withheld) holds.
    #[must_use]
    pub fn result(&self) -> Option<&Value> {
        self.result.as_ref()
    }

    /// Whether FCM's reply quoted the access token, so none of it is the result. What
    /// [`result`](Self::result) holds then is the package's own object, `{"withheld": "the reply
    /// quoted the access token"}`, and not FCM's answer.
    #[must_use]
    pub fn is_withheld(&self) -> bool {
        self.withheld
    }

    /// Why FCM refused the message. PHP: `SendReport::error()`.
    #[must_use]
    pub fn error(&self) -> Option<&SendError> {
        self.error.as_ref()
    }

    /// Whether FCM called the token invalid. PHP: `SendReport::messageTargetWasInvalid()`.
    #[must_use]
    pub fn target_was_invalid(&self) -> bool {
        self.error.as_ref().is_some_and(SendError::is_invalid_token)
    }

    /// Whether FCM refused the message itself. PHP: `SendReport::messageWasInvalid()`.
    #[must_use]
    pub fn message_was_invalid(&self) -> bool {
        self.error.as_ref().is_some_and(SendError::is_invalid_message)
    }

    /// Whether the token is not one to send to again, by PHP's rule. PHP:
    /// `SendReport::messageWasSentToUnknownToken()`. A listener that drops tokens goes by
    /// [`was_sent_to_unregistered_token`](Self::was_sent_to_unregistered_token).
    #[must_use]
    pub fn was_sent_to_unknown_token(&self) -> bool {
        self.error.as_ref().is_some_and(SendError::is_unknown_token)
    }

    /// Whether FCM said the device token is not registered any more, so that it is one to drop. A topic
    /// and a condition are never dropped: the question is about a device.
    #[must_use]
    pub fn was_sent_to_unregistered_token(&self) -> bool {
        self.target.kind == TargetKind::Token
            && self.error.as_ref().is_some_and(SendError::is_unregistered_token)
    }
}

/// What FCM answered for a list of targets, one report each and in the order they were given. PHP:
/// `Kreait\Firebase\Messaging\MulticastSendReport`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MulticastSendReport {
    items: Vec<SendReport>,
}

impl MulticastSendReport {
    /// A report of these reports. PHP: `MulticastSendReport::withItems()`.
    #[must_use]
    pub fn from_items(items: Vec<SendReport>) -> Self {
        Self { items }
    }

    /// How many targets were sent to. PHP: `MulticastSendReport::count()`.
    #[must_use]
    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// Every report, in the order of the targets. PHP: `MulticastSendReport::getItems()`.
    #[must_use]
    pub fn items(&self) -> &[SendReport] {
        &self.items
    }

    /// The reports of the messages FCM took. PHP: `MulticastSendReport::successes()`.
    pub fn successes(&self) -> impl Iterator<Item = &SendReport> {
        self.items.iter().filter(|item| item.is_success())
    }

    /// The reports of the messages FCM refused or never got. PHP: `MulticastSendReport::failures()`.
    pub fn failures(&self) -> impl Iterator<Item = &SendReport> {
        self.items.iter().filter(|item| item.is_failure())
    }

    /// Whether any message was refused or never got there. PHP: `MulticastSendReport::hasFailures()`.
    #[must_use]
    pub fn has_failures(&self) -> bool {
        self.items.iter().any(SendReport::is_failure)
    }

    /// The device tokens FCM took a message for. PHP: `MulticastSendReport::validTokens()`.
    #[must_use]
    pub fn valid_tokens(&self) -> Vec<&str> {
        self.successes()
            .filter(|item| item.target.kind == TargetKind::Token)
            .map(|item| item.target.value.as_str())
            .collect()
    }

    /// The tokens FCM answered `404` for, or `403` for a sender mismatch. PHP:
    /// `MulticastSendReport::unknownTokens()`, whose rule takes any `404`. What is safe to drop is
    /// [`unregistered_tokens`](Self::unregistered_tokens).
    #[must_use]
    pub fn unknown_tokens(&self) -> Vec<&str> {
        self.tokens_of(SendReport::was_sent_to_unknown_token)
    }

    /// The device tokens FCM said are not registered any more: the ones to drop.
    #[must_use]
    pub fn unregistered_tokens(&self) -> Vec<&str> {
        self.tokens_of(SendReport::was_sent_to_unregistered_token)
    }

    /// The tokens FCM called invalid. PHP: `MulticastSendReport::invalidTokens()`.
    #[must_use]
    pub fn invalid_tokens(&self) -> Vec<&str> {
        self.tokens_of(SendReport::target_was_invalid)
    }

    fn tokens_of(&self, keeps: fn(&SendReport) -> bool) -> Vec<&str> {
        self.items
            .iter()
            .filter(|item| keeps(item))
            .map(|item| item.target.value.as_str())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        MessageTarget, MulticastSendReport, SendError, SendErrorKind, SendReport, Value, has_reason,
        names_reason, quotes_token,
    };

    #[test]
    fn invalid_token_is_what_the_expression_matches() {
        let invalid = |message: &str| {
            assert!(
                SendError::new(SendErrorKind::InvalidMessage, message).is_invalid_token(),
                "{message:?}"
            );
        };
        let other = |message: &str| {
            assert!(
                !SendError::new(SendErrorKind::InvalidMessage, message).is_invalid_token(),
                "{message:?}"
            );
        };

        invalid("The registration token is not a valid FCM registration token.");
        invalid("Invalid token");
        invalid("INVALID TOKEN");
        invalid("not  valid token");
        invalid("one line\nis not a valid token\nanother");
        other("Requested entity was not found.");
        other("SenderId mismatch");
        other("not a token");
        other("token is not valid");
        other("Unregistered");
        other("");
        // What is left of the sentence before it says enough.
        other("The registration token is not a valid");
        other("The registration token is not a valid FCM registration");
        other("invalid");
        other("invalidtoken");
        invalid("invalid invoice for this token");
        other("invalid\ntoken");
        other("notvalid token");
        other("not quite validtoken");
        // One byte, not one character: the expression has no `u` flag.
        invalid("invalid\u{3000}token");
    }

    #[test]
    fn a_report_sorts_its_tokens() {
        let not_found = json!({
            "error": {
                "code": 404,
                "message": "Requested entity was not found.",
                "status": "NOT_FOUND",
            }
        });
        let mut unregistered = not_found.clone();
        unregistered["error"]["details"] = json!([{ "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError", "errorCode": "UNREGISTERED" }]);
        let report = MulticastSendReport::from_items(vec![
            SendReport::success("kept", json!({"name": "projects/p/messages/1"})),
            SendReport::failure(
                "gone",
                SendError::new(SendErrorKind::NotFound, "Requested entity was not found.")
                    .with_errors(unregistered.clone()),
            ),
            // A token of another project: the configuration's to look at, not a token to drop.
            SendReport::failure(
                "other",
                SendError::new(SendErrorKind::SenderIdMismatch, "SenderId mismatch"),
            ),
            SendReport::failure(
                "broken",
                SendError::new(
                    SendErrorKind::InvalidMessage,
                    "The registration token is not a valid token.",
                ),
            ),
            // A `404` that does not speak of the token: a gateway's, or a wrong project's.
            SendReport::failure(
                "lost",
                SendError::new(SendErrorKind::NotFound, "Requested entity was not found.")
                    .with_errors(not_found),
            ),
            // The same answer for a topic: there is no device to drop.
            SendReport::failure(
                MessageTarget::topic("news"),
                SendError::new(SendErrorKind::NotFound, "Requested entity was not found.")
                    .with_errors(unregistered),
            ),
        ]);

        assert_eq!(report.count(), 6);
        assert!(report.has_failures());
        assert_eq!(report.successes().count(), 1);
        assert_eq!(report.failures().count(), 5);
        assert_eq!(report.valid_tokens(), ["kept"]);
        // PHP's rule: any `404` makes a target unknown, a topic included.
        assert_eq!(report.unknown_tokens(), ["gone", "other", "lost", "news"]);
        // What FCM said of a device token: `gone` alone.
        assert_eq!(report.unregistered_tokens(), ["gone"]);
        assert_eq!(report.invalid_tokens(), ["broken"]);
        for (index, unregistered) in [(1, true), (2, false), (4, false), (5, false)] {
            assert!(report.items()[index].was_sent_to_unknown_token());
            assert_eq!(
                report.items()[index].was_sent_to_unregistered_token(),
                unregistered,
                "item {index}"
            );
        }
        assert!(report.items()[3].target_was_invalid());
        assert!(report.items()[3].message_was_invalid());
        assert!(!report.items()[3].was_sent_to_unknown_token());
    }

    #[test]
    fn a_failure_does_not_repeat_the_token_it_was_sent_with() {
        let mut failure = SendError::new(
            SendErrorKind::MessagingError,
            "Bearer synthetic-access-token is not allowed",
        )
        .with_errors(json!({
            "echo": "synthetic-access-token",
            "n": 1,
            "list": ["synthetic-access-token"],
        }));
        // A member's name can quote the token as well as its value.
        failure.errors["synthetic-access-token"] = json!("name");

        failure.without(&["synthetic-access-token", ""]);

        assert_eq!(failure.message(), "Bearer [not shown] is not allowed");
        assert_eq!(
            failure.errors(),
            &json!({
                "echo": "[not shown]",
                "n": 1,
                "list": ["[not shown]"],
                "[not shown]": "name",
            })
        );
    }

    #[test]
    fn redacting_colliding_members_keeps_every_value_and_safe_name() {
        let mut failure = SendError::new(SendErrorKind::MessagingError, "example").with_errors(json!({
            "first-token": 1,
            "second-token": 2,
            "[not shown]": 3,
            "[not shown]~": 4,
            "nested": [true, null, 249],
        }));

        failure.without(&["first-token", "second-token", "49"]);

        assert_eq!(
            failure.errors(),
            &json!({
                "[not shown]~1": 1,
                "[not shown]~10": 2,
                "[not shown]": 3,
                "[not shown]~": 4,
                "nested": [true, null, "[not shown]"],
            })
        );
    }

    #[test]
    fn a_token_of_digits_is_left_out_of_a_number_and_of_a_quoted_reply() {
        let mut failure = SendError::new(
            SendErrorKind::MessagingError,
            r#"{"error":{"code":400,"n":1234567890,"escaped":"12345\u00367890"}}"#,
        )
        .with_errors(json!({ "error": { "n": 1234567890, "escaped": "1234567890" } }));

        failure.without(&["1234567890"]);

        // The message is the reply quoted whole: read as the text it is.
        assert_eq!(
            failure.message(),
            r#"{"error":{"code":400,"n":"[not shown]","escaped":"[not shown]"}}"#
        );
        assert_eq!(
            failure.errors(),
            &json!({ "error": { "n": "[not shown]", "escaped": "[not shown]" } })
        );
        assert!(quotes_token(
            &json!({ "a": ["x", { "1234567890": false }] }),
            &["1234567890"]
        ));
        assert!(!quotes_token(
            &json!({ "a": ["x", 12, false, Value::Null] }),
            &["1234567890"]
        ));
        assert!(quotes_token(&json!([true]), &["true"]));
    }

    #[test]
    fn a_member_named_twice_does_not_hide_the_token_and_nothing_else_changes() {
        // A string is read as it was written and as it decodes, and a number as it was written. Parsing
        // the whole would keep the last of two members of one name and write the number another way.
        let mut twice = SendError::new(
            SendErrorKind::MessagingError,
            r#"{"note":"1234567890", "note": "nothing" }"#,
        );
        twice.without(&["1234567890"]);
        assert_eq!(twice.message(), r#"{"note":"[not shown]", "note": "nothing" }"#);

        let mut spelled = SendError::new(SendErrorKind::MessagingError, r#"{"n":123456789e1}"#);
        spelled.without(&["123456789e1"]);
        assert_eq!(spelled.message(), r#"{"n":"[not shown]"}"#);

        // A quote that says nothing of the token is kept as it came, an escape and a long number in it
        // included.
        let kept_text = r#"{"error": {"code": 400, "text": "caf\u00e9", "n": 9007199254740993.0}}"#;
        let mut kept = SendError::new(SendErrorKind::MessagingError, kept_text);
        kept.without(&["1234567890"]);
        assert_eq!(kept.message(), kept_text);
    }

    #[test]
    fn two_tokens_are_taken_out_in_one_pass() {
        // After a retry both tokens were carried. A pass for each could write the number back in a
        // spelling that holds the token a pass before had looked for.
        let mut failure = SendError::new(
            SendErrorKind::MessagingError,
            r#"{"n":9007199254740993.0,"a":"first-token-0001","b":"next-token-00002"}"#,
        );
        failure.without(&["first-token-0001", "next-token-00002"]);

        assert_eq!(
            failure.message(),
            r#"{"n":9007199254740993.0,"a":"[not shown]","b":"[not shown]"}"#
        );
    }

    #[test]
    fn a_number_json_cannot_hold_does_not_stop_the_reading() {
        // The whole cannot be parsed for its number, and the escape in the string decodes to the token.
        let mut failure = SendError::new(
            SendErrorKind::MessagingError,
            r#"{"n":1e999,"note":"synthetic\u002daccess\u002dtoken"}"#,
        );
        failure.without(&["synthetic-access-token"]);

        assert_eq!(failure.message(), r#"{"n":1e999,"note":"[not shown]"}"#);
    }

    #[test]
    fn a_token_across_two_literals_is_replaced_where_it_stands() {
        // The reading is of JSON's tokens and does not vouch for the structure. What it would leave is
        // not trusted: the token is replaced where it stands.
        let mut failure = SendError::new(SendErrorKind::MessagingError, r#"{"n":truetrue}"#);
        failure.without(&["truetrue"]);

        assert_eq!(failure.message(), r#"{"n":[not shown]}"#);
    }

    #[test]
    fn a_boolean_and_a_null_are_read_like_a_string() {
        let mut failure = SendError::new(SendErrorKind::MessagingError, r#"{"a":true,"b":null}"#);
        failure.without(&["true", "null"]);

        assert_eq!(failure.message(), r#"{"a":"[not shown]","b":"[not shown]"}"#);
        assert!(quotes_token(&json!(null), &["null"]));
        assert!(!quotes_token(&json!(null), &["true"]));
        assert!(quotes_token(&json!(true), &["true"]));
        assert!(!quotes_token(&json!(true), &["false"]));
        assert!(quotes_token(&json!(false), &["false"]));
    }

    #[test]
    fn the_words_that_call_a_token_invalid_are_read_as_the_message_arrived() {
        // A token that spells part of them cannot change the answer when it is left out.
        let mut failure = SendError::new(SendErrorKind::InvalidMessage, "invalid registration token");
        assert!(failure.is_invalid_token());

        failure.without(&["invalid"]);

        assert!(failure.is_invalid_token());
        assert_eq!(failure.message(), "[not shown] registration token");
    }

    #[test]
    fn a_reason_is_read_from_any_detail_for_php_and_from_a_typed_one_for_the_port() {
        let untyped = json!({ "error": { "details": [{ "errorCode": "SENDER_ID_MISMATCH" }] } });

        assert!(names_reason(&untyped, "SENDER_ID_MISMATCH"));
        assert!(!has_reason(&untyped, "SENDER_ID_MISMATCH"));

        // PHP reads the details from an object as from a list.
        let named = json!({ "error": { "details": { "mismatch": {
            "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError",
            "errorCode": "SENDER_ID_MISMATCH",
        } } } });

        assert!(names_reason(&named, "SENDER_ID_MISMATCH"));
        assert!(has_reason(&named, "SENDER_ID_MISMATCH"));
    }

    #[test]
    fn the_letter_of_an_escape_does_not_spell_the_token_with_what_follows() {
        // The text of the reply has the token: the `t` of `\t`, then the rest. What was parsed has a
        // tab and the rest, so nothing in it is the token to take out.
        let token = "tttttttttttttttttttttttt";
        let mut failure = SendError::new(
            SendErrorKind::MessagingError,
            format!(r#"{{"note":"\t{}"}}"#, &token[1..]),
        );
        assert!(failure.message().contains(token));

        failure.without(&[token]);

        assert_eq!(failure.message(), r#"{"note":"[not shown]"}"#);
    }

    #[test]
    fn a_quote_that_spells_the_token_is_not_given_back() {
        // What was parsed has a tab and the rest of the token. Written back, the `t` of `\t` starts it.
        let token = "tttttttttttttttttttttttt";
        let result = json!({ "name": "projects/p/messages/1", "note": format!("\t{}", &token[1..]) });

        assert!(quotes_token(&result, &[token]));
        assert!(!quotes_token(&result, &["false"]));

        // Any escape whose letter starts the token: `\u0001` for one that starts with `u0001`.
        let token = "u0001abcdefgh";
        let result = json!({ "note": format!("\u{1}{}", &token[5..]) });

        assert!(quotes_token(&result, &[token]));
    }

    #[test]
    fn debug_writes_the_message_as_it_is() {
        // Written as a string literal, the `t` of a tab would start the token again.
        let token = "tttttttttttttttttttttttt";
        let failure = SendError::new(
            SendErrorKind::InvalidMessage,
            format!("\t{} is not a token", &token[1..]),
        );

        assert!(!format!("{failure}").contains(token));
        assert!(!format!("{failure:?}").contains(token), "{failure:?}");
        assert!(format!("{failure:?}").contains("is not a token"));
    }

    #[test]
    fn many_colliding_redacted_keys_stay_bounded_in_size() {
        // Both 1-char secrets occur in `[not shown]`, so `marker` is `""` and every 12-char
        // binary combination of `n` and `o` redacts to the exact same empty key `""`.
        let mut raw = String::from("{");
        let count = 3_500usize;
        for index in 0..count {
            if index > 0 {
                raw.push(',');
            }
            raw.push('"');
            for bit in 0..12 {
                raw.push(if (index >> bit) & 1 == 0 { 'n' } else { 'o' });
            }
            raw.push_str("\":0");
        }
        raw.push('}');
        assert!(raw.len() <= 64 * 1024, "reply exceeded 64 KiB cap: {}", raw.len());

        let parsed: Value = serde_json::from_str(&raw).expect("valid JSON");
        let mut failure = SendError::new(SendErrorKind::MessagingError, "reply").with_errors(parsed);
        failure.without(&["n", "o"]);

        let object = failure.errors().as_object().expect("stays object");
        assert_eq!(object.len(), count);
        let written = failure.errors().to_string();
        // Quadratic suffix growth would exceed 6 MiB; O(log N) tags stay well under 128 KiB.
        assert!(
            written.len() < 128 * 1024,
            "output grew unexpectedly: {}",
            written.len()
        );
        assert!(!written.contains('n') && !written.contains('o'));
    }

    #[test]
    fn malformed_json_still_redacts_escaped_tokens_in_strings() {
        let token = "secret-bearer-token";
        let mut failure = SendError::new(
            SendErrorKind::MessagingError,
            r#"{"error":"\u0073ecret-bearer-token"} trailing garbage"#,
        );

        failure.without(&[token]);

        assert!(!failure.message().contains(token));
        assert!(!failure.message().contains(r"\u0073ecret-bearer-token"));
        assert!(failure.message().contains("[not shown]"));
        assert!(failure.message().contains("trailing garbage"));
    }

    #[test]
    fn malformed_quoting_does_not_hide_escaped_tokens() {
        let token = "secret-bearer-token";
        let mut failure = SendError::new(
            SendErrorKind::MessagingError,
            r#"{"error": "unterminated, "token":"\u0073ecret-bearer-token"}"#,
        );

        failure.without(&[token]);

        assert!(!failure.message().contains(token));
        assert!(!failure.message().contains(r"\u0073ecret-bearer-token"));
        assert_eq!(
            failure.message(),
            r#"{"error": "unterminated, "token":"[not shown]"}"#
        );
    }

    #[test]
    fn unclosed_quote_with_many_escaped_quotes_stays_linear() {
        let mut body = String::with_capacity(64 * 1024);
        body.push('"');
        for _ in 0..30_000 {
            body.push_str(r#"\""#);
        }
        body.push_str(r#"\u0073ecret-bearer-token"#);
        assert!(body.len() <= 64 * 1024);

        let mut failure = SendError::new(SendErrorKind::MessagingError, body);
        failure.without(&["secret-bearer-token"]);

        assert!(!failure.message().contains("secret-bearer-token"));
        assert!(!failure.message().contains(r"\u0073ecret-bearer-token"));
        assert!(failure.message().ends_with("[not shown]"));
    }

    #[test]
    fn malformed_text_with_many_overlapping_matches_stays_linear() {
        let mut body = String::with_capacity(64 * 1024);
        body.push_str(r#"{"bad":"#);
        for _ in 0..6_000 {
            body.push_str(r#"\u0073a "#);
        }
        assert!(body.len() <= 64 * 1024);

        let mut failure = SendError::new(SendErrorKind::MessagingError, body);
        failure.without(&["sa", "a"]);

        assert!(!failure.message().contains("sa"));
        assert!(!failure.message().contains('a'));
        assert!(!failure.message().contains(r"\u0073"));
    }
}
