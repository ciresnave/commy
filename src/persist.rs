// SPDX-License-Identifier: MIT
//! Durable state (plan R5): the service registry and the grants, on PersistAnt.
//!
//! Without this, a restart forgets every service id (the files are orphaned) and every grant. What
//! is stored:
//!
//! - one record per service, `services/<service_id>` (tenant, name, file path, `file_id`,
//!   whether it is open to local mapping), replaced atomically on every change;
//! - the grants as an append-only log of operations, `grants/<seq>`, replayed in order at start-up,
//!   and (R23) a snapshot, `grant-snapshot/current`, of the state the log up to `through` produces:
//!   compaction writes the snapshot first and removes the folded operations afterwards, so a crash
//!   between the two leaves operations the snapshot already covers, which replay skips.
//!
//! Not stored, on purpose: sessions, nonces, rotations in flight, per-file sequence numbers (clients
//! resynchronise after a restart), and the permissions a session carries from authentication (those
//! are re-imported when the client authenticates again).
//!
//! Writes go through before the change takes effect and a failed write refuses the change (fail
//! closed): a revoke that cannot be recorded must not be applied, or a restart would give the access back.

use persistant::blocking::registry::KvHandle;
use persistant::blocking::Store;
use persistant::blocking::registry;
use persistant::capability::{CapabilityId, choose::Durability, provider::ProviderNeeds};
use persistant::registry::{Endpoint, OpenOptions};
use persistant::{Config, Need, Needs, Record};
use serde::{Deserialize, Serialize};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// A service as stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceRow {
    pub tenant: String,
    pub name: String,
    pub path: String,
    pub file_id: u32,
    pub trusted_local: bool,
}

impl Record for ServiceRow {
    const KIND: &'static str = "commy-service";
    const SCHEMA: u32 = 1;
}

/// Grant or take away.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpKind {
    Grant,
    Revoke,
}

/// One change to the grants, as stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantOp {
    pub kind: OpKind,
    pub tenant: String,
    pub client: String,
    /// `None` = tenant-wide.
    pub service: Option<String>,
    /// Wire names (`service:read`, `tenant:admin`, ...); empty on a revoke means all at that scope.
    pub permissions: Vec<String>,
}

/// Marks a service as deleted. A write (atomic replace), so recording a deletion is as durable and as
/// testable as recording anything else; the service row is removed afterwards, best effort.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tombstone {
    pub tenant: String,
    pub name: String,
}

impl Record for Tombstone {
    const KIND: &'static str = "commy-service-tombstone";
    const SCHEMA: u32 = 1;
}

/// One audit event, as stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    /// Milliseconds since the Unix epoch, server clock.
    pub ts_ms: u64,
    pub line: String,
    /// Hash of the previous event (hex); empty for the first event of the chain. Events written
    /// before the chain existed have neither this nor `hash`.
    #[serde(default)]
    pub prev: String,
    /// The chain hash (see [`audit_hash`]; v1 or v2, named by its prefix); empty on an event written
    /// before the chain existed.
    #[serde(default)]
    pub hash: String,
    /// The tenant this event concerns; `None` for server-wide events and for every event written
    /// before tagging existed (they are never served over the wire; R24). Covered by a v2 `hash`
    /// (R30), so changing or removing it breaks the chain; a v1 hash (an event written by an older
    /// server) does not cover it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
}

/// The hash that chains an audit event to the one before it: `commy-audit-v2` (`commy-wire`,
/// `spec/audit.md`), which covers the sequence number (an event copied to another slot no longer
/// matches) and the tenant tag. Events written by older servers carry v1 hashes and still verify;
/// the hash's own prefix says which formula applies.
pub fn audit_hash(seq: u64, ts_ms: u64, prev: &str, tenant: Option<&str>, line: &str) -> String {
    commy_wire::audit_hash_v2(seq, ts_ms, prev, tenant, line)
}

/// What [`Persistence::check_audit_anchor`] found when it compared a recorded head with the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorCheck {
    /// The log holds that event with that hash.
    Matches,
    /// The log holds an event at that sequence number with a different hash: it was rewritten.
    Differs,
    /// The event is not there although the log has not been pruned past it: the tail was cut.
    Missing,
    /// The event is older than the oldest retained one; pruning removed it, nothing can be said.
    Pruned,
}

/// Read a head written by [`Persistence::write_audit_anchor`]: sequence number and hash.
pub fn read_audit_anchor(path: &Path) -> Result<(u64, String), PersistError> {
    let text = std::fs::read_to_string(path).map_err(err)?;
    let mut it = text.split_whitespace();
    match (it.next().and_then(|s| s.parse().ok()), it.next(), it.next()) {
        (Some(seq), Some(hash), None) => Ok((seq, hash.to_string())),
        _ => Err(PersistError(format!("{}: not an audit anchor", path.display()))),
    }
}

/// What [`Persistence::verify_audit`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditCheck {
    /// Events examined.
    pub events: u64,
    /// How many of them carry a chain hash (older ones do not).
    pub chained: u64,
    /// Sequence number of the first event that does not fit the chain; `None` if all do.
    pub first_bad: Option<u64>,
}

impl Record for AuditEvent {
    const KIND: &'static str = "commy-audit";
    const SCHEMA: u32 = 1;
}

/// Default number of audit events kept; the oldest are removed past this.
pub const DEFAULT_AUDIT_LIMIT: u64 = 100_000;

impl Record for GrantOp {
    const KIND: &'static str = "commy-grant-op";
    const SCHEMA: u32 = 1;
}

/// The grant state after every operation up to and including sequence number `through`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantSnapshot {
    pub through: u64,
    pub rows: Vec<crate::server::grants::RoleRow>,
}

impl Record for GrantSnapshot {
    const KIND: &'static str = "commy-grant-snapshot";
    const SCHEMA: u32 = 1;
}

const SNAPSHOT_KEY: &str = "grant-snapshot/current";

/// What start-up replays: the snapshot (if any), then the operations after it.
#[derive(Debug, Default)]
pub struct LoadedGrants {
    pub snapshot: Option<GrantSnapshot>,
    pub ops: Vec<GrantOp>,
    /// Sequence number of the newest operation in `ops`; `None` if there is none.
    pub last_seq: Option<u64>,
}

/// Why a read or write of the state failed.
#[derive(Debug)]
pub struct PersistError(pub String);

impl std::fmt::Display for PersistError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "state store: {}", self.0)
    }
}

impl std::error::Error for PersistError {}

fn err<E: std::fmt::Display>(e: E) -> PersistError {
    PersistError(e.to_string())
}

/// A failure of the key-value layer under [`Persistence`]; the text is the backend's own.
#[derive(Debug)]
struct KvError(String);

impl std::fmt::Display for KvError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where the state lives (`state_storage`): `fs` is the `persistant` `Store` layout every earlier version
/// wrote (the default, so an existing data directory opens unchanged); `fs-durable` is PersistAnt's
/// registry backend of that name, whose writes are flushed to stable storage before they are
/// acknowledged. The two lay their files out differently, so a directory holds one or the other and a
/// start that finds the other is refused, never converted (docs/PLAN-PERSISTANT-B.md).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StateStorage {
    #[default]
    Fs,
    FsDurable,
}

impl StateStorage {
    /// Parse the `state_storage` setting: `fs` or `fs-durable`.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "fs" => Ok(StateStorage::Fs),
            "fs-durable" => Ok(StateStorage::FsDurable),
            other => Err(format!("state_storage: `{other}` is not fs or fs-durable")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            StateStorage::Fs => "fs",
            StateStorage::FsDurable => "fs-durable",
        }
    }
}

/// The directories the `fs-durable` layout uses under the state directory (the `fs` layout uses `data`
/// and `audit`, with `data-tmp` and `audit-tmp` as scratch).
const DURABLE_STATE: &str = "state-kv";
const DURABLE_AUDIT: &str = "audit-kv";

/// Does `dir` hold any file at any depth? (An empty tree, or none, holds no data.)
fn holds_files(dir: &Path) -> Result<bool, PersistError> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(err(format!("{}: {e}", dir.display()))),
    };
    for entry in rd {
        let entry = entry.map_err(err)?;
        let ft = entry.file_type().map_err(err)?;
        if !ft.is_dir() || holds_files(&entry.path())? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Refuse a state directory that holds the other layout than `storage` asks for. Nothing is converted.
fn check_layout(dir: &Path, storage: StateStorage) -> Result<(), PersistError> {
    let old = holds_files(&dir.join("data"))? || holds_files(&dir.join("audit"))?;
    let durable = holds_files(&dir.join(DURABLE_STATE))? || holds_files(&dir.join(DURABLE_AUDIT))?;
    match storage {
        StateStorage::FsDurable if old => Err(PersistError(format!(
            "{} holds state written with state_storage = fs (`data` and `audit`); state_storage = fs-durable would open it empty and forget every service and grant. Set state_storage = fs to keep it, or start from an empty state_dir (nothing is converted on open)",
            dir.display()
        ))),
        StateStorage::Fs if durable => Err(PersistError(format!(
            "{} holds state written with state_storage = fs-durable (`{DURABLE_STATE}` and `{DURABLE_AUDIT}`); state_storage = fs would open it empty and forget every service and grant. Set state_storage = fs-durable to keep it (nothing is converted on open)",
            dir.display()
        ))),
        _ => Ok(()),
    }
}

/// The few operations `Persistence` needs from a key-value store: typed records by key, delete, and the
/// keys under a prefix in ascending order. Everything else in this file goes through it, so the grant,
/// service and audit logic is the same on both backends: the `persistant` `Store` on the backend named
/// by [`Config`] (`state_storage = fs`), or PersistAnt's registry handle (`fs-durable`; memory in tests).
struct StateKv {
    backend: Backend,
}

enum Backend {
    Store(Store),
    Registry(KvHandle),
}

fn registry_needs(min: Durability) -> ProviderNeeds {
    let ids = ["kv.get", "kv.put", "kv.delete", "kv.ordered_scan"]
        .map(|s| CapabilityId::new(s).expect("a fixed capability id"));
    ProviderNeeds::new(ids.to_vec(), min)
}

impl StateKv {
    fn open(config: Config) -> Result<Self, PersistError> {
        Ok(StateKv { backend: Backend::Store(Store::open(config, needs()).map_err(err)?) })
    }

    /// The registry's `fs-durable` on `root` (created private), needing `Durability::Machine`.
    fn open_durable(root: &Path) -> Result<Self, PersistError> {
        crate::private_dir::create_secret(root).map_err(err)?;
        let h = registry::open_named_with(
            "fs-durable",
            &Endpoint::Path(root.to_path_buf()),
            &registry_needs(Durability::Machine),
            &OpenOptions::new().with_owner_only(),
        )
        .map_err(err)?;
        Ok(StateKv { backend: Backend::Registry(h) })
    }

    /// The registry's `memory` provider (tests run the same logic over it).
    #[cfg(test)]
    fn open_registry_memory() -> Result<Self, PersistError> {
        let h = registry::open_named("memory", &Endpoint::None, &registry_needs(Durability::Volatile))
            .map_err(err)?;
        Ok(StateKv { backend: Backend::Registry(h) })
    }

    fn get_record<R: Record + Send + 'static>(&self, key: &str) -> Result<Option<R>, KvError> {
        match &self.backend {
            Backend::Store(s) => s.get_record::<R>(key).map_err(|e| KvError(e.to_string())),
            Backend::Registry(h) => h.get_record::<R>(key).map_err(|e| KvError(e.to_string())),
        }
    }

    fn put_record<R: Record>(&self, key: &str, record: &R) -> Result<(), KvError> {
        match &self.backend {
            Backend::Store(s) => s.put_record(key, record).map_err(|e| KvError(e.to_string())),
            Backend::Registry(h) => h.put_record(key, None, record).map_err(|e| KvError(e.to_string())),
        }
    }

    fn delete(&self, key: &str) -> Result<(), KvError> {
        match &self.backend {
            Backend::Store(s) => s.delete(key).map(|_| ()).map_err(|e| KvError(e.to_string())),
            Backend::Registry(h) => h.delete(key).map_err(|e| KvError(e.to_string())),
        }
    }

    /// Every key under `prefix`, ascending.
    fn keys(&self, prefix: &str) -> Result<Vec<String>, KvError> {
        let mut out = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let (keys, next) = match &self.backend {
                Backend::Store(s) => {
                    let page = s
                        .list(prefix, after.as_deref(), NonZeroUsize::new(PAGE).unwrap())
                        .map_err(|e| KvError(e.to_string()))?;
                    (page.entries.iter().map(|e| e.key.clone()).collect::<Vec<_>>(), page.next)
                }
                Backend::Registry(h) => {
                    let page = h
                        .ordered_scan(prefix, after.as_deref(), PAGE)
                        .map_err(|e| KvError(e.to_string()))?;
                    (page.keys, page.next)
                }
            };
            out.extend(keys);
            match next {
                Some(c) => after = Some(c),
                None => break,
            }
        }
        out.sort();
        Ok(out)
    }
}

/// The state store.
pub struct Persistence {
    store: StateKv,
    /// The audit log has a store of its own (its own directory on disk), so it can be kept,
    /// rotated, shipped or made append-only separately from the state, and so a failure of one
    /// does not take the other down.
    audit_store: StateKv,
    next_seq: Mutex<u64>,
    /// Operations stored after the snapshot (what compaction would fold).
    pending_ops: std::sync::atomic::AtomicU64,
    /// (next audit sequence, oldest audit sequence still stored, how many events to keep, hash of
    /// the newest event; empty if there is none or it predates the chain)
    audit: Mutex<(u64, u64, u64, String)>,
}

const PAGE: usize = 256;

fn needs() -> Needs {
    Needs::new()
        .with(Need::Read)
        .with(Need::Write)
        .with(Need::Delete)
        .with(Need::Stat)
        .with(Need::List)
        .with(Need::AtomicReplace)
}

impl Persistence {
    /// Open (creating it if need be) the state under `dir`. The directory is private to the server
    /// and administrators: it holds the access decisions.
    pub fn open(dir: &Path) -> Result<Self, PersistError> {
        Self::open_storage(dir, StateStorage::Fs)
    }

    /// As [`Persistence::open`] with the backend `storage` names (`state_storage`). A directory that
    /// holds the other layout is refused, naming the setting; nothing is converted.
    pub fn open_storage(dir: &Path, storage: StateStorage) -> Result<Self, PersistError> {
        crate::private_dir::create_secret(dir).map_err(err)?;
        check_layout(dir, storage)?;
        if storage == StateStorage::FsDurable {
            let state = StateKv::open_durable(&dir.join(DURABLE_STATE))?;
            let audit = StateKv::open_durable(&dir.join(DURABLE_AUDIT))?;
            return Self::from_stores(state, audit);
        }
        let fs = |name: &str| -> Result<Config, PersistError> {
            let root: PathBuf = dir.join(name);
            let scratch: PathBuf = dir.join(format!("{name}-tmp"));
            std::fs::create_dir_all(&root).map_err(err)?;
            std::fs::create_dir_all(&scratch).map_err(err)?;
            Ok(Config::Fs {
                root,
                atomic_write_dir: Some(scratch),
            })
        };
        Self::open_with_audit(fs("data")?, fs("audit")?)
    }

    /// Open on any PersistAnt backend, the same kind for the state and (separately) the audit log
    /// (tests use memory and fault-injecting fakes).
    pub fn open_with(config: Config) -> Result<Self, PersistError> {
        Self::open_with_audit(config.clone(), config)
    }

    /// Open with different backends for the state and the audit log.
    pub fn open_with_audit(state: Config, audit: Config) -> Result<Self, PersistError> {
        Self::from_stores(StateKv::open(state)?, StateKv::open(audit)?)
    }

    fn from_stores(store: StateKv, audit_store: StateKv) -> Result<Self, PersistError> {
        let this = Persistence {
            store,
            audit_store,
            next_seq: Mutex::new(0),
            pending_ops: std::sync::atomic::AtomicU64::new(0),
            audit: Mutex::new((0, 0, DEFAULT_AUDIT_LIMIT, String::new())),
        };
        let through = this.store.get_record::<GrantSnapshot>(SNAPSHOT_KEY).map_err(err)?.map(|s| s.through);
        let grant_keys = this.keys("grants/")?;
        // Never reuse a number the snapshot covers, even if compaction removed every operation.
        let next = grant_keys
            .last()
            .map_or(0, |k| seq_of(k) + 1)
            .max(through.map_or(0, |t| t + 1));
        *this.next_seq.lock().unwrap_or_else(|e| e.into_inner()) = next;
        let pending = grant_keys.iter().filter(|k| through.is_none_or(|t| seq_of(k) > t)).count();
        this.pending_ops.store(pending as u64, std::sync::atomic::Ordering::Relaxed);
        let audit_keys = Self::keys_in(&this.audit_store, "audit/")?;
        let first = audit_keys.first().map_or(0, |k| audit_seq_of(k));
        let after_last = audit_keys.last().map_or(0, |k| audit_seq_of(k) + 1);
        let last_hash = match audit_keys.last() {
            Some(k) => this
                .audit_store
                .get_record::<AuditEvent>(k)
                .map_err(err)?
                .map(|e| e.hash)
                .unwrap_or_default(),
            None => String::new(),
        };
        let mut a = this.audit.lock().unwrap_or_else(|e| e.into_inner());
        a.0 = after_last;
        a.1 = first;
        a.3 = last_hash;
        drop(a);
        Ok(this)
    }

    fn keys(&self, prefix: &str) -> Result<Vec<String>, PersistError> {
        Self::keys_in(&self.store, prefix)
    }

    fn keys_in(store: &StateKv, prefix: &str) -> Result<Vec<String>, PersistError> {
        store.keys(prefix).map_err(err)
    }

    /// Record (or replace) a service.
    pub fn put_service(&self, id: &str, row: &ServiceRow) -> Result<(), PersistError> {
        self.store
            .put_record(&format!("services/{id}"), row)
            .map_err(err)
    }

    /// Forget a service. The tombstone is written first (so a failure leaves the service in place);
    /// the row is then removed, and a failure to remove it is harmless because the tombstone wins.
    pub fn delete_service(&self, id: &str, tenant: &str, name: &str) -> Result<(), PersistError> {
        self.store
            .put_record(
                &format!("deleted/{id}"),
                &Tombstone {
                    tenant: tenant.to_string(),
                    name: name.to_string(),
                },
            )
            .map_err(err)?;
        let _ = self.store.delete(&format!("services/{id}"));
        Ok(())
    }

    /// Every stored service, with its id, except the deleted ones.
    pub fn load_services(&self) -> Result<Vec<(String, ServiceRow)>, PersistError> {
        let mut out = Vec::new();
        let deleted: std::collections::HashSet<String> = self
            .keys("deleted/")?
            .into_iter()
            .map(|k| k.trim_start_matches("deleted/").to_string())
            .collect();
        for key in self.keys("services/")? {
            let id = key.trim_start_matches("services/").to_string();
            if deleted.contains(&id) {
                continue;
            }
            if let Some(row) = self.store.get_record::<ServiceRow>(&key).map_err(err)? {
                out.push((id, row));
            }
        }
        Ok(out)
    }

    /// Append a grant operation; returns once it is durable.
    pub fn append_grant_op(&self, op: &GrantOp) -> Result<u64, PersistError> {
        let mut seq = self.next_seq.lock().unwrap_or_else(|e| e.into_inner());
        self.store
            .put_record(&format!("grants/{:020}", *seq), op)
            .map_err(err)?;
        let used = *seq;
        *seq += 1;
        self.pending_ops.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(used)
    }

    /// How many stored grant operations a compaction would fold into the snapshot.
    pub fn pending_grant_ops(&self) -> u64 {
        self.pending_ops.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Store `snapshot` as the grant state through `snapshot.through`, then remove the operations it
    /// covers. The snapshot is an atomic replace and goes first: if it cannot be written nothing
    /// has changed (fail closed), and if removing an operation fails the operation is harmless
    /// (replay skips what the snapshot covers) and the next compaction removes it.
    pub fn compact_grants(&self, snapshot: &GrantSnapshot) -> Result<(), PersistError> {
        self.store.put_record(SNAPSHOT_KEY, snapshot).map_err(err)?;
        let mut left = 0u64;
        for key in self.keys("grants/")? {
            if seq_of(&key) > snapshot.through || self.store.delete(&key).is_err() {
                left += 1;
            }
        }
        self.pending_ops.store(left, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// The snapshot and the operations after it, as start-up replays them.
    pub fn load_grants(&self) -> Result<LoadedGrants, PersistError> {
        let snapshot = self.store.get_record::<GrantSnapshot>(SNAPSHOT_KEY).map_err(err)?;
        let through = snapshot.as_ref().map(|s| s.through);
        let mut ops = Vec::new();
        let mut last_seq = None;
        for key in self.keys("grants/")? {
            let seq = seq_of(&key);
            if through.is_some_and(|t| seq <= t) {
                continue;
            }
            if let Some(op) = self.store.get_record::<GrantOp>(&key).map_err(err)? {
                ops.push(op);
                last_seq = Some(seq);
            }
        }
        Ok(LoadedGrants { snapshot, ops, last_seq })
    }

    /// How many audit events to keep (the oldest are removed past this); at least 1.
    pub fn set_audit_limit(&self, keep: u64) {
        self.audit.lock().unwrap_or_else(|e| e.into_inner()).2 = keep.max(1);
    }

    /// Append an audit event; returns its sequence number once it is durable. Old events past the
    /// limit are removed afterwards (a failure to remove one is harmless: the next append retries).
    pub fn append_audit(&self, line: &str) -> Result<u64, PersistError> {
        self.append_audit_tagged(line, None)
    }

    /// [`Persistence::append_audit`] for an event that concerns `tenant` (`None`: server-wide).
    pub fn append_audit_tagged(&self, line: &str, tenant: Option<&str>) -> Result<u64, PersistError> {
        let ts_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let mut a = self.audit.lock().unwrap_or_else(|e| e.into_inner());
        let seq = a.0;
        let prev = a.3.clone();
        let hash = audit_hash(seq, ts_ms, &prev, tenant, line);
        self.audit_store
            .put_record(
                &format!("audit/{seq:020}"),
                &AuditEvent {
                    ts_ms,
                    line: line.to_string(),
                    prev,
                    hash: hash.clone(),
                    tenant: tenant.map(str::to_string),
                },
            )
            .map_err(err)?;
        a.0 += 1;
        a.3 = hash;
        let mut removed = 0;
        while a.0 - a.1 > a.2 && removed < 8 {
            if self.audit_store.delete(&format!("audit/{:020}", a.1)).is_err() {
                break;
            }
            a.1 += 1;
            removed += 1;
        }
        Ok(seq)
    }

    /// Stored audit events with a sequence number above `after` (all if `None`), oldest first, at
    /// most `limit`.
    pub fn load_audit(&self, after: Option<u64>, limit: usize) -> Result<Vec<(u64, AuditEvent)>, PersistError> {
        let mut out = Vec::new();
        for key in Self::keys_in(&self.audit_store, "audit/")? {
            let seq = audit_seq_of(&key);
            if after.is_some_and(|a| seq <= a) {
                continue;
            }
            if let Some(e) = self.audit_store.get_record::<AuditEvent>(&key).map_err(err)? {
                out.push((seq, e));
                if out.len() >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// The stored events tagged with `tenant` and a sequence number above `after`, oldest first, at
    /// most `limit`; the flag is true when more matching events follow. Untagged events are never
    /// returned. **Every row is verified against its own hash for `tenant` before it is returned**
    /// (R30): a row that fails (edited, re-tagged under a v2 hash, unknown hash version) makes the
    /// read fail rather than be served. A v1 hash does not cover the tag, so a v1 event written by a
    /// 0.27.14 server can still be re-tagged undetected; that is the cost of keeping old events
    /// readable.
    pub fn load_audit_for_tenant(
        &self,
        tenant: &str,
        after: Option<u64>,
        limit: usize,
    ) -> Result<(Vec<(u64, AuditEvent)>, bool), PersistError> {
        let mut out = Vec::new();
        for key in Self::keys_in(&self.audit_store, "audit/")? {
            let seq = audit_seq_of(&key);
            if after.is_some_and(|a| seq <= a) {
                continue;
            }
            if let Some(e) = self.audit_store.get_record::<AuditEvent>(&key).map_err(err)? {
                if e.tenant.as_deref() == Some(tenant) {
                    let entry = commy_wire::AuditEntry {
                        seq,
                        ts_ms: e.ts_ms,
                        line: e.line.clone(),
                        prev: e.prev.clone(),
                        hash: e.hash.clone(),
                    };
                    if let Err(why) = commy_wire::verify_audit_entry(&entry, Some(tenant)) {
                        return Err(PersistError(format!("audit event {seq} failed verification: {why:?}")));
                    }
                    if out.len() >= limit {
                        return Ok((out, true));
                    }
                    out.push((seq, e));
                }
            }
        }
        Ok((out, false))
    }

    /// Check the hash chain over every stored audit event. An edited line, a removed or copied event
    /// and a broken link are found; the oldest retained event is the anchor (pruning removes from the
    /// front), so a log cut at the front or the tail verifies. To catch that, record
    /// [`Persistence::audit_head`] somewhere the server cannot write and compare it later.
    pub fn verify_audit(&self) -> Result<AuditCheck, PersistError> {
        let mut check = AuditCheck {
            events: 0,
            chained: 0,
            first_bad: None,
        };
        let mut before: Option<(u64, String)> = None;
        for key in Self::keys_in(&self.audit_store, "audit/")? {
            let seq = audit_seq_of(&key);
            let Some(e) = self.audit_store.get_record::<AuditEvent>(&key).map_err(err)? else {
                continue;
            };
            check.events += 1;
            let ok = if e.hash.is_empty() {
                // only the events from before the chain may lack a hash
                before.is_none()
            } else {
                check.chained += 1;
                let linked = match &before {
                    Some((s, h)) => *s + 1 == seq && *h == e.prev,
                    None => true,
                };
                let sound = commy_wire::verify_audit_entry(
                    &commy_wire::AuditEntry {
                        seq,
                        ts_ms: e.ts_ms,
                        line: e.line.clone(),
                        prev: e.prev.clone(),
                        hash: e.hash.clone(),
                    },
                    e.tenant.as_deref(),
                )
                .is_ok();
                before = Some((seq, e.hash.clone()));
                linked && sound
            };
            if !ok && check.first_bad.is_none() {
                check.first_bad = Some(seq);
            }
        }
        Ok(check)
    }

    /// The newest chained audit event as stored: its sequence number and hash. Keep a copy outside
    /// the server to notice a log that was cut short. `None` if there is no chained event.
    pub fn audit_head(&self) -> Result<Option<(u64, String)>, PersistError> {
        let Some(key) = Self::keys_in(&self.audit_store, "audit/")?.pop() else {
            return Ok(None);
        };
        Ok(self
            .audit_store
            .get_record::<AuditEvent>(&key)
            .map_err(err)?
            .filter(|e| !e.hash.is_empty())
            .map(|e| (audit_seq_of(&key), e.hash)))
    }

    /// Compare a head recorded earlier (see [`Persistence::audit_head`]) with the log as it is now.
    /// This finds what the chain alone cannot: a cut tail, or a whole log rewritten with fresh hashes.
    pub fn check_audit_anchor(&self, seq: u64, hash: &str) -> Result<AnchorCheck, PersistError> {
        let key = format!("audit/{seq:020}");
        if let Some(e) = self.audit_store.get_record::<AuditEvent>(&key).map_err(err)? {
            return Ok(if e.hash == hash { AnchorCheck::Matches } else { AnchorCheck::Differs });
        }
        let oldest = Self::keys_in(&self.audit_store, "audit/")?.first().map(|k| audit_seq_of(k));
        Ok(match oldest {
            Some(o) if seq < o => AnchorCheck::Pruned,
            _ => AnchorCheck::Missing,
        })
    }

    /// Write the current head to `path` as `<seq> <hash>`, replacing the file (written beside it
    /// and renamed). Point it at a place the server's own account cannot rewrite, or ship the file
    /// away. Returns `false`, writing nothing, if there is no chained event yet.
    pub fn write_audit_anchor(&self, path: &Path) -> Result<bool, PersistError> {
        let Some((seq, hash)) = self.audit_head()? else {
            return Ok(false);
        };
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, format!("{seq} {hash}
")).map_err(err)?;
        std::fs::rename(&tmp, path).map_err(err)?;
        Ok(true)
    }

    /// Every stored grant operation after the snapshot, oldest first.
    pub fn load_grant_ops(&self) -> Result<Vec<GrantOp>, PersistError> {
        Ok(self.load_grants()?.ops)
    }
}

fn audit_seq_of(key: &str) -> u64 {
    key.trim_start_matches("audit/").parse().unwrap_or(0)
}

fn seq_of(key: &str) -> u64 {
    key.trim_start_matches("grants/").parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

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
            service: Some("svc".into()),
            permissions: vec!["service:read".into()],
        }
    }

    #[test]
    fn services_round_trip_and_replace_and_delete() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        p.put_service("a", &row(1)).unwrap();
        p.put_service("b", &row(2)).unwrap();
        let mut changed = row(1);
        changed.file_id = 3;
        changed.trusted_local = true;
        p.put_service("a", &changed).unwrap();
        p.delete_service("b", "t", "svc2").unwrap();
        let all = p.load_services().unwrap();
        assert_eq!(all, vec![("a".to_string(), changed)]);
    }

    /// A row as 0.18.x wrote it: it still has `generation`. State directories made before the field
    /// was removed (commy-wire 0.5.0) must load.
    #[derive(Serialize, Deserialize)]
    struct RowWithGeneration {
        tenant: String,
        name: String,
        path: String,
        file_id: u32,
        generation: u64,
        trusted_local: bool,
    }

    impl Record for RowWithGeneration {
        const KIND: &'static str = "commy-service";
        const SCHEMA: u32 = 1;
    }

    #[test]
    fn a_row_written_with_a_generation_still_loads() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        let old = RowWithGeneration {
            tenant: "t".into(),
            name: "svc9".into(),
            path: "tenant_t/service_9.mem".into(),
            file_id: 9,
            generation: 4,
            trusted_local: true,
        };
        p.store.put_record("services/old", &old).unwrap();
        let all = p.load_services().unwrap();
        let mut want = row(9);
        want.name = "svc9".into();
        want.path = "tenant_t/service_9.mem".into();
        want.trusted_local = true;
        assert_eq!(all, vec![("old".to_string(), want)]);
    }

    #[test]
    fn a_deleted_service_stays_deleted_even_if_its_row_comes_back() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        p.put_service("a", &row(1)).unwrap();
        p.delete_service("a", "t", "svc1").unwrap();
        assert!(p.load_services().unwrap().is_empty());
        // a row written again under the same id (a stale copy) is still ignored: the tombstone wins
        p.put_service("a", &row(1)).unwrap();
        assert!(p.load_services().unwrap().is_empty());
    }

    #[test]
    fn a_deletion_that_cannot_be_recorded_leaves_the_service_stored() {
        let p = Persistence::open_with(Config::Faulty {
            inner: Box::new(Config::Memory),
            faults: persistant::Faults::fail_writes_after(1),
        })
        .unwrap();
        p.put_service("a", &row(1)).unwrap();
        assert!(p.delete_service("a", "t", "svc1").is_err());
        assert_eq!(p.load_services().unwrap().len(), 1);
    }

    #[test]
    fn audit_events_are_stored_in_order_with_timestamps_and_the_sequence_continues_after_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        {
            let p = Persistence::open(dir.path()).unwrap();
            assert_eq!(p.append_audit("one").unwrap(), 0);
            assert_eq!(p.append_audit("two").unwrap(), 1);
        }
        let p = Persistence::open(dir.path()).unwrap();
        assert_eq!(p.append_audit("three").unwrap(), 2, "the sequence continues");
        let all = p.load_audit(None, 100).unwrap();
        let lines: Vec<_> = all.iter().map(|(_, e)| e.line.as_str()).collect();
        assert_eq!(lines, ["one", "two", "three"]);
        assert!(all.windows(2).all(|w| w[0].1.ts_ms <= w[1].1.ts_ms), "timestamps do not go backwards");
        assert!(all[0].1.ts_ms > 1_700_000_000_000, "a real clock reading");
        let later = p.load_audit(Some(0), 100).unwrap();
        assert_eq!(later.len(), 2, "after=0 skips the first");
        assert_eq!(p.load_audit(None, 2).unwrap().len(), 2, "the limit applies");
    }

    #[test]
    fn the_audit_log_keeps_only_the_newest_events_up_to_the_limit() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        p.set_audit_limit(5);
        for i in 0..12 {
            p.append_audit(&format!("e{i}")).unwrap();
        }
        let lines: Vec<_> = p.load_audit(None, 100).unwrap().into_iter().map(|(_, e)| e.line).collect();
        assert_eq!(lines, ["e7", "e8", "e9", "e10", "e11"]);
    }

    #[test]
    fn a_reopened_store_prunes_from_the_right_place() {
        let dir = tempfile::tempdir().unwrap();
        {
            let p = Persistence::open(dir.path()).unwrap();
            p.set_audit_limit(3);
            for i in 0..6 {
                p.append_audit(&format!("a{i}")).unwrap();
            }
        }
        let p = Persistence::open(dir.path()).unwrap();
        p.set_audit_limit(3);
        p.append_audit("a6").unwrap();
        let lines: Vec<_> = p.load_audit(None, 100).unwrap().into_iter().map(|(_, e)| e.line).collect();
        assert_eq!(lines, ["a4", "a5", "a6"]);
    }

    #[test]
    fn more_than_a_page_of_audit_events_loads_in_order() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        let n = PAGE + 30;
        for i in 0..n {
            p.append_audit(&format!("{i:05}")).unwrap();
        }
        let all = p.load_audit(None, usize::MAX).unwrap();
        assert_eq!(all.len(), n);
        assert!(all.windows(2).all(|w| w[0].1.line < w[1].1.line));
    }

    fn audit_lines(p: &Persistence) -> Vec<String> {
        p.load_audit(None, usize::MAX).unwrap().into_iter().map(|(_, e)| e.line).collect()
    }

    fn five() -> Persistence {
        let p = Persistence::open_with(Config::Memory).unwrap();
        for i in 0..5 {
            p.append_audit(&format!("e{i}")).unwrap();
        }
        p
    }

    const K2: &str = "audit/00000000000000000002";

    #[test]
    fn an_untouched_audit_log_verifies_as_a_chain() {
        let c = five().verify_audit().unwrap();
        assert_eq!((c.events, c.chained, c.first_bad), (5, 5, None));
    }

    #[test]
    fn new_audit_events_are_hashed_with_v2_and_verify() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        p.append_audit_tagged("grant", Some("acme")).unwrap();
        p.append_audit("server-wide").unwrap();
        let (_, h) = p.audit_head().unwrap().unwrap();
        assert!(h.starts_with("v2:"), "{h}");
        assert_eq!(p.verify_audit().unwrap().first_bad, None);
    }

    #[test]
    fn a_retagged_audit_event_is_found() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        p.append_audit("before").unwrap();
        let seq = p.append_audit_tagged("grant", Some("acme")).unwrap();
        p.append_audit("after").unwrap();
        let key = format!("audit/{seq:020}");
        let mut e = p.audit_store.get_record::<AuditEvent>(&key).unwrap().unwrap();
        e.tenant = Some("globex".into());
        p.audit_store.put_record(&key, &e).unwrap();
        assert_eq!(p.verify_audit().unwrap().first_bad, Some(seq));
        e.tenant = None;
        p.audit_store.put_record(&key, &e).unwrap();
        assert_eq!(p.verify_audit().unwrap().first_bad, Some(seq), "a removed tag too");
    }

    #[test]
    fn a_log_written_under_v1_keeps_verifying_and_may_continue_under_v2() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        let mut seqs = Vec::new();
        for i in 0..3 {
            seqs.push(p.append_audit_tagged(&format!("e{i}"), Some("acme")).unwrap());
        }
        // Rewrite the first two as an older server would have: v1 hashes over the same chain.
        let mut prev = String::new();
        for &seq in &seqs[..2] {
            let key = format!("audit/{seq:020}");
            let mut e = p.audit_store.get_record::<AuditEvent>(&key).unwrap().unwrap();
            e.prev = prev.clone();
            e.hash = commy_wire::audit_hash_v1(seq, e.ts_ms, &e.prev, &e.line);
            prev = e.hash.clone();
            p.audit_store.put_record(&key, &e).unwrap();
        }
        // The third (v2) event follows the v1 chain.
        let key = format!("audit/{:020}", seqs[2]);
        let mut e = p.audit_store.get_record::<AuditEvent>(&key).unwrap().unwrap();
        e.prev = prev;
        e.hash = commy_wire::audit_hash_v2(seqs[2], e.ts_ms, &e.prev, e.tenant.as_deref(), &e.line);
        p.audit_store.put_record(&key, &e).unwrap();
        let c = p.verify_audit().unwrap();
        assert_eq!((c.events, c.chained, c.first_bad), (3, 3, None));
    }

    #[test]
    fn a_retagged_v2_event_is_never_served_to_the_other_tenant() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        let seq = p.append_audit_tagged("grant secret=1", Some("acme")).unwrap();
        let key = format!("audit/{seq:020}");
        let mut e = p.audit_store.get_record::<AuditEvent>(&key).unwrap().unwrap();
        e.tenant = Some("globex".into());
        p.audit_store.put_record(&key, &e).unwrap();
        let r = p.load_audit_for_tenant("globex", None, 10);
        assert!(r.is_err(), "a row that fails its hash is refused, not served: {r:?}");
        let r = p.load_audit_for_tenant("acme", None, 10).unwrap();
        assert!(r.0.is_empty(), "and it is no longer acme's either");
    }

    #[test]
    fn a_tagged_v1_event_from_a_0_27_server_is_still_served() {
        // The legacy formula, written out here (not through commy-wire) so the fixture does not
        // depend on the code under test.
        use sha2::{Digest, Sha256};
        let (seq, ts, line) = (0u64, 1_700_000_000_000u64, "grant");
        let mut h = Sha256::new();
        h.update(b"commy-audit-v1 ");
        h.update(seq.to_le_bytes());
        h.update(ts.to_le_bytes());
        h.update(0u64.to_le_bytes());
        h.update(line.as_bytes());
        let hash: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let p = Persistence::open_with(Config::Memory).unwrap();
        p.audit_store
            .put_record(
                "audit/00000000000000000000",
                &AuditEvent { ts_ms: ts, line: line.into(), prev: String::new(), hash, tenant: Some("acme".into()) },
            )
            .unwrap();
        assert_eq!(p.verify_audit().unwrap().first_bad, None);
        let (rows, _) = p.load_audit_for_tenant("acme", None, 10).unwrap();
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn an_unknown_hash_version_is_refused_not_skipped() {
        let p = five();
        let mut e = p.audit_store.get_record::<AuditEvent>(K2).unwrap().unwrap();
        e.hash = format!("v3:{}", &e.hash[3..]);
        p.audit_store.put_record(K2, &e).unwrap();
        assert_eq!(p.verify_audit().unwrap().first_bad, Some(2));
    }

    #[test]
    fn an_edited_audit_line_is_found_at_its_sequence() {
        let p = five();
        let mut e = p.audit_store.get_record::<AuditEvent>(K2).unwrap().unwrap();
        e.line = "forged".into();
        p.audit_store.put_record(K2, &e).unwrap();
        assert_eq!(p.verify_audit().unwrap().first_bad, Some(2));
    }

    #[test]
    fn an_edited_line_with_its_hash_recomputed_still_breaks_the_next_link() {
        let p = five();
        let mut e = p.audit_store.get_record::<AuditEvent>(K2).unwrap().unwrap();
        e.line = "forged".into();
        e.hash = audit_hash(2, e.ts_ms, &e.prev, e.tenant.as_deref(), &e.line);
        p.audit_store.put_record(K2, &e).unwrap();
        assert_eq!(p.verify_audit().unwrap().first_bad, Some(3));
    }

    #[test]
    fn a_removed_middle_event_is_found() {
        let p = five();
        p.audit_store.delete(K2).unwrap();
        assert_eq!(p.verify_audit().unwrap().first_bad, Some(3));
    }

    #[test]
    fn a_copied_event_in_another_slot_is_found() {
        let p = five();
        let e = p.audit_store.get_record::<AuditEvent>("audit/00000000000000000001").unwrap().unwrap();
        p.audit_store.put_record("audit/00000000000000000003", &e).unwrap();
        assert_eq!(p.verify_audit().unwrap().first_bad, Some(3));
    }

    #[test]
    fn two_events_swapped_into_each_others_slots_are_found() {
        let p = five();
        let k1 = "audit/00000000000000000001";
        let k2 = "audit/00000000000000000002";
        let e1 = p.audit_store.get_record::<AuditEvent>(k1).unwrap().unwrap();
        let e2 = p.audit_store.get_record::<AuditEvent>(k2).unwrap().unwrap();
        p.audit_store.put_record(k1, &e2).unwrap();
        p.audit_store.put_record(k2, &e1).unwrap();
        assert_eq!(p.verify_audit().unwrap().first_bad, Some(1));
    }

    #[test]
    fn tenant_reads_skip_untagged_and_other_tenants_events_and_page() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        p.append_audit("untagged").unwrap();
        p.append_audit_tagged("a1", Some("a")).unwrap();
        p.append_audit_tagged("b1", Some("b")).unwrap();
        p.append_audit_tagged("a2", Some("a")).unwrap();
        p.append_audit_tagged("a3", Some("a")).unwrap();
        let (rows, more) = p.load_audit_for_tenant("a", None, 2).unwrap();
        assert_eq!((rows.iter().map(|r| r.1.line.as_str()).collect::<Vec<_>>(), more), (vec!["a1", "a2"], true));
        let (rows, more) = p.load_audit_for_tenant("a", Some(rows[1].0), 2).unwrap();
        assert_eq!((rows.iter().map(|r| r.1.line.as_str()).collect::<Vec<_>>(), more), (vec!["a3"], false));
        assert!(p.load_audit_for_tenant("nobody", None, 10).unwrap().0.is_empty());
        assert_eq!(p.verify_audit().unwrap().first_bad, None, "tagging does not disturb the chain");
    }

    #[test]
    fn the_chain_continues_across_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        {
            let p = Persistence::open(dir.path()).unwrap();
            p.append_audit("one").unwrap();
            p.append_audit("two").unwrap();
        }
        let p = Persistence::open(dir.path()).unwrap();
        p.append_audit("three").unwrap();
        let c = p.verify_audit().unwrap();
        assert_eq!((c.events, c.chained, c.first_bad), (3, 3, None));
    }

    #[test]
    fn pruning_the_oldest_events_does_not_break_verification() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        p.set_audit_limit(3);
        for i in 0..10 {
            p.append_audit(&format!("e{i}")).unwrap();
        }
        let c = p.verify_audit().unwrap();
        assert_eq!((c.events, c.first_bad), (3, None));
    }

    /// An event as 0.19.x wrote it, before the chain existed.
    #[derive(Serialize, Deserialize)]
    struct UnchainedEvent {
        ts_ms: u64,
        line: String,
    }

    impl Record for UnchainedEvent {
        const KIND: &'static str = "commy-audit";
        const SCHEMA: u32 = 1;
    }

    #[test]
    fn events_written_before_the_chain_existed_load_and_the_chain_starts_after_them() {
        let dir = tempfile::tempdir().unwrap();
        {
            let p = Persistence::open(dir.path()).unwrap();
            for i in 0..2u64 {
                let e = UnchainedEvent { ts_ms: 1, line: format!("old{i}") };
                p.audit_store.put_record(&format!("audit/{i:020}"), &e).unwrap();
            }
        }
        let p = Persistence::open(dir.path()).unwrap();
        p.append_audit("new0").unwrap();
        p.append_audit("new1").unwrap();
        assert_eq!(audit_lines(&p), ["old0", "old1", "new0", "new1"]);
        let c = p.verify_audit().unwrap();
        assert_eq!((c.events, c.chained, c.first_bad), (4, 2, None));
    }

    #[test]
    fn the_head_changes_with_every_event_and_shows_a_cut_tail() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        assert_eq!(p.audit_head().unwrap(), None);
        p.append_audit("a").unwrap();
        let h0 = p.audit_head().unwrap().unwrap();
        p.append_audit("b").unwrap();
        let h1 = p.audit_head().unwrap().unwrap();
        assert_ne!(h0, h1);
        assert_eq!((h0.0, h1.0), (0, 1));
        // cutting the last event off leaves a chain that still verifies, but its head is no longer
        // the one an operator recorded
        p.audit_store.delete("audit/00000000000000000001").unwrap();
        assert_eq!(p.verify_audit().unwrap().first_bad, None);
        assert_eq!(p.audit_head().unwrap().unwrap(), h0);
    }

    #[test]
    fn a_recorded_head_matches_the_log_it_came_from_and_still_does_after_more_events() {
        let p = five();
        let (seq, hash) = p.audit_head().unwrap().unwrap();
        assert_eq!(p.check_audit_anchor(seq, &hash).unwrap(), AnchorCheck::Matches);
        p.append_audit("later").unwrap();
        assert_eq!(p.check_audit_anchor(seq, &hash).unwrap(), AnchorCheck::Matches);
    }

    #[test]
    fn a_cut_tail_is_found_against_a_recorded_head() {
        let p = five();
        let (seq, hash) = p.audit_head().unwrap().unwrap();
        p.audit_store.delete("audit/00000000000000000004").unwrap();
        p.audit_store.delete("audit/00000000000000000003").unwrap();
        assert_eq!(p.verify_audit().unwrap().first_bad, None, "the chain alone cannot see it");
        assert_eq!(p.check_audit_anchor(seq, &hash).unwrap(), AnchorCheck::Missing);
    }

    #[test]
    fn a_rewritten_log_is_found_against_a_recorded_head() {
        let p = five();
        let (seq, hash) = p.audit_head().unwrap().unwrap();
        let q = Persistence::open_with(Config::Memory).unwrap();
        for i in 0..5 {
            q.append_audit(&format!("other{i}")).unwrap();
        }
        assert_eq!(q.check_audit_anchor(seq, &hash).unwrap(), AnchorCheck::Differs);
    }

    #[test]
    fn a_head_older_than_the_retained_events_is_reported_as_pruned_not_as_cut() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        p.set_audit_limit(3);
        p.append_audit("a").unwrap();
        let (seq, hash) = p.audit_head().unwrap().unwrap();
        for i in 0..10 {
            p.append_audit(&format!("e{i}")).unwrap();
        }
        assert_eq!(p.check_audit_anchor(seq, &hash).unwrap(), AnchorCheck::Pruned);
    }

    #[test]
    fn the_head_is_written_to_and_read_from_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("anchor.txt");
        let p = five();
        assert!(p.write_audit_anchor(&file).unwrap());
        assert_eq!(read_audit_anchor(&file).unwrap(), p.audit_head().unwrap().unwrap());
        let empty = Persistence::open_with(Config::Memory).unwrap();
        assert!(!empty.write_audit_anchor(&dir.path().join("none")).unwrap(), "nothing to write yet");
    }

    fn snap(through: u64) -> GrantSnapshot {
        GrantSnapshot { through, rows: Vec::new() }
    }

    // ---- R40: tests for mutants the first cargo-mutants run left alive (docs/R40-MUTATION-RECORD.md) ----

    #[test]
    fn a_persist_error_names_the_state_store() {
        assert_eq!(PersistError("disk full".into()).to_string(), "state store: disk full");
    }

    #[test]
    fn a_reopened_store_counts_only_the_ops_after_the_snapshot_as_pending() {
        let dir = tempfile::tempdir().unwrap();
        {
            let p = Persistence::open(dir.path()).unwrap();
            for i in 0..5 {
                p.append_grant_op(&op(&format!("c{i}"))).unwrap();
            }
            // A crash between "write the snapshot" and "remove the folded ops": the snapshot says
            // through 1, but ops 0 and 1 are still on disk.
            p.store.put_record(SNAPSHOT_KEY, &snap(1)).unwrap();
        }
        let p = Persistence::open(dir.path()).unwrap();
        assert_eq!(p.pending_grant_ops(), 3, "ops 2, 3 and 4 are after the snapshot; 0 and 1 are covered");
    }

    #[test]
    fn pruning_removes_at_most_eight_events_per_append() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        for i in 0..20 {
            p.append_audit(&format!("e{i}")).unwrap();
        }
        p.set_audit_limit(1);
        p.append_audit("last").unwrap();
        let n = p.load_audit(None, 100).unwrap().len();
        assert_eq!(n, 21 - 8, "21 events, the cap removes 8, the rest wait for later appends");
        p.append_audit("again").unwrap();
        assert_eq!(p.load_audit(None, 100).unwrap().len(), 22 - 16, "each append removes up to 8 more");
    }

    #[test]
    fn compaction_removes_the_folded_ops_keeps_later_ones_and_never_reuses_a_number() {
        let dir = tempfile::tempdir().unwrap();
        {
            let p = Persistence::open(dir.path()).unwrap();
            for c in ["a", "b", "c"] {
                p.append_grant_op(&op(c)).unwrap();
            }
            assert_eq!(p.pending_grant_ops(), 3);
            p.compact_grants(&snap(1)).unwrap();
            assert_eq!(p.pending_grant_ops(), 1);
            let l = p.load_grants().unwrap();
            assert_eq!(l.snapshot, Some(snap(1)));
            assert_eq!(l.ops.iter().map(|o| o.client.as_str()).collect::<Vec<_>>(), ["c"]);
            assert_eq!(l.last_seq, Some(2));
            p.compact_grants(&snap(2)).unwrap();
        }
        let p = Persistence::open(dir.path()).unwrap();
        assert_eq!(p.pending_grant_ops(), 0);
        assert_eq!(p.append_grant_op(&op("d")).unwrap(), 3, "the numbering continues past the snapshot");
    }

    #[test]
    fn operations_a_snapshot_covers_are_skipped_if_removing_them_failed() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        for c in ["a", "b", "c"] {
            p.append_grant_op(&op(c)).unwrap();
        }
        // the snapshot is stored but nothing is removed (a crash between the two steps)
        p.store.put_record(SNAPSHOT_KEY, &snap(1)).unwrap();
        let l = p.load_grants().unwrap();
        assert_eq!(l.ops.len(), 1);
        assert_eq!(l.ops[0].client, "c");
    }

    #[test]
    fn a_snapshot_that_cannot_be_written_leaves_the_log_alone() {
        let p = Persistence::open_with(Config::Faulty {
            inner: Box::new(Config::Memory),
            faults: persistant::Faults::fail_writes_after(2),
        })
        .unwrap();
        p.append_grant_op(&op("a")).unwrap();
        p.append_grant_op(&op("b")).unwrap();
        assert!(p.compact_grants(&snap(1)).is_err());
        let l = p.load_grants().unwrap();
        assert!(l.snapshot.is_none());
        assert_eq!(l.ops.len(), 2);
        assert_eq!(p.pending_grant_ops(), 2);
    }

    #[test]
    fn grant_ops_keep_their_order() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        for c in ["a", "b", "c"] {
            p.append_grant_op(&op(c)).unwrap();
        }
        let clients: Vec<_> = p.load_grant_ops().unwrap().into_iter().map(|o| o.client).collect();
        assert_eq!(clients, ["a", "b", "c"]);
    }

    #[test]
    fn more_than_one_page_of_ops_loads_in_order() {
        let p = Persistence::open_with(Config::Memory).unwrap();
        let n = PAGE + 40;
        for i in 0..n {
            p.append_grant_op(&op(&format!("c{i:04}"))).unwrap();
        }
        let ops = p.load_grant_ops().unwrap();
        assert_eq!(ops.len(), n);
        assert_eq!(ops[0].client, "c0000");
        assert_eq!(ops[n - 1].client, format!("c{:04}", n - 1));
    }

    #[test]
    fn a_reopened_store_continues_the_sequence_and_keeps_everything() {
        let dir = tempfile::tempdir().unwrap();
        {
            let p = Persistence::open(dir.path()).unwrap();
            p.append_grant_op(&op("first")).unwrap();
            p.put_service("a", &row(1)).unwrap();
        }
        let p = Persistence::open(dir.path()).unwrap();
        assert_eq!(p.append_grant_op(&op("second")).unwrap(), 1, "the sequence continues");
        let clients: Vec<_> = p.load_grant_ops().unwrap().into_iter().map(|o| o.client).collect();
        assert_eq!(clients, ["first", "second"]);
        assert_eq!(p.load_services().unwrap().len(), 1);
    }

    #[test]
    fn a_failed_write_is_reported_and_does_not_advance_the_sequence() {
        // The first write goes through, the second and later ones fail.
        let p = Persistence::open_with(Config::Faulty {
            inner: Box::new(Config::Memory),
            faults: persistant::Faults::fail_writes_after(1),
        })
        .unwrap();
        assert_eq!(p.append_grant_op(&op("kept")).unwrap(), 0);
        assert!(p.append_grant_op(&op("lost")).is_err());
        assert!(p.append_grant_op(&op("lost-too")).is_err());
        let clients: Vec<_> = p.load_grant_ops().unwrap().into_iter().map(|o| o.client).collect();
        assert_eq!(clients, ["kept"], "a failed append leaves nothing behind");
    }

    // ---- state_storage: the registry backend (docs/PLAN-PERSISTANT-B.md) -------------------------

    fn registry_memory() -> Persistence {
        Persistence::from_stores(
            StateKv::open_registry_memory().unwrap(),
            StateKv::open_registry_memory().unwrap(),
        )
        .unwrap()
    }

    /// Services, grants (append, compact, reload) and the audit chain, the same steps on either backend.
    fn exercise(p: &Persistence) {
        p.put_service("a", &row(1)).unwrap();
        p.put_service("b", &row(2)).unwrap();
        p.delete_service("b", "t", "svc2").unwrap();
        assert_eq!(p.load_services().unwrap(), vec![("a".to_string(), row(1))]);
        for c in ["c1", "c2", "c3"] {
            p.append_grant_op(&op(c)).unwrap();
        }
        let clients: Vec<_> = p.load_grant_ops().unwrap().into_iter().map(|o| o.client).collect();
        assert_eq!(clients, ["c1", "c2", "c3"], "operations come back in order");
        assert_eq!(p.append_audit("one").unwrap(), 0);
        assert_eq!(p.append_audit("two").unwrap(), 1);
        let lines: Vec<_> = p.load_audit(None, 100).unwrap().into_iter().map(|(_, e)| e.line).collect();
        assert_eq!(lines, ["one", "two"]);
        assert!(p.verify_audit().unwrap().first_bad.is_none(), "the hash chain verifies");
    }

    #[test]
    fn the_registry_backend_stores_services_grants_and_the_audit_chain_like_the_store() {
        exercise(&registry_memory());
        exercise(&Persistence::open_with(Config::Memory).unwrap());
    }

    #[test]
    fn a_listing_longer_than_one_page_comes_back_whole_and_in_order_on_the_registry() {
        let p = registry_memory();
        let n = PAGE + 44;
        for i in 0..n {
            p.append_grant_op(&op(&format!("c{i}"))).unwrap();
        }
        let ops = p.load_grant_ops().unwrap();
        assert_eq!(ops.len(), n);
        assert_eq!(ops[0].client, "c0");
        assert_eq!(ops[n - 1].client, format!("c{}", n - 1));
    }

    #[test]
    fn fs_durable_state_survives_a_reopen_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        {
            let p = Persistence::open_storage(dir.path(), StateStorage::FsDurable).unwrap();
            exercise(&p);
        }
        assert!(dir.path().join(DURABLE_STATE).is_dir() && dir.path().join(DURABLE_AUDIT).is_dir());
        assert!(!holds_files(&dir.path().join("data")).unwrap(), "the fs layout is not touched");
        let p = Persistence::open_storage(dir.path(), StateStorage::FsDurable).unwrap();
        assert_eq!(p.load_services().unwrap().len(), 1);
        assert_eq!(p.load_grant_ops().unwrap().len(), 3);
        assert_eq!(p.append_grant_op(&op("c4")).unwrap(), 3, "the sequence continues after the reopen");
        assert_eq!(p.append_audit("three").unwrap(), 2);
        assert!(p.verify_audit().unwrap().first_bad.is_none());
    }

    #[test]
    fn a_directory_holding_the_other_layout_is_refused_naming_the_setting() {
        // written with fs, opened as fs-durable
        let dir = tempfile::tempdir().unwrap();
        Persistence::open(dir.path()).unwrap().put_service("a", &row(1)).unwrap();
        let e = Persistence::open_storage(dir.path(), StateStorage::FsDurable).err().expect("refused");
        assert!(e.0.contains("state_storage = fs-durable") && e.0.contains("state_storage = fs"), "{e}");
        assert_eq!(
            Persistence::open(dir.path()).unwrap().load_services().unwrap().len(),
            1,
            "the refusal changed nothing"
        );
        // written with fs-durable, opened as fs
        let dir = tempfile::tempdir().unwrap();
        Persistence::open_storage(dir.path(), StateStorage::FsDurable)
            .unwrap()
            .put_service("a", &row(1))
            .unwrap();
        let e = Persistence::open(dir.path()).err().expect("refused");
        assert!(e.0.contains("state_storage = fs-durable") && e.0.contains("forget every service"), "{e}");
        assert_eq!(
            Persistence::open_storage(dir.path(), StateStorage::FsDurable).unwrap().load_services().unwrap().len(),
            1
        );
    }

    #[test]
    fn an_empty_or_never_written_directory_opens_under_either_value() {
        let dir = tempfile::tempdir().unwrap();
        drop(Persistence::open(dir.path()).unwrap()); // creates the fs directories, writes nothing
        drop(Persistence::open_storage(dir.path(), StateStorage::FsDurable).unwrap());
        let fresh = tempfile::tempdir().unwrap();
        drop(Persistence::open_storage(fresh.path(), StateStorage::FsDurable).unwrap());
        drop(Persistence::open(fresh.path()).unwrap());
    }

    #[test]
    fn a_write_the_durable_backend_cannot_make_refuses_the_change() {
        let dir = tempfile::tempdir().unwrap();
        let p = Persistence::open_storage(dir.path(), StateStorage::FsDurable).unwrap();
        p.put_service("a", &row(1)).unwrap();
        p.append_grant_op(&op("kept")).unwrap();
        // The state directory stops being a directory: every write now fails.
        let root = dir.path().join(DURABLE_STATE);
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::write(&root, b"not a directory").unwrap();
        assert!(p.put_service("b", &row(2)).is_err());
        assert!(p.append_grant_op(&op("lost")).is_err());
        assert!(p.delete_service("a", "t", "svc1").is_err());
    }

    #[test]
    fn state_storage_parses_the_two_words_and_refuses_anything_else() {
        assert_eq!(StateStorage::parse("fs").unwrap(), StateStorage::Fs);
        assert_eq!(StateStorage::parse("fs-durable").unwrap(), StateStorage::FsDurable);
        assert_eq!(StateStorage::default(), StateStorage::Fs, "the default is today's layout");
        for bad in ["", "FS", "durable", "sqlite", "fs durable"] {
            assert!(StateStorage::parse(bad).unwrap_err().contains(bad), "{bad:?}");
        }
        assert_eq!(StateStorage::FsDurable.as_str(), "fs-durable");
        assert_eq!(StateStorage::Fs.as_str(), "fs");
    }

    #[test]
    fn holds_files_means_a_file_at_any_depth_and_nothing_else() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        assert!(!holds_files(&root.join("missing")).unwrap(), "no directory holds nothing");
        std::fs::create_dir_all(root.join("a/b/c")).unwrap();
        assert!(!holds_files(&root.join("a")).unwrap(), "empty directories hold nothing");
        std::fs::write(root.join("a/b/c/f"), b"x").unwrap();
        assert!(holds_files(&root.join("a")).unwrap(), "a file three levels down counts");
        std::fs::write(root.join("top"), b"x").unwrap();
        std::fs::create_dir(root.join("only-top")).unwrap();
        std::fs::write(root.join("only-top/f"), b"x").unwrap();
        assert!(holds_files(&root.join("only-top")).unwrap(), "a file directly inside counts");
        assert!(
            holds_files(&root.join("top")).is_err(),
            "a path that is a file, not a directory, is an error and not an empty answer"
        );
    }
}
