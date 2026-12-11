# FCM threat model

The package sends messages to Firebase Cloud Messaging for a Firebase project. Its secrets are the
service-account key and the access token made from it: whoever holds either can send messages as the
project. Its untrusted input is what comes back from the network, and the JSON an application puts in a
message.

## Trust boundaries

- **The key file** is the application's to provide. It is read once, when a sender is made, and checked
  before any of it is used: `type` has to be `service_account`, and `project_id`, `client_email` and
  `private_key` have to be there. A key can also be given to the configuration as JSON; it is then kept
  there for the life of the process, which is why a path is advised.
- **FCM and the token endpoint** are network peers. Their replies arrive over TLS, or in clear from a
  loopback address, and are read as untrusted: any bytes, any status, any header.
- **The application** builds the messages and names the senders. Its code can put any JSON in a
  message's options; the processors that add the APNs fields run over it.
- **The environment** gives the settings: the endpoints, the timeouts, the names of other senders, and
  the proxies an HTTP client would use.

## Assets

| Asset | Who may see it |
| --- | --- |
| The service-account key | Nobody. Not a log, not an error, not `Debug`. |
| The access token | FCM, over TLS. Not a log, not a proxy, not an error. |
| Device tokens | FCM and the application's records. They are identifiers, and personal data where a device is a person's. |

## Controls

### The key and the token

- `Debug` of `Credentials` prints a path, or `[not shown]`. `Debug` of `FcmConfig` shows what each
  setting names and nothing of what it holds: a sender's name, and whether an endpoint is Google's.
  An error about the key names the field and never holds a value: `ServiceAccount::from_json` returns
  fixed sentences, and `ConfigError` wraps those. `the_key_is_never_shown` puts a marker in a key and
  looks for it in the configuration's `Debug`, in the service's, and in the error.
- An endpoint that is refused is described without its address: `Error::InvalidEndpoint` holds what is
  wrong (`it has a user or a password`, `it has a query or a fragment`), never the address itself, which
  may hold a password. `an_endpoint_a_secret_may_not_be_posted_to_is_refused` and
  `a_refused_endpoint_is_never_repeated` put a marker in each.
- The private key is parsed once into `rsa::PrivateKey`, which zeroes its parts when it is dropped. The
  text of a key file is read into a `String` that is dropped after the parse. A key given as JSON is an
  ordinary `String` of the configuration for as long as the process lives.
- The project id is checked against Google's rule before it is put in the URL of every send:
  six to thirty lowercase letters, digits and hyphens, starting with a letter and not ending in a
  hyphen. The private key itself never leaves the process. What goes to the token endpoint is the
  assertion it signs, which carries `client_email` as `iss` and, when the file has one,
  `private_key_id` as `kid`: nothing else of the file is put on the wire.
- The access token is asked for with one scope, `https://www.googleapis.com/auth/firebase.messaging`.
  The assertion is the one `google/auth` makes: the token fixture is byte for byte the assertion the
  PHP library signed. Its `exp` is computed with a saturating addition, so a clock at the end of `u64`
  does not overflow (`a_clock_at_the_end_of_time_does_not_panic`).
- One token per sender is held in memory, in a `Zeroizing` string, and reused until a minute before it
  expires (`REFRESH_MARGIN`), for at most `MAX_TOKEN_LIFETIME` whatever the endpoint says. It is taken
  only when a request can carry it: `read_token` refuses a token with a character outside the bearer
  syntax of RFC 6750, which would break the request that carried it. Two sends that start at the same
  moment can both find the cache empty and both ask; the endpoint answers both.
- FCM's `401` refuses the token a request carried. The token is forgotten (`TokenCache::invalidate`)
  and the request goes once more with the next one (`again_after_a_refused_token`): FCM took nothing
  from the first attempt, so nothing is sent twice. What is refused again is reported.
- The token endpoint comes from the configuration and never from the key file: a file cannot decide
  where the signed assertion is posted.
- The access token is a return value of `Client::access_token`, for a caller that carries its own
  requests. The client never puts it anywhere else, and `HttpRequest` and `HttpResponse` print no
  header value and no body (`transport::tests::debug_shows_no_header_value_and_no_body`).

### Requests

- One HTTP client per sender, built from the settings when the sender is made, and a second one when
  either endpoint is on loopback. They are the package's own: no hook, no setting and no fake of the
  application's client applies to them. Redirects are off, and so are the HTTP library's own retries, so
  one attempt puts at most one request on the wire.
- Each request picks its client by its own address (`FcmTransport::post`). A request to a loopback
  address goes out on the client without proxies, whichever of the two endpoints is on loopback: it is
  in clear, and a proxy the environment names would read the token, a real one from Google when only
  the FCM endpoint is on loopback. A request to any other address keeps the proxies. Without the client
  without proxies a loopback request is refused, not sent. `tests/proxy.rs` runs the probe in a child
  process that has the proxy variables.
- The client is built with the framework's TLS provider, installed when the process has none.
- An endpoint is `https`, or `http` on a loopback address written as an address. A name is not accepted
  for `http`: which machine `localhost` stands for is the system's to say, and a wrong answer would post
  the token somewhere else in clear. An address with a user and a password, a query or a fragment is
  refused.
- `FCM_TIMEOUT` bounds one request and `FCM_CONNECT_TIMEOUT` the connection. Both are checked at boot.
- A multicast keeps sixteen requests in flight, in rounds of the 500 tokens of `TOKENS_PER_REQUEST`.

### Replies

- A body is read up to 64 KiB and one byte more; past the cap the read stops and every reader refuses
  the reply: a success and a token reply with `Error::InvalidResponse`, and a failure whose text is
  then not quoted.
- A failure is read from the status and the body with `SendError::from_reply`. A body that is not JSON
  gives its text as the message. The message and `errors()` do not repeat the access token the request
  carried: an occurrence is replaced by `[not shown]` (`SendError::without`).
- A `Retry-After` header that is not a number of seconds or an HTTP date is ignored; a number too
  large for a `Duration`, a year outside 1970 to 9999, and an hour, minute or second that overflows are
  ignored too (`retry_after_is_seconds_or_a_date`).
- A reply to a send is read as a success only from a `2xx`, as one JSON object or list (`read_reply`).
  A `3xx` is a failure: the transport follows no redirect, and nothing was delivered. PHP's handler
  takes a `3xx` with a JSON body for a success. Anything else fails the send, as the exception PHP
  throws for it.
- The token endpoint's reply is read only from status 200, with an `access_token` a request can carry
  and an `expires_in` (`read_token_reply`). The endpoint's `error` and `error_description` are cut at
  300 characters, with the assertion left out of them (`read_token`).
- The parsers are fuzzed; see [fuzzing](fuzzing.md).

### Targets

- A message sent to device tokens goes to those tokens alone: `to_token` leaves the message's own
  targets out, as PHP's `withChangedTarget()` does.
- A message sent to the topic a notifiable is routed to goes to that topic alone: `to_topic` leaves
  `token` and `condition` out and replaces `topic`. PHP lets an option of the message name another
  target, and its SDK sends to that one.
- `is_unknown_token` is PHP's rule, any `404` or a sender mismatch. `is_unusable_token` holds only when
  FCM spoke about the token: `404` with the reason `UNREGISTERED`, or a sender mismatch. A listener that
  drops tokens goes by the second, for a gateway or a wrong project answers `404` for every token.

### Failures

- A refusal FCM reports for one target is a failure in that target's report. It never fails a
  multicast, and a channel turns it into a `NotificationFailed` event, as PHP's channel does.
- Without an access token no request is made: every target left fails with an authentication error
  that says why.
- In production the application does not boot without a usable key. Elsewhere it boots, and a send
  fails with the reason instead of reaching for a key it does not have.
- The testing fake installs only with `APP_ENV=testing`: a fake sends nothing, so one left in a route
  would lose every notification.

### Not in the package

- `unsafe` is forbidden in both crates.
- No telemetry. The package contacts FCM and the token endpoint, and nothing else.

## What the application still has to do

These are the application's decisions, and the package cannot make them:

- Keep the key file private, and give it as a path.
- Decide who may trigger a notification.
- Check that a device token belongs to the user it is stored for: a token stored for the wrong user
  delivers that user's notifications to another device.
- Treat topics as public to the project, and device tokens as personal data.
- Drop the tokens FCM spoke about, from the `NotificationFailed` event with `is_unusable_token()`.
- Keep the details of a message out of its title and body, which the lock screen shows.
- Not log what FCM and the token endpoint said: it is quoted in errors and reports, bounded, and a
  peer can say anything.

## Residual risks

- A queue worker stores a notification's route and message encrypted with `APP_KEY`. A weak key
  exposes the device tokens in them.
- The access token lives in memory for about an hour. A process dump in that hour holds it.
- A service account with wider roles than sending messages is a larger blast radius than one with the
  message role alone. The scope of the assertion does not narrow the roles of the key.
- The text of a key file is dropped, not zeroed; only the parsed key zeroes itself. A key given as
  JSON stays in the configuration for the life of the process.
- A listener that drops tokens on `is_unknown_token()` loses devices when a gateway or a wrong project
  answers `404`. The package offers `is_unusable_token()`; it cannot make the listener use it.
- What a peer says is quoted in a failure's message and in its `errors()`, and an application may log
  them. The package bounds the quote and leaves its own secrets out of it; the rest is the peer's.
- The package trusts a loopback address to be a local server. Another process on the same machine can
  listen there first, and would read the token.
