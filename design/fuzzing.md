# Fuzzing

The four `cargo-fuzz` targets are in `fuzz/`, outside the package workspace and the crate archives.
There is one for every parser of untrusted input, and each has a seed corpus committed in
`fuzz/corpus/<target>/`.

| Target | Input | What it checks |
| --- | --- | --- |
| `fcm_reply` | A status (two bytes), the value of `Retry-After` up to a line feed, and a reply's body | `SendError::from_reply`, `read_reply`, `refuses_token`, `SendError::is_unregistered_token`, `Error::without` and `quotes_token`. A failure of a status that fixes its kind is of that kind whatever the body says, a `3xx` included; a wait is read only for `429`, `502` and `503`; the failure's words are the reply's, or the package's own sentence for a body past the cap or a `502` from a gateway; a send's reply is read only from a `2xx`, within the cap, as one JSON object or list, and comes back unchanged; a `401` refuses the token unless a detail FCM types as its error names `THIRD_PARTY_AUTH_ERROR`, and a body past the cap is a refusal; a failure says a device is not registered only for a `404` whose typed detail names `UNREGISTERED`; and the failure is read once more with the first word of the body taken for the token: the token is gone from the message and from the JSON, and the kind, the wait and the two classifications are as they were. |
| `token_reply` | A status (two bytes) and the token endpoint's body | `read_token_reply`. A token is read only from status 200, a body within the cap, an `access_token` in the bearer syntax of RFC 6750 and no longer than 4 KiB, and an `expires_in`; the token comes back unchanged and the lifetime is capped at a day. |
| `message_payload` | JSON, read as an `FcmMessage` | `payload`, `validate`, `to_token` and `to_topic`: the processors that add the two APNs fields run over options of any shape. What comes out is one JSON object; a message refused one way is refused the other; a multicast's token and a route's topic each replace every other target, `fid` included, and writing a message again changes nothing. |
| `service_account` | The text of a key file | `ServiceAccount::from_json`. A key is read only when it says it is a service account and its project id follows Google's rule; the project read back is the file's own; `Debug` never holds the key's own text. |

Run each from the repository root, with AddressSanitizer. libFuzzer adds each input it finds to the
first directory it is given, so run from a copy of the seeds: the committed ones stay as they are.

```sh
WORK=$(mktemp -d)
cp -r fuzz/corpus "$WORK/corpus"
cargo +nightly fuzz run fcm_reply -- "$WORK/corpus/fcm_reply" -max_total_time=120 -print_final_stats=1
cargo +nightly fuzz run token_reply -- "$WORK/corpus/token_reply" -max_total_time=120 -print_final_stats=1
cargo +nightly fuzz run message_payload -- "$WORK/corpus/message_payload" -max_total_time=120 -print_final_stats=1
cargo +nightly fuzz run service_account -- "$WORK/corpus/service_account" -max_total_time=120 -print_final_stats=1
```

## Recorded runs

Linux x86_64, rustc 1.102.0-nightly (5f4effd57 2026-11-13), cargo-fuzz 0.13.2, AddressSanitizer,
`-max_total_time=120`, two build jobs.

The last runs are on the package code of `ed51039`, after the fourth round of the release gate reviews.
No package code changed after them.

| Target | Time, UTC, 11 December 2026 | Executions | Edges covered | Features | Corpus inputs | Result |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `fcm_reply` | 16:02 | 412,002 | 3,140 | 12,969 | 2,388 | No crash |
| `token_reply` | 16:04 | 4,173,300 | 1,626 | 7,964 | 1,856 | No crash |
| `message_payload` | 16:06 | 4,873,795 | 2,547 | 8,689 | 2,541 | No crash |
| `service_account` | 16:08 | 3,081,629 | 3,136 | 9,293 | 1,841 | No crash |

The same four targets ran five times earlier that day. Each found nothing but the one before the last,
which stopped on the case the next section tells: it is the last column.

| Target | On the tree of `c0d6260` | Around `96dad4b` | On `32a7f04` | On `f67fd11` | On `ba4a9e0` |
| --- | ---: | ---: | ---: | ---: | ---: |
| `fcm_reply` | 1,308,726 | 1,237,929 | 1,283,944 | 837,191 | about 415,032, then a crash |
| `token_reply` | 4,148,635 | 3,992,808 | 3,724,698 | 3,915,083 | 3,956,834 |
| `message_payload` | 6,013,382 | 4,668,347 | 5,467,317 | 5,361,906 | 5,925,613 |
| `service_account` | 2,562,382 | 3,158,828 | 3,171,898 | 3,256,052 | 3,268,632 |

The second column is the first round of fixes. `message_payload` and `service_account` ran on
`96dad4b` itself; `fcm_reply` and `token_reply` on the package code of `96dad4b` as it stood before one
rename they do not reach (the size of the key in `credentials.rs` is read with `bit_width`, where it
was read with the `bits` of the release before, and the number is the same). The first run is recorded as
the tree of `c0d6260`: its log does not name the commit. The fewest executions of one target in a run
were 412,002, in the last one.

The oracles changed with the package between the runs:

- `fcm_reply` took a reply from any status under 400 for a success, as the package did. Both read a
  success from a `2xx` only now, and the oracle checks that a body past the cap is not quoted.
- `token_reply` took any non-empty token and any lifetime. Both read the bearer syntax, the length and
  the cap on the lifetime now; two seeds carry a token with a line feed and a lifetime that never ends.
- `message_payload` checks that the topic of a route leaves no other target, as `to_topic` does.
- Since the third round `fcm_reply` runs two readers more, `refuses_token` and `is_unregistered_token`,
  each against an independent reading of the same bytes, and both read a reason only from a detail
  FCM types as its error.
- Since the fourth round `fcm_reply` reads a failure once more with the first word of the body taken for
  the token, through `Error::without`, and `quotes_token` against a reading of its own;
  `message_payload` checks that `fid` is left out. Two of its expectations were its own and are the
  package's now: a `404` reason read from a body past the cap, and the cap's sentence expected from a
  `502` that is a gateway's page here, since no content type comes with a reply.

## What the targets' own writing led to

- `retry_after` read `1e300` seconds with `Duration::from_secs_f64`, which panics on a value too large
  for a `Duration`, and `http_date` multiplied a year and an hour read from the header without a check.
  Both now give no wait, and `retry_after_is_seconds_or_a_date` has the cases.
- Two targets stopped on an assertion of the oracle, not of the package. `service_account` flagged
  the text of a key that the input had put in the account's email as well, which `Debug` shows on
  purpose: the oracle now leaves such a line alone. `fcm_reply` indexed a map by a missing key and
  panicked on its own seed `{"error":{}}`: the oracle reads the field with `get`.
- In the run on `ba4a9e0` `fcm_reply` found a bearer left in a message. The text of the reply had the
  token as the `t` of `\t` and what followed it, and what was parsed had a tab and the rest: nothing
  there was the token to take out, and the quote written back had it again. `redact` looks at each
  string's quote now, `the_letter_of_an_escape_does_not_spell_the_token_with_what_follows` has the case,
  and the seed `token_escape` is that input.

The committed seeds are the ones written for the targets, 24 for `fcm_reply`, 13 for `token_reply`,
9 for `message_payload` and 9 for `service_account`, and five more for `fcm_reply` that carry a token or
the escape above. Each run started from a copy of the seeds its tree had: `token_reply` had 11 at
`c0d6260`.
