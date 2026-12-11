# The core sends through a transport

Date: 2026-12-11

## Context

The brief asks for a framework-free core that holds the message builder and the HTTP v1 client, and
for an adapter built on the framework's HTTP client. An HTTP library in the core would have decided
the runtime and the TLS stack for every user of the core.

## Decision

`laravel-rust-fcm-core` depends on no HTTP library and no runtime. `Transport` is a trait of one
async method: carry this request, return its reply or say why not. `Client<T: Transport>` builds the
requests, signs the assertion, caches the token, and reads the replies. `laravel-rust-fcm` has
`FcmTransport`, on the framework's own HTTP client, and `FcmClient` is `Client<FcmTransport>`.

## Consequences

- The core's tests use a scripted transport and need no server; the adapter's use a local one.
- A program on another runtime writes a transport and uses the core.
- A test of the core freezes the clock through `Client::with_clock`, which is how the token fixture
  is compared byte for byte.
- A caller that carries its own requests reads FCM's replies with `SendError::from_reply`,
  `read_reply` and `read_token_reply`, which the client uses itself.
