# Conformance

PHP is the oracle. The pinned PHP project in `php/` runs every case in `cases/` through
laravel-notification-channels/fcm 6.2.0, and through the `kreait/firebase-php` pipeline its channels send
with, then writes the results to `fixtures/`. The Rust tests compare the package's output with those fixtures
and name the case's id when one differs.

```text
conformance/
├── cases/         inputs, one case per call or scenario, each with a stable id
├── php/           the Composer project: laravel-notification-channels/fcm 6.2.0, kreait/laravel-firebase
│                  7.3.0 and what they resolve, pinned by composer.lock
│   └── generate.php  writes every fixture; the cases are the calls it makes
├── fixtures/      PHP's output, generated and committed, with provenance
└── generate.sh    the regeneration command named in parity.toml
```

## Nothing here reaches Firebase or Google

- `cases/service-account.json` and `cases/synthetic-rsa-key.pem` are a **synthetic** service account. Its
  private key was generated for this repository and belongs to no project. Every case that needs credentials
  uses it. GitHub's push protection reads a complete service-account file as a live credential, synthetic or
  not, so the key is kept beside the account's other fields and the oracle joins the two.
- Every HTTP reply is scripted. The SDK runs against a Guzzle mock handler that records each request and
  answers with the reply the case names.
- `php/freeze-time.php` freezes the clock for `google/auth`, which reads the time with an unqualified
  `time()` call from its own namespace. With the clock frozen, the assertion it signs (`iat`, `exp` and the
  signature with them) is the same at every run, and the port can sign the same assertion.
- The exceptions' converter gets a frozen clock too, so `Retry-After` is a number of seconds from it.

## The fixtures

Every case is an object with an `id`, in any fixture file but `inventory.json` and `manifest.json`. A case
that may fail is an outcome: a value, or `throws` with the class and message of PHP's exception. **A case is
one object with an `"id"`, in any fixture file but `inventory.json` and `manifest.json`.** `parity.toml` gives
that number as `[fixtures] count`, and `manifest.json` repeats it as `cases`.

A case id names its parts separated by colons: `message:data:set`, `errors:send:403-sender-id-mismatch-detail`.

| File | What PHP did |
| --- | --- |
| `inventory.json` | Every public method, property and constant the package declares, and the `Macroable` trait it uses. No cases. |
| `message.json` | `FcmMessage::toArray()` and `json_encode($message)`: every message shape, with PHP's key order. |
| `notification.json` | `Resources\Notification::toArray()`. |
| `channel.json` | `FcmChannel::send()` with a recording `Messaging` double: which client was called with which tokens, what was returned, which events were dispatched. |
| `topic-channel.json` | `FcmTopicChannel::send()` with the same double. |
| `wire.json` | The real `kreait/firebase-php` client: the method, URL, headers and exact body of each request, per message shape and target. |
| `errors.json` | The same client with scripted replies, one status and body at a time: the report's exception class, message, `errors()` and flags, and what each channel then returns, throws or dispatches. |
| `token.json` | The request `google/auth` makes for an access token with the synthetic service account: its form fields, and the JWT's header and claims. |

## Inputs

A case is JSON, with three forms for what JSON cannot hold or would make too long:

- `{"$binary_hex": "c328"}`: a string that is not UTF-8.
- `{"$notification": {"title": "…"}}`: a `Notification` made from named arguments.
- `{"$tokens": 500}`: a list of that many device tokens, `token-0001` to `token-0500`.

A message is `create` (the named arguments of `new FcmMessage(...)`) and `calls` (the fluent calls after
it, each the method and its arguments). A list of tokens longer than ten is written back as its length and
its first and last element.

## Where PHP and the port cannot agree

PHP has one type for lists and for maps. `json_encode` writes an empty map as `[]`, and a map whose keys are
whole numbers as a JSON list. The port has real maps, so it writes `{}` and keeps such keys. The tests treat an
empty list and an empty map as equal, and `fixtures/differences.json` holds the cases whose output differs for
that reason, with what the port writes instead. That file is maintained by hand: the generator never writes it.

## Regenerate

Regenerate in the pinned image (`[environment] image` in `parity.toml`), then compare:

```sh
scripts/kit parity regenerate
scripts/kit parity check     # fails if the committed fixtures differ from what PHP generates
```

Never edit a fixture by hand. The php-parity skill describes cases, diffs and differences from PHP.
