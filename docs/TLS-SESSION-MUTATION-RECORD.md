# Mutation record: `src/server/tls.rs`, `session_manager.rs` and `mtls.rs`

`cargo mutants --file <file> --jobs=1 -- --locked --lib`, base `bbcea73` (before the tests below).
`--list` counted 27 for `tls.rs`, 30 for `session_manager.rs` and 9 for `mtls.rs` (a count above 0, so the selection matched).

| File | Tested | Caught | Missed | Unviable | Timeouts |
|---|---|---|---|---|---|
| `tls.rs` | 27 (32 min) | 12 | 4 | 11 | 0 |
| `session_manager.rs` | 30 (47 min) | 28 | 1 | 1 | 0 |
| `mtls.rs` | 9 (18 min) | 8 | 0 | 1 | 0 |

Missed, and the test that now covers each (each written known-bad first: the break by hand, the test red by name; then the
code restored and the test green; this is a hand break, not a second `cargo mutants` run):

| Mutant | Test | Red under the break |
|---|---|---|
| `tls.rs:55` delete the `Io` arm in `pem_error` | `a_certificate_path_that_cannot_be_opened_is_an_io_error_not_a_bad_certificate` | yes, only it |
| `tls.rs:150` `<` to `<=` in `crl_is_stale` | `a_crl_is_stale_only_after_its_next_update_not_at_it` | yes, only it |
| `tls.rs:279` delete the `NoItemsFound` arm in `load` | `a_key_file_with_no_key_says_so` | yes, only it |
| `tls.rs:282` delete the `Io` arm in `load` | `a_key_path_that_cannot_be_read_is_an_io_error_not_a_bad_key` | yes, only it |
| `session_manager.rs:61:44` `!=` to `==` in `remove_session` | `removing_a_session_drops_that_clients_subscriptions_and_no_ones_else` | yes, only it |

Not re-run: the full `cargo mutants` over the two files after these tests. The tests are shown to fail under each break by hand only.
`crl_is_stale_at` is a private seam that takes the time; `crl_is_stale` calls it with the current time, so behaviour is unchanged.
The certificate-path test uses a directory on Windows and a file with no read permission on Unix, and does nothing when that
permission is not enforced (running as root).
