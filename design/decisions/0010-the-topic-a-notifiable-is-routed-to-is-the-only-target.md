# The topic a notifiable is routed to is the only target

Date: 2026-12-11

## Context

PHP's `FcmTopicChannel::send()` sets the topic on the message and calls `Messaging::send()`. The SDK
picks a target for its report: a condition, then a token, then a topic. It sends the whole message as
it stands, so a `token` or a `condition` the message's options name is on the wire with the topic, and
so is a `topic` of the options, which replaces the route's. FCM then chooses. An application that
takes message options from a producer it does not fully trust cannot say where the message goes.

## Decision

The topic channel sends through `Client::send_to_topic`. `to_topic` runs over the message as it will
be written: `token` and `condition` are left out, and `topic` gives way to the route's topic where it
stands. What is on the wire names the route's topic and nothing else. The fake of the adapter prepares
the same message, so what a test reads is what would have gone on the wire. A message whose model names
no topic sends nothing, as PHP's channel returns `null`.

## Consequences

- The row `topic-channel.send.route-wins` is `diverged` in `parity.toml`, and the README lists it. The
  difference is what is on the wire: the port does not claim to know which target FCM would have picked
  for PHP's message.
- A message whose own topic differs from the route's goes to the route's, as before.
- A device multicast was already this: `to_token` is PHP's `withChangedTarget()`.
