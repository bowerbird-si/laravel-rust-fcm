# The event carries the token, not the notifiable

Date: 2026-12-11

## Context

PHP's `NotificationFailed` holds the notifiable and the notification, and its README's listener
calls `$event->notifiable->notificationTokens()`. Laravel for Rust hands a channel only the route
and the message: `Channel::send(route, message)`, the same shape on a queue worker. A channel
cannot know which notifiable, or which notification, a message came from.

## Decision

The package's `NotificationFailed` holds what the channel has: the channel's name, the target (the
device token, the topic or the condition), and the failure, as a report for tokens and as the error
for a topic. It adds `token()`, `topic()`, `error()`, `is_unknown_token()` and `is_unregistered_token()`.

## Consequences

- A listener finds a device by its token, which is what the PHP README's listener does with
  `where('push_token', $target->value())`. It cannot filter by the notifiable's relation.
- The row is `diverged` in `parity.toml` for both channels, and the README lists it first among the
  differences.
- The queued job stores the route and the message, not the notifiable, so nothing more could be
  carried without a change in the framework.
- `is_unknown_token()` is PHP's `messageWasSentToUnknownToken()`: any `404`, or a sender mismatch. A
  gateway or a wrong project answers `404` for every token at once, and a sender mismatch says the
  token belongs to another project, where it is in order. So a listener that drops tokens goes by
  `is_unregistered_token()`: `404` with the reason `UNREGISTERED` in the details of FCM's error, for a
  device.
