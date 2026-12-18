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
| 3 | `src/auth/permissions.rs:235` `is_expired`: `>` -> `>=` | **no test: equivalent.** The line is `jiff::Timestamp::now() > expiry`. The mutant differs only when `now()` equals `expiry` exactly, i.e. the same nanosecond; `now()` is read inside the function and there is no clock seam, so a test cannot make them equal, and in production the instant of equality is not a state worth distinguishing (one nanosecond of grace) |
| 4 | `src/server/framework_verifier.rs:47` `SetupError` `Display::fmt` -> `Ok(Default::default())` | `setup_errors_say_which_variable_and_why` |
| 5 | `framework_verifier.rs:135` `file_format`: `\|\|` -> `&&` | `file_format_is_read_from_either_auth_framework_table` (files with only `auth_tokens`, only `kv_store`) |
| 6 | `framework_verifier.rs:170` `from_env` guard `!s.is_empty()` -> `true` | `the_verifier_refuses_to_start_without_a_long_enough_master_secret` (empty variable must be `MasterSecretMissing`) |
| 7 | `framework_verifier.rs:170` guard -> `false` | same test (a set, long-enough secret must start the verifier) |
| 8 | `framework_verifier.rs:170` delete `!` | same test, both assertions |
| 9 | `framework_verifier.rs:273` `valid_subject` -> `true` | `subjects_are_bounded_and_limited_to_a_safe_alphabet` |
| 10 | `framework_verifier.rs:274` `&&` -> `\|\|` | same test |
| 11 | `framework_verifier.rs:275` `&&` -> `\|\|` | same test |

Pass B: every grant mutant was already caught. Pass C: the one survivor is the equivalent mutant above.
