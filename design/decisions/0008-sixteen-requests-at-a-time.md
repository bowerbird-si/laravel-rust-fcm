# Sixteen requests at a time

Date: 2026-12-11

## Context

FCM HTTP v1 has no batch request: the SDK sends one request per token. PHP hands the requests of a
round to Guzzle's pool, 25 in flight at once by default, in chunks of `FcmChannel::TOKENS_PER_REQUEST`.

## Decision

`Client::send_multicast` keeps `CONCURRENT_REQUESTS` (sixteen) requests in flight, in rounds of the
`TOKENS_PER_REQUEST` (five hundred) tokens of the PHP constant. A round prepares every message
before it sends any, and the access token is read before each batch. The reports come back in the
order of the tokens.

## Consequences

- A round of five hundred tokens opens sixteen connections at once, not five hundred. How long it
  takes is FCM's: each batch of sixteen waits for its slowest reply.
- `TOKENS_PER_REQUEST` is the size of a round. It no longer limits a request, which was the legacy
  API's rule.
- An empty token is no target. When none is left, the send fails with `no registration tokens
  provided`, as PHP's `InvalidArgument` does.
- `a_multicast_keeps_the_order_of_the_tokens_however_long_each_takes` checks the order and the
  bound with a transport that delays.
