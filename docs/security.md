# Security

Where the secrets go, what the package checks, and what the application still has to do. To report a vulnerability, see [the security policy](../SECURITY.md).

## Assets

| Asset | What it is | Who may see it |
| --- | --- | --- |
| The service-account key | The private key that signs the request for an access token. Whoever holds it can send messages as the project. | Nobody outside the process: not the logs, not an error, not `Debug`. |
| The access token | What the key is exchanged for. It lets the holder send messages for about an hour. | FCM, in the header of each send. Over TLS, except to an address that is `http` on a loopback address, where it is in clear. A transport the application supplies receives every request, token included. The package's own errors and `Debug` output never hold it. |
| Device tokens | Which devices receive messages. They are identifiers, and personal data where a device is a person's. | FCM, and the application's own records. |

## Trust boundaries

- **The key** is the application's to provide: a file, read when the sender is made, or JSON kept in the configuration. The package checks that it is a service-account key before it uses any of it.
- **The replies of FCM and of the token endpoint** come from the network. They are read as JSON, cut at 64 KiB, and never cause a panic: a reply that is not a success becomes a failure in a report, or an error, and a success is returned.
- **The message** is the application's. Its data keys are checked against FCM's rules, its target fields are read to address the request, and its Apple options are read to add the two APNs fields. Nothing in it is executed.
- **Configuration** is the application's: the endpoints, the timeouts, the senders.

## What the package enforces

- **The key never leaves the process, and the package never shows it.** What goes to the token endpoint is the assertion the key signs. `Debug` of the configuration shows neither a key nor an address nor an entry of `FCM_SENDERS`: a key given as JSON is `Credentials::Json([not shown])`, a key given as a path shows the path, the entries of `FCM_SENDERS` are counted and the senders added in code are named. An error about the key names the field and never a value. An entry of `FCM_SENDERS` has to be `name=path` with a name that is one and a path that is one: the JSON of a key, put there by mistake, is refused and never repeated. The error for a key file that cannot be read names no path.
- **The project id is checked before it goes into a URL.** Six to thirty lowercase letters, digits and hyphens, starting with a letter. The assertion carries the account's email as `iss` and, when the file has one, the key's id as `kid`. The project id is in the URL of every send to FCM.
- **An endpoint is `https`, or `http` on a loopback address written as an address.** The client posts the access token to the FCM endpoint, and the assertion to the token endpoint, so a name is not accepted for `http`: `localhost` is resolved by the system, and a wrong resolution would send the secret somewhere else. An address with a user and a password, a query or a fragment is refused, and the refusal says what is wrong without the address.
- **The HTTP client of the adapter is the package's own.** Nothing of the application's client applies to its requests: no hook, no fake and no setting can read them. A request is never redirected. A request to an address that is `http` on a loopback address goes out without a proxy the environment names, whichever of the two endpoints is on loopback: it is in clear, and the proxy would read the token. A request to any other address, an `https` address on loopback included, keeps the proxies.
- **The access token is time-bound and cached.** One token per sender is held in memory and reused until a minute before it expires, and for at most a day after it was fetched. It is taken only when a request can carry it: ASCII letters, digits and `-._~+/`, then `=`, and at most 4 KiB. A sender that is never used again keeps its last token in memory until the process ends.
- **A token FCM refused is dropped from the cache.** When FCM answers `401` without the reason `THIRD_PARTY_AUTH_ERROR`, and the request goes once more with the next token the endpoint gives: at most twice on the wire. When the endpoint gives the same token again, or refuses the new one too, the request is not repeated and no refused token is kept. The package cannot tell a token the endpoint gives again from a new one: the next send carries it. A `401` for the Apple or the web push credentials is not about the token: the token stays and the refusal is reported.
- **The token endpoint is the application's setting.** The key file's own `token_uri` is not read: a file cannot decide where the signed assertion is posted.
- **Requests end.** Connecting and each whole request have a timeout, in the adapter.
- **A reply is read within bounds.** A body over 64 KiB is refused by every reader, whatever it answers, and its text is not quoted. Only a `2xx` says FCM took the message. A `Retry-After` header that is neither a number of seconds nor an HTTP date gives no wait; the reader is lenient, and takes a fractional or an exponential number of seconds, an impossible date and trailing words.
- **What the endpoints say is bounded, and repeats no secret in the package's own output.** A failure's message quotes FCM's reply and `errors()` its JSON; an error quotes the token endpoint's words, each cut at 300 characters and without line separators. Neither repeats the access token or the signed assertion, whatever their spelling: a JSON escape is decoded and left out, a token of digits is left out of a number, and the name of a member is treated like its value. What FCM sends back for a success it took is returned as it was; if it quotes the token, none of it is returned, and the report says so. What is recognised is the token as it was sent, in one piece: a reply that splits it over two strings, or changes it, is not recognised.
- **`Debug` of a request shows where it goes and how long it is; of a reply, the status and the lengths.** No header, by name or value, and no body. A transport that prints what it carries with `Debug` shows nothing else. A transport the application supplies can read the request's fields, token included: that is its to not log.
- **The topic a notifiable is routed to is the only target on the wire.** PHP sends the message as it stands, options included. Here `token`, `condition` and `fid` are left out of it, so one target field is on the wire and a producer of message options cannot put another there. What FCM makes of a message that names several is not asked.
- **In production the application does not boot without a default sender that can be made.** That checks the key file and the settings; it does not ask Google. The key of every other sender is read when the senders are made too, and a send that names a sender whose key could not be read fails with the reason. Outside production the application boots without a default sender, and a send fails with the reason instead of reaching for a key it does not have.
- **No telemetry.** The package contacts FCM and the token endpoint, and nothing else.
- **No `unsafe`.**

## What the application still has to do

- **Keep the key file private.** Readable by the service only. Give it as a path (`FCM_CREDENTIALS=/etc/laravel/service-account.json`) rather than as JSON in the environment, where a process listing or a dump of the environment could show it. A key given as JSON stays in the configuration.
- **Never log the key or the access token.** The package's own messages and `Debug` output never hold either. A transport you write sees the token: do not print what it carries. What FCM and the token endpoint say is quoted in a failure's message and in its `errors()`: a reply can say anything, so do not treat them as trusted text, and think before logging them.
- **Decide who may send.** A route that triggers a notification must be authenticated and authorized like any other write.
- **Check that a device token belongs to its user.** The app on the device gets its token from Firebase and sends it to you. A token stored for the wrong user delivers that user's notifications to someone else's device.
- **Treat topics as public to the project.** Whoever can send to the project can send to any topic. A topic per user is a name others can guess: `user-42` is not a secret. Use topics for news that all subscribers may see.
- **Drop only the devices FCM said are not registered.** A `NotificationFailed` event with `is_unregistered_token()` names a token to remove: FCM answered `404` with the reason `UNREGISTERED` in a detail it types as its error. `is_unknown_token()` is PHP's rule: any `404`, which a gateway or a wrong project answers as well, and a sender mismatch, which says the token belongs to another project and is in order there. See [Forget expired tokens](cookbook.md#forget-expired-tokens).
- **Mind what a message holds.** A push notification's title and body are shown on the lock screen by default. Put the details in `data`, and let the app fetch them.
- **Set a strong `APP_KEY`.** A queued notification stores its route and its message, encrypted with the application key. That includes device tokens.
- **Treat device tokens as personal data** in your records: they identify a device, and so a person. The `Debug` output of a report, of an event and of a message holds the token of its target: do not log them where logs are shared.

## Testing

The fake of the package sends nothing and needs no key: `laravel_rust_fcm::testing::fake()`. Never put a real service-account key in a test or a fixture. The repository's own fixtures use a synthetic key that was generated for them and belongs to no project; see [the conformance README](../conformance/README.md).
