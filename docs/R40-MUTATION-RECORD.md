# R40: first cargo-mutants run on the auth and grant code

Written 2026-12-18 by the Commy lane. Base: origin/main 96ab68a (0.34.4). Tool: cargo-mutants 27.1.0, toolchain stable.

## Settings (written in each record, as ROADMAP R40 requires)

- `--jobs=1`, `CARGO_BUILD_JOBS=2`, no rustc wrapper.
- Own target dir: `C:/Projects/commy-wt-r40-mutants-target` (not shared with any other build).
- Pass A: `--file src/server/framework_verifier.rs --file 'src/auth/**'`.
- Pass B: `--file src/persist.rs --re 'Persistence::(append_grant_op|pending_grant_ops|compact_grants|load_grants|load_grant_ops)'` (the grant code in `src/persist.rs`; the rest of that file has 99 more mutants and was not run).
- Pass C (after the new tests): the same files, `--re 'has_any|has_all|is_expired|SetupError|file_format|from_env|valid_subject'`, same jobs and target dir.

## Results

| Pass | Tested | Caught | Missed | Unviable | Timeout |
|---|---|---|---|---|---|
| A (before new tests) | 97 | 54 | 11 | 32 | 0 |
| B (before new tests) | 17 | 16 | 0 | 1 | 0 |
| C (after new tests) | 24 | 21 | 1 | 2 | 0 |

## The 11 missed in pass A (each, with the test that now kills it)

All tests are in the `tests` module of the file named. Pass C (same settings) re-ran these functions and caught 10; the 11th is equivalent.

| # | Mutant | Killed by |
|---|---|---|
| 1 | `src/auth/permissions.rs:105` `PermissionSet::has_any` -> `true` | `has_any_and_has_all_distinguish_present_from_absent` (asserts `has_any` false when none held and for an empty list) |
| 2 | `src/auth/permissions.rs:110` `PermissionSet::has_all` -> `false` | same test (asserts `has_all` true for a held permission and, vacuously, an empty list) |
| 3 | `src/auth/permissions.rs` `is_expired`: `>` -> `>=` | **killed since the clock seam:** `is_expired_at(now)` takes the clock as a parameter and `a_permission_is_valid_up_to_and_including_the_instant_it_names` tests the exact instant (and one nanosecond either side). Re-run with `--re is_expired --jobs=1`: 7 tested, 7 caught. |
| 4 | `src/server/framework_verifier.rs:47` `SetupError` `Display::fmt` -> `Ok(Default::default())` | `setup_errors_say_which_variable_and_why` |
| 5 | `framework_verifier.rs:135` `file_format`: `\|\|` -> `&&` | `file_format_is_read_from_either_auth_framework_table` (files with only `auth_tokens`, only `kv_store`) |
| 6 | `framework_verifier.rs:170` `from_env` guard `!s.is_empty()` -> `true` | `the_verifier_refuses_to_start_without_a_long_enough_master_secret` (empty variable must be `MasterSecretMissing`) |
| 7 | `framework_verifier.rs:170` guard -> `false` | same test (a set, long-enough secret must start the verifier) |
| 8 | `framework_verifier.rs:170` delete `!` | same test, both assertions |
| 9 | `framework_verifier.rs:273` `valid_subject` -> `true` | `subjects_are_bounded_and_limited_to_a_safe_alphabet` |
| 10 | `framework_verifier.rs:274` `&&` -> `\|\|` | same test |
| 11 | `framework_verifier.rs:275` `&&` -> `\|\|` | same test |

Pass B: every grant mutant was already caught. Pass C: the one survivor is the equivalent mutant above.

## The rest of `src/persist.rs` (second run, 2026-12-18)

Base: origin/main baed262 (0.34.6; `persist.rs` identical to 96ab68a except line numbers below). Settings: `--jobs=1`, `CARGO_BUILD_JOBS=2`, own target dir `C:/Projects/commy-wt-r40b-target`, `--file src/persist.rs --exclude-re 'Persistence::(append_grant_op|pending_grant_ops|compact_grants|load_grants|load_grant_ops)'` (the five grant functions were pass B above).

Result: 99 tested in 2h: 76 caught, 8 missed, 15 unviable, 0 timeouts.

| # | Mutant (line at baed262) | Killed by (in `src/persist.rs` tests) |
|---|---|---|
| 1 | 181 `PersistError` `Display::fmt` -> `Ok(Default::default())` | `a_persist_error_names_the_state_store` |
| 2-4 | 261 `open_with_audit` pending count `seq_of(k) > t`: `>` -> `==`, `<`, `>=` | `a_reopened_store_counts_only_the_ops_after_the_snapshot_as_pending` (ops 0-4 on disk, snapshot through 1 written without removing the folded ops, reopen: exactly 3 pending; the four operators give 4, 1, 1 and the right 3) |
| 5 | 435 `append_audit_tagged` `removed < 8` -> `<=` | `pruning_removes_at_most_eight_events_per_append` |
| 6-7 | 440 `removed += 1` -> `-=`, `*=` (the counter never reaches 8, so the cap is lost) | same test |
| 8 | 575 `check_audit_anchor` `seq < o` -> `<=` | **no test: equivalent.** That line runs only after `get_record` for `audit/<seq>` found nothing, so `seq` cannot be the oldest retained key `o`, which exists; `seq == o` is unreachable and `<` and `<=` give the same answer |

Re-run on the changed code (branch `persist-seam`, `--re 'PersistError|open_with_audit|append_audit_tagged|check_audit_anchor|StateKv'`, `--jobs=1`, target dir `C:/Projects/commy-wt-seam-target`): 86 tested in 79 min: 68 caught, 1 missed (#8, `persist.rs:618`, equivalent), 17 unviable. The new `StateKv` wrapper's mutants were all caught or unviable.

## The `state_storage` code (persistant B step 2, 2026-12-18)

Base: `persistant-b-step2` at 01f098e on origin/main e705cf7 (persistant 0.30.21 from crates.io). Settings: `--jobs=1`, `CARGO_BUILD_JOBS=2`, own target dir `C:/Projects/commy-wt-pb2-mut-target`, `--file src/persist.rs --re 'StateStorage|holds_files|check_layout|StateKv|registry_needs|open_storage|from_stores'`. Baseline built in 287s and passed.

Result: 39 tested in 49m: 31 caught, 2 missed, 6 unviable, 0 timeouts. The six unviable ones (`Default` is not implemented for the type) are `registry_needs`, `StateKv::open`, `open_durable`, `get_record`, `open_storage` and `from_stores` returning a default value.

| # | Mutant (line at 01f098e) | Killed by |
|---|---|---|
| 1 | 244 `holds_files`: match guard `e.kind() == NotFound` -> `true` (any read error became "no files") | `holds_files_means_a_file_at_any_depth_and_nothing_else` (a path that is a file is an error) |
| 2 | 250 `holds_files`: delete `!` in `!ft.is_dir() \|\| holds_files(..)` (an empty subdirectory counted as data) | same test (empty nested directories hold nothing) |

Both survivors were in the layout check and are now killed by one test; re-run with `--re holds_files` (same settings, output `out2`): 7 tested in 13m, 7 caught, 0 missed.

## `migrate-state` and the state-directory lock (branch `migrate-state`, from 4bdf1a4)

Settings: `cargo mutants --jobs=1 --file src/persist.rs --re 'DirLock|MigrateFailure|migrate_state|read_source|read_target|inventory|read_all|head_of|totals|sibling|Rec::|open_durable_existing|MigrationReport|MigrateError'`, `CARGO_BUILD_JOBS=2`, own target dir, through `build-slot`. Baseline first failed in the unmutated tree (exit 4: `grant_compaction` opened a second server on a directory the first still held); fixed by dropping the first server in that test, then re-run.

Result: 58 mutants, 45 caught, 7 missed, 6 unviable (80 min, output `out3`).

| # | Mutant | Killed by |
|---|---|---|
| 1-3 | `DirLock::held`: NotFound guard -> `true`, -> `false`, `==` -> `!=` | `a_source_from_before_the_lock_file_is_read_and_either_store_alone_is_enough` (a directory with no lock file is not "in use"; a lock path that cannot be opened is an error, asserted on Windows) |
| 4-5 | `Rec::json` -> `vec![0]`, `vec![1]` (byte count and comparison key) | same test (bytes exceed 20 per record) |
| 6 | `inventory`: `\|\|` -> `&&` in the unknown-key check | `a_second_snapshot_key_is_a_stranger_and_stops_the_migration` |
| 7 | `read_source`: `&&` -> `\|\|` (empty check on data and audit) | same first test (state alone, and audit alone, each migrate) |

Re-run with `--re 'DirLock::held|Rec::json|inventory|read_source'` (same settings, output `out4`): 19 tested in 32m, 19 caught, 0 missed.

## `main.rs` hook and exit codes (by hand, not cargo-mutants)

`src/main.rs` is not covered by the runs above. Its `migrate-state` hook (the argument check and `std::process::exit(code)`) is covered by the real-binary tests in `tests/migrate_state_cli.rs`: exit 0 (dry run, apply, repeat), 2 (usage), 3 (a running server holds the directory), 4 (nothing to read) and 5 (target holds something else). Exit 6 cannot be reached by a real process (it needs a fault between write and read-back), so it is covered in-process by the fault hook in `src/persist.rs`; exit 7 has no process-level test.

Break check, by hand: `Some("migrate-state")` changed to `Some("migrate-statx")` in `src/main.rs`: both tests in `tests/migrate_state_cli.rs` failed (0 passed, 2 failed). Reverted; `git diff` of `src/main.rs` is empty. The server start-up path in `main.rs` is exercised by `tests/restart.rs`, which starts the real binary; no mutation run was made on it.

## `grants.rs`, `mtls.rs`, `verify.rs` (2026-12-19, branch `r40-more-mutants`, from 4173d95)

Settings: `cargo mutants --cargo-arg=--locked --jobs=1 --file src/server/<file>.rs`, one file per run, `CARGO_BUILD_JOBS=2`, no rustc wrapper, own target dir `C:/Projects/commy-wt-mut2-target` (outputs `out-grants`, `out-mtls`, `out-verify`), through `build-slot`. cargo-mutants 27.1.0, stable.

| File | Tested | Caught | Missed | Unviable | Timeout |
|---|---|---|---|---|---|
| `src/server/mtls.rs` | 9 | 8 | 0 | 1 | 0 |
| `src/server/verify.rs` | 11 | 8 | 0 | 3 | 0 |
| `src/server/grants.rs` (before new tests) | 44 | 31 | 6 | 7 | 0 |

`mtls.rs`: the unviable one is `identity_from_certificate -> Ok(Default::default())` (no `Default`). `verify.rs`: the three unviable ones replace a `verify` body with `Default::default()` (no `Default` for the future type). No tests were needed for either.

The 6 missed in `grants.rs`:

| # | Mutant | Result |
|---|---|---|
| 1 | 88 `GrantError` `Display::fmt` -> `Ok(Default::default())` | killed by `grant_errors_say_what_went_wrong` (exact text of all three variants) |
| 2 | 453 `list`: delete arm `(TENANT_RESOURCE, "admin")` | killed by `list_names_tenant_admin_resize_and_tenant_wide_service_admin` |
| 3 | 456 `list`: delete arm `(SERVICE_RESOURCE, "resize")` | same test |
| 4 | 460 `list`: delete arm `(SERVICE_RESOURCE, "admin")` (tenant-wide service admin vanished from the list) | same test |
| 5, 6 | 457 `list`: match guard `scope.is_some()` -> `true` / -> `false` | **equivalent, no test**: the arm on line 457 (with the guard) and the arm on line 460 (without) return the same value, so the guard cannot change any output. The arm is redundant; it was left alone. |

Re-runs (same settings): `--re 'GrantError|RoleSystemGrants::list'` (outputs `out-grants2`) tested 8, 6 caught, 2 unviable, but its pattern did not match the `list` mutants (a pattern that matches nothing reports nothing); `--re 'RoleSystemGrants>::list'` (output `out-grants3`) tested 14 in 22m: 11 caught, 2 missed (the two equivalent ones, #5 and #6), 1 unviable; every arm deletion and #2 to #4 are caught. Not run again: the other 30 `grants.rs` mutants (already caught before the new tests).
