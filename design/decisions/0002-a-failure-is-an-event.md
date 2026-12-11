# A failure is an event

Date: 2026-12-11

## Context

`FcmChannel::send()` sends to every token, and a token FCM refuses does not throw: the channel
dispatches `Illuminate\Notifications\Events\NotificationFailed` with the report and goes on. The
framework's channel contract returns only `Result<()>`, and "a provider rejects a message" is
documented as a failure of the send.

## Decision

A refusal of one target never fails a send. `FcmChannel::send` sends to every token with
`send_multicast`, dispatches one `NotificationFailed` per failed report, and returns `Ok(())`.
`FcmTopicChannel::send` dispatches one for a refusal of the message and returns `Ok(())`, as PHP
returns `null`. What is not FCM's answer, such as a message that cannot be prepared or a sender that
does not exist, is an error.

## Consequences

- One expired token among five hundred costs nothing: the other four hundred and ninety-nine are
  sent, and the send succeeds.
- A listener that fails fails the send, as a listener's exception does in PHP.
- A queued notification is not retried by the queue for a refusal of one token. A listener decides
  what to retry.
- `errors.json` replays both channels with the real pipeline: `channel_failures_match_php` compares
  the events.
