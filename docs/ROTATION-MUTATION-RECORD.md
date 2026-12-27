# Rotation code: mutation record

Run on `89f9377` (branch `deps-newest2`), `cargo mutants --file src/server/ws_handler.rs -F 'switch_to_copy|run_rotation|spawn_revocation_rotation' -- --locked --lib`. `cargo mutants --list` with the same filter found 21 mutants (the control: more than zero). The unmutated baseline passed (372 s build, 27 s test) and the automatic test timeout was 139 s.

Result: **21 mutants tested in 33 minutes: 18 caught, 0 missed, 3 unviable, 0 timeouts** (18 + 0 + 3 + 0 = 21).

Unviable means the mutant did not compile; it says nothing about the tests. No mutant timed out, so no timeout needs confirming. The record does not say which test caught which mutant.

## Caught

- `src/server/ws_handler.rs:1190:5: replace run_rotation with ()`
- `src/server/ws_handler.rs:1206:15: replace == with != in run_rotation`
- `src/server/ws_handler.rs:1217:50: replace + with - in run_rotation`
- `src/server/ws_handler.rs:1226:21: replace || with && in run_rotation`
- `src/server/ws_handler.rs:1238:64: replace && with || in run_rotation`
- `src/server/ws_handler.rs:1238:43: replace == with != in run_rotation`
- `src/server/ws_handler.rs:1238:74: replace == with != in run_rotation`
- `src/server/ws_handler.rs:1259:66: replace + with - in run_rotation`
- `src/server/ws_handler.rs:1268:44: replace || with && in run_rotation`
- `src/server/ws_handler.rs:1335:37: replace match guard !drained.contains(&m.session_id) with true in run_rotation`
- `src/server/ws_handler.rs:1335:37: replace match guard !drained.contains(&m.session_id) with false in run_rotation`
- `src/server/ws_handler.rs:1339:20: replace match guard m.client_id.is_some() && m.client_id == revoke_client_id with true in run_rotation`
- `src/server/ws_handler.rs:1339:20: replace match guard m.client_id.is_some() && m.client_id == revoke_client_id with false in run_rotation`
- `src/server/ws_handler.rs:1335:37: delete ! in run_rotation`
- `src/server/ws_handler.rs:1339:42: replace && with || in run_rotation`
- `src/server/ws_handler.rs:1339:57: replace == with != in run_rotation`
- `src/server/ws_handler.rs:1358:12: delete ! in run_rotation`
- `src/server/ws_handler.rs:1617:5: replace spawn_revocation_rotation with ()`

## Unviable

- `src/server/ws_handler.rs:1217:50: replace + with * in run_rotation`
- `src/server/ws_handler.rs:1259:66: replace + with * in run_rotation`
- `src/server/ws_handler.rs:1506:5: replace switch_to_copy -> Result<Switch, String> with Ok(Default::default())`

— lane: commy
