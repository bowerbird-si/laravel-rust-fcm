# Troubleshooting

Entries for the failures that come up with push notifications: a symptom, its cause, and what to do.

## Nothing is sent, and nothing fails

**Cause:** the notifiable gave no target. A notifiable whose `route()` returns `None` is skipped for that channel, without an error.

**Fix:** return `Some(DeviceTokens::one(token))`. Check that the user has a token: a user with an empty `fcm_token` gives one empty token, which is no target. A list of empty tokens only does fail the send, with `no registration tokens provided`.

For a topic, a `TopicRoute::Named` topic that is empty makes the channel skip the message, as PHP returns `null`.

## The send fails with `FCM_CREDENTIALS is not set`

**Cause:** no key was given, and the application is not in production. In production the application does not start without one.

**Fix:** set `FCM_CREDENTIALS` to the path of a service-account key file. In a test, install the fake: `laravel_rust_fcm::testing::fake().await?` needs no key.

## The application does not boot

The error names the setting:

- `FCM_CREDENTIALS is not set`, in production: give the key.
- `its `type` is not `service_account``, or a field of the key is missing: the file is not a service-account key. Download one from Google's console.
- `FCM_ENDPOINT: the endpoint is not an address the client can post a secret to: …`, or the same for `FCM_TOKEN_ENDPOINT`. The message says what is wrong: the address has to be `https`, or `http` on a loopback address written as one, without a user, a password, a query or a fragment. `http://localhost:8080` is refused. Write `http://127.0.0.1:8080`.
- `fcm.timeout and fcm.connect_timeout have to be above zero`.
- ``FCM_SENDERS entries have to be `name=path` to a service-account key file``: an entry has no `=`, no name that is one or no path, or holds the JSON of a key where a path belongs. The JSON is never repeated.
- `the sender … is named twice`: two entries give one name, or a sender added in code has the name of one.

## The send fails with `no FCM sender is named …`

**Cause:** the message names a sender with `using_client()` that was never given.

**Fix:** name it in `FCM_SENDERS` as `name=path`, or add it in `src/app.rs` with `config.section_mut::<FcmConfig>().sender(name, Credentials::file(path))`. See [Other senders](configuration.md#other-senders).

## The message fails before anything is sent

The error names what is wrong with the message, as an exception PHP throws out of the channel:

- `'from' is a reserved word and can not be used as a key in FCM data payloads`. The keys `from` and `message_type`, and any key starting with `google` or `gcm`, are FCM's. Rename the key.
- `` `data` must hold strings only``. A value of `data` is not a string.
- `` `apns.headers` must be a JSON object``, or another part of `apns`. The Apple options have a section that is not an object, such as `"headers": "10"` where `"headers": { "apns-priority": "10" }` was meant.
- `the given message is missing a target`. A message sent with `Fcm::send` names no token, topic or condition.

## FCM answered 401 or 403 for every token

**Cause:** the key or the project. The failure's kind is `AuthenticationError`.

**Fix:** check that the key is the key of the project the devices are registered in, and that the project may send: [Google's documentation for FCM](https://firebase.google.com/docs/cloud-messaging) lists what to enable on a project and what the service account needs.

A token FCM refused is dropped and asked for again. When the endpoint gives another, the request goes once more with it, so one that expired early costs one request and not the sender. When it gives the same token again, or none, the request is not repeated and the failure stays. When FCM refuses the new token as well, that failure is reported. A `401` for the Apple or the web push credentials is not about the token: check those.

## FCM answered 404 for some tokens

**Cause:** FCM answered `404`, the kind `NotFound`. When its reply says `UNREGISTERED`, FCM does not know those tokens any more: the app was uninstalled. A `404` that does not say so speaks of something else: a gateway, or a wrong project in the key. It then comes for every token at once.

**Fix:** listen for `NotificationFailed` and drop the tokens where `is_unregistered_token()` holds. A send to them never succeeds again. Where `is_unknown_token()` holds and `is_unregistered_token()` does not, drop nothing: a `404` that does not speak of the token is the network's or the project's, and a sender mismatch means the token belongs to another project, where it is in order. See [Forget expired tokens](cookbook.md#forget-expired-tokens).

## FCM answered 400 with `Invalid JSON payload received. Unknown name …`

**Cause:** a field FCM does not know, in the Android, Apple or web push options. PHP sends the same message and gets the same reply.

**Fix:** compare the option with [Google's reference for the message](https://firebase.google.com/docs/reference/fcm/rest/v1/projects.messages).

## FCM answered 429, 500, 502 or 503

**Cause:** the quota is used up, or FCM is unavailable. The kinds are `QuotaExceeded`, `ServerError` and `ServerUnavailable`. The first and the last carry a `retry_after()` when FCM says how long to wait. A `502` whose reply is not JSON, by its `Content-Type`, gets PHP's SDK's own sentence, and asks for thirty seconds when its `Retry-After` gives no wait.

**Fix:** wait for `retry_after()` and send again. The channel reports each refusal of a token as an event and the send succeeds, so the queue does not retry the notification, queued or not. To send again, keep the notification and send it once the wait has passed.

## The device shows nothing for a data-only message

**Cause:** a message with data and no notification is sent with `apns.payload.aps.content-available: 1`, which tells iOS to deliver it silently. The SDK of the PHP package does the same.

**Fix:** that is what a data-only message is for. To show something, add a notification: `.notification(Notification::new().title("…"))`.

## A queued notification never arrives

**Cause:** no queue worker is running.

**Fix:** run one. See the framework's queues guide.

## The fake refuses to install

**Cause:** `testing::fake()` installs only with `APP_ENV=testing`. A name that is merely not `production`, such as a misspelt one, does not take a fake either.

**Fix:** run the test in the testing environment.
