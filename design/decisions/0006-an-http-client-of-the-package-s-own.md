# An HTTP client of the package's own

Date: 2026-12-11

## Context

The requests carry the access token, and the token request carries the signed assertion. Going
through the application's HTTP client would let a hook or a setting of the application read them,
and the framework's fake would be able to answer a send.

## Decision

`FcmTransport` builds one HTTP client from the settings when a sender is made. It is the package's
own: redirects are off, the library's own retries are off, and the framework's HTTP fake cannot see
a request. An endpoint has to be `https`, or `http` on a loopback address written as an address;
with a user and a password, a query or a fragment it is refused. When both endpoints are on loopback,
the proxy settings of the environment are ignored. The framework's TLS provider is installed when
the process has none.

## Consequences

- Nothing in the application can answer a send in FCM's place. The package has its own fake, at the
  channel.
- A test that needs FCM's answer runs a local server: `tests/support/server.rs`.
- `http://localhost:8080` is refused and `http://127.0.0.1:8080` is not: which machine a name stands
  for is the system's to say.
- The package names one dependency it would not otherwise need: `rustls`, to install the provider.
