# R44: cargo-mutants run on the OCSP code

Written 2026-12-24 by the Commy lane. Base: origin/main a008704 (0.38.0 stamp). Tool: cargo-mutants 27.1.0, toolchain stable. File: `src/server/ocsp.rs`.

## Settings

- `--jobs 1`, `--no-shuffle`, `CARGO_BUILD_JOBS=2`, no rustc wrapper, every run through the mutation-run slots of `tools/build-slot.py`.
- Own target dirs: `C:/Projects/commy-wt-ocsp-mut-target` (run 1), `C:/Projects/commy-wt-ocsp-tests-target` (rerun and subset rerun).
- Run 1: `--file src/server/ocsp.rs` at a008704. Rerun: the same file at the tests of this branch (d8b7341), `--re` on the functions that held the misses (`algorithm`, `verify_response`, `next_update_of`, `queries`, `cached`, `status_of`).
- Subset rerun: `--re 'OcspChecker::cached'` at the tests of this branch plus the fixed-clock test below. Queued, not printed at the time of writing.

## Results

| Run | Tested | Caught | Missed | Unviable | Timeout |
|---|---|---|---|---|---|
| 1 (a008704) | 74 | 50 | 12 | 12 | 0 |
| Rerun (d8b7341 tests), 42 mutants, baseline 367 s build + 115 s test, limit 576 s | 42 | 33 | 1 | 8 | 0 |

The rerun covers the functions that held the 12 misses; it is a rerun of those, not of all 74. The 42 = 33 + 1 + 8 + 0 line is the record of that run.

The one miss of the rerun, `src/server/ocsp.rs:364:45` (`>` to `>=` in `OcspChecker::cached`), is closed by a test seen red by hand (with `>=` the test fails, with `>` it passes). A cargo-mutants subset rerun (`--re 'OcspChecker::cached'`) is queued and has not printed; the line above is not a cargo-mutants count.

## The 12 missed in run 1 (each, with the test that now kills it)

Line numbers are those of a008704. The tests are in the `tests` module of `src/server/ocsp.rs`. The clock is injected (`OcspChecker::with_clock`, a test-only constructor), so no test depends on wall-clock margins.

| # | Mutant | Killed by |
|---|---|---|
| 1 | 95 `algorithm`: `==` -> `!=` (the Ed25519 branch) | `an_ed25519_signed_response_is_accepted_and_the_same_signature_under_another_name_is_not` |
| 2 | 148 `verify_response`: `>` -> `>=` | `the_date_limits_of_a_response_are_exact` |
| 3 | 153 `<` -> `<=` | same test |
| 4-6 | 158 `>` -> `==`, `<`, `>=` | same test |
| 7 | 158 `+` -> `-` | same test |
| 8 | 239 `next_update_of` -> `None` | `an_answer_is_not_kept_past_its_own_next_update` |
| 9 | 338 `queries` -> `1` | the cache-time test, which asserts the query count |
| 10 | 354 `cached` guard -> `true` | the cache-time test (an answer is asked again once its time has passed) |
| 11 | 354 `cached`: `>` -> `>=` | `an_answer_is_not_served_at_the_instant_its_cache_time_ends`: a fixed clock, cache time 300 s; at +299 s the answer is served, at +300 s the responder is asked again. Checked by hand, red first: with `>=` the test fails (asked 1 time, expected 2); with `>` it passes. |
| 12 | 414 `status_of` cache-size check: `>=` -> `<` | `two_certificates_are_both_kept_in_the_cache` |

In the rerun every one of 1-10 and 12 was caught by name; mutant 11 was the single miss, and the test in row 11 was written for it.
