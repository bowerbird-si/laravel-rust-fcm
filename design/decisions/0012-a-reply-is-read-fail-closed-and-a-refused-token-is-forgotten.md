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
  than 4 KiB. It is reused for at most a day, whatever the endpoint says.
- FCM's `401` refuses the token when it carries no reason `THIRD_PARTY_AUTH_ERROR`, which is its answer
  for the Apple or the web push credentials. A refused token is forgotten, and the request that got
  the refusal goes once more with the next token, when the endpoint gives another one. FCM reported
  not to have taken the first attempt, so a request is on the wire at most twice. When the endpoint
  gives the same token again it is forgotten too, and the request is not repeated. A token refused
  again on the second attempt is forgotten as well.
- A failure, a success and the words of a transport that failed repeat neither the token the requests
  carried nor the assertion: an occurrence is replaced by `[not shown]`, in the name of a member of a
  JSON object as in its value, in a number as in a string, and in a JSON escape.

## Consequences

- The rows `client.replies.redirect` and `client.auth.refused-token` are `diverged` in `parity.toml`,
  and the README lists them. `errors:send:401` is in `differences.json`: the port asks the token
  endpoint twice where PHP asks once.
- `HttpRequest` and `HttpResponse` print no header and no body: a request shows where it goes and the
  lengths, a reply the status and the lengths. Their fields are public, so a transport the application
  writes can read the token: what it logs is its own.
