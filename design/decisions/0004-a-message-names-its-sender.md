# A message names its sender

Date: 2026-12-11

## Context

`FcmMessage::usingClient()` holds a `Messaging` object, built anywhere, and both channels use it in
place of their own. In Laravel for Rust a notification's message is stored, encrypted, and sent by a
queue worker: it has to serialise, and it cannot hold a client.

## Decision

`FcmMessage::using_client(name)` holds the name of a sender. The `fcm` section names the other
senders, in `FCM_SENDERS` as `name=path` or with `FcmConfig::sender()` in code, and `Fcm` makes one
client for each when the application boots. A channel resolves the sender the message names, or the
default one.

## Consequences

- A sender exists for the whole application, with one access token each; it is not built per message.
- A name that was never given fails the send with `no FCM sender is named …`.
- The name is part of the message's stored form, so renaming a sender strands queued messages that
  name it.
- `channel.json` and `topic-channel.json` show the custom client being used; the adapter replays
  them with two synthetic projects.
