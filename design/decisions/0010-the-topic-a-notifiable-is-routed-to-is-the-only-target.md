# The topic a notifiable is routed to is the only target

Date: 2026-12-11

## Context

PHP's `FcmTopicChannel::send()` sets the topic on the message and calls `Messaging::send()`. The
message's custom options are spread over its fields last, in `toArray()`, so an option named `token`
or `condition` replaces or outranks the topic, and the SDK sends to that target: it picks a condition,
then a token, before a topic. An application that takes message options from a producer it does not
fully trust would let that producer send to any device or topic of the project.

## Decision

The topic channel sends through `Client::send_to_topic`. `to_topic` runs over the message as it will
be written: `token` and `condition` are left out, and `topic` gives way to the route's topic where it
stands. The fake of the adapter prepares the same message, so what a test reads is what would have
gone on the wire. A message whose model names no topic sends nothing, as PHP's channel returns `null`.

## Consequences

- The row `topic-channel.send.route-wins` is `diverged` in `parity.toml`, and the README lists it.
- A message whose own topic differs from the route's goes to the route's, as before.
- A device multicast was already safe: `to_token` is PHP's `withChangedTarget()`.
