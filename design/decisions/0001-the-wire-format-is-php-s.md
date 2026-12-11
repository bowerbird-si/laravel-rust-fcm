# The wire format is PHP's

Date: 2026-12-11

## Context

The PHP package's `FcmMessage::toArray()` keeps a key order and drops the values `array_filter`
drops: `""`, `"0"`, `false`, `0` and an empty array. The SDK it sends through then changes every
message: one that shows something gets `apns.headers.apns-push-type: alert`, and one that only
carries data gets `apns-push-type: background` and `aps.content-available: 1`, which makes iOS
deliver it silently. The port could have sent what the builder holds and left the APNs fields to
the caller.

## Decision

The port writes what PHP sends. `FcmMessage::to_value()` has PHP's key order and drops the same
values. The client makes the two APNs changes before a request, and rebuilds the `apns` section as
the SDK does: `headers`, `payload`, `fcm_options` and `live_activity_token`, without a `null` or an
empty array, and without a key the SDK does not know. An `apns-push-type` header the caller set is
kept, read with the exact case.

## Consequences

- An application moving from PHP sends the same requests, and iOS devices behave the same.
- A title of `"0"` is not sent, and a topic or a token of `"0"` is no target. `message.json` has the
  fixtures; the migration guide lists it under traps.
- PHP has one type for lists and maps. Where it writes a list for a map with whole-number keys, the
  port keeps an object: `conformance/fixtures/differences.json` holds those two cases.
- `to_json()` does not show the APNs fields, which are added at send time. The wire fixtures and the
  fake's records do.
