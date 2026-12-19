// SPDX-License-Identifier: MIT
//! `commy migrate-state` run as the real binary: argument parsing, the exit codes an operator's script
//! sees, and the hand-off from `main` to the command. The in-process tests in `src/persist.rs` cover
//! the logic (including a fault injected between write and read-back, exit 6, which a real process
//! cannot be made to hit); this file checks that the shipped binary reports each outcome with its code.

use std::path::Path;
use std::process::Command;

/// An fs-layout state directory holding some audit events, written the way a server writes it.
fn fs_source(dir: &Path) {
    let mut server = commy::Server::new();
    server.enable_persistence(dir).expect("open the state directory");
    for line in ["one", "two", "three"] {
        server.audit(line);
    }
}

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_commy")).arg("migrate-state").args(args).output().expect("run commy");
    (
        out.status.code().expect("the process ended by itself"),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn p(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn the_binary_dry_runs_applies_and_repeats_with_exit_0() {
    let root = tempfile::tempdir().unwrap();
    let (from, to) = (root.path().join("state"), root.path().join("new"));
    fs_source(&from);

    let (code, out, err) = run(&["--from", p(&from), "--to", p(&to)]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(!to.exists(), "a dry run writes nothing");
    // the three events written here, plus the one the server writes itself when it opens the directory
    let records: u32 = out.split(" records").next().and_then(|s| s.rsplit(' ').next()).and_then(|n| n.parse().ok()).expect("the report names a record count");
    assert!(records >= 3, "{out}");

    let (code, out, err) = run(&["--from", p(&from), "--to", p(&to), "--apply"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(to.join("state-kv").exists() || to.join("audit-kv").exists(), "the fs-durable layout is on disk");
    assert!(out.contains("NOT changed"), "the output says no setting was changed: {out}");

    let (code, out, err) = run(&["--from", p(&from), "--to", p(&to), "--apply"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("ALREADY MIGRATED"), "{out}");
}

#[test]
fn the_binary_reports_each_refusal_with_its_own_exit_code() {
    let root = tempfile::tempdir().unwrap();
    let (from, to) = (root.path().join("state"), root.path().join("new"));
    fs_source(&from);

    // 2: usage
    assert_eq!(run(&[]).0, 2);
    assert_eq!(run(&["--from", p(&from), "--frobnicate"]).0, 2);

    // 4: nothing to read in the source
    let empty = root.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    assert_eq!(run(&["--from", p(&empty), "--to", p(&to)]).0, 4);

    // 5: the target holds something else
    let busy = root.path().join("busy");
    std::fs::create_dir_all(&busy).unwrap();
    std::fs::write(busy.join("other.txt"), b"not ours").unwrap();
    let (code, out, err) = run(&["--from", p(&from), "--to", p(&busy), "--apply"]);
    assert_eq!(code, 5, "{out}{err}");
    assert!(busy.join("other.txt").exists());

    // 3: a running server holds the directory (this process is the server)
    let live = root.path().join("live");
    let mut server = commy::Server::new();
    server.enable_persistence(&live).unwrap();
    let (code, out, err) = run(&["--from", p(&live), "--to", p(&to), "--apply"]);
    assert_eq!(code, 3, "{out}{err}");
    assert!(err.contains("SOURCE_IN_USE") || out.contains("SOURCE_IN_USE"), "{out}{err}");
    assert!(!to.exists(), "a refused run writes nothing");
    drop(server);
}
