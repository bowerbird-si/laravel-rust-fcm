# Security

Where the secrets go, what the package checks, and what the application still has to do. To report a vulnerability, see [the security policy](../SECURITY.md).

## Assets

| Asset | What it is | Who may see it |
| --- | --- | --- |
| The service account’s `private_key` field | The private key signs the request for an access token. Whoever holds it can send messages as the project. | Only this process. The package keeps this field out of logs, errors and `Debug`. |
| The access token | What the key is exchanged for. It lets the holder send messages for about an hour. | FCM, in the header of each send. Over TLS, except to an address that is `http` on a loopback address, where it is in clear. A transport the application supplies receives every request, token included. The package's own errors and `Debug` output never hold it. |
| Device tokens | Which devices receive messages. They are identifiers, and personal data where a device is a person's. | FCM, and the application's own records. |

## Trust boundaries

- **The key** is the application's to provide: a file, read when the sender is made, or JSON kept in the configuration. The package checks that it is a service-account key before it uses any of it.
- **The replies of FCM and of the token endpoint** come from the network. They are read as JSON, cut at 64 KiB, and never cause a panic: a reply that is not a success becomes a failure in a report, or an error, and a success is returned.
- **The message** is the application's. Its data keys are checked against FCM's rules, its target fields are read to address the request, and its Apple options are read to add the two APNs fields. Nothing in it is executed.
- **Configuration** is the application's: the endpoints, the timeouts, the senders.

## What the package enforces

- **The `private_key` field stays in the process.** The token endpoint receives the signed
  assertion. `Debug` of `Credentials` identifies the variant without its contents. `Debug` of
  `FcmConfig` counts the entries of `FCM_SENDERS` and names senders added in code. Entries of
  `FCM_SENDERS` use `name=path`. A malformed entry or inaccessible key file produces an error
  without quoting its contents or path.
- **The project id is checked before it goes into a URL.** Six to thirty lowercase letters, digits and hyphens, starting with a letter. The assertion carries the account's email as `iss` and, when the file has one, the key's id as `kid`. The project id is in the URL of every send to FCM.
- **An endpoint is `https`, or `http` on a loopback address written as an address.** The client posts the access token to the FCM endpoint, and the assertion to the token endpoint, so a name is not accepted for `http`: `localhost` is resolved by the system, and a wrong resolution would send the secret somewhere else. An address with a user and a password, a query or a fragment is refused, and the refusal says what is wrong without the address. An address that passed is not held back after that: `Endpoints` shows it in `Debug`, and a transport's error may repeat the URL it could not reach. What an address can hold is a host and a path.
- **The HTTP client of the adapter is the package's own.** Nothing of the application's client applies to its requests: no hook, no fake and no setting can read them. A request is never redirected. A request to an address that is `http` on a loopback address goes out without a proxy the environment names, whichever of the two endpoints is on loopback: it is in clear, and the proxy would read the token. A request to any other address, an `https` address on loopback included, keeps the proxies.
- **The access token is time-bound and cached.** One token per sender is held in memory and reused until a minute before it expires, and for at most a day after it was fetched. It is taken only when a request can carry it: ASCII letters, digits and `-._~+/`, then `=`, and at most 4 KiB. A sender that is never used again keeps its last token in memory until the process ends.
- **A token FCM refused is dropped from the cache.** When FCM answers `401` without the reason `THIRD_PARTY_AUTH_ERROR`, the token is dropped and asked for again. When the endpoint gives another, the request goes once more with it: at most twice on the wire. When it gives the same token again, or none, the request is not repeated and no refused token is kept. When FCM refuses the new token as well, that refusal is reported. The package cannot tell a token the endpoint gives again from a new one: the next send carries it. A `401` with a typed FCM `THIRD_PARTY_AUTH_ERROR` detail is reported without invalidation for that response. Another `401` in the same batch can still invalidate the shared token.
- **The token endpoint is the application's setting.** The key file's own `token_uri` is not read: a file cannot decide where the signed assertion is posted.
- **Requests end.** Connecting and each whole request have a timeout, in the adapter.
- **A reply is read within bounds.** A body over 64 KiB is refused by every reader, whatever it answers, and its text is not quoted. Only a `2xx` says FCM took the message. A `Retry-After` header gives no wait when it can be read neither as a number of seconds nor as an HTTP date, or when its arithmetic would overflow: a number too large for a `Duration`, a year outside 1970 to 9999, a day outside 1 to 31. A gateway `502` defaults to a 30-second wait when the header supplies no usable delay. The reader is lenient otherwise: it takes a fractional or an exponential number of seconds, an hour, minute or second out of its range, and words after the date.
- **Endpoint diagnostics are bounded and redacted.** A failure can quote the UTF-8 reply in its
  message and the parsed JSON in `errors()`. A body with invalid UTF-8 is omitted. Matching member
  names in the parsed JSON are redacted and kept distinct. Matching scalar spellings are replaced
  with a string, and unaffected values keep their type. The token endpoint's error and description
  are each limited to 300 characters and omit line separators. The readers recognize a contiguous
  token as sent or as decoded or written in a JSON string. A successful response that quotes the
  token is withheld, as indicated by `is_withheld()`. The token classifications are computed before
  redaction. `is_invalid_token()` uses PHP's message pattern, which also matches text such as
  “invalid invoice for this token”.
- **`Debug` of a request shows where it goes and how long it is; of a reply, the status and the lengths.** No header, by name or value, and no body. A transport that prints what it carries with `Debug` shows nothing else. A transport the application supplies can read the request's fields, token included: that is its to not log.
- **The topic a notifiable is routed to is the only target on the wire.** PHP sends the message as it stands, options included. Here `token`, `condition` and `fid` are left out of it, so one target field is on the wire and a producer of message options cannot put another there. What FCM makes of a message that names several is not asked.
- **In production the application does not boot without a default sender that can be made.** That checks the key file and the settings; it does not ask Google. The key of every other sender is read when the senders are made too, and a send that names a sender whose key could not be read fails with the reason. Outside production the application boots without a default sender, and a send fails with the reason instead of reaching for a key it does not have.
- **No telemetry.** The package contacts FCM and the token endpoint, and nothing else.
- **No `unsafe`.**

## What the application still has to do

- **Keep the key file private.** Readable by the service only. Give it as a path (`FCM_CREDENTIALS=/etc/laravel/service-account.json`) rather than as JSON in the environment, where a process listing or a dump of the environment could show it. A key given as JSON stays in the configuration.
- **Keep credentials out of logs.** `ServiceAccount` displays the project and `client_email` in
  `Debug`, while the assertion includes `client_email` and the optional `private_key_id`. The package
  redacts the `private_key` field. A custom transport receives requests with the access token or
  assertion. Treat endpoint diagnostics as untrusted text. A transport error may show an endpoint
  host and path, and a missing sender error names the sender the message asked for.
- **Decide who may send.** A route that triggers a notification must be authenticated and authorized like any other write.
- **Check that a device token belongs to its user.** The app on the device gets its token from Firebase and sends it to you. A token stored for the wrong user delivers that user's notifications to someone else's device.
- **Treat topics as public to the project.** Whoever can send to the project can send to any topic. A topic per user is a name others can guess: `user-42` is not a secret. Use topics for news that all subscribers may see.
- **Drop only tokens reported as unregistered.** `is_unregistered_token()` requires a `404` and
  `UNREGISTERED` in a detail typed as an FCM error. PHP's `is_unknown_token()` also matches any
  `404` or a `403` whose message is `SenderId mismatch` (case-insensitive) or whose details contain
  `errorCode: SENDER_ID_MISMATCH`, regardless of detail type. See
  [Forget expired tokens](cookbook.md#forget-expired-tokens).
- **Mind what a message holds.** A push notification's title and body are shown on the lock screen by default. Put the details in `data`, and let the app fetch them.
- **Set a strong `APP_KEY`.** A queued notification stores its route and its message, encrypted with the application key. That includes device tokens.
- **Treat device tokens as personal data** in your records: they identify a device, and so a person. The `Debug` output of a report, of an event and of a message holds the token of its target: do not log them where logs are shared.

## Testing

The fake of the package sends nothing and needs no key: `laravel_rust_fcm::testing::fake()`. Never put a real service-account key in a test or a fixture. The repository's own fixtures use a synthetic key that was generated for them and belongs to no project; see [the conformance README](../conformance/README.md).
