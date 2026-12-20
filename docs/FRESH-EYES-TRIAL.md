# Fresh-eyes README trial

## 0.35.5 (2026-12-20): PARTIAL, not a pass

A fresh agent read the published README and the published crate and checked its links. It did **not** run `cargo install commy`, `cargo add commy` plus a build, the embedded example, `commy` or `commy migrate-state`: its cargo commands never left the build-slot queue (36 entries ahead, about 12 minutes). Findings from reading are fixed in the README; every command in it is still untested as written.

Still to do: repeat the install, build and example part when a build slot frees.

### Second run, 2026-12-20 (build slots freed)

Run: a new project with `commy = "0.35.5"` from crates.io built clean (12 min, one warning only because the project did not use the dependency); the published crate, unpacked, built `--example embedded_server` clean (11.5 min). **Not run:** `cargo install commy --locked`, starting the example or the `commy` binary, `commy migrate-state`. The trial stays partial.

### Third run, 2026-12-20 (queued through build-slot)

Run: `cargo install commy --version 0.35.5 --locked` into a scratch root installed `commy` and `gen_certs` (34 min with the queue). The built `embedded_server` example started and printed `Commy listening on wss://localhost:18443` (10 s, then stopped). `commy migrate-state --from <empty directory>` refused with `SOURCE_UNREADABLE (4)` and changed nothing, as the README says it does without `--apply`. **Not run:** the `commy` server itself, `migrate-state` on a populated `fs` state directory or with `--apply`, a client connecting (the README quick-start). The trial stays partial.
