# FCM threat model

The package sends messages to Firebase Cloud Messaging for a Firebase project. Its secrets are the
service-account key and the access token made from it: whoever holds either can send messages as the
project. Its untrusted input is what comes back from the network, and the JSON an application puts in a
message.

## Trust boundaries

- **The key file** is the application's to provide. It is read once, when a sender is made, and checked
  before any of it is used: `type` has to be `service_account`, and `project_id`, `client_email` and
  `private_key` have to be there. It is the only place the package reads a secret from.
- **FCM and the token endpoint** are network peers. Their replies arrive over TLS and are read as
  untrusted: any bytes, any status, any header.
- **The application** builds the messages and names the senders. Its code can put any JSON in a
  message's options; the processors that add the APNs fields run over it.
- **The environment** gives the settings: the endpoints, the timeouts, the names of other senders.

## Assets

| Asset | Who may see it |
| --- | --- |
| The service-account key | Nobody. Not a log, not an error, not `Debug`. |
| The access token | FCM, over TLS. Not a log. |
| Device tokens | FCM and the application's records. They are identifiers, and personal data where a device is a person's. |

## Controls

### The key and the token

- `Debug` of `Credentials` prints a path, or `[not shown]`. An error about the key names the field and
  never holds a value: `ServiceAccount::from_json` returns fixed sentences, and `ConfigError` wraps
  those. `the_key_is_never_shown` puts a marker in a key and looks for it in the configuration's
  `Debug`, in the service's, and in the error.
- The private key is parsed once into `rsa::PrivateKey`, which zeroes itself when it is dropped. The
  text of the key is not kept: `from_json` takes a `&str` the caller owns, and a file is read into a
  `String` that is dropped after the parse.
- The project id is checked against Google's rule before it is put in the URL of every send:
  six to thirty lowercase letters, digits and hyphens, starting with a letter and not ending in a
  hyphen. Nothing else from the key file reaches a URL.
- The access token is asked for with one scope, `https://www.googleapis.com/auth/firebase.messaging`.
  The assertion is the one `google/auth` makes: the token fixture is byte for byte the assertion the
  PHP library signed.
- One token per sender is held in memory, in a `Zeroizing` string, and reused until a minute before it
  expires (`REFRESH_MARGIN`). Two sends that start at the same moment can both find the cache empty
  and both ask; the endpoint answers both.
- The token endpoint comes from the configuration and never from the key file: a file cannot decide
  where the signed assertion is posted.
- The access token is a return value of `Client::access_token`, for a caller that carries its own
  requests. The client never puts it anywhere else, and `HttpRequest` is not printed by the package.

### Requests

- One HTTP client per sender, built from the settings when the sender is made. It is the package's own:
  no hook, no setting and no fake of the application's client applies to it. Redirects are off, and so
  are the HTTP library's own retries, so one attempt puts at most one request on the wire.
- The client is built with the framework's TLS provider, installed when the process has none.
- An endpoint is `https`, or `http` on a loopback address written as an address. A name is not accepted
  for `http`: which machine `localhost` stands for is the system's to say, and a wrong answer would post
  the token somewhere else in clear. An address with a user and a password, a query or a fragment is
  refused. When both endpoints are on loopback, no proxy the environment names is used.
- `FCM_TIMEOUT` bounds one request and `FCM_CONNECT_TIMEOUT` the connection. Both are checked at boot.
- A multicast keeps sixteen requests in flight, in rounds of the 500 tokens of `TOKENS_PER_REQUEST`.

### Replies

- A body is read up to 64 KiB and one byte more; past the cap the read stops and the client refuses the
  reply (`Error::InvalidResponse`).
- A failure is read from the status and the body with `SendError::from_reply`. A body that is not JSON
  gives its text as the message. A `Retry-After` header that is not a number of seconds or an HTTP
  date is ignored; a number too large for a `Duration`, a year outside 1970 to 9999, and an hour,
  minute or second that overflows are ignored too (`retry_after_is_seconds_or_a_date`).
- A reply to a send is read only from a status under 400, as one JSON object or list (`read_reply`).
  Anything else fails the send, as the exception PHP throws for it.
- The token endpoint's reply is read only from status 200, with a non-empty `access_token` and an
  `expires_in` (`read_token_reply`). The endpoint's `error_description` is cut at 300 characters
  before it goes into an error.
- The parsers are fuzzed; see [fuzzing](fuzzing.md).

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
- Drop the tokens FCM does not know, from the `NotificationFailed` event.
- Keep the details of a message out of its title and body, which the lock screen shows.

## Residual risks

- A queue worker stores a notification's route and message encrypted with `APP_KEY`. A weak key
  exposes the device tokens in them.
- The access token lives in memory for about an hour. A process dump in that hour holds it.
- A service account with wider roles than sending messages is a larger blast radius than one with the
  message role alone. The scope of the assertion does not narrow the roles of the key.
- The package trusts FCM's replies to be truthful about tokens: a `404` for a token that is fine
  costs a device its notifications. FCM's own documentation asks for the tokens to be dropped then.
