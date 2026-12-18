# Plan: persistant B, the durable state on the registry (`fs-durable`)

Written 2026-12-18 by the Commy lane for pm-ants, before any code. Base: origin/main baed262 (0.34.6). Where it says "read" it names the file; "not checked" marks a guess.

## What this is and why

`src/persist.rs` keeps the service registry, the grants (an append-only log plus a snapshot) and the audit log on the old `persistant::blocking::Store`, opened with a hand-picked `Config::Fs { root, atomic_write_dir }` under `<dir>/data` and `<dir>/audit` (`Persistence::open`, read). That names the backend in code. CireSnave's standing order (EXPECTATIONS 6.17) is that the operator chooses the backend from a list PersistAnt offers, and that the choice lives in the project's configuration. PersistAnt ROADMAP row 70 (built, persistant 0.30.20) gives `persistant::put_record` / `get_record::<_, R>` over `handle.kv()` with the same `{kind, schema, data}` envelope as `Store`, which was the missing piece. The file backend that survives a power cut is `fs-durable` (PersistAnt guide `docs/REGISTRY-FOR-STORE-USERS.md`: listed at `Machine` for the blob leaves; its own scope note applies).

## What the configuration picks

One new start-up setting, read through ConfigurAnt like `auth_storage` (R26 pattern, `src/config.rs`): `state_storage`.

- `fs` (**the default**): today's behaviour, the old `Store` layout, unchanged.
- `fs-durable`: the registry's `fs-durable`, via `registry::open_named`, needs stated as capability ids (`kv.get`, `kv.put`, `kv.delete`, `kv.ordered_scan`) at `Durability::Machine`.

Later values (`sqlite-full`, `postgres`, `mysql`) only if a consumer asks; the setting is a name, so adding one adds no new key.

## An existing data directory opens unchanged

The default is `fs`, so a directory written by 0.34.x opens exactly as today. Nothing is migrated implicitly.

**The two layouts are not shared** (PersistAnt ROADMAP row 70: "`Store` and the registry's `fs` lay keys out differently, so a directory is not shared"). If an operator sets `fs-durable` over a directory holding `Store`-layout data, the registry would open an empty store and the server would start having silently forgotten every service id and grant. So, as R21 did for `auth_storage`: **detect and refuse**. At open, read which layout the directory holds (the registry keeps its files under the reserved `kv/` / `kvx/` names; `Store` writes `data/`; the exact markers are **not checked**: measure them on a throwaway directory first), and refuse with an error naming both the setting and the migration step. A fresh, empty directory opens under either value.

**As built (step 2):** the registry layout lives in its own directories, `state-kv` and `audit-kv`, beside `data` and `audit`, so the check is not a guess at the registry's internal file names: a start with `fs-durable` is refused when `data` or `audit` holds any file, and a start with `fs` is refused when `state-kv` or `audit-kv` does (`check_layout`, tests in `persist.rs`). An empty or never-written directory opens under either value.

## Migration (a separate, explicit step; not in the first slice)

A one-shot subcommand reads the old layout with `Store`, writes the registry layout, reads every record back and compares counts and bytes (services, grant ops, snapshot, audit events and the audit chain head hash), and leaves the old directory untouched. Switching `state_storage` is then a second, visible act. Not built until the first slice is merged and pm-ants agrees the order.

## Smallest tested slice (one PR)

1. A small private trait or enum in `src/persist.rs` over the five operations the file uses: `get_record`, `put_record`, `delete`, an ordered key listing under a prefix, and the `Stat` need dropped if nothing reads it (**check which `Need`s are really used before dropping `Need::Stat`**). The old `Store` implements it unchanged.
2. A registry-backed implementation over `handle.kv()` with `persistant::put_record` / `get_record`; the list uses `kv.ordered_scan` (keys only, ascending, which is what grant replay and audit paging rely on; `Store::list` also gave `len`/`modified`, check that no caller uses them).
3. The `state_storage` setting, the layout refusal, and a test that the two layouts refuse each other.
4. The existing `persist.rs` tests run against both implementations (they already open `Config::Memory`; the registry's `memory` provider takes the same role) plus the fault-injection test (`Config::Faulty`) re-expressed for the registry so **fail-closed stays tested**: a write that cannot be recorded refuses the change.
5. A cargo-mutants run on the new code (R40 settings: `--jobs=1`, own target dir).

## Risks and unknowns (each to be settled before or in the slice)

- **Blocking vs async:** `Persistence` is synchronous. The guide says `persistant::blocking::registry` returns a `KvHandle`; whether it has `put_record` / `get_record` is **not checked** (row 70 says "records on the blocking handle" were *not built*). If not, either call the async functions from a private runtime owned by `Persistence` (one handle for the life of the program, per the guide) or ask PersistAnt for the blocking record functions. I would ask PersistAnt first.
- **Reserved keys:** `kv`, `kvx` and anything under `kv/` / `kvx/` are refused as keys on every provider. Commy's keys are `services/<id>`, `grants/<seq>`, `grant-snapshot/current`, `audit/<seq>`, none of them reserved (read in `persist.rs`; confirm against the constants).
- **Two stores:** the state and the audit log are separate stores today so the audit log can sit elsewhere. Keep that: two registry handles, one `state_storage` value for both at first.
- **fs-durable's stated scope:** verified on ext4 and NTFS guests only; macOS, ReFS and network shares are unverified (PersistAnt guide). The note for operators says so; Commy must not claim more.
- **Atomicity of compaction:** compaction relies on write-snapshot-then-delete-ops (`compact_grants`); that needs only per-key atomic replace, which the registry's `fs` gives. No compare-and-swap is needed, so `update_record`'s refusal on `fs` does not bite.

## Decisions (pm-ants, cluster PM, 2026-12-18)

1. The default stays `fs`; existing data directories open unchanged. `fs-durable` is **opt-in** until the migration exists, because otherwise an upgrade would open users' state under a different layout. Changing the default afterwards is a separate decision pm-ants takes to the PM.
2. (Answered yes, 2026-12-18, built on persistant's `lane/blocking-records`, not yet merged or published: `KvHandle::put_record<R: Record>(&self, key, ttl: Option<Duration>, &R) -> Result<(), RecordError>` and `get_record<R: Record + Send + 'static>(&self, key) -> Result<Option<R>, RecordError>`; commy passes `ttl = None`. Use it once published to crates.io; no path or git dependency.) Ask PersistAnt for blocking `put_record` / `get_record` on `blocking::registry::KvHandle` (asked 2026-12-18, shape in the ASK); a private runtime inside Commy is not preferred. If PersistAnt says no, bring the reason and decide then.
3. Slice first, migration second. The layout-mismatch refusal names the setting and what to do.
