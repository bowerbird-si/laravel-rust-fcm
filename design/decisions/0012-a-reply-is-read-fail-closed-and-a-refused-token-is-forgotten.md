# A reply is read fail-closed, and a refused token is forgotten

Date: 2026-12-11

## Context

PHP's fulfilled handler takes any status under 400 with a JSON body for a successful send, and its
token cache is kept whatever FCM answers. A `3xx` with a JSON body would be reported as delivered,
although the transport follows no redirect. A token that expired early or was revoked would fail
every send for the rest of the process's life. A token endpoint could also give a token with a
control character in it, or a lifetime that never ends.

## Decision

- Only a `2xx` says FCM took the message. A `3xx` is a failure, `MessagingError`.
- A body over 64 KiB is refused by every reader, and its text is not quoted.
- A token is taken only when a request can carry it: the bearer syntax of RFC 6750, and no longer
  than 4 KiB. It is kept for at most a day, whatever the endpoint says.
- FCM's `401` refuses the token: it is forgotten, and the request that got the refusal goes once more
  with the next token. FCM took nothing from the first attempt, so nothing is sent twice.
- A failure's text does not repeat the token the request carried, and a token endpoint's error does
  not repeat the assertion: an occurrence is replaced by `[not shown]`.

## Consequences

- The rows `client.replies.redirect` and `client.auth.refused-token` are `diverged` in `parity.toml`,
  and the README lists them. `errors:send:401` is in `differences.json`: the port asks the token
  endpoint twice where PHP asks once.
- `HttpRequest` and `HttpResponse` print no header value and no body, so a transport that logs what
  it carries shows no token.
