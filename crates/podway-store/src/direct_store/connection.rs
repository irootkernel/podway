use std::{
    cell::{Cell, RefCell},
    fs::File,
    io::Read,
    os::unix::ffi::OsStrExt,
    sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use podway_core::{
    AttemptId, SessionId, Sha256Digest, TerminalDispositionV2, UnixMillis, WorkspaceId,
    WorkspaceKindV1,
};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, config::DbConfig};

use crate::{
    DurableWorkspaceIdentityV1, DurableWorktreeIdentityV1, GraphSessionStateV2, IdempotencyKeyV1,
    SessionArchiveListPageV2, WorkspaceBindingV1, v2_delegation, v2_state,
};

use super::{
    DIRECT_SCHEMA_GENERATION_V1, DirectRecordedOutcomeV1, DirectStoreErrorV1, DirectStoreResultV1,
    DirectStoreSchema, DirectTransactionBoundaryV1, DirectWorkspaceLayoutV1,
    LEGACY_DIRECT_SCHEMA_GENERATION_V1, maintenance::DirectOpenLease,
};

type BoundaryObserver = Arc<dyn Fn(DirectTransactionBoundaryV1) + Send + Sync>;

// The Unix VFS shares SHM mappings between same-process SQLite connections. A
// read-only connection must never inherit a writable mapping from a direct writer.
// A CLI invocation owns one worktree; this bounded process-local gate creates no
// filesystem/global runtime state and leaves independent processes concurrent.
static CONNECTION_GATE: Mutex<()> = Mutex::new(());

thread_local! {
    static BUSY_DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
    static BUSY_JITTER: Cell<u64> = const { Cell::new(0) };
}

fn short_busy_wait(_attempts: i32) -> bool {
    let Some(deadline) = BUSY_DEADLINE.with(Cell::get) else {
        return false;
    };
    if Instant::now() >= deadline {
        return false;
    }
    let jitter = BUSY_JITTER.with(|state| {
        let mut value = state.get();
        if value == 0 {
            value = (SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(1, |time| time.as_nanos() as u64)
                ^ u64::from(std::process::id()))
                | 1;
        }
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        state.set(value);
        value % 401
    });
    std::thread::sleep(
        Duration::from_micros(100 + jitter).min(deadline.saturating_duration_since(Instant::now())),
    );
    Instant::now() < deadline
}

pub(super) fn install_busy_deadline(
    connection: &mut Connection,
    deadline: Instant,
) -> DirectStoreResultV1<()> {
    BUSY_DEADLINE.with(|current| current.set(Some(deadline)));
    connection.busy_handler(Some(short_busy_wait))?;
    Ok(())
}

pub(super) fn connection_gate(deadline: Instant) -> DirectStoreResultV1<MutexGuard<'static, ()>> {
    loop {
        match CONNECTION_GATE.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return Err(DirectStoreErrorV1::ConnectionBusy);
                }
                std::thread::sleep(
                    Duration::from_micros(500)
                        .min(deadline.saturating_duration_since(Instant::now())),
                );
                if Instant::now() >= deadline {
                    return Err(DirectStoreErrorV1::ConnectionBusy);
                }
            }
            Err(TryLockError::Poisoned(_)) => return Err(DirectStoreErrorV1::Unreadable),
        }
    }
}

/// Expected durable root fingerprints for Direct Store admission and bootstrap.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectStoreIdentityV1 {
    GitWorktree {
        common: Sha256Digest,
        admin: Sha256Digest,
    },
    Directory {
        directory_root: Sha256Digest,
    },
}

impl DirectStoreIdentityV1 {
    pub fn workspace_kind(&self) -> WorkspaceKindV1 {
        match self {
            Self::GitWorktree { .. } => WorkspaceKindV1::GitWorktree,
            Self::Directory { .. } => WorkspaceKindV1::Directory,
        }
    }
}

/// Non-creating read-only Store kind inspection outcome (`create = false`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectStoreKindInspectionV1 {
    Absent,
    Kind(WorkspaceKindV1),
    Legacy {
        generation: Option<u32>,
        marker: Option<&'static str>,
    },
    Newer {
        generation: u32,
    },
    Maintenance,
    Unrecognized,
}

/// Inspect an existing Store's persisted `workspace_kind` via a non-creating
/// read-only path (`create = false`) running before writer-digest and binding
/// admission. Creates zero database, WAL, SHM, or lockfile bytes.
pub fn inspect_direct_store_workspace_kind_v1(
    layout: &DirectWorkspaceLayoutV1,
    deadline: Instant,
) -> DirectStoreResultV1<DirectStoreKindInspectionV1> {
    use super::DirectStoreClassificationV1;
    let directories = super::classification::ClassificationDirectories::open(layout)?;
    let marked = super::classification::maintenance_marked(layout)?;
    let classification = super::classification::classify_unmarked_store_v1(layout)?;
    match classification {
        DirectStoreClassificationV1::Missing => {
            directories.revalidate(layout)?;
            return Ok(if marked {
                DirectStoreKindInspectionV1::Maintenance
            } else {
                DirectStoreKindInspectionV1::Absent
            });
        }
        DirectStoreClassificationV1::Legacy { generation, marker } => {
            directories.revalidate(layout)?;
            return Ok(DirectStoreKindInspectionV1::Legacy { generation, marker });
        }
        DirectStoreClassificationV1::Newer { generation } => {
            directories.revalidate(layout)?;
            return Ok(DirectStoreKindInspectionV1::Newer { generation });
        }
        DirectStoreClassificationV1::Unrecognized => {
            directories.revalidate(layout)?;
            return Ok(if marked {
                DirectStoreKindInspectionV1::Maintenance
            } else {
                DirectStoreKindInspectionV1::Unrecognized
            });
        }
        DirectStoreClassificationV1::Maintenance => {
            directories.revalidate(layout)?;
            return Ok(DirectStoreKindInspectionV1::Maintenance);
        }
        DirectStoreClassificationV1::Current => {}
    }
    if marked {
        directories.revalidate(layout)?;
        return Ok(DirectStoreKindInspectionV1::Maintenance);
    }

    enum KindInspectLease {
        Shared(super::maintenance::SharedMaintenanceLeaseV1),
        Exclusive(super::maintenance::ExclusiveMaintenanceLeaseV1),
        DirectoryExclusive(super::maintenance::RuntimeDirectoryExclusiveGuardV1),
    }

    impl KindInspectLease {
        fn is_exclusive(&self) -> bool {
            matches!(self, Self::Exclusive(_) | Self::DirectoryExclusive(_))
        }

        fn revalidate(&self, layout: &DirectWorkspaceLayoutV1) -> DirectStoreResultV1<()> {
            match self {
                Self::Shared(lease) => lease.revalidate(layout),
                Self::Exclusive(lease) => {
                    if super::classification::maintenance_marked(layout)? {
                        return Err(DirectStoreErrorV1::Maintenance);
                    }
                    lease.revalidate(layout)
                }
                Self::DirectoryExclusive(guard) => {
                    if super::classification::maintenance_marked(layout)? {
                        return Err(DirectStoreErrorV1::Maintenance);
                    }
                    guard.revalidate(layout)
                }
            }
        }
    }

    let mut require_exclusive = false;
    loop {
        let locks_present = super::classification::path_exists(&layout.maintenance_lock())?
            && super::classification::path_exists(&layout.intent_lock())?;
        let wal_exists = super::classification::path_exists(&layout.wal())?;
        let shm_exists = super::classification::path_exists(&layout.shm())?;
        let need_cold = require_exclusive || !wal_exists || !shm_exists;

        // Always acquire the native lease before `connection_gate` (canonical lock order).
        // Cold snapshots (`heap_snapshot = true`) only run under an exclusive lease or
        // non-creating exclusive runtime-directory guard — never under a shared lease.
        let lease = if locks_present && !need_cold {
            match super::maintenance::SharedMaintenanceLeaseV1::acquire(layout, deadline) {
                Ok(lease) => KindInspectLease::Shared(lease),
                Err(DirectStoreErrorV1::Legacy { generation, marker }) => {
                    directories.revalidate(layout)?;
                    return Ok(DirectStoreKindInspectionV1::Legacy { generation, marker });
                }
                Err(DirectStoreErrorV1::UnsupportedGeneration { generation }) => {
                    directories.revalidate(layout)?;
                    return Ok(DirectStoreKindInspectionV1::Newer { generation });
                }
                Err(DirectStoreErrorV1::Unreadable) => {
                    directories.revalidate(layout)?;
                    return Ok(DirectStoreKindInspectionV1::Unrecognized);
                }
                Err(DirectStoreErrorV1::Maintenance) => {
                    if super::classification::maintenance_marked(layout)? {
                        directories.revalidate(layout)?;
                        return Ok(DirectStoreKindInspectionV1::Maintenance);
                    }
                    return Err(DirectStoreErrorV1::Maintenance);
                }
                Err(DirectStoreErrorV1::NotInitialized) => {
                    // Lockfiles vanished concurrently; fall through to re-evaluate.
                    require_exclusive = true;
                    continue;
                }
                Err(error) => return Err(error),
            }
        } else if locks_present {
            match super::maintenance::ExclusiveMaintenanceLeaseV1::acquire(layout, deadline, false)
            {
                Ok(lease) => {
                    if super::classification::maintenance_marked(layout)? {
                        return Ok(DirectStoreKindInspectionV1::Maintenance);
                    }
                    KindInspectLease::Exclusive(lease)
                }
                Err(DirectStoreErrorV1::NotInitialized) => {
                    // Lockfiles vanished concurrently; re-evaluate on next iteration.
                    continue;
                }
                Err(error) => return Err(error),
            }
        } else {
            match super::maintenance::RuntimeDirectoryExclusiveGuardV1::acquire(layout, deadline) {
                Ok(super::maintenance::RuntimeDirectoryGuardOutcomeV1::Acquired(guard)) => {
                    if super::classification::maintenance_marked(layout)? {
                        return Ok(DirectStoreKindInspectionV1::Maintenance);
                    }
                    KindInspectLease::DirectoryExclusive(guard)
                }
                Ok(super::maintenance::RuntimeDirectoryGuardOutcomeV1::LocksPresent) => {
                    // Lockfiles appeared while waiting; restart to take the full lease.
                    continue;
                }
                Err(DirectStoreErrorV1::NotInitialized) => {
                    directories.revalidate(layout)?;
                    return Ok(DirectStoreKindInspectionV1::Absent);
                }
                Err(error) => return Err(error),
            }
        };

        let use_heap_snapshot = lease.is_exclusive();
        // If we took a shared lease but WAL or SHM vanished before opening, upgrade cleanly
        // by dropping the shared lease first (never holding `connection_gate` across lease change).
        if !use_heap_snapshot
            && (!super::classification::path_exists(&layout.wal())?
                || !super::classification::path_exists(&layout.shm())?)
        {
            drop(lease);
            require_exclusive = true;
            continue;
        }

        let _gate = connection_gate(deadline)?;
        let database = match super::classification::open_read_nofollow(&layout.database()) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                directories.revalidate(layout)?;
                return Ok(if super::classification::maintenance_marked(layout)? {
                    DirectStoreKindInspectionV1::Maintenance
                } else {
                    DirectStoreKindInspectionV1::Absent
                });
            }
            Err(error) => return Err(error.into()),
        };
        if database.metadata()?.len() < 100 {
            return Err(DirectStoreErrorV1::SchemaMismatch);
        }

        let open_result = open_readonly_connection_for_layout(layout, deadline, use_heap_snapshot)
            .map_err(invalid_admission_error);
        let (mut connection, immutable) = match open_result {
            Ok(pair) => pair,
            Err(error) if readonly_recovery(&error) && !use_heap_snapshot => {
                drop(_gate);
                drop(lease);
                require_exclusive = true;
                recovery_wait(deadline)?;
                continue;
            }
            Err(error) if readonly_recovery(&error) => {
                drop(_gate);
                drop(lease);
                recovery_wait(deadline)?;
                continue;
            }
            Err(error) => return Err(read_admission_error(error)),
        };
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .map_err(DirectStoreErrorV1::from)
            .map_err(read_admission_error)?;
        let inspect = (|| -> DirectStoreResultV1<WorkspaceKindV1> {
            let generation: u32 =
                transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
            if generation != layout.schema.generation {
                return Err(if generation > layout.schema.generation {
                    DirectStoreErrorV1::UnsupportedGeneration { generation }
                } else {
                    DirectStoreErrorV1::Legacy {
                        generation: Some(generation),
                        marker: None,
                    }
                });
            }
            let mode: String =
                transaction.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
            if mode != if immutable { "delete" } else { "wal" } {
                return Err(DirectStoreErrorV1::SchemaMismatch);
            }
            verify_schema(&transaction, layout.schema)?;
            read_workspace_kind(&transaction)
        })()
        .map_err(invalid_admission_error);
        let kind = match inspect {
            Ok(kind) => kind,
            Err(error) if readonly_recovery(&error) && !use_heap_snapshot => {
                drop(transaction);
                drop(connection);
                drop(_gate);
                drop(lease);
                require_exclusive = true;
                recovery_wait(deadline)?;
                continue;
            }
            Err(error) if readonly_recovery(&error) => {
                drop(transaction);
                drop(connection);
                drop(_gate);
                drop(lease);
                recovery_wait(deadline)?;
                continue;
            }
            Err(error) => return Err(read_admission_error(error)),
        };

        lease.revalidate(layout)?;
        if !super::maintenance::same_file(&database, &layout.database())? {
            return Err(DirectStoreErrorV1::Maintenance);
        }
        return Ok(DirectStoreKindInspectionV1::Kind(kind));
    }
}

/// Non-creating read-only Store `workspace_kind` inspection under an already-held
/// `ExclusiveMaintenanceLeaseV1`. Uses `heap_snapshot = true` so it never creates
/// WAL or SHM sidecars, and runs before writer-digest, binding, or marker writes.
pub fn inspect_direct_store_workspace_kind_under_exclusive_lease_v1(
    lease: &super::maintenance::ExclusiveMaintenanceLeaseV1,
    layout: &DirectWorkspaceLayoutV1,
    deadline: Instant,
) -> DirectStoreResultV1<DirectStoreKindInspectionV1> {
    use super::classification::DirectStoreClassificationV1;
    lease.revalidate(layout)?;
    let marked = super::classification::maintenance_marked(layout)?;
    match super::classification::classify_direct_store_v1(layout)? {
        DirectStoreClassificationV1::Missing => {
            return Ok(if marked {
                DirectStoreKindInspectionV1::Maintenance
            } else {
                DirectStoreKindInspectionV1::Absent
            });
        }
        DirectStoreClassificationV1::Legacy { generation, marker } => {
            return Ok(DirectStoreKindInspectionV1::Legacy { generation, marker });
        }
        DirectStoreClassificationV1::Newer { generation } => {
            return Ok(DirectStoreKindInspectionV1::Newer { generation });
        }
        DirectStoreClassificationV1::Unrecognized => {
            return Ok(if marked {
                DirectStoreKindInspectionV1::Maintenance
            } else {
                DirectStoreKindInspectionV1::Unrecognized
            });
        }
        DirectStoreClassificationV1::Maintenance => {
            return Ok(DirectStoreKindInspectionV1::Maintenance);
        }
        DirectStoreClassificationV1::Current => {}
    }
    if marked {
        return Ok(DirectStoreKindInspectionV1::Maintenance);
    }
    let _gate = connection_gate(deadline)?;
    let database = match super::classification::open_read_nofollow(&layout.database()) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(DirectStoreKindInspectionV1::Absent);
        }
        Err(error) => return Err(error.into()),
    };
    if database.metadata()?.len() < 100 {
        return Err(DirectStoreErrorV1::SchemaMismatch);
    }
    let (mut connection, immutable) = open_readonly_connection_for_layout(layout, deadline, true)
        .map_err(invalid_admission_error)
        .map_err(read_admission_error)?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(DirectStoreErrorV1::from)
        .map_err(read_admission_error)?;
    let kind = (|| -> DirectStoreResultV1<WorkspaceKindV1> {
        let generation: u32 = transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if generation != layout.schema.generation {
            return Err(if generation > layout.schema.generation {
                DirectStoreErrorV1::UnsupportedGeneration { generation }
            } else {
                DirectStoreErrorV1::Legacy {
                    generation: Some(generation),
                    marker: None,
                }
            });
        }
        let mode: String = transaction.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        if mode != if immutable { "delete" } else { "wal" } {
            return Err(DirectStoreErrorV1::SchemaMismatch);
        }
        verify_schema(&transaction, layout.schema)?;
        read_workspace_kind(&transaction)
    })()
    .map_err(invalid_admission_error)
    .map_err(read_admission_error)?;
    lease.revalidate(layout)?;
    if !super::maintenance::same_file(&database, &layout.database())? {
        return Err(DirectStoreErrorV1::Maintenance);
    }
    Ok(DirectStoreKindInspectionV1::Kind(kind))
}

/// Non-creating read-only check for an active (`Prepared` or `Running`) current session
/// under an already-held `ExclusiveMaintenanceLeaseV1`, used by unfenced removal when
/// removing a `git_worktree`-kind `.podway/` at a non-Git root (ADR-0047 D-01).
pub fn inspect_direct_store_has_active_session_under_exclusive_lease_v1(
    lease: &super::maintenance::ExclusiveMaintenanceLeaseV1,
    layout: &DirectWorkspaceLayoutV1,
    deadline: Instant,
) -> DirectStoreResultV1<bool> {
    lease.revalidate(layout)?;
    let _gate = connection_gate(deadline)?;
    let database = match super::classification::open_read_nofollow(&layout.database()) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    if database.metadata()?.len() < 100 {
        return Err(DirectStoreErrorV1::SchemaMismatch);
    }
    let (mut connection, immutable) = open_readonly_connection_for_layout(layout, deadline, true)
        .map_err(invalid_admission_error)
        .map_err(read_admission_error)?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Deferred)
        .map_err(DirectStoreErrorV1::from)
        .map_err(read_admission_error)?;
    let active = (|| -> DirectStoreResultV1<bool> {
        let generation: u32 = transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if generation != layout.schema.generation {
            return Err(if generation > layout.schema.generation {
                DirectStoreErrorV1::UnsupportedGeneration { generation }
            } else {
                DirectStoreErrorV1::Legacy {
                    generation: Some(generation),
                    marker: None,
                }
            });
        }
        let mode: String = transaction.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        if mode != if immutable { "delete" } else { "wal" } {
            return Err(DirectStoreErrorV1::SchemaMismatch);
        }
        verify_schema(&transaction, layout.schema)?;
        crate::successor_store::current_session_is_active(&transaction)
    })()
    .map_err(invalid_admission_error)
    .map_err(read_admission_error)?;
    lease.revalidate(layout)?;
    if !super::maintenance::same_file(&database, &layout.database())? {
        return Err(DirectStoreErrorV1::Maintenance);
    }
    Ok(active)
}

/// The production direct Store has no queue, worker, runtime mode or IPC dependency.
/// Each invocation obtains its own lease and connection; this value owns no process.
#[derive(Clone)]
pub struct DirectStoreV1 {
    pub(super) layout: DirectWorkspaceLayoutV1,
    pub(super) manifest: Sha256Digest,
    pub(super) expected_identity: DirectStoreIdentityV1,
    pub(super) observer: Option<BoundaryObserver>,
}

/// Stage attribution for a binding-admitted operation in one qualified snapshot.
#[derive(Debug)]
pub enum DirectReadFailureV1<E> {
    Admission(DirectStoreErrorV1),
    Resolver(E),
    Operation(DirectStoreErrorV1),
}

impl std::fmt::Debug for DirectStoreV1 {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DirectStoreV1")
            .field("layout", &self.layout)
            .field("manifest", &self.manifest)
            .field("expected_identity", &self.expected_identity)
            .finish_non_exhaustive()
    }
}

impl DirectStoreV1 {
    /// Git fingerprints are supplied by the canonical read-only workspace resolver.
    pub fn new(
        layout: DirectWorkspaceLayoutV1,
        manifest: Sha256Digest,
        common: Sha256Digest,
        admin: Sha256Digest,
    ) -> Self {
        Self {
            layout,
            manifest,
            expected_identity: DirectStoreIdentityV1::GitWorktree { common, admin },
            observer: None,
        }
    }

    /// Standalone directory root fingerprint supplied by the canonical directory resolver.
    pub fn new_directory(
        layout: DirectWorkspaceLayoutV1,
        manifest: Sha256Digest,
        directory_root: Sha256Digest,
    ) -> Self {
        Self {
            layout,
            manifest,
            expected_identity: DirectStoreIdentityV1::Directory { directory_root },
            observer: None,
        }
    }

    pub fn workspace_kind(&self) -> WorkspaceKindV1 {
        self.expected_identity.workspace_kind()
    }

    pub fn expected_identity(&self) -> &DirectStoreIdentityV1 {
        &self.expected_identity
    }

    pub fn layout(&self) -> &DirectWorkspaceLayoutV1 {
        &self.layout
    }

    /// Explicit test instrumentation, without environment variables or product flags.
    /// A parent process can rendezvous here and kill only its owned child.
    #[doc(hidden)]
    pub fn with_boundary_observer(
        mut self,
        observer: impl Fn(DirectTransactionBoundaryV1) + Send + Sync + 'static,
    ) -> Self {
        self.observer = Some(Arc::new(observer));
        self
    }

    pub(super) fn boundary(&self, boundary: DirectTransactionBoundaryV1) {
        if let Some(observer) = &self.observer {
            observer(boundary);
        }
    }

    /// One coherent read transaction, including binding, outcomes and domain projections.
    /// Neither this path nor SQLite's read-only WAL index creates or updates sidecars.
    pub fn read<T>(
        &self,
        deadline: Instant,
        read: impl FnOnce(&DirectReadSnapshotV1<'_>) -> DirectStoreResultV1<T>,
    ) -> DirectStoreResultV1<T> {
        let lease = DirectOpenLease::acquire(&self.layout, deadline, &mut || {
            self.boundary(DirectTransactionBoundaryV1::UnmarkedMissingReadClassified)
        })?;
        let _connection_gate = connection_gate(deadline)?;
        let database = super::classification::open_read_nofollow(&self.layout.database())?;
        self.qualified_read_admitted(
            deadline,
            lease.heap_snapshot(),
            |transaction, binding, generation| {
                self.revalidate_files(&lease, &database)?;
                let snapshot = DirectReadSnapshotV1 {
                    connection: transaction,
                    binding,
                    admission: Some(ReadAdmissionV1 {
                        root: self.layout.root().clone(),
                        manifest: self.manifest.clone(),
                        generation,
                    }),
                    staged_current: RefCell::new(StagedCurrentAdmissionV1::Unadmitted),
                };
                let result = read(&snapshot)?;
                self.revalidate_files(&lease, &database)?;
                Ok(result)
            },
        )
    }

    /// Admit binding and run an operation in one qualified read. Resolver failures
    /// return before operation witnesses; operation results stay carried until the
    /// final witness. Neither callback is retried or normalized as a Store error.
    pub fn read_admitting_typed<A, T, E>(
        &self,
        deadline: Instant,
        admit: impl FnOnce(&WorkspaceBindingV1) -> Result<A, E>,
        operation: impl FnOnce(A, &DirectReadSnapshotV1<'_>) -> T,
    ) -> Result<T, DirectReadFailureV1<E>> {
        let lease = DirectOpenLease::acquire(&self.layout, deadline, &mut || {
            self.boundary(DirectTransactionBoundaryV1::UnmarkedMissingReadClassified)
        })
        .map_err(DirectReadFailureV1::Admission)?;
        let _connection_gate = connection_gate(deadline).map_err(DirectReadFailureV1::Admission)?;
        let database = super::classification::open_read_nofollow(&self.layout.database())
            .map_err(|error| DirectReadFailureV1::Admission(error.into()))?;
        self.qualified_read_admitted(
            deadline,
            lease.heap_snapshot(),
            |transaction, binding, generation| {
                self.revalidate_files(&lease, &database)?;
                let snapshot = DirectReadSnapshotV1 {
                    connection: transaction,
                    binding,
                    admission: Some(ReadAdmissionV1 {
                        root: self.layout.root().clone(),
                        manifest: self.manifest.clone(),
                        generation,
                    }),
                    staged_current: RefCell::new(StagedCurrentAdmissionV1::Unadmitted),
                };
                self.boundary(DirectTransactionBoundaryV1::BeforeBindingReadCompletion);
                self.revalidate_files(&lease, &database)?;
                let admitted = match admit(snapshot.binding()) {
                    Ok(admitted) => admitted,
                    Err(error) => return Ok(Err(DirectReadFailureV1::Resolver(error))),
                };
                if let Err(error) = self.revalidate_files(&lease, &database) {
                    return Ok(Err(DirectReadFailureV1::Operation(read_admission_error(
                        error,
                    ))));
                }
                let result = operation(admitted, &snapshot);
                Ok(self
                    .revalidate_files(&lease, &database)
                    .map_err(read_admission_error)
                    .map_err(DirectReadFailureV1::Operation)
                    .map(|()| result))
            },
        )
        .map_err(DirectReadFailureV1::Admission)?
    }

    /// Qualified coherent read while the engine owns an exact maintenance intent.
    /// This never acquires a nested lock or resumes/removes a marker.
    pub fn read_under_exclusive_lease<T>(
        &self,
        lease: &super::ExclusiveMaintenanceLeaseV1,
        deadline: Instant,
        read: impl FnOnce(&DirectReadSnapshotV1<'_>) -> DirectStoreResultV1<T>,
    ) -> DirectStoreResultV1<T> {
        (|| {
            lease.revalidate(&self.layout)?;
            super::classification::classify_unmarked_store_v1(&self.layout)?.require_current()?;
            let _gate = connection_gate(deadline)?;
            let database = super::classification::open_read_nofollow(&self.layout.database())?;
            let result = (|| {
                let (mut connection, immutable) = self
                    .open_readonly_connection(
                        deadline,
                        !super::classification::path_exists(&self.layout.wal())?
                            || !super::classification::path_exists(&self.layout.shm())?,
                    )
                    .map_err(invalid_admission_error)?;
                let transaction = connection
                    .transaction_with_behavior(TransactionBehavior::Deferred)
                    .map_err(DirectStoreErrorV1::from)
                    .map_err(invalid_admission_error)?;
                let binding = self.validate_connection_with_mode(&transaction, immutable)?;
                read(&DirectReadSnapshotV1 {
                    connection: &transaction,
                    binding,
                    admission: None,
                    staged_current: RefCell::new(StagedCurrentAdmissionV1::Unadmitted),
                })
                .map_err(invalid_admission_error)
            })();
            // Invalid admission can authorize confirmed recovery only for this exact file.
            lease.revalidate(&self.layout)?;
            if !super::maintenance::same_file(&database, &self.layout.database())? {
                return Err(DirectStoreErrorV1::Maintenance);
            }
            result
        })()
        .map_err(read_admission_error)
    }

    /// Resume only a committed private bootstrap generation owned by the exact
    /// engine intent. Fixed sidecars must be absent or hard links to that private
    /// generation; an unrelated publication is never replaced or removed.
    pub fn recover_bootstrap_publication(
        &self,
        lease: &super::ExclusiveMaintenanceLeaseV1,
        workspace: &WorkspaceId,
        generation: &str,
        request: &super::DirectMutationRequestV1,
        deadline: Instant,
    ) -> DirectStoreResultV1<Option<DirectRecordedOutcomeV1>> {
        use std::fs;
        lease.revalidate(&self.layout)?;
        if super::classification::path_exists(&self.layout.database())? {
            return Err(DirectStoreErrorV1::Maintenance);
        }
        let _gate = connection_gate(deadline)?;
        let mut owned = None;
        for (index, entry) in fs::read_dir(self.layout.runtime_directory())?.enumerate() {
            if index >= 1024 {
                return Err(DirectStoreErrorV1::Unreadable);
            }
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !name.starts_with(".direct-store-")
                || name.ends_with("-wal")
                || name.ends_with("-shm")
            {
                continue;
            }
            let path = entry.path();
            let file = super::classification::open_read_nofollow(&path)?;
            let mut connection = match Connection::open_with_flags(
                file_uri(&path, true),
                OpenFlags::SQLITE_OPEN_URI
                    | OpenFlags::SQLITE_OPEN_READ_ONLY
                    | OpenFlags::SQLITE_OPEN_NOFOLLOW,
            ) {
                Ok(connection) => connection,
                Err(_) => continue,
            };
            configure_connection(&mut connection, true, deadline, self.layout.schema)?;
            let Ok(binding) = self.validate_connection(&connection) else {
                continue;
            };
            let found_generation: String = connection.query_row(
                "SELECT generation_id FROM writer_contract WHERE singleton=1",
                [],
                |row| row.get(0),
            )?;
            if found_generation != generation
                || binding.workspace_uuid() != workspace
                || binding.last_validated_root() != self.layout.root()
            {
                continue;
            }
            let Some(outcome) = super::transaction::read_outcome(&connection, request.key())?
            else {
                continue;
            };
            if outcome.digest() != request.digest() || outcome.command() != request.command() {
                return Err(DirectStoreErrorV1::IdempotencyKeyReused);
            }
            if owned.is_some() {
                return Err(DirectStoreErrorV1::Maintenance);
            }
            drop(connection);
            // A committed WAL can be published with its exact main/index files;
            // no recovery writes or conversion are necessary.
            let mut sidecars = Vec::new();
            for suffix in ["-wal", "-shm"] {
                let source = super::sidecar(&path, suffix);
                let source_file = super::classification::open_read_nofollow(&source)?;
                let target = super::sidecar(&self.layout.database(), suffix);
                if super::classification::path_exists(&target)?
                    && !super::maintenance::same_file(&source_file, &target)?
                {
                    return Err(DirectStoreErrorV1::Maintenance);
                }
                sidecars.push((source, source_file, target));
            }
            owned = Some((path, file, sidecars, outcome));
        }
        let Some((path, file, sidecars, outcome)) = owned else {
            return Ok(None);
        };
        lease.revalidate(&self.layout)?;
        if !super::maintenance::same_file(&file, &path)? {
            return Err(DirectStoreErrorV1::Maintenance);
        }
        for (source, source_file, target) in &sidecars {
            if !super::maintenance::same_file(source_file, source)? {
                return Err(DirectStoreErrorV1::Maintenance);
            }
            if !super::classification::path_exists(target)? {
                fs::hard_link(source, target)?;
            }
            if !super::maintenance::same_file(source_file, target)? {
                return Err(DirectStoreErrorV1::Maintenance);
            }
            source_file.sync_all()?;
        }
        file.sync_all()?;
        fs::hard_link(&path, self.layout.database())?;
        super::maintenance::open_directory(&self.layout.runtime_directory())?.sync_all()?;
        // Remove only the exact private inodes after durable main publication.
        if super::maintenance::same_file(&file, &path)? {
            fs::remove_file(path)?;
        }
        for (source, source_file, _) in sidecars {
            if super::maintenance::same_file(&source_file, &source)? {
                fs::remove_file(source)?;
            }
        }
        super::maintenance::open_directory(&self.layout.runtime_directory())?.sync_all()?;
        Ok(Some(outcome))
    }

    /// A writer may be rebuilding the shared WAL index while a write-free
    /// preflight tries to read it. Retry that admission only; never rerun a caller's
    /// callback or ask a read-only connection to repair authoritative cache files.
    pub(super) fn qualified_read<T>(
        &self,
        deadline: Instant,
        heap_snapshot: bool,
        read: impl FnOnce(&rusqlite::Transaction<'_>, WorkspaceBindingV1) -> DirectStoreResultV1<T>,
    ) -> DirectStoreResultV1<T> {
        self.qualified_read_admitted(deadline, heap_snapshot, |transaction, binding, _| {
            read(transaction, binding)
        })
    }

    fn qualified_read_admitted<T>(
        &self,
        deadline: Instant,
        heap_snapshot: bool,
        read: impl FnOnce(
            &rusqlite::Transaction<'_>,
            WorkspaceBindingV1,
            String,
        ) -> DirectStoreResultV1<T>,
    ) -> DirectStoreResultV1<T> {
        loop {
            let (mut connection, immutable) =
                match self.open_readonly_connection(deadline, heap_snapshot) {
                    Ok(connection) => connection,
                    Err(error) if readonly_recovery(&error) => {
                        recovery_wait(deadline)?;
                        continue;
                    }
                    Err(error) => return Err(read_admission_error(error)),
                };
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Deferred)
                .map_err(DirectStoreErrorV1::from)
                .map_err(read_admission_error)?;
            match self
                .validate_current_connection(&transaction, immutable)
                .map_err(invalid_admission_error)
            {
                Ok((binding, generation)) => {
                    return read(&transaction, binding, generation).map_err(read_admission_error);
                }
                Err(error) if readonly_recovery(&error) => {
                    drop(transaction);
                    drop(connection);
                    recovery_wait(deadline)?;
                }
                Err(error) => return Err(read_admission_error(error)),
            }
        }
    }

    pub(super) fn open_connection(
        &self,
        readonly: bool,
        deadline: Instant,
    ) -> DirectStoreResultV1<Connection> {
        self.open_sqlite_connection(readonly, false, false, deadline)
    }

    /// Cold snapshots require an already held exclusive native lease. Without
    /// WAL, immutable mode avoids creating it. With WAL, unix-flock supplies
    /// exclusive locking without a write lock on an O_RDONLY POSIX descriptor.
    pub(super) fn open_readonly_connection(
        &self,
        deadline: Instant,
        heap_snapshot: bool,
    ) -> DirectStoreResultV1<(Connection, bool)> {
        open_readonly_connection_for_layout(&self.layout, deadline, heap_snapshot)
    }

    fn open_sqlite_connection(
        &self,
        readonly: bool,
        heap_snapshot: bool,
        immutable: bool,
        deadline: Instant,
    ) -> DirectStoreResultV1<Connection> {
        open_sqlite_connection_for_layout(
            &self.layout,
            readonly,
            heap_snapshot,
            immutable,
            deadline,
        )
    }

    pub(super) fn matches_binding(&self, binding: &WorkspaceBindingV1) -> DirectStoreResultV1<()> {
        if binding.workspace_kind() != self.workspace_kind() {
            return Err(DirectStoreErrorV1::KindConflict {
                expected: self.workspace_kind(),
                actual: binding.workspace_kind(),
            });
        }
        match (&self.expected_identity, binding.workspace_identity()) {
            (
                DirectStoreIdentityV1::GitWorktree { common, admin },
                DurableWorkspaceIdentityV1::GitWorktree(stored),
            ) => {
                if stored.common_dir_identity() != common
                    || stored.worktree_admin_identity() != admin
                {
                    return Err(DirectStoreErrorV1::BindingMismatch);
                }
            }
            (
                DirectStoreIdentityV1::Directory { directory_root },
                DurableWorkspaceIdentityV1::Directory {
                    directory_root_identity,
                    ..
                },
            ) => {
                if directory_root_identity != directory_root {
                    return Err(DirectStoreErrorV1::BindingMismatch);
                }
            }
            _ => {
                return Err(DirectStoreErrorV1::KindConflict {
                    expected: self.workspace_kind(),
                    actual: binding.workspace_kind(),
                });
            }
        }
        Ok(())
    }

    pub(super) fn validate_connection(
        &self,
        connection: &Connection,
    ) -> DirectStoreResultV1<WorkspaceBindingV1> {
        self.validate_connection_with_mode(connection, false)
    }

    pub(super) fn validate_connection_with_mode(
        &self,
        connection: &Connection,
        immutable: bool,
    ) -> DirectStoreResultV1<WorkspaceBindingV1> {
        self.validate_current_connection(connection, immutable)
            .map(|(binding, _)| binding)
            .map_err(invalid_admission_error)
    }

    fn validate_current_connection(
        &self,
        connection: &Connection,
        immutable: bool,
    ) -> DirectStoreResultV1<(WorkspaceBindingV1, String)> {
        let generation: u32 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if generation != self.layout.schema.generation {
            return Err(if generation > self.layout.schema.generation {
                DirectStoreErrorV1::UnsupportedGeneration { generation }
            } else {
                DirectStoreErrorV1::Legacy {
                    generation: Some(generation),
                    marker: None,
                }
            });
        }
        let mode: String = connection.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        if mode != if immutable { "delete" } else { "wal" } {
            return Err(DirectStoreErrorV1::SchemaMismatch);
        }
        verify_schema(connection, self.layout.schema)?;
        if self.layout.schema.generation >= DIRECT_SCHEMA_GENERATION_V1 {
            let stored_kind = read_workspace_kind(connection)?;
            if stored_kind != self.workspace_kind() {
                return Err(DirectStoreErrorV1::KindConflict {
                    expected: self.workspace_kind(),
                    actual: stored_kind,
                });
            }
        }
        let writer: (String, String, i64) = connection.query_row(
            "SELECT contract_manifest_digest, generation_id, recorded_at_ms FROM writer_contract WHERE singleton = 1",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        if writer.0 != self.manifest.as_str() {
            return Err(DirectStoreErrorV1::WriterMismatch {
                expected: self.manifest.clone(),
                actual: writer.0,
            });
        }
        if writer.1.is_empty() || writer.1.len() > 64 || writer.2 < 0 {
            return Err(DirectStoreErrorV1::Unreadable);
        }
        let binding = read_binding(connection)?;
        self.matches_binding(&binding)?;
        Ok((binding, writer.1))
    }

    pub(super) fn revalidate_files(
        &self,
        lease: &DirectOpenLease,
        database: &File,
    ) -> DirectStoreResultV1<()> {
        lease.revalidate(&self.layout)?;
        if !super::maintenance::same_file(database, &self.layout.database())? {
            return Err(DirectStoreErrorV1::Maintenance);
        }
        Ok(())
    }

    /// Expensive integrity checks are explicit maintenance/doctor work, not cheap admission.
    pub fn verify_integrity(&self, deadline: Instant) -> DirectStoreResultV1<()> {
        let lease = super::ExclusiveMaintenanceLeaseV1::acquire(&self.layout, deadline, false)?;
        self.verify_integrity_under_exclusive_lease(&lease, deadline, |_| Ok(()))
    }

    /// Diagnose and project the exact same committed snapshot under exclusion.
    pub fn verify_integrity_under_exclusive_lease<T>(
        &self,
        lease: &super::ExclusiveMaintenanceLeaseV1,
        deadline: Instant,
        read: impl FnOnce(&DirectReadSnapshotV1<'_>) -> DirectStoreResultV1<T>,
    ) -> DirectStoreResultV1<T> {
        (|| {
            lease.revalidate(&self.layout)?;
            let _connection_gate = connection_gate(deadline)?;
            super::classify_direct_store_v1(&self.layout)?.require_current()?;
            let database = super::classification::open_read_nofollow(&self.layout.database())?;
            let (mut connection, immutable) = self.open_readonly_connection(
                deadline,
                !super::classification::path_exists(&self.layout.wal())?
                    || !super::classification::path_exists(&self.layout.shm())?,
            )?;
            let transaction = connection.transaction_with_behavior(TransactionBehavior::Deferred)?;
            let binding = self.validate_connection_with_mode(&transaction, immutable)?;
            let check: String = transaction.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
            if check != "ok" {
                return Err(DirectStoreErrorV1::Unreadable);
            }
            if transaction
                .prepare("PRAGMA foreign_key_check")?
                .query([])?
                .next()?
                .is_some()
            {
                return Err(DirectStoreErrorV1::Unreadable);
            }
            let staged_current = if binding.schema_version() == super::EXECUTION_GROUP_STORE_GENERATION_V1 {
                // The Engine supplies the admitted Config definition decoder for the v17
                // reconstruction in its callback over this same snapshot.
                StagedCurrentAdmissionV1::Unadmitted
            } else {
                let admission = v2_state::verify_v2_graph_state_connection_v2(&transaction)?;
                // Reconstruct inactive graphs one at a time.
                let mut statement = transaction.prepare(
                    "SELECT session_id FROM v2_task_sessions WHERE activity = 'inactive' ORDER BY session_id")?;
                let mut rows = statement.query([])?;
                while let Some(row) = rows.next()? {
                    let id: String = row.get(0)?;
                    let id = SessionId::new(id).map_err(|_| DirectStoreErrorV1::Unreadable)?;
                    v2_state::load_archived_session_connection_v2(&transaction, &id)?
                        .ok_or(DirectStoreErrorV1::Unreadable)?;
                }
                StagedCurrentAdmissionV1::Admitted(Box::new(admission))
            };
            let mut outcomes = transaction
                .prepare("SELECT idempotency_key FROM mutation_outcomes ORDER BY workspace_sequence")?;
            let mut outcomes = outcomes.query([])?;
            while let Some(row) = outcomes.next()? {
                let key: String = row.get(0)?;
                let key = IdempotencyKeyV1::new(key).map_err(|_| DirectStoreErrorV1::Unreadable)?;
                super::transaction::read_outcome(&transaction, &key)?
                    .ok_or(DirectStoreErrorV1::Unreadable)?;
            }
            let snapshot = DirectReadSnapshotV1 {
                connection: &transaction,
                binding,
                admission: None,
                staged_current: RefCell::new(staged_current),
            };
            let result = read(&snapshot)?;
            lease.revalidate(&self.layout)?;
            if !super::maintenance::same_file(&database, &self.layout.database())? {
                return Err(DirectStoreErrorV1::Maintenance);
            }
            Ok(result)
        })().map_err(read_admission_error)
    }
}

fn readonly_recovery(error: &DirectStoreErrorV1) -> bool {
    matches!(error, DirectStoreErrorV1::Sqlite(rusqlite::Error::SqliteFailure(error, _))
        if error.extended_code == rusqlite::ffi::SQLITE_READONLY_RECOVERY)
}

fn recovery_wait(deadline: Instant) -> DirectStoreResultV1<()> {
    if Instant::now() >= deadline {
        return Err(DirectStoreErrorV1::ReadAdmissionBusy);
    }
    std::thread::sleep(
        Duration::from_micros(200).min(deadline.saturating_duration_since(Instant::now())),
    );
    if Instant::now() >= deadline {
        return Err(DirectStoreErrorV1::ReadAdmissionBusy);
    }
    Ok(())
}

pub(super) fn read_admission_error(error: DirectStoreErrorV1) -> DirectStoreErrorV1 {
    match error {
        DirectStoreErrorV1::Busy => DirectStoreErrorV1::ReadAdmissionBusy,
        error => error,
    }
}

fn invalid_admission_error(error: DirectStoreErrorV1) -> DirectStoreErrorV1 {
    match error {
        DirectStoreErrorV1::State(crate::StoreErrorV1::CorruptStateV1 { .. }) => {
            DirectStoreErrorV1::Unreadable
        }
        DirectStoreErrorV1::Sqlite(
            rusqlite::Error::QueryReturnedNoRows
            | rusqlite::Error::InvalidColumnType(..)
            | rusqlite::Error::IntegralValueOutOfRange(..)
            | rusqlite::Error::FromSqlConversionFailure(..),
        ) => DirectStoreErrorV1::Unreadable,
        DirectStoreErrorV1::Sqlite(rusqlite::Error::SqliteFailure(code, _))
            if matches!(
                code.code,
                rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase
            ) =>
        {
            DirectStoreErrorV1::Unreadable
        }
        error => error,
    }
}

/// A projection from a single WAL snapshot. Ordinary reads never expose a connection.
pub struct DirectReadSnapshotV1<'connection> {
    pub(super) connection: &'connection Connection,
    pub(super) binding: WorkspaceBindingV1,
    admission: Option<ReadAdmissionV1>,
    /// One admitted current graph staged for later reuse in this snapshot.
    staged_current: RefCell<StagedCurrentAdmissionV1>,
}

/// Staged reuse state for the current graph. `Admitted(None)` records an
/// admitted empty store so an empty snapshot is not re-admitted.
enum StagedCurrentAdmissionV1 {
    Unadmitted,
    Admitted(Box<Option<v2_state::AdmittedGraphStateV2>>),
}

impl DirectReadSnapshotV1<'_> {
    pub fn binding(&self) -> &WorkspaceBindingV1 {
        &self.binding
    }

    #[doc(hidden)]
    pub fn successor_state(
        &self,
        admit: impl Fn(
            &str,
        ) -> Result<
            crate::successor_store::CandidateDefinition,
            crate::successor_store::CandidateStoreError,
        >,
    ) -> Result<
        Option<(
            podway_core::execution_groups::ExecutionSessionV3,
            crate::successor_store::CandidateSources,
        )>,
        crate::successor_store::CandidateStoreError,
    > {
        super::require_execution_group_schema(&self.binding)?;
        crate::successor_store::load_current_execution(self.connection, admit)
    }

    #[doc(hidden)]
    pub fn successor_metadata(
        &self,
        session: &SessionId,
    ) -> Result<
        Option<crate::successor_store::SuccessorSessionMetadata>,
        crate::successor_store::CandidateStoreError,
    > {
        super::require_execution_group_schema(&self.binding)?;
        crate::successor_store::session_metadata(self.connection, session)
    }

    pub fn successor_context_refs(
        &self,
        session: &SessionId,
    ) -> Result<podway_core::ContextRefListV1, crate::successor_store::CandidateStoreError> {
        super::require_execution_group_schema(&self.binding)?;
        crate::successor_store::load_session_context_refs_v1(self.connection, session)
    }

    #[doc(hidden)]
    pub fn successor_disposition(
        &self,
        session: &SessionId,
        revision: podway_core::Revision,
    ) -> Result<Option<TerminalDispositionV2>, crate::successor_store::CandidateStoreError> {
        super::require_execution_group_schema(&self.binding)?;
        crate::successor_store::terminal_disposition(self.connection, session, revision)
    }

    #[doc(hidden)]
    pub fn archived_successor_state(
        &self,
        session: &SessionId,
        admit: impl Fn(
            &str,
        ) -> Result<
            crate::successor_store::CandidateDefinition,
            crate::successor_store::CandidateStoreError,
        >,
    ) -> Result<
        Option<(
            podway_core::execution_groups::ExecutionSessionV3,
            crate::successor_store::CandidateSources,
        )>,
        crate::successor_store::CandidateStoreError,
    > {
        super::require_execution_group_schema(&self.binding)?;
        crate::successor_store::load_archived_execution(self.connection, session, admit)
    }

    pub fn successor_current_session_id(
        &self,
    ) -> Result<Option<SessionId>, crate::successor_store::CandidateStoreError> {
        super::require_execution_group_schema(&self.binding)?;
        Ok(crate::successor_store::current_execution(self.connection)?.map(|(id, _)| id))
    }

    pub fn successor_history(
        &self,
        session: &SessionId,
        location: crate::successor_store::CandidateSessionLocation,
        admit: impl Fn(
            &str,
        ) -> Result<
            crate::successor_store::CandidateDefinition,
            crate::successor_store::CandidateStoreError,
        >,
    ) -> Result<
        crate::successor_store::CandidateHistorySnapshot,
        crate::successor_store::CandidateStoreError,
    > {
        use crate::successor_store;
        super::require_execution_group_schema(&self.binding)?;
        let result =
            successor_store::admitted_history_snapshot(self.connection, session, location, admit)?;
        successor_store::require_settled_goal_assessments(&result.state)?;
        successor_store::verify_receipts(self.connection, &result.state)?;
        let metadata =
            successor_store::session_metadata(self.connection, session)?.ok_or_else(|| {
                successor_store::CandidateStoreError::Corrupt("retained session metadata is absent")
            })?;
        if let Some(archive) = metadata.archived {
            successor_store::check_archived_state(self.connection, &result.state, &archive)?;
        }
        Ok(result)
    }

    pub fn successor_delegation_receipt(
        &self,
        state: &podway_core::execution_groups::ExecutionSessionV3,
        attempt: &podway_core::AttemptId,
    ) -> Result<
        Option<podway_core::execution_groups::ScopedDelegationReceiptV1>,
        crate::successor_store::CandidateStoreError,
    > {
        super::require_execution_group_schema(&self.binding)?;
        crate::successor_store::read_receipt(self.connection, state, attempt)
    }

    pub fn verify_successor_integrity(
        &self,
        admit: impl Fn(
            &str,
        ) -> Result<
            crate::successor_store::CandidateDefinition,
            crate::successor_store::CandidateStoreError,
        >,
    ) -> Result<
        Option<(
            podway_core::execution_groups::ExecutionSessionV3,
            crate::successor_store::CandidateSources,
        )>,
        crate::successor_store::CandidateStoreError,
    > {
        super::require_execution_group_schema(&self.binding)?;
        crate::successor_store::verify_integrity(self.connection, admit)
    }

    pub fn successor_archives(
        &self,
        limit: usize,
    ) -> Result<
        crate::successor_store::SuccessorArchivePage,
        crate::successor_store::CandidateStoreError,
    > {
        super::require_execution_group_schema(&self.binding)?;
        crate::successor_store::list_archives(self.connection, limit)
    }

    pub fn successor_archives_paged(
        &self,
        limit: u8,
        after: Option<(i64, i64, &SessionId)>,
    ) -> Result<
        crate::successor_store::SuccessorArchiveKeysetPage,
        crate::successor_store::CandidateStoreError,
    > {
        super::require_execution_group_schema(&self.binding)?;
        crate::successor_store::list_archives_paged(self.connection, limit, after)
    }

    pub fn committed_sequence(&self) -> DirectStoreResultV1<u64> {
        let sequence: i64 = crate::query_accounting::accounted_query_row(
            self.connection,
            "SELECT next_workspace_sequence FROM workspace_state WHERE singleton=1",
            [],
            |row| row.get(0),
        )?;
        u64::try_from(sequence).map_err(|_| DirectStoreErrorV1::Unreadable)
    }

    pub fn current_graph(&self) -> DirectStoreResultV1<Option<GraphSessionStateV2>> {
        Ok(v2_state::load_graph_session_connection_v2(self.connection)?)
    }

    /// Lends this snapshot's admitted current graph, admitting it first when
    /// this snapshot has not admitted one yet. The admitted graph and its
    /// terminal dispositions stay staged for a later [`Self::view`] call in
    /// the same snapshot.
    ///
    /// Re-entrancy contract: `body` must not call [`Self::view`] on the same
    /// snapshot. The staged admission is borrowed shared for `body`'s
    /// duration, so such a call is a programming error and panics on that
    /// borrow. A nested `with_admitted_current_graph` only re-lends the same
    /// admitted graph.
    pub fn with_admitted_current_graph<T, E>(
        &self,
        body: impl FnOnce(Option<&GraphSessionStateV2>) -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<DirectStoreErrorV1>,
    {
        if matches!(
            &*self.staged_current.borrow(),
            StagedCurrentAdmissionV1::Unadmitted
        ) {
            let admitted = v2_state::load_graph_session_admission_connection_v2(self.connection)
                .map_err(DirectStoreErrorV1::from)?;
            *self.staged_current.borrow_mut() =
                StagedCurrentAdmissionV1::Admitted(Box::new(admitted));
        }
        let staged = self.staged_current.borrow();
        let graph = match &*staged {
            StagedCurrentAdmissionV1::Admitted(admitted) => {
                admitted.as_ref().as_ref().map(|admitted| &admitted.graph)
            }
            StagedCurrentAdmissionV1::Unadmitted => None,
        };
        body(graph)
    }

    pub fn outcome(
        &self,
        key: &IdempotencyKeyV1,
    ) -> DirectStoreResultV1<Option<DirectRecordedOutcomeV1>> {
        super::transaction::read_outcome(self.connection, key)
    }

    pub fn latest_outcome(&self) -> DirectStoreResultV1<Option<DirectRecordedOutcomeV1>> {
        use rusqlite::OptionalExtension;
        let key: Option<String> = crate::query_accounting::accounted_query_row(
            self.connection,
            "SELECT idempotency_key FROM mutation_outcomes ORDER BY workspace_sequence DESC LIMIT 1",
            [], |row| row.get(0),
        )
        .optional()?;
        key.map(|key| {
            let key = IdempotencyKeyV1::new(key).map_err(|_| DirectStoreErrorV1::Unreadable)?;
            self.outcome(&key)?.ok_or(DirectStoreErrorV1::Unreadable)
        })
        .transpose()
    }

    /// Bounded, read-only qualification inventory from this exact WAL snapshot.
    #[doc(hidden)]
    pub fn retained_outcome_keys_for_qualification_v1(
        &self,
        maximum: usize,
    ) -> DirectStoreResultV1<Vec<IdempotencyKeyV1>> {
        if maximum == 0 || maximum > 10_000 {
            return Err(DirectStoreErrorV1::InvalidInput {
                reason: "qualification outcome inventory bound is invalid",
            });
        }
        let outcome_keys_sql =
            "SELECT idempotency_key FROM mutation_outcomes ORDER BY workspace_sequence LIMIT ?1";
        let mut statement =
            crate::query_accounting::accounted_prepare(self.connection, outcome_keys_sql)?;
        let rows = crate::query_accounting::accounted_query_map_prepared(
            &mut statement,
            outcome_keys_sql,
            [i64::try_from(maximum + 1).expect("bounded qualification inventory")],
            |row| row.get::<_, String>(0),
        )?;
        let mut keys = Vec::new();
        for row in rows {
            if keys.len() == maximum {
                return Err(DirectStoreErrorV1::InvalidInput {
                    reason: "qualification outcome inventory exceeds its bound",
                });
            }
            keys.push(IdempotencyKeyV1::new(row?).map_err(|_| DirectStoreErrorV1::Unreadable)?);
        }
        Ok(keys)
    }

    pub fn archived_graph(
        &self,
        session: &SessionId,
    ) -> DirectStoreResultV1<Option<GraphSessionStateV2>> {
        Ok(v2_state::load_archived_session_connection_v2(
            self.connection,
            session,
        )?)
    }

    pub fn archive_summary(
        &self,
        session: &SessionId,
    ) -> DirectStoreResultV1<Option<crate::SessionArchiveSummaryV2>> {
        Ok(v2_state::archived_session_summary_connection_v2(
            self.connection,
            session,
        )?)
    }

    pub fn delegation_receipt(
        &self,
        session: &SessionId,
        attempt: &AttemptId,
    ) -> DirectStoreResultV1<Option<crate::DelegationReceiptV1>> {
        Ok(v2_delegation::read_receipt_connection_v1(
            self.connection,
            self.binding.workspace_uuid(),
            session,
            attempt,
        )?)
    }

    pub fn archived_view(
        &self,
        session: &SessionId,
        observed_at: UnixMillis,
    ) -> DirectStoreResultV1<Option<DirectWorkspaceViewV1>> {
        let Some(admitted) =
            v2_state::load_archived_session_admission_connection_v2(self.connection, session)?
        else {
            return Ok(None);
        };
        let receipts = v2_delegation::receipt_snapshot_connection_v1(
            self.connection,
            &admitted.graph,
            self.binding.workspace_uuid(),
            v2_delegation::DelegationReadinessAcquisitionV1::AdmittedWindow,
        )?;
        Ok(Some(DirectWorkspaceViewV1 {
            binding: self.binding.clone(),
            graph: Some(admitted.graph),
            receipts,
            dispositions: admitted.dispositions,
            sequence: self.committed_sequence()?,
            observed_at,
            admission: None,
        }))
    }

    pub fn archives(&self, window: usize) -> DirectStoreResultV1<SessionArchiveListPageV2> {
        Ok(v2_state::list_archived_sessions_connection_v2(
            self.connection,
            window,
        )?)
    }

    pub fn view(&self, observed_at: UnixMillis) -> DirectStoreResultV1<DirectWorkspaceViewV1> {
        // Take any staged admission; otherwise admit once here. A shared
        // borrow from `with_admitted_current_graph` makes this take panic
        // instead of silently re-admitting.
        let staged = std::mem::replace(
            &mut *self.staged_current.borrow_mut(),
            StagedCurrentAdmissionV1::Unadmitted,
        );
        let admitted = match staged {
            StagedCurrentAdmissionV1::Admitted(admitted) => *admitted,
            StagedCurrentAdmissionV1::Unadmitted => {
                v2_state::load_graph_session_admission_connection_v2(self.connection)?
            }
        };
        let (receipts, dispositions, graph) = match admitted {
            Some(admitted) => {
                let receipts = v2_delegation::receipt_snapshot_connection_v1(
                    self.connection,
                    &admitted.graph,
                    self.binding.workspace_uuid(),
                    v2_delegation::DelegationReadinessAcquisitionV1::AdmittedWindow,
                )?;
                (receipts, admitted.dispositions, Some(admitted.graph))
            }
            None => (
                v2_delegation::DelegationReceiptSnapshotV1::empty(),
                Vec::new(),
                None,
            ),
        };
        let sequence = self.committed_sequence()?;
        Ok(DirectWorkspaceViewV1 {
            binding: self.binding.clone(),
            graph,
            receipts,
            dispositions,
            sequence,
            observed_at,
            admission: self.admission.clone(),
        })
    }
}

#[derive(Clone, Debug)]
pub struct DirectWorkspaceViewV1 {
    binding: WorkspaceBindingV1,
    graph: Option<GraphSessionStateV2>,
    receipts: v2_delegation::DelegationReceiptSnapshotV1,
    dispositions: Vec<TerminalDispositionV2>,
    sequence: u64,
    observed_at: UnixMillis,
    admission: Option<ReadAdmissionV1>,
}

#[derive(Clone, Debug)]
struct ReadAdmissionV1 {
    root: crate::ValidatedWorkspaceRootV1,
    manifest: Sha256Digest,
    generation: String,
}

impl DirectWorkspaceViewV1 {
    /// Convert already admitted values only. The caller must publish this hint
    /// only after the enclosing read's final file witness has succeeded.
    pub fn into_prepared_graph(self) -> Option<DirectPreparedGraphV1> {
        let admission = self.admission?;
        Some(DirectPreparedGraphV1 {
            root: admission.root,
            manifest: admission.manifest,
            generation_id: admission.generation,
            workspace: self.binding.workspace_uuid().clone(),
            sequence: self.sequence,
            graph: Arc::new(self.graph?),
        })
    }

    pub fn binding(&self) -> &WorkspaceBindingV1 {
        &self.binding
    }
    pub fn graph(&self) -> Option<&GraphSessionStateV2> {
        self.graph.as_ref()
    }
    pub fn delegation_receipts(&self) -> &v2_delegation::DelegationReceiptSnapshotV1 {
        &self.receipts
    }
    pub fn terminal_dispositions(&self) -> &[TerminalDispositionV2] {
        &self.dispositions
    }
    pub fn sequence(&self) -> u64 {
        self.sequence
    }
    pub fn observed_at(&self) -> UnixMillis {
        self.observed_at
    }
}

pub(super) fn configure_connection(
    connection: &mut Connection,
    readonly: bool,
    deadline: Instant,
    schema: DirectStoreSchema,
) -> DirectStoreResultV1<()> {
    install_busy_deadline(connection, deadline)?;
    // Bound SQLite decoding before a corrupt persisted cell can allocate memory.
    // Retained attempt rows have their own bound, independently of response size.
    connection.set_limit(
        rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH,
        schema.max_payload_bytes as i32 + 16_384,
    )?;
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    connection.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL; PRAGMA temp_store=MEMORY;")?;
    if readonly {
        connection.execute_batch("PRAGMA query_only=ON;")?;
    } else {
        connection
            .execute_batch("PRAGMA wal_autocheckpoint=256; PRAGMA journal_size_limit=4194304;")?;
    }
    Ok(())
}

/// A Store-created immutable graph body fully admitted by a Store read during
/// cold preparation or the same invocation's successful preflight. Retained hints
/// carry the preflight read's identity/revision stamps. Before writer use, cold
/// preparation supplies current stamps, or matching reuse restamps the value at
/// the preparation read after every stamp compares equal, without repeating full
/// graph validation. Callers cannot construct or edit stamps. Transactions
/// revalidate them before reuse; original-key replay still precedes that check.
#[derive(Clone, Debug)]
pub struct DirectPreparedGraphV1 {
    pub(super) root: crate::ValidatedWorkspaceRootV1,
    pub(super) manifest: Sha256Digest,
    pub(super) generation_id: String,
    pub(super) workspace: WorkspaceId,
    pub(super) sequence: u64,
    pub(super) graph: Arc<GraphSessionStateV2>,
}

impl DirectPreparedGraphV1 {
    pub fn graph(&self) -> &GraphSessionStateV2 {
        &self.graph
    }
    pub fn sequence(&self) -> u64 {
        self.sequence
    }
}

impl DirectStoreV1 {
    pub fn prepare_graph(
        &self,
        deadline: Instant,
    ) -> DirectStoreResultV1<Option<DirectPreparedGraphV1>> {
        self.read(deadline, |snapshot| self.prepare_graph_cold(snapshot))
    }

    /// Consume the optional hint only inside the ordinary preparation read.
    /// Qualification and file witnesses remain outside optional comparison.
    pub fn prepare_graph_with_hint(
        &self,
        deadline: Instant,
        hint: &mut Option<DirectPreparedGraphV1>,
    ) -> DirectStoreResultV1<Option<DirectPreparedGraphV1>> {
        self.read(deadline, |snapshot| {
            if let Some(prepared) = hint.take()
                && let Some(admission) = snapshot.admission.as_ref()
                && matches!(snapshot.matches_prepared(&prepared), Ok(true))
            {
                // Restamp at this read; only the immutable graph body crosses
                // the preflight-to-preparation boundary.
                return Ok(Some(DirectPreparedGraphV1 {
                    root: admission.root.clone(),
                    manifest: admission.manifest.clone(),
                    generation_id: admission.generation.clone(),
                    workspace: snapshot.binding.workspace_uuid().clone(),
                    sequence: prepared.sequence,
                    graph: prepared.graph,
                }));
            }
            self.prepare_graph_cold(snapshot)
        })
    }

    fn prepare_graph_cold(
        &self,
        snapshot: &DirectReadSnapshotV1<'_>,
    ) -> DirectStoreResultV1<Option<DirectPreparedGraphV1>> {
        let Some(graph) = snapshot.current_graph()? else {
            return Ok(None);
        };
        let generation_id: String = crate::query_accounting::accounted_query_row(
            snapshot.connection,
            "SELECT generation_id FROM writer_contract WHERE singleton=1",
            [],
            |row| row.get(0),
        )?;
        let sequence: i64 = crate::query_accounting::accounted_query_row(
            snapshot.connection,
            "SELECT next_workspace_sequence FROM workspace_state WHERE singleton=1",
            [],
            |row| row.get(0),
        )?;
        Ok(Some(DirectPreparedGraphV1 {
            root: self.layout.root().clone(),
            manifest: self.manifest.clone(),
            generation_id,
            workspace: snapshot.binding.workspace_uuid().clone(),
            sequence: u64::try_from(sequence).map_err(|_| DirectStoreErrorV1::Unreadable)?,
            graph: Arc::new(graph),
        }))
    }
}

impl DirectReadSnapshotV1<'_> {
    // Only errors from this optional stamp comparison become a miss. Never put
    // qualification, witnesses or the authoritative cold loader in this scope.
    fn matches_prepared(&self, prepared: &DirectPreparedGraphV1) -> DirectStoreResultV1<bool> {
        use rusqlite::OptionalExtension;
        #[cfg(test)]
        if let Some(error) = COMPARISON_FAILURE.with(|failure| failure.borrow_mut().take()) {
            return Err(error);
        }
        let Some(admission) = &self.admission else {
            return Ok(false);
        };
        if prepared.root != admission.root
            || prepared.manifest != admission.manifest
            || prepared.generation_id != admission.generation
            || &prepared.workspace != self.binding.workspace_uuid()
        {
            return Ok(false);
        }
        let sequence = self.committed_sequence()?;
        if sequence != prepared.sequence {
            return Ok(false);
        }
        let stamps: Option<(String, i64, i64, String, String)> = crate::query_accounting::accounted_query_row(
            self.connection,
            "SELECT s.session_id,s.session_revision,w.workspace_revision,s.procedure_snapshot_id,p.digest \
             FROM v2_workspace_state w JOIN v2_task_sessions s ON s.session_id=w.current_session_id \
             JOIN v2_procedure_snapshots p ON p.snapshot_id=s.procedure_snapshot_id WHERE w.singleton=1",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        ).optional()?;
        let graph = prepared.graph();
        Ok(
            stamps.is_some_and(|(id, revision, workspace_revision, snapshot, digest)| {
                id == graph.trace().session_id().as_str()
                    && u64::try_from(revision).ok() == Some(graph.trace().revision().get())
                    && u64::try_from(workspace_revision).ok()
                        == Some(graph.workspace_revision().get())
                    && snapshot == graph.snapshot().snapshot_id().as_str()
                    && digest == graph.snapshot().digest().as_str()
            }),
        )
    }
}

fn file_uri(path: &std::path::Path, readonly: bool) -> String {
    let mut uri = String::from("file:");
    for byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~') {
            uri.push(char::from(*byte));
        } else {
            use std::fmt::Write;
            // Writing to an owned String cannot fail.
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    if readonly {
        uri.push_str("?mode=ro&readonly_shm=1");
    }
    uri
}

fn open_readonly_connection_for_layout(
    layout: &DirectWorkspaceLayoutV1,
    deadline: Instant,
    heap_snapshot: bool,
) -> DirectStoreResultV1<(Connection, bool)> {
    // An absent-WAL main file can be opened immutable without creating sidecars.
    // Never use immutable mode while a WAL is present: SQLite would omit its committed frames.
    let immutable = heap_snapshot && !super::classification::path_exists(&layout.wal())?;
    if immutable {
        let mut header = [0; 20];
        super::classification::open_read_nofollow(&layout.database())?.read_exact(&mut header)?;
        // Immutable SQLite reports journal_mode=delete. Qualify the actual
        // persistent WAL format before accepting that connection-local mode.
        if &header[..16] != b"SQLite format 3\0" || header[18..20] != [2, 2] {
            return Err(DirectStoreErrorV1::SchemaMismatch);
        }
    }
    Ok((
        open_sqlite_connection_for_layout(layout, true, heap_snapshot, immutable, deadline)?,
        immutable,
    ))
}

fn open_sqlite_connection_for_layout(
    layout: &DirectWorkspaceLayoutV1,
    readonly: bool,
    heap_snapshot: bool,
    immutable: bool,
    deadline: Instant,
) -> DirectStoreResultV1<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW
        | if readonly {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        };
    let mut uri = file_uri(&layout.database(), readonly);
    if immutable {
        uri.push_str("&immutable=1");
    } else if heap_snapshot {
        uri.push_str("&vfs=unix-flock");
    }
    let mut connection = Connection::open_with_flags(uri, flags)?;
    if heap_snapshot && !immutable {
        connection.execute_batch("PRAGMA locking_mode=EXCLUSIVE;")?;
    }
    configure_connection(&mut connection, readonly, deadline, layout.schema)?;
    Ok(connection)
}

pub(super) fn read_workspace_kind(connection: &Connection) -> DirectStoreResultV1<WorkspaceKindV1> {
    let kind: String = crate::query_accounting::accounted_query_row(
        connection,
        "SELECT workspace_kind FROM workspace_state WHERE singleton = 1",
        [],
        |row| row.get(0),
    )?;
    WorkspaceKindV1::parse(&kind).map_err(|_| DirectStoreErrorV1::Unreadable)
}

pub(super) fn read_binding(connection: &Connection) -> DirectStoreResultV1<WorkspaceBindingV1> {
    let generation: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if generation < 18 {
        let (uuid, common, admin, root): (String, String, String, String) =
            crate::query_accounting::accounted_query_row(
                connection,
                "SELECT workspace_uuid, git_common_fingerprint, git_worktree_fingerprint, last_validated_root FROM workspace_state WHERE singleton = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
        let identity = DurableWorktreeIdentityV1::new(
            Sha256Digest::new(common).map_err(|_| DirectStoreErrorV1::Unreadable)?,
            WorkspaceId::new(uuid).map_err(|_| DirectStoreErrorV1::Unreadable)?,
            Sha256Digest::new(admin).map_err(|_| DirectStoreErrorV1::Unreadable)?,
        );
        let root = crate::ValidatedWorkspaceRootV1::from_encoded(root)
            .map_err(|_| DirectStoreErrorV1::Unreadable)?;
        if !root.to_path_buf().is_absolute() {
            return Err(DirectStoreErrorV1::Unreadable);
        }
        return Ok(WorkspaceBindingV1::new_with_identity(
            DurableWorkspaceIdentityV1::GitWorktree(identity),
            root,
            generation,
        ));
    }

    let (uuid, kind, common, admin, dir_root, root): (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
    ) = crate::query_accounting::accounted_query_row(
        connection,
        "SELECT workspace_uuid, workspace_kind, git_common_fingerprint, git_worktree_fingerprint, directory_root_fingerprint, last_validated_root FROM workspace_state WHERE singleton = 1",
        [],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        },
    )?;
    let kind = WorkspaceKindV1::parse(&kind).map_err(|_| DirectStoreErrorV1::Unreadable)?;
    let uuid = WorkspaceId::new(uuid).map_err(|_| DirectStoreErrorV1::Unreadable)?;
    let workspace_identity = match (kind, common, admin, dir_root) {
        (WorkspaceKindV1::GitWorktree, Some(common), Some(admin), None) => {
            DurableWorkspaceIdentityV1::GitWorktree(DurableWorktreeIdentityV1::new(
                Sha256Digest::new(common).map_err(|_| DirectStoreErrorV1::Unreadable)?,
                uuid,
                Sha256Digest::new(admin).map_err(|_| DirectStoreErrorV1::Unreadable)?,
            ))
        }
        (WorkspaceKindV1::Directory, None, None, Some(dir_root)) => {
            DurableWorkspaceIdentityV1::Directory {
                workspace_uuid: uuid,
                directory_root_identity: Sha256Digest::new(dir_root)
                    .map_err(|_| DirectStoreErrorV1::Unreadable)?,
            }
        }
        _ => return Err(DirectStoreErrorV1::Unreadable),
    };
    let root = crate::ValidatedWorkspaceRootV1::from_encoded(root)
        .map_err(|_| DirectStoreErrorV1::Unreadable)?;
    if !root.to_path_buf().is_absolute() {
        return Err(DirectStoreErrorV1::Unreadable);
    }
    Ok(WorkspaceBindingV1::new_with_identity(
        workspace_identity,
        root,
        generation,
    ))
}

type SchemaInventory = Vec<(String, String, String, String)>;
static EXPECTED_WORKFLOW_SCHEMA: OnceLock<Result<SchemaInventory, String>> = OnceLock::new();
static EXPECTED_EXECUTION_GROUP_SCHEMA: OnceLock<Result<SchemaInventory, String>> = OnceLock::new();

fn verify_schema(connection: &Connection, schema: DirectStoreSchema) -> DirectStoreResultV1<()> {
    let expected = if schema.generation == LEGACY_DIRECT_SCHEMA_GENERATION_V1 {
        &EXPECTED_WORKFLOW_SCHEMA
    } else {
        &EXPECTED_EXECUTION_GROUP_SCHEMA
    }
    .get_or_init(|| {
        let connection = Connection::open_in_memory().map_err(|error| error.to_string())?;
        connection
            .execute_batch(schema.ddl)
            .map_err(|error| error.to_string())?;
        schema_inventory(&connection).map_err(|error| error.to_string())
    })
    .as_ref()
    .map_err(|_| DirectStoreErrorV1::SchemaMismatch)?;
    if &schema_inventory(connection)? != expected {
        return Err(DirectStoreErrorV1::SchemaMismatch);
    }
    Ok(())
}

/// A predecessor supplies its own reviewed DDL. Qualification must not assume
/// the current schema before the migration has run.
pub(super) fn verify_declared_schema(
    connection: &Connection,
    ddl: &str,
) -> DirectStoreResultV1<()> {
    let reference = Connection::open_in_memory()?;
    reference.execute_batch(ddl)?;
    if schema_inventory(connection)? != schema_inventory(&reference)? {
        return Err(DirectStoreErrorV1::SchemaMismatch);
    }
    Ok(())
}

fn schema_inventory(connection: &Connection) -> DirectStoreResultV1<SchemaInventory> {
    // Bound both collection count and each returned cell before SQLite allocates it.
    let mut statement = connection.prepare(
        "SELECT substr(type,1,128), substr(name,1,256), substr(tbl_name,1,256), substr(coalesce(sql,''),1,65537) \
         FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name LIMIT 257")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    let inventory = rows.collect::<Result<Vec<_>, _>>()?;
    if inventory.len() > 256 || inventory.iter().any(|row| row.3.len() > 65_536) {
        return Err(DirectStoreErrorV1::SchemaMismatch);
    }
    Ok(inventory)
}

// A unit-test-only comparison-result seam; absent even from test-support builds.
#[cfg(test)]
thread_local! {
    static COMPARISON_FAILURE: RefCell<Option<DirectStoreErrorV1>> = const { RefCell::new(None) };
}

#[cfg(test)]
mod admit003_tests {
    use super::super::{
        DirectMutationRequestV1, DirectOutcomeScopeV1, ExclusiveMaintenanceLeaseV1,
    };
    use super::*;
    use crate::test_support::query_account::QueryAccountant;
    use crate::{CanonicalExecutionJsonV1, ValidatedWorkspaceRootV1};
    use podway_core::canonicalize_json_v1;
    use serde_json::json;
    use std::path::Path;

    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }
    fn digest(nibble: char) -> Sha256Digest {
        Sha256Digest::new(format!("sha256:{}", nibble.to_string().repeat(64))).unwrap()
    }
    fn fixture() -> (tempfile::TempDir, DirectStoreV1) {
        let temporary = tempfile::TempDir::new().unwrap();
        let root = std::fs::canonicalize(temporary.path()).unwrap();
        let store = DirectStoreV1::new(
            DirectWorkspaceLayoutV1::for_v15_fixture(
                ValidatedWorkspaceRootV1::from_path(&root).unwrap(),
            )
            .unwrap(),
            digest('c'),
            digest('a'),
            digest('b'),
        );
        let request = DirectMutationRequestV1::new(
            IdempotencyKeyV1::new("admit003-init").unwrap(),
            digest('d'),
            "workspace.init",
            "00000000-0000-4000-8000-000000000002",
            DirectOutcomeScopeV1::Workspace,
        )
        .unwrap();
        let lease = ExclusiveMaintenanceLeaseV1::acquire(store.layout(), deadline(), true).unwrap();
        store
            .bootstrap(
                &lease,
                WorkspaceId::new("00000000-0000-4000-8000-000000000001").unwrap(),
                "admit003-generation",
                &request,
                deadline(),
                || UnixMillis::new(10),
                |transaction| {
                    transaction.now();
                    let graph = crate::test_support::running_archive_fixture_session_v2(10, 20, 10);
                    transaction.create_graph(&graph)?;
                    Ok(CanonicalExecutionJsonV1::new(
                        canonicalize_json_v1(&json!({
                            "schema":"podway.output/v4", "request_id":request.response_id(),
                            "command":request.command(), "generated_at":"1970-01-01T00:00:00.010Z",
                            "result":{"initialized":true}, "warnings":[]
                        }))
                        .unwrap(),
                    )
                    .unwrap())
                },
            )
            .unwrap();
        drop(lease);
        (temporary, store)
    }
    fn hint(store: &DirectStoreV1) -> DirectPreparedGraphV1 {
        // Publish only after the real read, including its final witness, returns.
        store
            .read(deadline(), |snapshot| snapshot.view(UnixMillis::new(20)))
            .unwrap()
            .into_prepared_graph()
            .unwrap()
    }

    #[test]
    fn matching_hint_reuses_body_once_and_missing_metadata_is_infallible() {
        let (_temporary, store) = fixture();
        let prepared = hint(&store);
        let mut pending = Some(prepared.clone());
        let accountant = QueryAccountant::start();
        let current = store
            .prepare_graph_with_hint(deadline(), &mut pending)
            .unwrap()
            .unwrap();
        let report = accountant.finish();
        assert!(pending.is_none());
        assert!(Arc::ptr_eq(&prepared.graph, &current.graph));
        assert_eq!(report.retention.graph_scopes, 0);
        assert_eq!(report.retention.decode_attempts, 0);
        let accountant = QueryAccountant::start();
        let cold = store
            .prepare_graph_with_hint(deadline(), &mut pending)
            .unwrap()
            .unwrap();
        assert!(accountant.finish().retention.graph_scopes > 0);
        assert!(!Arc::ptr_eq(&prepared.graph, &cold.graph));
        let mut view = store
            .read(deadline(), |snapshot| snapshot.view(UnixMillis::new(20)))
            .unwrap();
        view.admission = None;
        assert!(view.into_prepared_graph().is_none());
    }

    #[test]
    fn every_identity_and_graph_stamp_mismatch_uses_cold_preparation() {
        for component in ["root", "manifest", "generation", "workspace", "sequence"] {
            let (_temporary, store) = fixture();
            let prepared = hint(&store);
            let mut stale = prepared.clone();
            match component {
                "root" => {
                    stale.root =
                        ValidatedWorkspaceRootV1::from_path(Path::new("/admit003-other-root"))
                            .unwrap()
                }
                "manifest" => stale.manifest = digest('e'),
                "generation" => stale.generation_id = "other-generation".into(),
                "workspace" => {
                    stale.workspace =
                        WorkspaceId::new("00000000-0000-4000-8000-000000000099").unwrap()
                }
                "sequence" => stale.sequence += 1,
                _ => unreachable!(),
            }
            let mut pending = Some(stale);
            let current = store
                .prepare_graph_with_hint(deadline(), &mut pending)
                .unwrap()
                .unwrap();
            assert!(pending.is_none(), "{component}");
            assert!(!Arc::ptr_eq(&prepared.graph, &current.graph), "{component}");
            assert_eq!(current.generation_id, prepared.generation_id);
            assert_eq!(current.sequence, prepared.sequence);
        }
        for sql in [
            "UPDATE v2_task_sessions SET session_id='00000000-0000-4000-8000-000000000098' WHERE activity='current'",
            "UPDATE v2_task_sessions SET session_revision=session_revision+1 WHERE activity='current'",
            "UPDATE v2_workspace_state SET workspace_revision=workspace_revision+1 WHERE singleton=1",
            "UPDATE v2_task_sessions SET procedure_snapshot_id='00000000-0000-4000-8000-000000000097' WHERE activity='current'",
            "UPDATE v2_procedure_snapshots SET digest='sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee'",
        ] {
            let (_temporary, store) = fixture();
            let mut pending = Some(hint(&store));
            let connection = Connection::open(store.layout.database()).unwrap();
            connection
                .pragma_update(None, "foreign_keys", false)
                .unwrap();
            connection.execute(sql, []).unwrap();
            drop(connection);
            let accountant = QueryAccountant::start();
            let actual = store.prepare_graph_with_hint(deadline(), &mut pending);
            let report = accountant.finish();
            assert!(pending.is_none(), "{sql}");
            let accountant = QueryAccountant::start();
            let cold = store.prepare_graph(deadline());
            let cold_report = accountant.finish();
            for (statement, counts) in cold_report.sql {
                assert!(
                    report
                        .sql
                        .get(&statement)
                        .is_some_and(|actual| actual.executes >= counts.executes),
                    "cold loader statement not reached: {sql}: {statement}"
                );
            }
            assert_eq!(format!("{actual:?}"), format!("{cold:?}"), "{sql}");
        }
    }

    #[test]
    fn comparison_errors_fall_back_but_cold_fault_and_mandatory_admission_keep_priority() {
        for decode in [false, true] {
            let (_temporary, store) = fixture();
            let mut pending = Some(hint(&store));
            let connection = Connection::open_in_memory().unwrap();
            let failure = if decode {
                connection
                    .query_row("SELECT 'not-an-integer'", [], |row| row.get::<_, i64>(0))
                    .unwrap_err()
            } else {
                connection
                    .query_row("SELECT absent FROM absent", [], |row| row.get::<_, i64>(0))
                    .unwrap_err()
            };
            // Real SQLite query/conversion errors are injected only at the
            // optional comparison result boundary. The cold loader is real.
            COMPARISON_FAILURE.with(|slot| *slot.borrow_mut() = Some(failure.into()));
            Connection::open(store.layout.database()).unwrap().execute(
                "UPDATE v2_task_sessions SET latest_trace_sequence=latest_trace_sequence+1 WHERE activity='current'", []
            ).unwrap();
            let actual = store
                .prepare_graph_with_hint(deadline(), &mut pending)
                .unwrap_err();
            let cold = store.prepare_graph(deadline()).unwrap_err();
            assert_eq!(format!("{actual:?}"), format!("{cold:?}"));
            assert!(pending.is_none());
            assert!(COMPARISON_FAILURE.with(|slot| slot.borrow().is_none()));
        }
        let (_temporary, store) = fixture();
        let mut pending = Some(hint(&store));
        Connection::open(store.layout.database())
            .unwrap()
            .execute("PRAGMA user_version=999", [])
            .unwrap();
        assert!(matches!(
            store.prepare_graph_with_hint(deadline(), &mut pending),
            Err(DirectStoreErrorV1::UnsupportedGeneration { generation: 999 })
        ));
        assert!(
            pending.is_some(),
            "mandatory admission must precede hint consumption"
        );
    }

    #[test]
    fn real_comparison_decode_failure_is_an_optional_miss() {
        let (_temporary, store) = fixture();
        let prepared = hint(&store);
        // STRICT tables forbid this cell in qualified production state. Exercise
        // the actual comparison decoder on a private non-STRICT SQLite fixture;
        // full cold-error priority is covered by the result-injection case.
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(&format!(
                "CREATE TABLE workspace_state(singleton,next_workspace_sequence); \
             INSERT INTO workspace_state VALUES(1,{}); \
             CREATE TABLE v2_workspace_state(singleton,current_session_id,workspace_revision); \
             INSERT INTO v2_workspace_state VALUES(1,'session',1); \
             CREATE TABLE v2_task_sessions(session_id,session_revision,procedure_snapshot_id); \
             INSERT INTO v2_task_sessions VALUES('session','bad-integer','snapshot'); \
             CREATE TABLE v2_procedure_snapshots(snapshot_id,digest); \
             INSERT INTO v2_procedure_snapshots VALUES('snapshot','digest');",
                prepared.sequence
            ))
            .unwrap();
        store
            .read(deadline(), |snapshot| {
                let malformed = DirectReadSnapshotV1 {
                    connection: &connection,
                    binding: snapshot.binding.clone(),
                    admission: snapshot.admission.clone(),
                    staged_current: RefCell::new(StagedCurrentAdmissionV1::Unadmitted),
                };
                assert!(matches!(
                    malformed.matches_prepared(&prepared),
                    Err(DirectStoreErrorV1::Sqlite(
                        rusqlite::Error::InvalidColumnType(..)
                    ))
                ));
                Ok(())
            })
            .unwrap();
    }
}
