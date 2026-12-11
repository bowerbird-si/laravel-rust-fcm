# Security

Where the secrets go, what the package checks, and what the application still has to do. To report a vulnerability, see [the security policy](../SECURITY.md).

## Assets

| Asset | What it is | Who may see it |
| --- | --- | --- |
| The service-account key | The private key that signs the request for an access token. Whoever holds it can send messages as the project. | Nobody: not the logs, not an error, not `Debug`. |
| The access token | What the key is exchanged for. It lets the holder send messages for about an hour. | FCM, over TLS. Not the logs. |
| Device tokens | Which devices receive messages. They are identifiers, and personal data where a device is a person's. | FCM, and the application's own records. |

## Trust boundaries

- **The key file** is the application's to provide. The package reads it when the sender is made, and checks that it is a service-account key before it uses any of it.
- **FCM's replies** come from the network. They are read as JSON, cut at 64 KiB, and never cause a panic: a reply of any shape becomes a failure in a report, or an error.
- **The message** is the application's. It is checked against FCM's rules for the data keys, and written as JSON; nothing in it is executed or interpreted.
- **Configuration** is the application's: the endpoints, the timeouts, the senders.

## What the package enforces

- **The key is never shown.** `Debug` of the configuration prints `Credentials::Json([not shown])`; an error about the key names the field and never a value. A key file is read once, when the sender is made.
- **The project id is checked before it goes into a URL.** It has to be six to thirty lowercase letters, digits and hyphens, starting with a letter. Nothing else of the key file is put on the wire.
- **An endpoint is `https`, or `http` on a loopback address written as an address.** The client posts the access token to it, so a name is not accepted for `http`: `localhost` is resolved by the system, and a wrong resolution would send the token somewhere else. An address with a user and a password, a query or a fragment is refused.
- **The HTTP client is the package's own.** Nothing of the application's client applies to its requests: no hook, no fake and no setting can read them. A request is never redirected, and when both endpoints are on loopback no proxy the environment names is used, so a local test server gets the request directly.
- **The access token is time-bound and cached.** One token per sender is held in memory and reused until a minute before it expires. It is asked for with one scope, `https://www.googleapis.com/auth/firebase.messaging`.
- **The token endpoint is the application's setting.** The key file's own `token_uri` is not read: a file cannot decide where the signed assertion is posted.
- **Requests end.** Connecting and each whole request have a timeout.
- **A reply is read within bounds.** A body over 64 KiB is refused, and a `Retry-After` header that is not a number of seconds or an HTTP date is ignored.
- **Production fails closed.** Without a usable key the application does not boot in production. Elsewhere it boots, and a send fails with the reason instead of reaching for a key it does not have.
- **No telemetry.** The package contacts FCM and the token endpoint, and nothing else.
- **No `unsafe`.**

## What the application still has to do

- **Keep the key file private.** Readable by the service only. Give it as a path (`FCM_CREDENTIALS=/etc/laravel/service-account.json`) rather than as JSON in the environment, where a process listing or a dump of the environment could show it.
- **Never log the key or the access token.** The package's own messages never hold either; do not print the configuration beyond its `Debug`, or the request a transport carries.
- **Decide who may send.** A route that triggers a notification must be authenticated and authorized like any other write.
- **Check that a device token belongs to its user.** The app on the device gets its token from Firebase and sends it to you. A token stored for the wrong user delivers that user's notifications to someone else's device.
- **Treat topics as public to the project.** Whoever can send to the project can send to any topic. A topic per user is a name others can guess: `user-42` is not a secret. Use topics for news that all subscribers may see.
- **Drop the tokens FCM does not know.** A `NotificationFailed` event with `is_unknown_token()` names a token to remove. See [Forget expired tokens](cookbook.md#forget-expired-tokens).
- **Mind what a message holds.** A push notification's title and body are shown on the lock screen by default. Put the details in `data`, and let the app fetch them.
- **Set a strong `APP_KEY`.** A queued notification stores its route and its message, encrypted with the application key. That includes device tokens.
- **Treat device tokens as personal data** in your records: they identify a device, and so a person. A report's and an event's `Debug` output hold the token of their target: do not log them where logs are shared.

## Testing

The fake of the package sends nothing and needs no key: `laravel_rust_fcm::testing::fake()`. Never put a real service-account key in a test or a fixture. The repository's own fixtures use a synthetic key that was generated for them and belongs to no project; see [the conformance README](../conformance/README.md).
