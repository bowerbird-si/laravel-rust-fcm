# Design

Internal notes for maintainers: the spec, decisions, the threat model, plans. Not published on the docs
site.

- `decisions/`: one file per decision (`0001-<slug>.md`): context, decision, consequences.
- `threat-model.md`: the secrets, the trust boundaries and the controls. The package is
  security-sensitive: it holds a private key and signs with it.
- `fuzzing.md`: one target per parser of untrusted input, and the recorded runs.
