//! DIRWS-003 Store generation 18 tests: discriminated workspace_state CHECK constraints,
//! directory and git_worktree bindings, distinct typed KindConflict excluded from
//! is_invalid_current_state(), non-creating read-only Store kind inspection (create = false),
//! frozen generation-17 fixture byte-identical no-SHM refusal, and kind-tagged / prior-schema
//! maintenance markers.

use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    time::{Duration, Instant},
};

use podway_core::{
    SessionId, Sha256Digest, UnixMillis, WorkspaceId, WorkspaceKindV1, canonicalize_json_v1,
};
use podway_store::{
    CanonicalExecutionJsonV1, IdempotencyKeyV1, ValidatedWorkspaceRootV1,
    direct_store::{
        DIRECT_SCHEMA_GENERATION_V1, DIRECT_STORE_DDL_V1, DirectMaintenanceMarkerKindV1,
        DirectMaintenanceMarkerV1, DirectMutationRequestV1, DirectOutcomeScopeV1,
        DirectStoreClassificationV1, DirectStoreErrorV1, DirectStoreKindInspectionV1,
        DirectStoreV1, DirectWorkspaceLayoutV1, ExclusiveMaintenanceLeaseV1,
        LEGACY_XREFS_STORE_DDL_V1, LEGACY_XREFS_STORE_GENERATION_V1,
        ObservedDirectMaintenanceMarkerV1, classify_direct_store_v1,
        inspect_direct_store_workspace_kind_v1, observe_direct_maintenance_marker_state_v1,
        observe_direct_maintenance_marker_v1, require_destructive_generation_v1,
        writer_predecessor_manifests_v1,
    },
    successor_store::{CandidateStoreError, NativeSuccessorStore, SuccessorReadStore},
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use tempfile::TempDir;

const GEN17_POPULATED_SQL: &str =
    include_str!("../../../tests/fixtures/storage/direct-v17/generation-17-populated.sql");
const GEN17_INTERRUPTED_MARKERS_JSON: &str =
    include_str!("../../../tests/fixtures/storage/direct-v17/interrupted-markers.json");

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

fn digest(ch: char) -> Sha256Digest {
    Sha256Digest::new(format!("sha256:{}", ch.to_string().repeat(64))).unwrap()
}

fn layout_for(root: &Path) -> DirectWorkspaceLayoutV1 {
    let canonical = root.canonicalize().unwrap();
    DirectWorkspaceLayoutV1::new(ValidatedWorkspaceRootV1::from_path(&canonical).unwrap()).unwrap()
}

fn git_store_for(root: &Path, manifest: Sha256Digest) -> DirectStoreV1 {
    DirectStoreV1::new(layout_for(root), manifest, digest('a'), digest('b'))
}

fn dir_store_for(root: &Path, manifest: Sha256Digest, dir_fp: Sha256Digest) -> DirectStoreV1 {
    DirectStoreV1::new_directory(layout_for(root), manifest, dir_fp)
}

fn init_request(key: &str) -> DirectMutationRequestV1 {
    DirectMutationRequestV1::new(
        IdempotencyKeyV1::new(key).unwrap(),
        digest('d'),
        "workspace.init",
        "00000000-0000-4000-8000-000000000002",
        DirectOutcomeScopeV1::Workspace,
    )
    .unwrap()
}

fn init_envelope(workspace: &WorkspaceId) -> CanonicalExecutionJsonV1 {
    let value = json!({
        "schema": "podway.output/v4",
        "request_id": "00000000-0000-4000-8000-000000000002",
        "command": "workspace.init",
        "generated_at": "2026-12-08T00:00:00.000Z",
        "workspace": {
            "uuid": workspace.as_str(),
            "root": "/fixture",
            "latest_workspace_sequence": 1,
        },
        "result": {
            "schema": "podway.workspace-init-result/v2",
            "initialized": true,
            "revision": 0,
        },
        "warnings": [],
    });
    CanonicalExecutionJsonV1::new(canonicalize_json_v1(&value).unwrap()).unwrap()
}

fn bootstrap_store(store: &DirectStoreV1, workspace: &WorkspaceId) {
    let lease = ExclusiveMaintenanceLeaseV1::acquire(store.layout(), deadline(), true).unwrap();
    store
        .bootstrap(
            &lease,
            workspace.clone(),
            "dirws003-gen",
            &init_request("dirws003-init-key"),
            deadline(),
            || UnixMillis::new(1_796_700_000_000),
            |_| Ok(init_envelope(workspace)),
        )
        .unwrap();
}

#[test]
fn dirws003_store_generation_18_ddl_enforces_discriminated_workspace_kind_check_constraints() {
    assert_eq!(DIRECT_SCHEMA_GENERATION_V1, 18);
    assert_eq!(LEGACY_XREFS_STORE_GENERATION_V1, 17);
    assert!(LEGACY_XREFS_STORE_DDL_V1.contains("PRAGMA user_version = 17;"));
    assert!(DIRECT_STORE_DDL_V1.contains("PRAGMA user_version = 18;"));
    assert!(writer_predecessor_manifests_v1().next().is_none());

    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(DIRECT_STORE_DDL_V1).unwrap();
    let uv: u32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(uv, 18);

    // Preserves successor_session_context_refs from generation 17.
    let ctx_table: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'successor_session_context_refs'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(ctx_table, 1);

    let fp_a = digest('a');
    let fp_b = digest('b');
    let fp_d = digest('d');
    let insert_sql = "INSERT INTO workspace_state (singleton, workspace_uuid, workspace_kind, git_common_fingerprint, git_worktree_fingerprint, directory_root_fingerprint, last_validated_root, next_workspace_sequence, created_at_ms, updated_at_ms) VALUES (1, ?1, ?2, ?3, ?4, ?5, 'podway.unix-path/v1:2f746d70', 0, 1, 1)";

    // Valid git_worktree row succeeds.
    conn.execute(
        insert_sql,
        params![
            "00000000-0000-4000-8000-000000000001",
            "git_worktree",
            Some(fp_a.as_str()),
            Some(fp_b.as_str()),
            Option::<&str>::None,
        ],
    )
    .unwrap();
    conn.execute("DELETE FROM workspace_state", []).unwrap();

    // Valid directory row succeeds.
    conn.execute(
        insert_sql,
        params![
            "00000000-0000-4000-8000-000000000002",
            "directory",
            Option::<&str>::None,
            Option::<&str>::None,
            Some(fp_d.as_str()),
        ],
    )
    .unwrap();
    conn.execute("DELETE FROM workspace_state", []).unwrap();

    // Every malformed / mixed discriminated combination fails SQLite CHECK constraint.
    let invalid_rows = [
        (
            "git_with_dir_fp",
            "git_worktree",
            Some(fp_a.as_str()),
            Some(fp_b.as_str()),
            Some(fp_d.as_str()),
        ),
        (
            "git_missing_common",
            "git_worktree",
            None,
            Some(fp_b.as_str()),
            None,
        ),
        (
            "git_missing_admin",
            "git_worktree",
            Some(fp_a.as_str()),
            None,
            None,
        ),
        ("git_all_null", "git_worktree", None, None, None),
        (
            "dir_with_both_git_fps",
            "directory",
            Some(fp_a.as_str()),
            Some(fp_b.as_str()),
            Some(fp_d.as_str()),
        ),
        (
            "dir_with_common_only",
            "directory",
            Some(fp_a.as_str()),
            None,
            Some(fp_d.as_str()),
        ),
        (
            "dir_with_admin_only",
            "directory",
            None,
            Some(fp_b.as_str()),
            Some(fp_d.as_str()),
        ),
        ("dir_missing_root_fp", "directory", None, None, None),
        (
            "unknown_kind",
            "remote_ssh",
            None,
            None,
            Some(fp_d.as_str()),
        ),
    ];
    for (label, kind, common, admin, dir_root) in invalid_rows {
        let result = conn.execute(
            insert_sql,
            params![
                "00000000-0000-4000-8000-000000000003",
                kind,
                common,
                admin,
                dir_root,
            ],
        );
        assert!(
            result.is_err(),
            "workspace_state CHECK must reject invalid case: {label}"
        );
    }
}

#[test]
fn dirws003_directory_and_git_store_bootstrap_read_and_binding_mismatch() {
    let dir_root = TempDir::new().unwrap();
    let dir_fp = digest('e');
    let dir_ws = WorkspaceId::new("00000000-0000-4000-8000-000000000101").unwrap();
    let dir_store = dir_store_for(dir_root.path(), digest('c'), dir_fp.clone());
    bootstrap_store(&dir_store, &dir_ws);

    let binding = dir_store
        .read(deadline(), |snapshot| Ok(snapshot.binding().clone()))
        .unwrap();
    assert_eq!(binding.workspace_kind(), WorkspaceKindV1::Directory);
    assert_eq!(binding.workspace_uuid(), &dir_ws);
    assert_eq!(binding.directory_root_identity(), Some(&dir_fp));
    assert_eq!(binding.git_identity(), None);
    assert_eq!(binding.schema_version(), 18);

    let wrong_fp_store = dir_store_for(dir_root.path(), digest('c'), digest('f'));
    let mismatch = wrong_fp_store
        .read::<()>(deadline(), |_| panic!("mismatched directory fp must fail"))
        .unwrap_err();
    assert!(matches!(mismatch, DirectStoreErrorV1::BindingMismatch));
    assert!(mismatch.is_invalid_current_state());

    let git_root = TempDir::new().unwrap();
    let git_ws = WorkspaceId::new("00000000-0000-4000-8000-000000000102").unwrap();
    let git_store = git_store_for(git_root.path(), digest('c'));
    bootstrap_store(&git_store, &git_ws);
    let git_binding = git_store
        .read(deadline(), |snapshot| Ok(snapshot.binding().clone()))
        .unwrap();
    assert_eq!(git_binding.workspace_kind(), WorkspaceKindV1::GitWorktree);
    assert_eq!(git_binding.workspace_uuid(), &git_ws);
    assert_eq!(git_binding.directory_root_identity(), None);
    assert_eq!(
        git_binding.git_identity().unwrap().common_dir_identity(),
        &digest('a')
    );
    assert_eq!(
        git_binding
            .git_identity()
            .unwrap()
            .worktree_admin_identity(),
        &digest('b')
    );
}

#[test]
fn dirws003_kind_conflict_is_distinct_excluded_from_invalid_current_state_and_precedes_writer_and_binding()
 {
    // 1. Directory Store opened by Git worktree Store with a DIFFERENT writer manifest digest.
    let dir_root = TempDir::new().unwrap();
    let dir_ws = WorkspaceId::new("00000000-0000-4000-8000-000000000201").unwrap();
    let dir_store = dir_store_for(dir_root.path(), digest('1'), digest('e'));
    bootstrap_store(&dir_store, &dir_ws);

    let git_opener = git_store_for(dir_root.path(), digest('2'));
    let read_err = git_opener
        .read::<()>(deadline(), |_| panic!("kind conflict must fail"))
        .unwrap_err();
    assert!(matches!(
        read_err,
        DirectStoreErrorV1::KindConflict {
            expected: WorkspaceKindV1::GitWorktree,
            actual: WorkspaceKindV1::Directory,
        }
    ));
    assert!(
        !read_err.is_invalid_current_state(),
        "KindConflict must NEVER be classified as invalid current state"
    );

    let lease =
        ExclusiveMaintenanceLeaseV1::acquire(git_opener.layout(), deadline(), false).unwrap();
    let lease_read_err = git_opener
        .read_under_exclusive_lease::<()>(&lease, deadline(), |_| {
            panic!("kind conflict under exclusive lease must fail before writer digest")
        })
        .unwrap_err();
    assert!(matches!(
        lease_read_err,
        DirectStoreErrorV1::KindConflict {
            expected: WorkspaceKindV1::GitWorktree,
            actual: WorkspaceKindV1::Directory,
        }
    ));
    assert!(!lease_read_err.is_invalid_current_state());
    drop(lease);

    // 2. Git worktree Store opened by Directory Store with a DIFFERENT writer manifest digest.
    let git_root = TempDir::new().unwrap();
    let git_ws = WorkspaceId::new("00000000-0000-4000-8000-000000000202").unwrap();
    let git_store = git_store_for(git_root.path(), digest('1'));
    bootstrap_store(&git_store, &git_ws);

    let dir_opener = dir_store_for(git_root.path(), digest('2'), digest('e'));
    let reverse_err = dir_opener
        .read::<()>(deadline(), |_| panic!("reverse kind conflict must fail"))
        .unwrap_err();
    assert!(matches!(
        reverse_err,
        DirectStoreErrorV1::KindConflict {
            expected: WorkspaceKindV1::Directory,
            actual: WorkspaceKindV1::GitWorktree,
        }
    ));
    assert!(!reverse_err.is_invalid_current_state());

    // 3. Genuine invalid-current-state variants retain is_invalid_current_state() == true.
    assert!(
        DirectStoreErrorV1::WriterMismatch {
            expected: digest('1'),
            actual: digest('2').as_str().to_owned(),
        }
        .is_invalid_current_state()
    );
    assert!(DirectStoreErrorV1::SchemaMismatch.is_invalid_current_state());
    assert!(DirectStoreErrorV1::BindingMismatch.is_invalid_current_state());
    assert!(DirectStoreErrorV1::Unreadable.is_invalid_current_state());
}

#[test]
fn dirws003_non_creating_store_kind_inspection_creates_zero_bytes_and_runs_before_writer_and_binding()
 {
    // Case A: Absent .podway/ creates zero files or directories.
    let empty_root = TempDir::new().unwrap();
    let empty_layout = layout_for(empty_root.path());
    assert_eq!(
        inspect_direct_store_workspace_kind_v1(&empty_layout, deadline()).unwrap(),
        DirectStoreKindInspectionV1::Absent
    );
    assert!(!empty_layout.podway_directory().exists());

    // Case B: Populated directory Store with foreign writer digest, tested with:
    //   1. main + WAL + SHM present
    //   2. main-only (no WAL, no SHM, no lockfiles)
    //   3. main + uncheckpointed WAL (no SHM, no lockfiles)
    let source = TempDir::new().unwrap();
    let ws = WorkspaceId::new("00000000-0000-4000-8000-000000000301").unwrap();
    let store = dir_store_for(source.path(), digest('9'), digest('e'));
    bootstrap_store(&store, &ws);
    assert_eq!(
        inspect_direct_store_workspace_kind_v1(store.layout(), deadline()).unwrap(),
        DirectStoreKindInspectionV1::Kind(WorkspaceKindV1::Directory)
    );

    // Main-only (no WAL, no SHM, no lockfiles).
    let main_only = TempDir::new().unwrap();
    let main_only_layout = layout_for(main_only.path());
    fs::create_dir_all(main_only_layout.runtime_directory()).unwrap();
    fs::copy(store.layout().database(), main_only_layout.database()).unwrap();
    let before_bytes = fs::read(main_only_layout.database()).unwrap();
    let before_ino = fs::metadata(main_only_layout.database()).unwrap().ino();
    assert_eq!(
        inspect_direct_store_workspace_kind_v1(&main_only_layout, deadline()).unwrap(),
        DirectStoreKindInspectionV1::Kind(WorkspaceKindV1::Directory)
    );
    assert_eq!(fs::read(main_only_layout.database()).unwrap(), before_bytes);
    assert_eq!(
        fs::metadata(main_only_layout.database()).unwrap().ino(),
        before_ino
    );
    assert!(!main_only_layout.wal().exists());
    assert!(!main_only_layout.shm().exists());
    assert!(!main_only_layout.maintenance_lock().exists());
    assert!(!main_only_layout.intent_lock().exists());

    // Main + uncheckpointed WAL (no SHM, no lockfiles).
    let wal_staging = TempDir::new().unwrap();
    let staged_db = wal_staging.path().join("state.sqlite3");
    let conn = Connection::open(&staged_db).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    conn.execute_batch(DIRECT_STORE_DDL_V1).unwrap();
    conn.execute(
        "INSERT INTO workspace_state (singleton, workspace_uuid, workspace_kind, git_common_fingerprint, git_worktree_fingerprint, directory_root_fingerprint, last_validated_root, next_workspace_sequence, created_at_ms, updated_at_ms) VALUES (1, ?1, 'directory', NULL, NULL, ?2, 'podway.unix-path/v1:2f746d70', 0, 1, 1)",
        params![ws.as_str(), digest('e').as_str()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO writer_contract VALUES (1, ?1, 'foreign-writer', 1)",
        params![digest('7').as_str()],
    )
    .unwrap();

    let wal_only = TempDir::new().unwrap();
    let wal_only_layout = layout_for(wal_only.path());
    fs::create_dir_all(wal_only_layout.runtime_directory()).unwrap();
    fs::copy(&staged_db, wal_only_layout.database()).unwrap();
    fs::copy(
        wal_staging.path().join("state.sqlite3-wal"),
        wal_only_layout.wal(),
    )
    .unwrap();
    drop(conn);

    let db_before = fs::read(wal_only_layout.database()).unwrap();
    let wal_before = fs::read(wal_only_layout.wal()).unwrap();
    assert_eq!(
        inspect_direct_store_workspace_kind_v1(&wal_only_layout, deadline()).unwrap(),
        DirectStoreKindInspectionV1::Kind(WorkspaceKindV1::Directory)
    );
    assert_eq!(fs::read(wal_only_layout.database()).unwrap(), db_before);
    assert_eq!(fs::read(wal_only_layout.wal()).unwrap(), wal_before);
    assert!(!wal_only_layout.shm().exists());
    assert!(!wal_only_layout.maintenance_lock().exists());
    assert!(!wal_only_layout.intent_lock().exists());
}

#[test]
fn dirws003_frozen_generation_17_fixture_refused_byte_identically_without_shm() {
    for checkpointed in [true, false] {
        let root = TempDir::new().unwrap();
        let staging = TempDir::new().unwrap();
        let git_store = git_store_for(root.path(), digest('c'));
        let dir_store = dir_store_for(root.path(), digest('c'), digest('e'));

        let staged_db = staging.path().join("state.sqlite3");
        let conn = Connection::open(&staged_db).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
        if !checkpointed {
            conn.execute_batch(
                "CREATE TABLE _seed(x INT); DROP TABLE _seed; PRAGMA wal_checkpoint(TRUNCATE);",
            )
            .unwrap();
        }
        conn.execute_batch(GEN17_POPULATED_SQL).unwrap();
        let uv: u32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(uv, 17);
        let ctx_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM successor_session_context_refs",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(ctx_rows, 3);
        let outcome_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM mutation_outcomes", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(outcome_rows, 25);
        if checkpointed {
            let ckpt: (i64, i64, i64) = conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .unwrap();
            assert_eq!(ckpt, (0, 0, 0));
        }

        fs::create_dir_all(git_store.layout().runtime_directory()).unwrap();
        let mut tracked = vec![git_store.layout().database()];
        fs::copy(&staged_db, git_store.layout().database()).unwrap();
        let staged_wal = staging.path().join("state.sqlite3-wal");
        if staged_wal.exists() {
            fs::copy(&staged_wal, git_store.layout().wal()).unwrap();
            tracked.push(git_store.layout().wal());
        }
        drop(conn);

        if !checkpointed {
            let main_header = fs::read(git_store.layout().database()).unwrap();
            assert_eq!(
                u32::from_be_bytes(main_header[60..64].try_into().unwrap()),
                0,
                "WAL-only witness must keep user_version=0 in the main header"
            );
        }

        let before: Vec<_> = tracked
            .iter()
            .map(|p| (fs::read(p).unwrap(), fs::metadata(p).unwrap().ino()))
            .collect();

        assert_eq!(
            classify_direct_store_v1(git_store.layout()).unwrap(),
            DirectStoreClassificationV1::Legacy {
                generation: Some(17),
                marker: None,
            },
            "checkpointed={checkpointed}"
        );
        assert_eq!(
            inspect_direct_store_workspace_kind_v1(git_store.layout(), deadline()).unwrap(),
            DirectStoreKindInspectionV1::Legacy {
                generation: Some(17),
                marker: None,
            }
        );
        require_destructive_generation_v1(git_store.layout()).unwrap();

        for store in [&git_store, &dir_store] {
            assert!(matches!(
                store.read::<()>(deadline(), |_| panic!("gen-17 read must not open")),
                Err(DirectStoreErrorV1::Legacy {
                    generation: Some(17),
                    marker: None,
                })
            ));
        }

        for (path, (bytes, ino)) in tracked.iter().zip(before) {
            assert_eq!(fs::read(path).unwrap(), bytes);
            assert_eq!(fs::metadata(path).unwrap().ino(), ino);
        }
        assert!(!git_store.layout().shm().exists());
        assert!(!git_store.layout().maintenance_lock().exists());
        assert!(!git_store.layout().intent_lock().exists());
    }

    // Also verify every generation 1..=17 is classified Legacy and generation 19 is Newer.
    for generation in 1_u32..=19 {
        if generation == 18 {
            continue;
        }
        let root = TempDir::new().unwrap();
        let layout = layout_for(root.path());
        fs::create_dir_all(layout.runtime_directory()).unwrap();
        let conn = Connection::open(layout.database()).unwrap();
        conn.execute_batch(&format!(
            "PRAGMA journal_mode=WAL; CREATE TABLE t(x INT); PRAGMA user_version = {generation}; PRAGMA wal_checkpoint(TRUNCATE);"
        ))
        .unwrap();
        drop(conn);
        let _ = fs::remove_file(layout.shm());

        let expected = if generation < 18 {
            DirectStoreClassificationV1::Legacy {
                generation: Some(generation),
                marker: None,
            }
        } else {
            DirectStoreClassificationV1::Newer { generation }
        };
        assert_eq!(classify_direct_store_v1(&layout).unwrap(), expected);
        assert!(!layout.shm().exists());
    }
}

#[test]
fn dirws003_kind_tagged_markers_and_frozen_prior_schema_markers_refused_before_lease() {
    // 1. Validate kind-tagged markers (both git_worktree and directory) and reject malformed mixes.
    for kind in [
        DirectMaintenanceMarkerKindV1::Intent,
        DirectMaintenanceMarkerKindV1::Reset,
        DirectMaintenanceMarkerKindV1::Removal,
    ] {
        let command = match kind {
            DirectMaintenanceMarkerKindV1::Intent => "workspace.init",
            DirectMaintenanceMarkerKindV1::Reset => "workspace.reset_all",
            DirectMaintenanceMarkerKindV1::Removal => "workspace.remove",
        };
        for (workspace_kind, root_identity) in [
            (
                WorkspaceKindV1::GitWorktree,
                json!({
                    "workspace_kind": "git_worktree",
                    "root_path_bytes_base64url": "L3RtcC9naXQ",
                    "common_dir_identity": digest('a').as_str(),
                    "worktree_admin_identity": digest('b').as_str(),
                }),
            ),
            (
                WorkspaceKindV1::Directory,
                json!({
                    "workspace_kind": "directory",
                    "root_path_bytes_base64url": "L3RtcC9kaXI",
                    "directory_root_identity": digest('e').as_str(),
                }),
            ),
        ] {
            let mut doc = json!({
                "schema": kind.schema(),
                "command": command,
                "operation_id": "00000000-0000-4000-8000-000000000003",
                "response_request_id": "00000000-0000-4000-8000-000000000002",
                "workspace_uuid": null,
                "idempotency_key": "dirws003-marker-key",
                "request_digest": digest('d').as_str(),
                "contract_manifest_digest": digest('c').as_str(),
                "created_at": "2026-12-08T00:00:00.000Z",
                "root_identity": root_identity,
            });
            if kind != DirectMaintenanceMarkerKindV1::Intent {
                doc["request"] = json!({"workspace_uuid": null, "force": false});
                doc["phase"] = json!("prepared");
            }
            let marker = DirectMaintenanceMarkerV1::new(
                kind,
                CanonicalExecutionJsonV1::new(canonicalize_json_v1(&doc).unwrap()).unwrap(),
            )
            .unwrap();
            assert_eq!(marker.workspace_kind(), workspace_kind);

            // Reject mixed fields.
            let mut mixed = doc.clone();
            if workspace_kind == WorkspaceKindV1::Directory {
                mixed["root_identity"]["common_dir_identity"] = json!(digest('a').as_str());
            } else {
                mixed["root_identity"]["directory_root_identity"] = json!(digest('e').as_str());
            }
            assert!(
                DirectMaintenanceMarkerV1::new(
                    kind,
                    CanonicalExecutionJsonV1::new(canonicalize_json_v1(&mixed).unwrap()).unwrap(),
                )
                .is_err()
            );
        }
    }

    // 2. Frozen generation-17 interrupted prior-schema markers are refused before lease acquisition
    //    with zero lockfiles or SHM created.
    let fixture: Value = serde_json::from_str(GEN17_INTERRUPTED_MARKERS_JSON).unwrap();
    assert_eq!(fixture["store_schema_version"], 17);
    let markers = fixture["markers"].as_object().unwrap();

    for (filename, expected_kind, expected_schema) in [
        (
            "maintenance-intent.json",
            DirectMaintenanceMarkerKindV1::Intent,
            "podway.workspace-maintenance-intent-marker/v1",
        ),
        (
            "reset-all.marker",
            DirectMaintenanceMarkerKindV1::Reset,
            "podway.workspace-reset-marker/v1",
        ),
        (
            "removal.marker",
            DirectMaintenanceMarkerKindV1::Removal,
            "podway.workspace-removal-marker/v2",
        ),
    ] {
        let root = TempDir::new().unwrap();
        let layout = layout_for(root.path());
        fs::create_dir_all(layout.runtime_directory()).unwrap();
        let marker_path = layout.runtime_directory().join(filename);
        let canonical = canonicalize_json_v1(&markers[filename]).unwrap();
        fs::write(&marker_path, canonical.as_bytes()).unwrap();
        let before_ino = fs::metadata(&marker_path).unwrap().ino();

        assert_eq!(
            classify_direct_store_v1(&layout).unwrap(),
            DirectStoreClassificationV1::Maintenance
        );
        assert_eq!(
            observe_direct_maintenance_marker_state_v1(&layout).unwrap(),
            Some(ObservedDirectMaintenanceMarkerV1::PriorSchema {
                kind: expected_kind,
                schema: expected_schema,
            })
        );
        assert!(matches!(
            observe_direct_maintenance_marker_v1(&layout),
            Err(DirectStoreErrorV1::Maintenance)
        ));
        for create in [false, true] {
            assert!(matches!(
                ExclusiveMaintenanceLeaseV1::acquire(&layout, deadline(), create),
                Err(DirectStoreErrorV1::Maintenance)
            ));
        }

        // Zero lockfiles or SHM created; marker file untouched.
        assert!(!layout.maintenance_lock().exists());
        assert!(!layout.intent_lock().exists());
        assert!(!layout.shm().exists());
        assert_eq!(fs::read(&marker_path).unwrap(), canonical.as_bytes());
        assert_eq!(fs::metadata(&marker_path).unwrap().ino(), before_ino);
    }

    // 3. Oversized marker exceeding 1_048_576 bytes fails closed as Unreadable.
    // Using a padded prior-schema `v1` payload makes the 1 MiB cap uniquely falsifiable:
    // without `bytes.len() > 1_048_576` in `read_marker_text`, serde_json accepts the
    // trailing whitespace and classifies it as `PriorSchema` instead of `Unreadable`.
    {
        let root = TempDir::new().unwrap();
        let layout = layout_for(root.path());
        fs::create_dir_all(layout.runtime_directory()).unwrap();
        let prefix = br#"{"schema":"podway.workspace-maintenance-intent-marker/v1"}"#;

        let mut at_limit = prefix.to_vec();
        at_limit.resize(1_048_576, b' ');
        fs::write(layout.intent_marker(), &at_limit).unwrap();
        assert_eq!(
            observe_direct_maintenance_marker_state_v1(&layout).unwrap(),
            Some(ObservedDirectMaintenanceMarkerV1::PriorSchema {
                kind: DirectMaintenanceMarkerKindV1::Intent,
                schema: "podway.workspace-maintenance-intent-marker/v1",
            })
        );

        let mut oversized = prefix.to_vec();
        oversized.resize(1_048_577, b' ');
        fs::write(layout.intent_marker(), &oversized).unwrap();
        assert!(matches!(
            observe_direct_maintenance_marker_state_v1(&layout),
            Err(DirectStoreErrorV1::Unreadable)
        ));
    }
}

#[test]
fn dirws003_native_successor_store_directory_expected_workspace_mismatch_returns_error_without_panicking()
 {
    let dir_root = TempDir::new().unwrap();
    let manifest = digest('c');
    let dir_fp = digest('f');
    let store = dir_store_for(dir_root.path(), manifest, dir_fp);
    let actual_workspace = WorkspaceId::new("00000000-0000-4000-8000-000000000010").unwrap();
    let other_workspace = WorkspaceId::new("00000000-0000-4000-8000-000000000020").unwrap();
    let session = SessionId::new("00000000-0000-4000-8000-000000000099").unwrap();
    bootstrap_store(&store, &actual_workspace);

    let mut reader = NativeSuccessorStore::new(&store, deadline(), |_| Ok(()));
    let err = reader
        .current_snapshot(&other_workspace, &session, |_| unreachable!())
        .unwrap_err();
    assert!(matches!(
        err,
        CandidateStoreError::Direct(DirectStoreErrorV1::ExpectedWorkspaceUuidMismatch {
            ref expected,
            ref actual,
        }) if expected == &other_workspace && actual == &actual_workspace
    ));
}

#[test]
fn dirws003_non_creating_store_kind_inspection_respects_markers_and_short_main_db_without_mutating_wal()
 {
    let dir_root = TempDir::new().unwrap();
    let dir_store = dir_store_for(dir_root.path(), digest('c'), digest('f'));
    let ws = WorkspaceId::new("00000000-0000-4000-8000-000000000011").unwrap();
    bootstrap_store(&dir_store, &ws);

    // 1. Any active maintenance marker short-circuits before opening SQLite.
    let intent_doc = json!({
        "schema": "podway.workspace-maintenance-intent-marker/v2",
        "command": "workspace.init",
        "operation_id": "00000000-0000-4000-8000-000000000003",
        "response_request_id": "00000000-0000-4000-8000-000000000002",
        "workspace_uuid": null,
        "idempotency_key": "dirws003-marker-key",
        "request_digest": digest('d').as_str(),
        "contract_manifest_digest": digest('c').as_str(),
        "created_at": "2026-12-08T00:00:00.000Z",
        "root_identity": {
            "workspace_kind": "directory",
            "root_path_bytes_base64url": "L3RtcC9kaXI",
            "directory_root_identity": digest('f').as_str(),
        },
    });
    fs::write(
        dir_store.layout().intent_marker(),
        canonicalize_json_v1(&intent_doc).unwrap().as_bytes(),
    )
    .unwrap();
    assert_eq!(
        inspect_direct_store_workspace_kind_v1(dir_store.layout(), deadline()).unwrap(),
        DirectStoreKindInspectionV1::Maintenance
    );
    fs::remove_file(dir_store.layout().intent_marker()).unwrap();

    // 2. Truncated (< 100 byte) main DB with committed gen-18 WAL fails closed without deleting WAL.
    let wal_staging = TempDir::new().unwrap();
    let staged_db = wal_staging.path().join("state.sqlite3");
    let conn = Connection::open(&staged_db).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    conn.execute_batch(
        "CREATE TABLE _seed(x INT); DROP TABLE _seed; PRAGMA wal_checkpoint(TRUNCATE);",
    )
    .unwrap();
    conn.execute_batch(DIRECT_STORE_DDL_V1).unwrap();
    let wal_root = TempDir::new().unwrap();
    let wal_layout = layout_for(wal_root.path());
    fs::create_dir_all(wal_layout.runtime_directory()).unwrap();
    fs::write(wal_layout.database(), b"").unwrap();
    fs::copy(
        wal_staging.path().join("state.sqlite3-wal"),
        wal_layout.wal(),
    )
    .unwrap();
    drop(conn);
    let wal_before = fs::read(wal_layout.wal()).unwrap();
    assert!(matches!(
        inspect_direct_store_workspace_kind_v1(&wal_layout, deadline()),
        Err(DirectStoreErrorV1::SchemaMismatch)
    ));
    assert_eq!(fs::read(wal_layout.wal()).unwrap(), wal_before);
    assert!(!wal_layout.shm().exists());
    assert!(!wal_layout.maintenance_lock().exists());
}

#[test]
fn dirws004_kind_inspection_acquires_lease_before_connection_gate_and_rejects_exclusive_holder() {
    use std::sync::{Arc, Barrier};
    use std::thread;

    let dir_root = TempDir::new().unwrap();
    let store = dir_store_for(dir_root.path(), digest('c'), digest('f'));
    let workspace = WorkspaceId::new("00000000-0000-4000-8000-000000000010").unwrap();
    bootstrap_store(&store, &workspace);

    // Ensure WAL + SHM + lockfiles are present (active Store path using SharedMaintenanceLeaseV1).
    store.read(deadline(), |_| Ok(())).unwrap();
    assert!(store.layout().maintenance_lock().exists());
    assert!(store.layout().intent_lock().exists());

    // 1. While an exclusive maintenance lease is held, `inspect_direct_store_workspace_kind_v1`
    // rejects before opening SQLite and returns Maintenance once the deadline expires.
    let lease = ExclusiveMaintenanceLeaseV1::acquire(store.layout(), deadline(), false).unwrap();
    let short_deadline = Instant::now() + Duration::from_millis(25);
    assert!(matches!(
        inspect_direct_store_workspace_kind_v1(store.layout(), short_deadline),
        Err(DirectStoreErrorV1::Maintenance)
    ));

    // 2. Lock-order proof (`lease -> connection_gate`):
    // Thread A holds ExclusiveMaintenanceLeaseV1 and calls `read_under_exclusive_lease` (which
    // acquires `connection_gate`), while Thread B concurrently calls
    // `inspect_direct_store_workspace_kind_v1`. If kind inspection acquired `connection_gate`
    // before acquiring the maintenance lease, this would deadlock.
    let entered = Arc::new(Barrier::new(2));
    let entered_b = Arc::clone(&entered);
    let layout_b = store.layout().clone();
    let inspector = thread::spawn(move || {
        entered_b.wait();
        inspect_direct_store_workspace_kind_v1(&layout_b, Instant::now() + Duration::from_secs(5))
    });

    entered.wait();
    // Give Thread B time to enter lease acquisition, then acquire connection_gate under our lease.
    thread::sleep(Duration::from_millis(15));
    let observed_uuid = store
        .read_under_exclusive_lease(&lease, deadline(), |snapshot| {
            Ok(snapshot.binding().workspace_uuid().clone())
        })
        .unwrap();
    assert_eq!(observed_uuid, workspace);
    drop(lease);

    assert_eq!(
        inspector.join().unwrap().unwrap(),
        DirectStoreKindInspectionV1::Kind(WorkspaceKindV1::Directory)
    );

    // 3. Cold Store path (no SHM, lockfiles present): exclusive lease holder still blocks
    // kind inspection cleanly without creating SHM.
    if store.layout().shm().exists() {
        fs::remove_file(store.layout().shm()).unwrap();
    }
    let cold_lease =
        ExclusiveMaintenanceLeaseV1::acquire(store.layout(), deadline(), false).unwrap();
    assert!(matches!(
        inspect_direct_store_workspace_kind_v1(
            store.layout(),
            Instant::now() + Duration::from_millis(25)
        ),
        Err(DirectStoreErrorV1::Maintenance)
    ));
    assert!(!store.layout().shm().exists());
    drop(cold_lease);
    assert_eq!(
        inspect_direct_store_workspace_kind_v1(store.layout(), deadline()).unwrap(),
        DirectStoreKindInspectionV1::Kind(WorkspaceKindV1::Directory)
    );
    assert!(!store.layout().shm().exists());
}

#[test]
fn dirws004_migrate_declared_writer_checks_workspace_kind_before_writer_digest() {
    // R3-N1: `sqlite-model.md` requires workspace_kind refusal before writer-digest checks
    // on every Store admission path, including `migrate_declared_writer`.
    let dir_root = TempDir::new().unwrap();
    let dir_store = dir_store_for(dir_root.path(), digest('c'), digest('f'));
    let workspace = WorkspaceId::new("00000000-0000-4000-8000-000000000010").unwrap();
    bootstrap_store(&dir_store, &workspace);

    let git_different_writer = git_store_for(dir_root.path(), digest('e'));
    let err = git_different_writer
        .migrate_declared_writer(deadline(), || UnixMillis::new(1_700_000_000_100))
        .unwrap_err();
    assert!(matches!(
        err,
        DirectStoreErrorV1::KindConflict {
            expected: WorkspaceKindV1::GitWorktree,
            actual: WorkspaceKindV1::Directory,
        }
    ));

    // And the symmetric direction: Directory writer with a different manifest against a Git Store.
    let git_root = TempDir::new().unwrap();
    let git_store = git_store_for(git_root.path(), digest('c'));
    bootstrap_store(&git_store, &workspace);
    let dir_different_writer = dir_store_for(git_root.path(), digest('e'), digest('f'));
    let err = dir_different_writer
        .migrate_declared_writer(deadline(), || UnixMillis::new(1_700_000_000_100))
        .unwrap_err();
    assert!(matches!(
        err,
        DirectStoreErrorV1::KindConflict {
            expected: WorkspaceKindV1::Directory,
            actual: WorkspaceKindV1::GitWorktree,
        }
    ));
}
