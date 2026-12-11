# The fake answers at the channel

Date: 2026-12-11

## Context

A fake could stand under the client, where the transport is, and speak HTTP to it. That would have
made every test build a sender, so find a service-account key, even to check what a notification
asks to send. PHP's tests mock the `Messaging` contract instead, one level up.

## Decision

`testing::fake()` is checked in the channels and in the `Fcm` service, before any client is asked
for. It prepares the message as the client does, records it with its target, answers the failures a
test scripted with the error the client would make, and dispatches the event a channel dispatches.

## Consequences

- A fake needs no credentials and makes no request.
- What runs for real in a test with the fake: the builder, the check of the message, the preparation
  with the APNs fields, and the event.
- What does not: the HTTP request and the reading of a reply. `errors.json` covers those against a
  local server.
- The fake installs only with `APP_ENV=testing`, and refuses elsewhere with a message that says so.
