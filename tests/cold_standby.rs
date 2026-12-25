// SPDX-License-Identifier: MIT
//! Cold standby (docs/RUNBOOK-COLD-STANDBY.md): stop the server, copy its state directory, start a
//! server on the copy, and every record comes back. Same machine, a different directory: another
//! machine is not tested here.

use commy::persist::{GrantOp, OpKind, Persistence, ServiceRow};
use std::path::Path;

fn row(n: u32) -> ServiceRow {
    ServiceRow {
        tenant: "t".into(),
        name: format!("svc{n}"),
        path: format!("tenant_t/service_{n}.mem"),
        file_id: n,
        trusted_local: false,
    }
}

fn op(client: &str) -> GrantOp {
    GrantOp {
        kind: OpKind::Grant,
        tenant: "t".into(),
        client: client.into(),
        service: Some("svc1".into()),
        permissions: vec!["service:read".into()],
    }
}

/// What a restart restores, read through the public API.
type Restored = (Vec<String>, Vec<GrantOp>, Vec<String>, Option<(u64, String)>, bool);

fn everything(dir: &Path) -> Restored {
    let p = Persistence::open(dir).expect("open the state directory");
    let mut services: Vec<String> =
        p.load_services().unwrap().into_iter().map(|(id, r)| format!("{id}={}/{}/{}", r.tenant, r.name, r.file_id)).collect();
    services.sort();
    let audit = p.load_audit(None, 1000).unwrap().into_iter().map(|(seq, e)| format!("{seq}:{e:?}")).collect();
    let ok = p.verify_audit().unwrap().first_bad.is_none();
    (services, p.load_grant_ops().unwrap(), audit, p.audit_head().unwrap(), ok)
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

#[test]
fn a_stopped_state_directory_copied_elsewhere_starts_and_reads_back_every_record() {
    let root = tempfile::tempdir().unwrap();
    let (primary, standby) = (root.path().join("primary"), root.path().join("standby"));
    {
        let p = Persistence::open(&primary).unwrap();
        p.put_service("a", &row(1)).unwrap();
        p.put_service("b", &row(2)).unwrap();
        p.delete_service("b", "t", "svc2").unwrap();
        for c in ["c1", "c2", "c3"] {
            p.append_grant_op(&op(c)).unwrap();
        }
        for l in ["one", "two", "three"] {
            p.append_audit(l).unwrap();
        }
    } // stopped: the lock is released
    let before = everything(&primary);
    assert_eq!(before.0.len(), 1, "one live service, one deleted");
    assert_eq!(before.1.len(), 3);
    assert_eq!(before.2.len(), 3);
    assert!(before.4, "the audit chain verifies on the primary");

    copy_dir(&primary, &standby);

    let after = everything(&standby);
    assert_eq!(after, before, "the standby restores exactly what the primary had, audit head included");
    // and a real server starts on it
    let mut server = commy::Server::new();
    server.enable_persistence(&standby).expect("a server starts on the copy");
}

#[test]
fn a_directory_a_running_server_holds_cannot_be_opened_by_a_second_server() {
    let dir = tempfile::tempdir().unwrap();
    let running = Persistence::open(dir.path()).unwrap();
    running.append_audit("live").unwrap();

    // Commy refuses a second server (and `migrate-state`) on the live directory. It does not stop an
    // operating-system file copy: that is why the runbook says to stop the server first.
    let refused = Persistence::open(dir.path()).err().expect("a second open is refused while the first is running");
    assert!(refused.to_string().contains("in use by another Commy server"), "{refused}");
    let mut second = commy::Server::new();
    let e = second.enable_persistence(dir.path()).expect_err("a second server is refused");
    assert!(e.to_string().contains("in use by another Commy server"), "{e}");

    drop(running);
    Persistence::open(dir.path()).expect("free again once the first server has stopped");
}
