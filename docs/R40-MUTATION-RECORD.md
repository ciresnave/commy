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

## The 11 missed in pass A

| Mutant | Disposition |
|---|---|
| `PermissionSet::has_any` -> `true`; `has_all` -> `false` | caught now: `has_any_and_has_all_distinguish_present_from_absent` |
| `SetupError` `Display::fmt` -> `Ok(Default::default())` | caught now: `setup_errors_say_which_variable_and_why` |
| `file_format`: `\|\|` -> `&&` | caught now: `file_format_is_read_from_either_auth_framework_table` (a file with only one of the two tables) |
| `from_env` match guard (3 mutants) | caught now: `the_verifier_refuses_to_start_without_a_long_enough_master_secret` (empty and set values) |
| `valid_subject` -> `true`; two `&&` -> `\|\|` | caught now: `subjects_are_bounded_and_limited_to_a_safe_alphabet` |
| `ClientTenantPermissions::is_expired`: `>` -> `>=` | **equivalent, no test**: it compares `now()` with the expiry, so the two differ only when the two timestamps are equal to the nanosecond; a test cannot arrange that without a clock seam |

Pass B: every grant mutant was already caught. Pass C: the one survivor is the equivalent mutant above.
