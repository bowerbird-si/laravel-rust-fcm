# A request to a loopback address never goes through a proxy

Date: 2026-12-11

## Context

A loopback endpoint is how a local server stands in for FCM. The request to it is in clear, and
carries the access token. The transport first dropped the proxies the environment names only when
both endpoints were on loopback. With Google's token endpoint and a loopback FCM endpoint, a proxy
named by `HTTP_PROXY` would have received the request, and a real token with it.

## Decision

Each request picks its HTTP client by its own address. When either endpoint is on loopback, the
transport is built with a second client without proxies beside the first; a request to a loopback
address goes out on that one, and a request to any other address keeps the proxies it would use.
Without the second client a loopback request is refused, not sent. `FcmTransport::new` takes the
endpoints and decides this itself, so a caller cannot get it wrong.

## Consequences

- The crate forbids `unsafe`, and setting a variable of the process takes it: `tests/proxy.rs` starts
  its own binary again with the proxy variables, and the probe runs in that child.
- An application behind a proxy that also overrides one endpoint to a loopback address keeps the
  proxy for the other endpoint.
