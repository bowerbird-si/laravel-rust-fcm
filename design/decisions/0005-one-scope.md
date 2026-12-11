# One scope

Date: 2026-12-11

## Context

The SDK the PHP package sends through asks for an access token with eight Google scopes, for all
the Firebase products it covers: IAM, cloud-platform, firebase, the database, messaging, remote
config, userinfo.email and securetoken. A package that only sends messages needs one of them.

## Decision

The assertion asks for `https://www.googleapis.com/auth/firebase.messaging` alone. Everything else
in the request is the PHP library's: the JWT header, the order of the claims, `exp` an hour ahead and
`iat` a minute back, the form body and the headers.

## Consequences

- A token taken from this package cannot reach the database or the remote config of the project.
- `token.json` holds the assertion `google/auth` signed with the same key at the same moment, with
  the port's scope and with the SDK's eight. The port's assertion equals the first, byte for byte:
  RS256 is deterministic.
- The scope of the assertion does not narrow what the key itself may do; the threat model says so
  under residual risks.
