# Fuzzing

The four `cargo-fuzz` targets are in `fuzz/`, outside the package workspace and the crate archives.
There is one for every parser of untrusted input, and each has a seed corpus committed in
`fuzz/corpus/<target>/`.

| Target | Input | What it checks |
| --- | --- | --- |
| `fcm_reply` | A status (two bytes), the value of `Retry-After` up to a line feed, and a reply's body | `SendError::from_reply` and `read_reply`. A failure of a status that fixes its kind is of that kind whatever the body says; a wait is read only for `429`, `502` and `503`; the failure's words are the reply's, or the sentence PHP writes for an HTML page from a gateway; a send's reply is read only from a status under `400`, within the size cap, as one JSON object or list, and comes back unchanged. |
| `token_reply` | A status (two bytes) and the token endpoint's body | `read_token_reply`. A token is read only from status 200 and a body that holds a non-empty `access_token` and an `expires_in`, and comes back unchanged. |
| `message_payload` | JSON, read as an `FcmMessage` | `payload`, `validate` and `to_token`: the processors that add the two APNs fields run over options of any shape. What comes out is one JSON object; a message refused one way is refused the other; a multicast's target replaces every other at the end, and writing a message again changes nothing. |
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

| Target | Date | Executions | Edges covered | Features | Corpus inputs | Result |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `fcm_reply` | 11 December 2026 | 1,308,726 | 2,190 | 9,308 | 2,020 | No crash |
| `token_reply` | 11 December 2026 | 4,148,635 | 1,530 | 7,673 | 1,905 | No crash |
| `message_payload` | 11 December 2026 | 6,013,382 | 2,484 | 8,572 | 2,586 | No crash |
| `service_account` | 11 December 2026 | 2,562,382 | 3,117 | 9,247 | 1,627 | No crash |

All four ran on the working tree of 11 December 2026 that the commits of that day record. No package
code changed after the runs.

These runs follow two fixes the targets' own writing led to:

- `retry_after` read `1e300` seconds with `Duration::from_secs_f64`, which panics on a value too large
  for a `Duration`, and `http_date` multiplied a year and an hour read from the header without a check.
  Both now give no wait, and `retry_after_is_seconds_or_a_date` has the cases.
- Two targets stopped on an assertion of the oracle, not of the package. `service_account` flagged
  the text of a key that the input had put in the account's email as well, which `Debug` shows on
  purpose: the oracle now leaves such a line alone. `fcm_reply` indexed a map by a missing key and
  panicked on its own seed `{"error":{}}`: the oracle reads the field with `get`. Both ran again from
  their seeds after the fix, and their runs above are the second ones.

The first `service_account` run of the day stopped after 836,877 executions on the oracle's
assertion. It found nothing in the package, and the table does not count it.

The committed seeds are the ones written for the targets: 24 for `fcm_reply`, 11 for `token_reply`,
9 for `message_payload` and 9 for `service_account`. The runs above each started from a copy of them.
