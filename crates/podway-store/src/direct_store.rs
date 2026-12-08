//! Native direct persistence for the current Store.
//!
//! This boundary owns native maintenance leases and private SQLite transactions. The
//! engine supplies pure domain transitions and validates the complete public success.
//! It never exposes a SQLite connection or applies the daemon-era migration chain.

use std::{
    fmt, io,
    path::{Path, PathBuf},
};

use podway_core::{Sha256Digest, WorkspaceId, WorkspaceKindV1};

use crate::{GraphMutationErrorV2, StoreErrorV1, ValidatedWorkspaceRootV1};

mod classification;
mod connection;
mod maintenance;
mod markers;
mod predecessor;
mod transaction;

pub(crate) use transaction::next_workspace_sequence;
#[cfg(feature = "test-support")]
pub(crate) use transaction::{
    candidate_committed_outcome, commit, persist_success, read_outcome, replay_outcome,
    validate_success,
};

#[cfg(feature = "test-support")]
pub(crate) fn verify_candidate_schema(
    connection: &rusqlite::Connection,
    ddl: &str,
) -> DirectStoreResultV1<()> {
    connection::verify_declared_schema(connection, ddl)
}

pub use classification::{
    DirectStoreClassificationV1, classify_direct_store_v1, require_destructive_generation_v1,
};
pub use connection::{
    DirectPreparedGraphV1, DirectReadFailureV1, DirectReadSnapshotV1, DirectStoreIdentityV1,
    DirectStoreKindInspectionV1, DirectStoreV1, DirectWorkspaceViewV1,
    inspect_direct_store_has_active_session_under_exclusive_lease_v1,
    inspect_direct_store_workspace_kind_under_exclusive_lease_v1,
    inspect_direct_store_workspace_kind_v1,
};
pub use maintenance::{ExclusiveMaintenanceLeaseV1, SharedMaintenanceLeaseV1};
pub use markers::{
    DirectMaintenanceMarkerKindV1, DirectMaintenanceMarkerV1, ObservedDirectMaintenanceMarkerV1,
    observe_direct_maintenance_marker_state_v1, observe_direct_maintenance_marker_v1,
};
pub use predecessor::writer_predecessor_manifests_v1;
pub use transaction::{
    DirectMutationFailureV1, DirectMutationRequestV1, DirectMutationResultV1, DirectOutcomeScopeV1,
    DirectRecordedOutcomeV1, DirectTransactionBoundaryV1, DirectTransactionV1,
};

pub const DIRECT_SCHEMA_GENERATION_V1: u32 = 18;
pub const DIRECT_STORE_DDL_V1: &str = include_str!("../../../assets/specifications/sqlite-v18.sql");
pub(crate) const LEGACY_DIRECT_SCHEMA_GENERATION_V1: u32 = 15;
#[cfg(any(test, feature = "test-support"))]
const LEGACY_DIRECT_STORE_DDL: &str = include_str!("../../../assets/specifications/sqlite-v15.sql");
#[cfg(any(test, feature = "test-support"))]
pub const LEGACY_EXECUTION_GROUP_STORE_GENERATION_V1: u32 = 16;
#[cfg(any(test, feature = "test-support"))]
pub const LEGACY_EXECUTION_GROUP_STORE_DDL_V1: &str =
    include_str!("../../../assets/specifications/sqlite-v16.sql");
#[cfg(any(test, feature = "test-support"))]
pub const LEGACY_XREFS_STORE_GENERATION_V1: u32 = 17;
#[cfg(any(test, feature = "test-support"))]
pub const LEGACY_XREFS_STORE_DDL_V1: &str =
    include_str!("../../../assets/specifications/sqlite-v17.sql");
pub(crate) const EXECUTION_GROUP_STORE_GENERATION_V1: u32 = DIRECT_SCHEMA_GENERATION_V1;
pub(crate) const EXECUTION_GROUP_STORE_DDL_V1: &str = DIRECT_STORE_DDL_V1;
pub(crate) const MAX_EXECUTION_GROUP_ATTEMPT_ROW_BYTES_V1: usize = 150_994_944;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct DirectStoreSchema {
    generation: u32,
    ddl: &'static str,
    max_payload_bytes: usize,
}

#[cfg(any(test, feature = "test-support"))]
const WORKFLOW_STORE_SCHEMA: DirectStoreSchema = DirectStoreSchema {
    generation: LEGACY_DIRECT_SCHEMA_GENERATION_V1,
    ddl: LEGACY_DIRECT_STORE_DDL,
    max_payload_bytes: 1_048_576,
};

const EXECUTION_GROUP_STORE_SCHEMA: DirectStoreSchema = DirectStoreSchema {
    generation: EXECUTION_GROUP_STORE_GENERATION_V1,
    ddl: EXECUTION_GROUP_STORE_DDL_V1,
    max_payload_bytes: MAX_EXECUTION_GROUP_ATTEMPT_ROW_BYTES_V1,
};
pub const LEGACY_RUNTIME_MARKERS_V1: [&str; 3] = [
    "reset.marker",
    "workspace-removal.marker",
    "development-v2.marker",
];
pub const LEGACY_PODWAY_MARKER_V1: &str = "mode-switch.json";

/// Errors at the direct persistence, process and filesystem boundary.
#[derive(Debug)]
pub enum DirectStoreErrorV1 {
    NotInitialized,
    Maintenance,
    Busy,
    ConnectionBusy,
    ReadAdmissionBusy,
    Legacy {
        generation: Option<u32>,
        marker: Option<&'static str>,
    },
    UnsupportedGeneration {
        generation: u32,
    },
    Unreadable,
    WriterMismatch {
        expected: Sha256Digest,
        actual: String,
    },
    SchemaMismatch,
    BindingMismatch,
    /// Distinct workspace kind conflict under ADR-0047. Explicitly excluded from
    /// [`Self::is_invalid_current_state`] so destructive recovery cannot wipe a
    /// workspace whose kind disagrees with the caller's resolved workspace kind.
    KindConflict {
        expected: WorkspaceKindV1,
        actual: WorkspaceKindV1,
    },
    ExpectedWorkspaceUuidMismatch {
        expected: WorkspaceId,
        actual: WorkspaceId,
    },
    IdempotencyKeyReused,
    MutationOutcomeUnknown,
    InvalidInput {
        reason: &'static str,
    },
    Domain(GraphMutationErrorV2),
    State(StoreErrorV1),
    Storage(io::Error),
    Sqlite(rusqlite::Error),
}

impl DirectStoreErrorV1 {
    /// Current-state admission failures; filesystem, contention and generation
    /// failures cannot supply destructive recovery authority.
    pub fn is_invalid_current_state(&self) -> bool {
        matches!(
            self,
            Self::WriterMismatch { .. }
                | Self::SchemaMismatch
                | Self::BindingMismatch
                | Self::Unreadable
        )
    }
}

impl fmt::Display for DirectStoreErrorV1 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Storage(error) => write!(formatter, "direct Store filesystem error: {error}"),
            Self::Sqlite(error) => write!(formatter, "direct Store SQLite error: {error}"),
            _ => write!(formatter, "direct Store boundary: {self:?}"),
        }
    }
}

impl std::error::Error for DirectStoreErrorV1 {}

impl From<io::Error> for DirectStoreErrorV1 {
    fn from(error: io::Error) -> Self {
        Self::Storage(error)
    }
}

impl From<StoreErrorV1> for DirectStoreErrorV1 {
    fn from(error: StoreErrorV1) -> Self {
        Self::State(error)
    }
}

impl From<GraphMutationErrorV2> for DirectStoreErrorV1 {
    fn from(error: GraphMutationErrorV2) -> Self {
        Self::Domain(error)
    }
}

impl From<rusqlite::Error> for DirectStoreErrorV1 {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
                Self::Busy
            }
            _ => Self::Sqlite(error),
        }
    }
}

pub type DirectStoreResultV1<T> = Result<T, DirectStoreErrorV1>;

fn require_execution_group_schema(binding: &crate::WorkspaceBindingV1) -> DirectStoreResultV1<()> {
    if binding.schema_version() != EXECUTION_GROUP_STORE_GENERATION_V1 {
        return Err(DirectStoreErrorV1::UnsupportedGeneration {
            generation: binding.schema_version(),
        });
    }
    Ok(())
}

/// Fixed worktree-local paths. The resolver supplies an absolute, lossless root.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectWorkspaceLayoutV1 {
    root: ValidatedWorkspaceRootV1,
    schema: DirectStoreSchema,
}

impl DirectWorkspaceLayoutV1 {
    pub fn new(root: ValidatedWorkspaceRootV1) -> DirectStoreResultV1<Self> {
        Self::with_schema(root, EXECUTION_GROUP_STORE_SCHEMA)
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn for_v15_fixture(root: ValidatedWorkspaceRootV1) -> DirectStoreResultV1<Self> {
        Self::with_schema(root, WORKFLOW_STORE_SCHEMA)
    }

    fn with_schema(
        root: ValidatedWorkspaceRootV1,
        schema: DirectStoreSchema,
    ) -> DirectStoreResultV1<Self> {
        if !root.to_path_buf().is_absolute()
            || root.unix_bytes().len() > 4096
            || root.unix_bytes().contains(&0)
        {
            return Err(DirectStoreErrorV1::InvalidInput {
                reason: "worktree root must be absolute",
            });
        }
        Ok(Self { root, schema })
    }

    pub fn root(&self) -> &ValidatedWorkspaceRootV1 {
        &self.root
    }
    pub fn podway_directory(&self) -> PathBuf {
        self.root.to_path_buf().join(".podway")
    }
    pub fn runtime_directory(&self) -> PathBuf {
        self.podway_directory().join("runtime")
    }
    pub fn database(&self) -> PathBuf {
        self.runtime_directory().join("state.sqlite3")
    }
    pub fn wal(&self) -> PathBuf {
        sidecar(&self.database(), "-wal")
    }
    pub fn shm(&self) -> PathBuf {
        sidecar(&self.database(), "-shm")
    }
    pub fn maintenance_lock(&self) -> PathBuf {
        self.runtime_directory().join("maintenance.lock")
    }
    pub fn intent_lock(&self) -> PathBuf {
        self.runtime_directory().join("maintenance-intent.lock")
    }
    pub fn intent_marker(&self) -> PathBuf {
        self.runtime_directory().join("maintenance-intent.json")
    }
    pub fn reset_marker(&self) -> PathBuf {
        self.runtime_directory().join("reset-all.marker")
    }
    pub fn removal_marker(&self) -> PathBuf {
        self.runtime_directory().join("removal.marker")
    }
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    name.into()
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn explain_read_query(
    snapshot: &DirectReadSnapshotV1<'_>,
    sql: &str,
) -> Result<Vec<crate::test_support::ReadQueryOpcode>, DirectStoreErrorV1> {
    let mut statement = snapshot.connection.prepare(&format!("EXPLAIN {sql}"))?;
    let mut rows = statement.raw_query();
    let mut opcodes = Vec::new();
    while let Some(row) = rows.next()? {
        opcodes.push(crate::test_support::ReadQueryOpcode {
            opcode: row.get(1)?,
            p1: row.get(2)?,
            p2: row.get(3)?,
            p3: row.get(4)?,
            p4: row.get(5)?,
        });
    }
    Ok(opcodes)
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn read_query_settings(
    snapshot: &DirectReadSnapshotV1<'_>,
    sql: &str,
) -> Result<(usize, bool, i32), DirectStoreErrorV1> {
    let count = snapshot.connection.prepare(sql)?.parameter_count();
    let query_only = snapshot
        .connection
        .query_row("PRAGMA query_only", [], |row| row.get(0))?;
    let length_limit = snapshot
        .connection
        .limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH)?;
    Ok((count, query_only, length_limit))
}
