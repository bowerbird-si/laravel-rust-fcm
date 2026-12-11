# FCM threat model

The package sends messages to Firebase Cloud Messaging for a Firebase project. Its secrets are the
service-account key and the access token made from it: whoever holds either can send messages as the
project. Its untrusted input is what comes back from the network, and the JSON an application puts in a
message.

## Trust boundaries

- **The key** is the application's to provide. A file is read once, when a sender is made, and checked
  before any of it is used: `type` has to be `service_account`, and `project_id`, `client_email` and
  `private_key` have to be there. A key can also be given to the configuration as JSON; it is then kept
  there for the life of the process, which is why a path is advised.
- **FCM and the token endpoint** are network peers. Their replies arrive over TLS, or in clear from an
  address that is `http` on loopback, and are read as untrusted: any bytes, any status, any header.
- **The application** builds the messages and names the senders. Its code can put any JSON in a
  message's options; the processors that add the APNs fields run over it.
- **The environment** gives the settings: the endpoints, the timeouts, the names of other senders, and
  the proxies an HTTP client would use.

## Assets

| Asset | Who may see it |
| --- | --- |
| The service-account key | Nobody outside the process. Not a log, not an error, not `Debug`. |
| The access token | FCM, in the header of a send: over TLS, or in clear to an address that is `http` on loopback, never through a proxy. And a transport the application supplies, which receives every request. Not a log, not an error, not `Debug` of the package. |
| Device tokens | FCM and the application's records. They are identifiers, and personal data where a device is a person's. |

## Controls

### The key and the token

- `Debug` of `Credentials` prints a path, or `[not shown]`. `Debug` of `FcmConfig` counts the entries of
  `FCM_SENDERS` and names the senders added in code; it shows a key's path, the timeouts, and whether
  an endpoint is Google's, and nothing else of what a setting holds. An error about the key names the
  field and never holds a value: `ServiceAccount::from_json` returns fixed sentences, and `ConfigError`
  wraps those. `the_key_is_never_shown` puts a marker in a key and looks for it in the configuration's
  `Debug`, in the service's, and in the error.
- An entry of `FCM_SENDERS` is `name=path` with a name that is one and a path that is one
  (`sender_of`). The JSON of a key, put there by mistake, is cut at its commas by the framework's
  reader; no fragment is a path, each is refused, and none is repeated. `Debug` counts the entries and
  reads none of them. `a_key_put_in_the_senders_by_mistake_is_never_shown` and
  `a_sender_entry_names_one_sender_and_a_key_file` put markers in such fragments.
- An endpoint that is refused is described without its address: `Error::InvalidEndpoint` holds what is
  wrong (`it has a user or a password`, `it has a query or a fragment`), never the address itself, which
  may hold a password. `an_endpoint_a_secret_may_not_be_posted_to_is_refused` and
  `a_refused_endpoint_is_never_repeated` put a marker in each.
- The private key is parsed once into `rsa::PrivateKey`, which zeroes its parts when it is dropped, and
  is refused below 2048 bits, counted in bits. The text of a key file is read into a `String` that is
  dropped after the parse. A key given as JSON is an ordinary `String` of the configuration for as long
  as the process lives.
- The project id is checked against Google's rule before it is put in the URL of every send:
  six to thirty lowercase letters, digits and hyphens, starting with a letter and not ending in a
  hyphen. The private key itself never leaves the process. What goes to the token endpoint is the
  assertion it signs, which carries `client_email` as `iss` and, when the file has one,
  `private_key_id` as `kid`. The project id goes in the URL of every send to FCM.
- The access token is asked for with one scope, `https://www.googleapis.com/auth/firebase.messaging`.
  The assertion is the one `google/auth` makes: the token fixture is byte for byte the assertion the
  PHP library signed. Its `exp` is computed with a saturating addition, so a clock at the end of `u64`
  does not overflow (`a_clock_at_the_end_of_time_does_not_panic`).
- One token per sender is held in memory, in a `Zeroizing` string, and reused until a minute before it
  expires (`REFRESH_MARGIN`), for at most `MAX_TOKEN_LIFETIME` after it was fetched. That bounds when
  it is used again, not when it leaves memory: a sender that is never used again keeps its last token
  until the process ends. A token is taken only when a request can carry it: `read_token` refuses one
  with a character outside the bearer syntax of RFC 6750, or longer than 4 KiB. Two sends that start at
  the same moment can both find the cache empty and both ask; the endpoint answers both.
- FCM's `401` can refuse the access token a request carried, and can be about the Apple or the web
  push credentials instead. `refuses_token` tells them by the reason `THIRD_PARTY_AUTH_ERROR`, in a
  detail FCM types as its error; a `401` whose body is past the cap is not read and is taken for a
  refusal of the token. For a refused token, the token is dropped (`TokenCache::invalidate`) and the
  request goes once more with the next token the endpoint gives
  (`again_after_a_refused_token`): FCM reported not to have taken the first attempt. So a request is
  on the wire at most twice. When the endpoint gives the same token, that one is dropped too and the
  request is not repeated. A token refused again on the second attempt is dropped too. The package
  cannot tell a token the endpoint gives again from a new one: the next send carries it.
- The token endpoint comes from the configuration and never from the key file: a file cannot decide
  where the signed assertion is posted.
- The access token is a return value of `Client::access_token`, for a caller that carries its own
  requests. The client puts it in the header of each send it makes, and nowhere else. `HttpRequest`
  and `HttpResponse` print no header, by name or value, and no body: a request shows where it goes,
  without a user, a password, a query or a fragment, and the lengths; a reply shows the status and
  the lengths
  (`transport::tests::debug_shows_where_a_request_goes_and_nothing_of_what_it_carries`). Their fields
  are public, and a transport the application writes can read them.

### Requests

- One HTTP client per sender, built from the settings when the sender is made, and a second one when
  either endpoint is an address that is `http` on loopback. They are the package's own: no hook, no
  setting and no fake of the application's client applies to them. Redirects are off, and so are the
  HTTP library's own retries, so one attempt puts at most one request on the wire.
- Each request picks its client by its own address (`FcmTransport::post`). A request to an address that
  is `http` on loopback goes out on the client without proxies, whichever of the two endpoints is on
  loopback: it is in clear, and a proxy the environment names would read the token, a real one from
  Google when only the FCM endpoint is on loopback. A request to any other address, an `https` address
  on loopback included, keeps the proxies. Without the client without proxies a loopback request is
  refused, not sent. `tests/proxy.rs` runs the probe in a child process that has the proxy variables.
- The client is built with the framework's TLS provider, installed when the process has none.
- An endpoint is `https`, or `http` on a loopback address written as an address. A name is not accepted
  for `http`: which machine `localhost` stands for is the system's to say, and a wrong answer would post
  the token somewhere else in clear. An address with a user and a password, a query or a fragment is
  refused.
- `FCM_TIMEOUT` bounds one request and `FCM_CONNECT_TIMEOUT` the connection. Both are checked when a
  sender is made.
- A multicast keeps sixteen requests in flight, in rounds of the 500 tokens of `TOKENS_PER_REQUEST`
  (`a_round_is_the_500_tokens_of_the_constant`). The bound is on one call: two calls at once have
  thirty-two in flight, and each may fetch a token on a cold cache.

### Replies

- The adapter reads a body in chunks up to 64 KiB and one byte more; past the cap the read stops, and
  the body is a buffer of 65,537 bytes. Every reader in the core refuses a body longer than 64 KiB: a
  success and a token reply with `Error::InvalidResponse`, a failure whose text is then not quoted,
  and the reader of a `401`, which is not read.
- A failure is read from the status and the body with `SendError::from_reply`. A body that is not JSON
  gives its text as the message, up to the cap; a `502` that is not JSON gives a fixed sentence, as
  PHP's SDK answers. The message and `errors()` do not repeat the access tokens the requests carried:
  an occurrence is replaced by `[not shown]`, in the name of a member as in its value, in a number as
  in a string, and in a JSON escape as spelled out
  (`SendError::without`, `a_failure_does_not_repeat_the_token_it_was_sent_with`,
  `a_json_reply_quoted_whole_does_not_repeat_the_token_in_any_spelling`). The same is done for the
  words of a transport that failed (`what_the_transport_says_is_not_repeated_either`). What came
  back for a success is returned as it was, unless it quotes a token: then none of it is returned
  (`a_success_that_quotes_the_token_is_not_given_back`). What is looked for is the token as it was
  sent, in one piece: one that a reply splits over two strings is not found.
- A `Retry-After` header that is neither a number of seconds nor an HTTP date gives no wait. A number
  too large for a `Duration`, a year outside 1970 to 9999, and an hour, minute or second that
  overflows give no wait either (`retry_after_is_seconds_or_a_date`). The reader is lenient, as
  PHP's: a fractional or an exponential number of seconds, an impossible date and trailing words are
  taken.
- A reply to a send is read as a success only from a `2xx`, as one JSON object or list (`read_reply`).
  A `3xx` is a failure. The adapter follows no redirect; the status alone cannot say what a server
  that is not FCM did with the request. PHP's handler takes a `3xx` with a JSON body for a success.
  Anything else fails the send, as the exception PHP throws for it.
- The token endpoint's reply is read only from status 200, with an `access_token` a request can carry
  and an `expires_in` (`read_token_reply`). The endpoint's `error` and `error_description` are each cut
  at 300 characters, without control characters or line separators, with the assertion left out of
  them (`read_token`).
- The parsers are fuzzed; see [fuzzing](fuzzing.md).

### Targets

- A message sent to device tokens goes to those tokens alone: `to_token` leaves the message's own
  targets out, as PHP's `withChangedTarget()` does, and `fid` with them.
- A message sent to the topic a notifiable is routed to goes to that topic alone: `to_topic` leaves
  `token`, `condition` and `fid` out and replaces `topic`. FCM lists the four as mutually exclusive
  targets. PHP sets the topic and sends the message as it stands, so every target its options name
  is on the wire. What FCM does with several is not known here, and not claimed.
- `is_unknown_token` is PHP's rule: any `404`, or a sender mismatch. `is_unregistered_token` holds only
  for `404` with the reason `UNREGISTERED` in a detail FCM types as its error, and a report holds it
  only for a device. It is read in `with_errors`, from the reply as it arrived: a token that spells
  the reason cannot hide it when the diagnostic is cleaned
  (`a_token_that_spells_a_reason_does_not_hide_it`). A sender mismatch says the token belongs to
  another project: it is in order there, and the configuration names the wrong sender. A listener
  that drops tokens goes by the second.

### Failures

- A refusal FCM reports for one target is a failure in that target's report. It never fails a
  multicast, and a channel turns it into a `NotificationFailed` event, as PHP's channel does.
- Without an access token no request to FCM is made in that round: every target left in it fails with
  an authentication error that says why. The request for the token is made, and the next round of a
  multicast asks again.
- In production the application does not boot without a default sender that can be made from its key
  file and the settings. That does not ask Google whether the key is good. The key of every other
  sender is read when the senders are made, at boot: a sender whose key could not be read is kept as
  its error, and a send that names it fails with the reason. Elsewhere the application boots without
  a default sender, and a send fails with the reason instead of reaching for a key it does not have.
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
- Drop the tokens FCM said are not registered, from the `NotificationFailed` event with
  `is_unregistered_token()`.
- Keep the details of a message out of its title and body, which the lock screen shows.
- Think before logging what FCM and the token endpoint said: it is quoted in errors and reports,
  bounded, and a peer can say anything.

## Residual risks

- A queue worker stores a notification's route and message encrypted with `APP_KEY`. A weak key
  exposes the device tokens in them.
- The access token lives in memory, and a sender that is never used again keeps its last one until the
  process ends. A process dump in that time holds it.
- A service account with wider roles than sending messages is a larger blast radius than one with the
  message role alone. The scope of the assertion does not narrow the roles of the key.
- The text of a key file is dropped, not zeroed; only the parsed key zeroes itself. A key given as
  JSON stays in the configuration for the life of the process.
- A listener that drops tokens on `is_unknown_token()` loses devices when a gateway or a wrong project
  answers `404`. The package offers `is_unregistered_token()`; it cannot make the listener use it.
- What a peer says is quoted in a failure's message and in its `errors()`, and an application may log
  them. The package bounds the quote and leaves its own secrets out of it; the rest is the peer's. A
  testing assertion that fails prints every message the fake recorded.
- A retry after a refused token is one more request on the wire, and the report says the token was
  refused only when FCM says so. The package believes FCM's `401`.
- A token the endpoint gives again after refusing it is carried by the next send. The package drops
  what it refused and cannot know a repeated token from a new one.
- A reply that splits the token over two strings returns both pieces in a failure's diagnostic. The
  package leaves out the token as it was sent, in one piece, and nothing else.
- The package trusts an address that is `http` on loopback to be a local server. Another process on the
  same machine can listen there first, and would read the token.
- The bound of sixteen requests is on one call, and a multicast holds a payload and a report for each
  of its targets. Cancelling a send loses the reports of what went out.
