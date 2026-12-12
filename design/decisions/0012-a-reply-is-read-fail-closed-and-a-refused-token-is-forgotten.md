# A reply is read fail-closed, and a refused token is forgotten

Date: 2026-12-11

## Context

PHP's fulfilled handler takes any status under 400 with a JSON body that is an array for a successful
send, and its token cache is kept whatever FCM answers. PHP can treat a `3xx` with a JSON body as a
success. The Rust transport follows no redirect, and a `3xx` status alone cannot establish delivery. A token that expired early or was revoked
would fail every send until it expired in the cache as well. A token endpoint could also give a token
with a control character in it, or a lifetime that never ends.

## Decision

- Only a `2xx` says FCM took the message. A `3xx` is a failure, `MessagingError`.
- A body over 64 KiB is refused by every reader, and its text is not quoted.
- A token is taken only when a request can carry it: the bearer syntax of RFC 6750, and no longer
  than 4 KiB. It is reused for at most a day, whatever the endpoint says.
- FCM's `401` refuses the token when it carries no reason `THIRD_PARTY_AUTH_ERROR`, which is its answer
  for the Apple or the web push credentials. That exemption applies to a single response. A
  separate refusal in the same batch can still invalidate the shared token. A refused token is
  forgotten and asked for again. When
  the endpoint gives another one, the request that got the refusal goes once more with it: FCM
  reported not to have taken the first attempt, so a request is on the wire at most twice per call.
  When the endpoint gives the same token again, or none, the request is not repeated and the refusal
  is reported. A token refused again on the second attempt is forgotten as well, and that refusal is
  reported.
- A failure and the words of a transport that failed repeat neither the token the requests carried
  nor the assertion: an occurrence is replaced by `[not shown]`, in the name of a member of a JSON
  object as in its value, in a number, a boolean or a null as in a string, and in a JSON escape. A
  reply quoted whole is read as the text it is, in one pass for every token, so that only what holds
  one changes. A string that spells the token as it is written, with the letter of an escape, is not
  shown; `quotes_token` reads a success the same way, and `Debug` of a failure writes the message as
  it is. A non-UTF-8 body is omitted from diagnostics. Parsed JSON keeps unaffected values and
  retains all members when redacted names collide. A success that quotes the token is not
  patched: none of it is the result, the report holds an object that says so, and `is_withheld()` holds.
- The words that call a token invalid, and the reason that says a device is not registered, are read
  from the reply as it arrived, before anything is left out of it.

## Consequences

- The rows `client.replies.redirect` and `client.auth.refused-token` are `diverged` in `parity.toml`,
  and the README lists them. `errors:send:401` is in `differences.json`: the port asks the token
  endpoint twice where PHP asks once.
- `HttpRequest` and `HttpResponse` print no header and no body: a request shows where it goes and the
  lengths, a reply the status and the lengths. Their fields are public, so a transport the application
  writes can read the token: what it logs is its own.
