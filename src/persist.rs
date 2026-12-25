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

    /// As [`StateKv::open_durable`] on a directory that must already exist: it creates nothing, so a
    /// read-only look at a target leaves it as it was.
    fn open_durable_existing(root: &Path) -> Result<Self, PersistError> {
        if !root.is_dir() {
            return Err(err(format!("{} is not a directory", root.display())));
        }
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
    /// Held for the life of the value when the state lives in a directory: a second server (or a
    /// `migrate-state` run) on the same directory finds it taken. `None` for in-memory stores.
    _lock: Option<DirLock>,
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
        let lock = DirLock::take(dir)?;
        if storage == StateStorage::FsDurable {
            let state = StateKv::open_durable(&dir.join(DURABLE_STATE))?;
            let audit = StateKv::open_durable(&dir.join(DURABLE_AUDIT))?;
            return Self::from_stores(state, audit, Some(lock));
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
        let (state, audit) = (fs("data")?, fs("audit")?);
        let mut p = Self::open_with_audit(state, audit)?;
        p._lock = Some(lock);
        Ok(p)
    }

    /// Open on any PersistAnt backend, the same kind for the state and (separately) the audit log
    /// (tests use memory and fault-injecting fakes).
    pub fn open_with(config: Config) -> Result<Self, PersistError> {
        Self::open_with_audit(config.clone(), config)
    }

    /// Open with different backends for the state and the audit log.
    pub fn open_with_audit(state: Config, audit: Config) -> Result<Self, PersistError> {
        Self::from_stores(StateKv::open(state)?, StateKv::open(audit)?, None)
    }

    fn from_stores(store: StateKv, audit_store: StateKv, lock: Option<DirLock>) -> Result<Self, PersistError> {
        let this = Persistence {
            store,
            _lock: lock,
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

// ---- the state directory lock ------------------------------------------------------------------

/// The file in a state directory that a running server holds (exclusively) for its whole life. A
/// second server on the same directory is refused, and `migrate-state` refuses a directory that is in
/// use. A directory a pre-0.34.10 server uses has no such file, so the check cannot see that server:
/// stop it before migrating.
const LOCK_FILE: &str = "commy.lock";

struct DirLock {
    _file: std::fs::File,
}

impl DirLock {
    fn take(dir: &Path) -> Result<DirLock, PersistError> {
        let path = dir.join(LOCK_FILE);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| err(format!("{}: {e}", path.display())))?;
        match file.try_lock() {
            Ok(()) => Ok(DirLock { _file: file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(PersistError(format!(
                "{} is in use by another Commy server (it holds {}); stop that server first, or use a different state_dir",
                dir.display(),
                path.display()
            ))),
            Err(std::fs::TryLockError::Error(e)) => Err(err(format!("{}: {e}", path.display()))),
        }
    }

    /// Is a server holding `dir`? Reads only: it never creates the lock file, and a directory without
    /// one is reported as not in use.
    fn held(dir: &Path) -> Result<bool, PersistError> {
        let path = dir.join(LOCK_FILE);
        let file = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(err(format!("{}: {e}", path.display()))),
        };
        match file.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(std::fs::TryLockError::WouldBlock) => Ok(true),
            Err(std::fs::TryLockError::Error(e)) => Err(err(format!("{}: {e}", path.display()))),
        }
    }
}

// ---- migrate-state: fs -> fs-durable ------------------------------------------------------------

/// Which store a record is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Which {
    State,
    Audit,
}

/// Every kind of record the state directory holds, read typed so a damaged or unknown record is an
/// error and not a silent drop.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Rec {
    Service(ServiceRow),
    Deleted(Tombstone),
    Op(GrantOp),
    Snapshot(GrantSnapshot),
    Audit(AuditEvent),
}

impl Rec {
    /// The bytes compared and counted: the record as JSON.
    fn json(&self) -> Vec<u8> {
        let v = match self {
            Rec::Service(r) => serde_json::to_vec(r),
            Rec::Deleted(r) => serde_json::to_vec(r),
            Rec::Op(r) => serde_json::to_vec(r),
            Rec::Snapshot(r) => serde_json::to_vec(r),
            Rec::Audit(r) => serde_json::to_vec(r),
        };
        v.expect("these records serialise")
    }

    fn put(&self, kv: &StateKv, key: &str) -> Result<(), KvError> {
        match self {
            Rec::Service(r) => kv.put_record(key, r),
            Rec::Deleted(r) => kv.put_record(key, r),
            Rec::Op(r) => kv.put_record(key, r),
            Rec::Snapshot(r) => kv.put_record(key, r),
            Rec::Audit(r) => kv.put_record(key, r),
        }
    }
}

type Inventory = std::collections::BTreeMap<(Which, String), Rec>;

fn read_all<R: Record + Send + 'static>(
    kv: &StateKv,
    prefix: &str,
    which: Which,
    wrap: fn(R) -> Rec,
    out: &mut Inventory,
) -> Result<(), String> {
    for key in kv.keys(prefix).map_err(|e| format!("listing `{prefix}`: {e}"))? {
        let rec = kv
            .get_record::<R>(&key)
            .map_err(|e| format!("reading `{key}`: {e}"))?
            .ok_or_else(|| format!("`{key}` was listed and then not found"))?;
        out.insert((which, key), wrap(rec));
    }
    Ok(())
}

/// Every record in the two stores. A key outside the known prefixes is an error: migrating must not
/// drop what it does not understand.
fn inventory(state: &StateKv, audit: &StateKv) -> Result<Inventory, String> {
    let mut inv = Inventory::new();
    read_all::<ServiceRow>(state, "services/", Which::State, Rec::Service, &mut inv)?;
    read_all::<Tombstone>(state, "deleted/", Which::State, Rec::Deleted, &mut inv)?;
    read_all::<GrantOp>(state, "grants/", Which::State, Rec::Op, &mut inv)?;
    read_all::<GrantSnapshot>(state, SNAPSHOT_KEY, Which::State, Rec::Snapshot, &mut inv)?;
    read_all::<AuditEvent>(audit, "audit/", Which::Audit, Rec::Audit, &mut inv)?;
    let known = |k: &str| {
        ["services/", "deleted/", "grants/", "audit/"].iter().any(|p| k.starts_with(p)) || k == SNAPSHOT_KEY
    };
    for (kv, which) in [(state, Which::State), (audit, Which::Audit)] {
        for key in kv.keys("").map_err(|e| format!("listing every key: {e}"))? {
            if !known(&key) || !inv.contains_key(&(which, key.clone())) {
                return Err(format!("the store holds `{key}`, which migrate-state does not know; nothing is migrated"));
            }
        }
    }
    Ok(inv)
}

/// What a migration found or did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub outcome: MigrationOutcome,
    pub records: u64,
    pub bytes: u64,
    /// (sequence, hash) of the newest audit event, if any.
    pub audit_head: Option<(u64, String)>,
    /// Where the fs-durable state is (or would be).
    pub target: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrationOutcome {
    /// Nothing written: the source was read and the plan is shown.
    DryRun,
    /// Written, re-read from disk and compared equal.
    Written,
    /// The target already holds exactly the source's records; nothing was changed.
    AlreadyMigrated,
}

/// Why a migration stopped; each has its own exit code. Whatever the code, `state_storage` and the
/// source directory are untouched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrateFailure {
    Usage,
    SourceInUse,
    SourceUnreadable,
    TargetConflict,
    VerifyMismatch,
    WriteFailed,
}

impl MigrateFailure {
    pub fn code(self) -> i32 {
        match self {
            MigrateFailure::Usage => 2,
            MigrateFailure::SourceInUse => 3,
            MigrateFailure::SourceUnreadable => 4,
            MigrateFailure::TargetConflict => 5,
            MigrateFailure::VerifyMismatch => 6,
            MigrateFailure::WriteFailed => 7,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            MigrateFailure::Usage => "USAGE",
            MigrateFailure::SourceInUse => "SOURCE_IN_USE",
            MigrateFailure::SourceUnreadable => "SOURCE_UNREADABLE",
            MigrateFailure::TargetConflict => "TARGET_CONFLICT",
            MigrateFailure::VerifyMismatch => "VERIFY_MISMATCH",
            MigrateFailure::WriteFailed => "WRITE_FAILED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrateError {
    pub failure: MigrateFailure,
    pub message: String,
}

impl std::fmt::Display for MigrateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}): {}", self.failure.name(), self.failure.code(), self.message)
    }
}

impl std::error::Error for MigrateError {}

fn fail<T>(failure: MigrateFailure, message: impl Into<String>) -> Result<T, MigrateError> {
    Err(MigrateError { failure, message: message.into() })
}

fn head_of(inv: &Inventory) -> Option<(u64, String)> {
    inv.iter()
        .rev()
        .find_map(|((w, k), r)| match (w, r) {
            (Which::Audit, Rec::Audit(e)) => Some((audit_seq_of(k), e.hash.clone())),
            _ => None,
        })
}

fn totals(inv: &Inventory) -> (u64, u64) {
    (inv.len() as u64, inv.values().map(|r| r.json().len() as u64).sum())
}

/// The source's records, read without writing anything into the source directory.
fn read_source(from: &Path) -> Result<Inventory, MigrateError> {
    if !from.is_dir() {
        return fail(MigrateFailure::SourceUnreadable, format!("{} is not a directory", from.display()));
    }
    match DirLock::held(from) {
        Ok(false) => {}
        Ok(true) => {
            return fail(
                MigrateFailure::SourceInUse,
                format!("a Commy server is running on {}; stop it, then run this again", from.display()),
            )
        }
        Err(e) => return fail(MigrateFailure::SourceUnreadable, e.to_string()),
    }
    if !holds_files(&from.join("data")).map_err(|e| MigrateError { failure: MigrateFailure::SourceUnreadable, message: e.0 })?
        && !holds_files(&from.join("audit")).map_err(|e| MigrateError { failure: MigrateFailure::SourceUnreadable, message: e.0 })?
    {
        let hint = if holds_files(&from.join(DURABLE_STATE)).unwrap_or(false) {
            " (it holds the fs-durable layout already)"
        } else {
            ""
        };
        return fail(
            MigrateFailure::SourceUnreadable,
            format!("{} holds no state_storage = fs data (`data` and `audit`){hint}", from.display()),
        );
    }
    let open = |name: &str| -> Result<StateKv, MigrateError> {
        // Read, List and Stat only, and no scratch directory: opening must not write into the source.
        let needs = Needs::new().with(Need::Read).with(Need::Stat).with(Need::List);
        let config = Config::Fs { root: from.join(name), atomic_write_dir: None };
        match Store::open(config, needs) {
            Ok(store) => Ok(StateKv { backend: Backend::Store(store) }),
            Err(e) => fail(MigrateFailure::SourceUnreadable, format!("{}: {e}", from.join(name).display())),
        }
    };
    let (state, audit) = (open("data")?, open("audit")?);
    inventory(&state, &audit).or_else(|m| fail(MigrateFailure::SourceUnreadable, m))
}

/// The target's records if it holds an fs-durable state, read without a lock and without writing.
fn read_target(to: &Path) -> Result<Inventory, String> {
    let open = |name: &str| StateKv::open_durable_existing(&to.join(name)).map_err(|e| e.0);
    inventory(&open(DURABLE_STATE)?, &open(DURABLE_AUDIT)?)
}

fn sibling(to: &Path, suffix: &str) -> PathBuf {
    let mut s = to.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Copy the fs state under `from` into a new fs-durable state at `to` (`apply`), or only read and
/// report (`!apply`). Never writes into `from`; never changes a setting; `to` appears only once its
/// records have been read back from disk and compared equal.
pub fn migrate_state(from: &Path, to: &Path, apply: bool) -> Result<MigrationReport, MigrateError> {
    migrate_state_with(from, to, apply, &|_, _| {})
}

fn migrate_state_with(
    from: &Path,
    to: &Path,
    apply: bool,
    after_write: &dyn Fn(&StateKv, &StateKv),
) -> Result<MigrationReport, MigrateError> {
    // The real path of the deepest part that exists, then the rest as written, so a directory that
    // does not exist yet is compared in the same form as one that does.
    let norm = |p: &Path| -> PathBuf {
        let mut rest = Vec::new();
        let mut cur = p.to_path_buf();
        loop {
            if let Ok(real) = std::fs::canonicalize(&cur) {
                return rest.iter().rev().fold(real, |acc, c| acc.join(c));
            }
            match (cur.file_name().map(|n| n.to_owned()), cur.parent().map(Path::to_path_buf)) {
                (Some(name), Some(parent)) => {
                    rest.push(name);
                    cur = parent;
                }
                _ => return p.to_path_buf(),
            }
        }
    };
    let (nf, nt) = (norm(from), norm(to));
    if nf == nt || nt.starts_with(&nf) || nf.starts_with(&nt) {
        return fail(
            MigrateFailure::Usage,
            "the target must be a new directory, not the source and not inside it (a migration never works in place)",
        );
    }
    let source = read_source(from)?;
    let (records, bytes) = totals(&source);
    let audit_head = head_of(&source);
    let report = |outcome| MigrationReport { outcome, records, bytes, audit_head: audit_head.clone(), target: to.to_path_buf() };

    if holds_files(to).map_err(|e| MigrateError { failure: MigrateFailure::TargetConflict, message: e.0 })? {
        return match read_target(to) {
            Ok(found) if found == source => Ok(report(MigrationOutcome::AlreadyMigrated)),
            Ok(_) => fail(
                MigrateFailure::TargetConflict,
                format!("{} already holds different state; choose another --to or remove it yourself (this command never deletes)", to.display()),
            ),
            Err(m) => fail(
                MigrateFailure::TargetConflict,
                format!("{} is not empty and does not hold an fs-durable state that can be read ({m})", to.display()),
            ),
        };
    }
    if !apply {
        return Ok(report(MigrationOutcome::DryRun));
    }
    let partial = sibling(to, ".partial");
    if partial.exists() {
        return fail(
            MigrateFailure::TargetConflict,
            format!("{} is left from an earlier run; look at it and remove it yourself, then run this again", partial.display()),
        );
    }
    let wf = |m: String| MigrateError { failure: MigrateFailure::WriteFailed, message: m };
    {
        let state = StateKv::open_durable(&partial.join(DURABLE_STATE)).map_err(|e| wf(e.0))?;
        let audit = StateKv::open_durable(&partial.join(DURABLE_AUDIT)).map_err(|e| wf(e.0))?;
        for ((which, key), rec) in &source {
            let kv = if *which == Which::State { &state } else { &audit };
            rec.put(kv, key).map_err(|e| wf(format!("writing `{key}`: {e}")))?;
        }
        after_write(&state, &audit);
    }
    let found = read_target(&partial).map_err(|m| MigrateError {
        failure: MigrateFailure::VerifyMismatch,
        message: format!("re-reading what was written failed: {m}; nothing was switched; {} is left for you to look at", partial.display()),
    })?;
    if found != source {
        let (fr, fb) = totals(&found);
        return fail(
            MigrateFailure::VerifyMismatch,
            format!(
                "what was written does not match the source (source: {records} records, {bytes} bytes, audit head {audit_head:?}; written: {fr} records, {fb} bytes, audit head {:?}); nothing was switched; {} is left for you to look at",
                head_of(&found),
                partial.display()
            ),
        );
    }
    std::fs::rename(&partial, to).map_err(|e| wf(format!("moving {} to {}: {e}", partial.display(), to.display())))?;
    Ok(report(MigrationOutcome::Written))
}

/// `commy migrate-state --from <state_dir> [--to <dir>] [--apply]`: parse, run, print, and return the
/// process exit code (0, or a [`MigrateFailure`] code).
pub fn migrate_state_cli(args: &[String], out: &mut dyn std::io::Write, err_out: &mut dyn std::io::Write) -> i32 {
    let (mut from, mut to, mut apply) = (None, None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--from" => from = it.next().cloned(),
            "--to" => to = it.next().cloned(),
            "--apply" => apply = true,
            other => {
                let _ = writeln!(err_out, "[migrate-state] {}", MigrateError { failure: MigrateFailure::Usage, message: format!("unknown argument `{other}`; usage: commy migrate-state --from <state_dir> [--to <new dir>] [--apply]") });
                return MigrateFailure::Usage.code();
            }
        }
    }
    let Some(from) = from else {
        let _ = writeln!(err_out, "[migrate-state] {}", MigrateError { failure: MigrateFailure::Usage, message: "--from <state_dir> is required; usage: commy migrate-state --from <state_dir> [--to <new dir>] [--apply]".into() });
        return MigrateFailure::Usage.code();
    };
    let from = PathBuf::from(from);
    let to = to.map(PathBuf::from).unwrap_or_else(|| sibling(&from, ".durable"));
    match migrate_state(&from, &to, apply) {
        Ok(r) => {
            let head = r.audit_head.as_ref().map_or("none".to_string(), |(s, h)| format!("{s}:{h}"));
            let what = match r.outcome {
                MigrationOutcome::DryRun => "DRY RUN: nothing was written. Run again with --apply to write the target",
                MigrationOutcome::Written => "WRITTEN: the target was re-read from disk and matches the source",
                MigrationOutcome::AlreadyMigrated => "ALREADY MIGRATED: the target holds exactly the source's records; nothing was changed",
            };
            let _ = writeln!(out, "[migrate-state] {what}");
            let _ = writeln!(out, "[migrate-state] source {} (never modified); target {}", from.display(), r.target.display());
            let _ = writeln!(out, "[migrate-state] {} records, {} bytes (as JSON), audit head {head}", r.records, r.bytes);
            let _ = writeln!(out, "[migrate-state] state_storage and state_dir were NOT changed. To use the target: stop the server, set state_storage = \"fs-durable\" and state_dir = \"{}\", start it.", r.target.display());
            0
        }
        Err(e) => {
            let _ = writeln!(err_out, "[migrate-state] {e}");
            let _ = writeln!(err_out, "[migrate-state] nothing was switched; the source directory and state_storage are unchanged");
            e.failure.code()
        }
    }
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
    fn an_event_placed_after_a_gap_in_the_sequence_is_found() {
        let p = five();
        let k2 = "audit/00000000000000000002";
        let k9 = "audit/00000000000000000009";
        let (_, head) = p.audit_head().unwrap().unwrap();
        let mut e = p.audit_store.get_record::<AuditEvent>(k2).unwrap().unwrap();
        e.line = "inserted".into();
        e.prev = head;
        e.hash = audit_hash(9, e.ts_ms, &e.prev, e.tenant.as_deref(), &e.line);
        p.audit_store.put_record(k9, &e).unwrap();
        assert_eq!(p.verify_audit().unwrap().first_bad, Some(9));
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
            None,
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

    // ---- migrate-state ----------------------------------------------------------------------------

    /// An fs-layout state directory with services (one deleted), grant operations (one compacted away,
    /// so the numbers have a gap) and audit events.
    fn fs_source(dir: &Path) {
        let p = Persistence::open(dir).unwrap();
        p.put_service("a", &row(1)).unwrap();
        p.put_service("b", &row(2)).unwrap();
        p.delete_service("b", "t", "svc2").unwrap();
        for c in ["c1", "c2", "c3"] {
            p.append_grant_op(&op(c)).unwrap();
        }
        p.compact_grants(&GrantSnapshot { through: 0, rows: vec![] }).unwrap();
        for l in ["one", "two", "three"] {
            p.append_audit(l).unwrap();
        }
    }

    /// Every file and directory under `dir` with its bytes: what "never modified" compares.
    fn tree(dir: &Path) -> std::collections::BTreeMap<String, Option<Vec<u8>>> {
        fn walk(base: &Path, d: &Path, out: &mut std::collections::BTreeMap<String, Option<Vec<u8>>>) {
            for e in std::fs::read_dir(d).unwrap() {
                let e = e.unwrap();
                let rel = e.path().strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                if e.file_type().unwrap().is_dir() {
                    out.insert(rel, None);
                    walk(base, &e.path(), out);
                } else {
                    // The lock file of a running server cannot be read on Windows while it is locked.
                    let bytes = if rel.ends_with(LOCK_FILE) { Some(Vec::new()) } else { Some(std::fs::read(e.path()).unwrap()) };
                    out.insert(rel, bytes);
                }
            }
        }
        let mut out = Default::default();
        walk(dir, dir, &mut out);
        out
    }

    fn cli(args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut o, mut e) = (Vec::new(), Vec::new());
        let code = migrate_state_cli(&args, &mut o, &mut e);
        (code, String::from_utf8(o).unwrap(), String::from_utf8(e).unwrap())
    }

    fn two_dirs() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("state"), root.path().join("new"));
        fs_source(&from);
        (root, from, to)
    }

    fn f(p: &Path) -> &str {
        p.to_str().unwrap()
    }

    #[test]
    fn a_dry_run_is_the_default_and_writes_nothing_anywhere() {
        let (root, from, to) = two_dirs();
        let before = tree(root.path());
        let (code, out, _) = cli(&["--from", f(&from), "--to", f(&to)]);
        assert_eq!(code, 0);
        assert!(out.contains("DRY RUN: nothing was written"), "{out}");
        assert_eq!(tree(root.path()), before, "no file, directory or byte changed, target included");
        assert!(!to.exists() && !sibling(&to, ".partial").exists());
    }

    #[test]
    fn apply_copies_every_record_and_the_new_state_opens_as_fs_durable() {
        let (_root, from, to) = two_dirs();
        let src = Persistence::open(&from).unwrap();
        let (services, ops, audit, head) =
            (src.load_services().unwrap(), src.load_grant_ops().unwrap(), src.load_audit(None, 100).unwrap(), src.audit_head().unwrap());
        drop(src);
        let (code, out, e) = cli(&["--from", f(&from), "--to", f(&to), "--apply"]);
        assert_eq!(code, 0, "{out}{e}");
        assert!(out.contains("WRITTEN") && out.contains("matches the source"), "{out}");
        let p = Persistence::open_storage(&to, StateStorage::FsDurable).unwrap();
        assert_eq!(p.load_services().unwrap(), services);
        assert_eq!(p.load_grant_ops().unwrap(), ops, "the operations and their gap in numbering survive");
        assert_eq!(p.load_audit(None, 100).unwrap(), audit);
        assert_eq!(p.audit_head().unwrap(), head, "the audit chain head is the same");
        assert!(p.verify_audit().unwrap().first_bad.is_none());
        assert_eq!(p.append_grant_op(&op("c4")).unwrap(), 3, "the next number continues after the last one");
        assert!(!sibling(&to, ".partial").exists(), "the partial directory became the target");
    }

    #[test]
    fn the_source_is_never_modified_by_a_dry_run_or_an_apply() {
        let (_root, from, to) = two_dirs();
        let before = tree(&from);
        assert_eq!(cli(&["--from", f(&from), "--to", f(&to)]).0, 0);
        assert_eq!(cli(&["--from", f(&from), "--to", f(&to), "--apply"]).0, 0);
        assert_eq!(cli(&["--from", f(&from), "--to", f(&to), "--apply"]).0, 0);
        assert_eq!(tree(&from), before);
        Persistence::open(&from).unwrap().load_services().unwrap(); // and it still opens as fs
    }

    #[test]
    fn a_directory_a_server_holds_is_refused_with_a_named_code_and_nothing_is_written() {
        let (root, from, to) = two_dirs();
        let _running = Persistence::open(&from).unwrap();
        let before = tree(root.path());
        let e = migrate_state(&from, &to, true).unwrap_err();
        assert_eq!(e.failure, MigrateFailure::SourceInUse);
        let (code, _, err) = cli(&["--from", f(&from), "--to", f(&to), "--apply"]);
        assert_eq!(code, 3);
        assert!(err.contains("SOURCE_IN_USE") && err.contains("stop it"), "{err}");
        assert_eq!(tree(root.path()), before);
    }

    #[test]
    fn a_second_server_on_the_same_state_directory_is_refused_until_the_first_stops() {
        let dir = tempfile::tempdir().unwrap();
        let first = Persistence::open(dir.path()).unwrap();
        let e = Persistence::open(dir.path()).err().expect("refused");
        assert!(e.0.contains("in use by another Commy server"), "{e}");
        let e = Persistence::open_storage(dir.path(), StateStorage::FsDurable).err().expect("refused");
        assert!(e.0.contains("in use by another Commy server"), "{e}");
        drop(first);
        Persistence::open(dir.path()).unwrap();
    }

    #[test]
    fn a_target_that_holds_something_else_is_refused_and_left_as_it_was() {
        let (root, from, to) = two_dirs();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("notes.txt"), b"mine").unwrap();
        let before = tree(root.path());
        for args in [vec!["--from", f(&from), "--to", f(&to)], vec!["--from", f(&from), "--to", f(&to), "--apply"]] {
            let (code, _, err) = cli(&args);
            assert_eq!(code, 5, "{err}");
            assert!(err.contains("TARGET_CONFLICT"), "{err}");
        }
        assert_eq!(tree(root.path()), before);
        // a different fs-durable state is a conflict too
        let other = root.path().join("other");
        Persistence::open_storage(&other, StateStorage::FsDurable).unwrap().put_service("x", &row(9)).unwrap();
        let e = migrate_state(&from, &other, true).unwrap_err();
        assert_eq!(e.failure, MigrateFailure::TargetConflict);
    }

    #[test]
    fn a_leftover_partial_directory_is_refused_not_overwritten() {
        let (root, from, to) = two_dirs();
        std::fs::create_dir_all(sibling(&to, ".partial")).unwrap();
        let before = tree(root.path());
        let e = migrate_state(&from, &to, true).unwrap_err();
        assert_eq!(e.failure, MigrateFailure::TargetConflict);
        assert!(e.message.contains(".partial"), "{e}");
        assert_eq!(tree(root.path()), before);
    }

    #[test]
    fn a_write_that_does_not_read_back_the_same_exits_with_a_mismatch_and_nothing_appears_at_the_target() {
        type Tamper = Box<dyn Fn(&StateKv, &StateKv)>;
        let cases: Vec<(&str, Tamper)> = vec![
            ("a record lost", Box::new(|s, _| s.delete("services/a").unwrap())),
            ("a record changed", Box::new(|s, _| s.put_record("services/a", &row(7)).unwrap())),
            ("an audit event lost", Box::new(|_, a| a.delete("audit/00000000000000000002").unwrap())),
            ("a record added", Box::new(|s, _| s.put_record("services/zz", &row(8)).unwrap())),
        ];
        for (name, tamper) in cases {
            let (_root, from, to) = two_dirs();
            let before = tree(&from);
            let e = migrate_state_with(&from, &to, true, &*tamper).unwrap_err();
            assert_eq!(e.failure, MigrateFailure::VerifyMismatch, "{name}: {e}");
            assert!(e.message.contains("nothing was switched"), "{name}: {e}");
            assert!(!to.exists(), "{name}: the target must not appear");
            assert!(sibling(&to, ".partial").exists(), "{name}: the partial is left to look at");
            assert_eq!(tree(&from), before, "{name}");
            assert_eq!(e.failure.code(), 6);
        }
    }

    #[test]
    fn a_second_run_on_a_completed_target_says_so_and_changes_nothing() {
        let (root, from, to) = two_dirs();
        assert_eq!(migrate_state(&from, &to, true).unwrap().outcome, MigrationOutcome::Written);
        let before = tree(root.path());
        for apply in [true, false] {
            let r = migrate_state(&from, &to, apply).unwrap();
            assert_eq!(r.outcome, MigrationOutcome::AlreadyMigrated);
        }
        let (code, out, _) = cli(&["--from", f(&from), "--to", f(&to), "--apply"]);
        assert_eq!((code, out.contains("ALREADY MIGRATED")), (0, true));
        assert_eq!(tree(root.path()), before, "not one byte changed, the target included");
    }

    #[test]
    fn migrating_changes_no_setting_and_the_report_says_the_operator_switches_by_hand() {
        let (_root, from, to) = two_dirs();
        let (_, out, _) = cli(&["--from", f(&from), "--to", f(&to), "--apply"]);
        assert!(out.contains("state_storage and state_dir were NOT changed"), "{out}");
        assert!(out.contains("state_storage = \"fs-durable\""), "{out}");
        assert_eq!(StateStorage::default(), StateStorage::Fs);
        // the target is a different directory than the source, never the source rewritten in place
        assert!(holds_files(&from.join("data")).unwrap() && !holds_files(&from.join(DURABLE_STATE)).unwrap());
    }

    #[test]
    fn the_report_counts_records_and_bytes_and_names_the_audit_head() {
        let (_root, from, to) = two_dirs();
        let r = migrate_state(&from, &to, true).unwrap();
        // services/a, deleted/b, services/b is gone, grants c2 and c3, the snapshot, three audit events
        assert_eq!(r.records, 8);
        assert!(r.bytes > 0);
        let (seq, hash) = r.audit_head.unwrap();
        assert_eq!(seq, 2);
        assert!(!hash.is_empty());
        let again = migrate_state(&from, &to, false).unwrap();
        assert_eq!((again.records, again.bytes), (r.records, r.bytes));
    }

    #[test]
    fn working_in_place_or_inside_the_source_is_refused() {
        let (_root, from, _to) = two_dirs();
        for to in [from.clone(), from.join("inside"), from.parent().unwrap().to_path_buf()] {
            let e = migrate_state(&from, &to, true).unwrap_err();
            assert_eq!(e.failure, MigrateFailure::Usage, "{}", to.display());
        }
    }

    #[test]
    fn a_source_that_is_empty_missing_or_already_fs_durable_is_refused_and_a_stranger_key_stops_it() {
        let root = tempfile::tempdir().unwrap();
        let to = root.path().join("new");
        for from in [root.path().join("missing"), root.path().join("empty")] {
            std::fs::create_dir_all(root.path().join("empty")).unwrap();
            assert_eq!(migrate_state(&from, &to, true).unwrap_err().failure, MigrateFailure::SourceUnreadable);
        }
        let durable = root.path().join("durable");
        Persistence::open_storage(&durable, StateStorage::FsDurable).unwrap().put_service("a", &row(1)).unwrap();
        let e = migrate_state(&durable, &to, true).unwrap_err();
        assert_eq!(e.failure, MigrateFailure::SourceUnreadable);
        assert!(e.message.contains("fs-durable layout already"), "{e}");
        // a key migrate-state does not know is an error, not a silent drop
        let (_r, from, to2) = two_dirs();
        {
            let p = Persistence::open(&from).unwrap();
            p.store.put_record("mystery/x", &row(5)).unwrap();
        }
        let e = migrate_state(&from, &to2, true).unwrap_err();
        assert_eq!(e.failure, MigrateFailure::SourceUnreadable);
        assert!(e.message.contains("mystery/x"), "{e}");
        assert!(!to2.exists());
    }

    #[test]
    fn a_source_from_before_the_lock_file_is_read_and_either_store_alone_is_enough() {
        // A directory written before the lock file existed has none, and is not "in use".
        let (_root, from, to) = two_dirs();
        std::fs::remove_file(from.join(LOCK_FILE)).unwrap();
        assert!(!DirLock::held(&from).unwrap());
        // a lock path that cannot be opened for a reason other than absence is an error, not "free"
        std::fs::create_dir(from.join(LOCK_FILE)).unwrap();
        if cfg!(windows) {
            assert!(DirLock::held(&from).is_err());
        }
        std::fs::remove_dir(from.join(LOCK_FILE)).unwrap();
        let r = migrate_state(&from, &to, false).unwrap();
        assert_eq!(r.records, 8);
        // each record is more than a byte of JSON, so the byte count is of the records themselves
        assert!(r.bytes > r.records * 20, "{} bytes for {} records", r.bytes, r.records);
        // state without any audit events, and audit events without any state, both migrate
        let root = tempfile::tempdir().unwrap();
        let (only_state, only_audit) = (root.path().join("s"), root.path().join("a"));
        Persistence::open(&only_state).unwrap().put_service("a", &row(1)).unwrap();
        Persistence::open(&only_audit).unwrap().append_audit("one").unwrap();
        for from in [&only_state, &only_audit] {
            let to = root.path().join(format!("{}-new", from.file_name().unwrap().to_string_lossy()));
            assert_eq!(migrate_state(from, &to, true).unwrap().records, 1, "{}", from.display());
        }
    }

    /// Run only as the child of `a_lock_left_by_a_killed_process_does_not_block_the_next_start`: take the
    /// lock, say so, and wait to be killed. Without the environment variable it does nothing.
    #[test]
    fn lock_holder_child() {
        let Ok(dir) = std::env::var("COMMY_LOCK_CHILD_DIR") else { return };
        let _lock = DirLock::take(Path::new(&dir)).unwrap();
        println!("LOCKED");
        use std::io::Write;
        std::io::stdout().flush().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(120));
    }

    #[test]
    fn a_lock_left_by_a_killed_process_does_not_block_the_next_start() {
        use std::io::BufRead;
        let dir = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "persist::tests::lock_holder_child", "--nocapture", "--test-threads=1"])
            .env("COMMY_LOCK_CHILD_DIR", dir.path())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::inherit())
            .spawn()
            .unwrap();
        let mut lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
        // the test harness prints its own text on the same line, so match inside it
        loop {
            let line = lines.next().expect("the child ended before it took the lock").unwrap();
            if line.contains("LOCKED") {
                break;
            }
        }
        // while the other process is alive, this one is refused
        let e = DirLock::take(dir.path()).err().expect("refused while the other process lives");
        assert!(e.0.contains("in use by another Commy server"), "{e}");
        // kill it without any chance to clean up: the file stays behind, the lock does not
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(dir.path().join(LOCK_FILE).exists(), "the killed process leaves its lock file behind");
        assert!(!DirLock::held(dir.path()).unwrap());
        DirLock::take(dir.path()).expect("a killed server must not wedge its state directory");
    }

    #[test]
    fn a_second_snapshot_key_is_a_stranger_and_stops_the_migration() {
        let (_r, from, to) = two_dirs();
        {
            let p = Persistence::open(&from).unwrap();
            p.store.put_record(&format!("{SNAPSHOT_KEY}-old"), &GrantSnapshot { through: 0, rows: vec![] }).unwrap();
        }
        let e = migrate_state(&from, &to, true).unwrap_err();
        assert_eq!(e.failure, MigrateFailure::SourceUnreadable);
        assert!(e.message.contains("-old"), "{e}");
        assert!(!to.exists());
    }

    #[test]
    fn the_command_line_names_its_mistakes_and_defaults_the_target_next_to_the_source() {
        assert_eq!(cli(&[]).0, 2);
        let (c, _, e) = cli(&["--from", "x", "--frobnicate"]);
        assert_eq!(c, 2);
        assert!(e.contains("USAGE") && e.contains("frobnicate"), "{e}");
        let (_root, from, _to) = two_dirs();
        let (code, out, _) = cli(&["--from", f(&from)]);
        assert_eq!(code, 0);
        assert!(out.contains(&format!("{}.durable", from.display())), "{out}");
        assert!(!sibling(&from, ".durable").exists(), "a dry run does not create it");
        assert_eq!(MigrateFailure::SourceInUse.name(), "SOURCE_IN_USE");
        let codes = [
            MigrateFailure::Usage, MigrateFailure::SourceInUse, MigrateFailure::SourceUnreadable,
            MigrateFailure::TargetConflict, MigrateFailure::VerifyMismatch, MigrateFailure::WriteFailed,
        ]
        .map(MigrateFailure::code);
        assert_eq!(codes, [2, 3, 4, 5, 6, 7]);
    }
}
