//! XREFS-003 Store generation 17 tests: frozen gen-16 refusal, gen-18 newer refusal,
//! empty predecessor registry, and immutable session correlation ref persistence.

use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    time::{Duration, Instant},
};

use podway_core::{
    ActionDefinitionV2, ActionOutcomeV2, AttemptId, ContextRefListV1, GraphNodeId, ItemCommonV2,
    ItemId, ItemSpecV2, NodeDefinitionId, ReasonV2, Revision, SessionId, Sha256Digest,
    TerminalDispositionV2, UnixMillis, WorkspaceId, canonicalize_json_v1,
    execution_groups::{
        DefinitionHeaderV3, ExecutionSessionV3, GroupBoundaryV1, NodeDefinitionV3, PlacementKindV3,
        PlacementV3, ProcedureDefinitionV3, TopologyV3,
    },
};
use podway_store::{
    CanonicalExecutionJsonV1, IdempotencyKeyV1, ValidatedWorkspaceRootV1,
    direct_store::{
        DIRECT_SCHEMA_GENERATION_V1, DirectMutationRequestV1, DirectOutcomeScopeV1,
        DirectStoreClassificationV1, DirectStoreErrorV1, DirectStoreV1, DirectWorkspaceLayoutV1,
        ExclusiveMaintenanceLeaseV1, LEGACY_EXECUTION_GROUP_STORE_DDL_V1,
        LEGACY_EXECUTION_GROUP_STORE_GENERATION_V1, classify_direct_store_v1,
        require_destructive_generation_v1, writer_predecessor_manifests_v1,
    },
    successor_store::{
        CandidateDefinition, CandidateSources, CandidateStoreError, load_session_context_refs_v1,
    },
};
use rusqlite::{Connection, params};
use serde_json::json;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const GEN16_POPULATED_SQL: &str =
    include_str!("../../../tests/fixtures/storage/direct-v16/generation-16-populated.sql");

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

fn sha256_str(bytes: &[u8]) -> Sha256Digest {
    Sha256Digest::new(format!("sha256:{:x}", Sha256::digest(bytes))).unwrap()
}

fn digest_byte(byte: &str) -> Sha256Digest {
    Sha256Digest::new(format!("sha256:{}", byte.repeat(64))).unwrap()
}

fn temp_root() -> TempDir {
    tempfile::Builder::new()
        .prefix("podway-xrefs003-")
        .tempdir_in(fs::canonicalize("/tmp").unwrap())
        .unwrap()
}

fn store_for(root: &Path) -> DirectStoreV1 {
    let layout =
        DirectWorkspaceLayoutV1::new(ValidatedWorkspaceRootV1::from_path(root).unwrap()).unwrap();
    DirectStoreV1::new(layout, digest_byte("a"), digest_byte("b"), digest_byte("c"))
}

fn mutation_request(
    key: &str,
    command: &str,
    scope: DirectOutcomeScopeV1,
) -> DirectMutationRequestV1 {
    DirectMutationRequestV1::new(
        IdempotencyKeyV1::new(key).unwrap(),
        sha256_str(format!("{key}:{command}").as_bytes()),
        command,
        "00000000-0000-4000-8000-000000000099",
        scope,
    )
    .unwrap()
}

fn ok_response(command: &str, workspace: &WorkspaceId, sequence: u64) -> CanonicalExecutionJsonV1 {
    let canonical = canonicalize_json_v1(&json!({
        "schema": "podway.output/v4",
        "request_id": "00000000-0000-4000-8000-000000000099",
        "command": command,
        "generated_at": "2026-12-07T00:00:00.000Z",
        "workspace": {
            "uuid": workspace.as_str(),
            "root": "/fixture",
            "latest_workspace_sequence": sequence,
        },
        "result": {
            "schema": "podway.workspace-init-result/v2",
            "initialized": true,
            "revision": 0,
        },
        "warnings": [],
    }))
    .unwrap();
    CanonicalExecutionJsonV1::new(canonical).unwrap()
}

fn bootstrap_v17(root: &Path, workspace: &WorkspaceId) -> DirectStoreV1 {
    let direct = store_for(root);
    let lease = ExclusiveMaintenanceLeaseV1::acquire(direct.layout(), deadline(), true).unwrap();
    direct
        .bootstrap(
            &lease,
            workspace.clone(),
            "xrefs-003-fixture",
            &mutation_request("init", "workspace.init", DirectOutcomeScopeV1::Workspace),
            deadline(),
            || UnixMillis::new(100),
            |_| Ok(ok_response("workspace.init", workspace, 1)),
        )
        .unwrap();
    direct
}

fn minimal_base() -> (ProcedureDefinitionV3, Sha256Digest, CandidateSources) {
    let plan_item = ItemId::new("plan-note").unwrap();
    let result_item = ItemId::new("result-note").unwrap();
    let anchor_id = GraphNodeId::new("anchor").unwrap();
    let finish_id = GraphNodeId::new("finish").unwrap();
    let anchor_def_id = NodeDefinitionId::new("anchor-def").unwrap();
    let finish_def_id = NodeDefinitionId::new("finish-def").unwrap();

    let anchor_def = NodeDefinitionV3::Action(
        ActionDefinitionV2::new(
            anchor_def_id.clone(),
            "Anchor",
            "Plan the work",
            None,
            vec!["Record the plan.".into()],
            vec![ItemSpecV2::confirm(
                ItemCommonV2::new(plan_item.clone(), "Plan ready", None, true).unwrap(),
            )],
        )
        .unwrap(),
    );
    let finish_def = NodeDefinitionV3::Action(
        ActionDefinitionV2::new(
            finish_def_id.clone(),
            "Finish",
            "Finish the work",
            None,
            vec!["Complete the work.".into()],
            vec![],
        )
        .unwrap(),
    );

    let topology = TopologyV3::new(
        anchor_id.clone(),
        vec![
            PlacementV3::new(
                anchor_id.clone(),
                anchor_def_id,
                vec![],
                PlacementKindV3::Action {
                    outcome: ActionOutcomeV2::Next(finish_id.clone()),
                    skip: None,
                    delegation: None,
                },
            )
            .unwrap(),
            PlacementV3::new(
                finish_id.clone(),
                finish_def_id,
                vec![],
                PlacementKindV3::Action {
                    outcome: ActionOutcomeV2::Terminal,
                    skip: None,
                    delegation: None,
                },
            )
            .unwrap(),
        ],
        vec![],
    )
    .unwrap();

    let boundary = GroupBoundaryV1::new(
        anchor_id,
        finish_id,
        vec![plan_item],
        vec![ItemSpecV2::confirm(
            ItemCommonV2::new(result_item, "Result ready", None, true).unwrap(),
        )],
        vec![],
    )
    .unwrap();

    let base = ProcedureDefinitionV3::new(
        DefinitionHeaderV3::new(
            NodeDefinitionId::new("xrefs003-base").unwrap(),
            "1".into(),
            "XREFS-003 Fixture Base".into(),
            "Minimal base for Store generation 17 tests.".into(),
            None,
        )
        .unwrap(),
        vec![anchor_def, finish_def],
        topology,
        None,
        boundary,
    )
    .unwrap();

    let canonical =
        canonicalize_json_v1(&json!({"schema": "podway.procedure/v3", "id": "xrefs003-base"}))
            .unwrap();
    let base_digest = sha256_str(canonical.as_bytes());
    let mut sources = BTreeMap::new();
    sources.insert(base_digest.clone(), canonical);
    (base, base_digest, sources)
}

fn make_refs(count: usize, prefix: &str) -> ContextRefListV1 {
    let raw: Vec<String> = (1..=count)
        .map(|i| format!("aq:gul:task:{prefix}-{i:02}"))
        .collect();
    ContextRefListV1::from_explicit(raw).unwrap()
}

fn raw_context_ref_count(db_path: &Path, session: Option<&SessionId>) -> i64 {
    let conn = Connection::open(db_path).unwrap();
    match session {
        Some(session) => conn
            .query_row(
                "SELECT COUNT(*) FROM successor_session_context_refs WHERE session_id = ?1",
                [session.as_str()],
                |row| row.get(0),
            )
            .unwrap(),
        None => conn
            .query_row(
                "SELECT COUNT(*) FROM successor_session_context_refs",
                [],
                |row| row.get(0),
            )
            .unwrap(),
    }
}

#[test]
fn xrefs003_writer_predecessor_registry_is_empty_and_generation_is_current() {
    assert_eq!(DIRECT_SCHEMA_GENERATION_V1, 18);
    assert_eq!(LEGACY_EXECUTION_GROUP_STORE_GENERATION_V1, 16);
    assert!(LEGACY_EXECUTION_GROUP_STORE_DDL_V1.contains("PRAGMA user_version = 16;"));
    assert!(writer_predecessor_manifests_v1().next().is_none());
}

#[test]
fn xrefs003_frozen_generation_16_fixture_refused_byte_identically_without_shm() {
    for checkpointed in [true, false] {
        let root = TempDir::new().unwrap();
        let staging = TempDir::new().unwrap();
        let direct = store_for(root.path());

        let staged_db = staging.path().join("state.sqlite3");
        let connection = Connection::open(&staged_db).unwrap();
        connection
            .execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
        if !checkpointed {
            // Checkpoint the empty schema (user_version=0) to the main file first so that
            // replaying GEN16_POPULATED_SQL places PRAGMA user_version=16 solely in the WAL.
            connection
                .execute_batch(
                    "CREATE TABLE _seed(x INT); DROP TABLE _seed; PRAGMA wal_checkpoint(TRUNCATE);",
                )
                .unwrap();
        }
        connection.execute_batch(GEN16_POPULATED_SQL).unwrap();

        let (current_count, archived_count): (i64, i64) = connection
            .query_row(
                "SELECT
                    SUM(CASE WHEN archived = 0 THEN 1 ELSE 0 END),
                    SUM(CASE WHEN archived = 1 THEN 1 ELSE 0 END)
                 FROM successor_sessions",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((current_count, archived_count), (1, 1));
        let outcome_count: i64 = connection
            .query_row("SELECT COUNT(*) FROM mutation_outcomes", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!(outcome_count >= 2);

        if checkpointed {
            let checkpoint: (i64, i64, i64) = connection
                .query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .unwrap();
            assert_eq!(
                checkpoint,
                (0, 0, 0),
                "TRUNCATE checkpoint must complete without busy frames"
            );
            let main_bytes = fs::read(&staged_db).unwrap();
            assert_eq!(
                u32::from_be_bytes(main_bytes[60..64].try_into().unwrap()),
                16,
                "checkpointed witness must carry main header user_version=16"
            );
            let staged_wal = staging.path().join("state.sqlite3-wal");
            if staged_wal.exists() {
                assert_eq!(
                    fs::metadata(&staged_wal).unwrap().len(),
                    0,
                    "checkpointed witness WAL must be 0 bytes after TRUNCATE"
                );
            }
        } else {
            let main_bytes = fs::read(&staged_db).unwrap();
            assert_eq!(
                u32::from_be_bytes(main_bytes[60..64].try_into().unwrap()),
                0,
                "WAL-only witness must keep main header user_version=0"
            );
        }

        fs::create_dir_all(direct.layout().runtime_directory()).unwrap();
        let mut tracked_files = vec![direct.layout().database()];
        fs::copy(&staged_db, direct.layout().database()).unwrap();
        let staged_wal = staging.path().join("state.sqlite3-wal");
        if staged_wal.exists() {
            fs::copy(&staged_wal, direct.layout().wal()).unwrap();
            tracked_files.push(direct.layout().wal());
        } else {
            assert!(checkpointed, "WAL-only witness must have a non-empty WAL");
        }
        assert!(!direct.layout().shm().exists());
        drop(connection);

        let before: Vec<_> = tracked_files
            .iter()
            .map(|path| {
                let meta = fs::metadata(path).unwrap();
                (fs::read(path).unwrap(), meta.dev(), meta.ino())
            })
            .collect();

        assert_eq!(
            classify_direct_store_v1(direct.layout()).unwrap(),
            DirectStoreClassificationV1::Legacy {
                generation: Some(16),
                marker: None,
            },
            "checkpointed={checkpointed}"
        );
        assert!(matches!(
            direct.read::<()>(deadline(), |_| panic!("gen-16 read must not open")),
            Err(DirectStoreErrorV1::Legacy {
                generation: Some(16),
                marker: None,
            })
        ));
        assert!(matches!(
            direct.mutate(
                &mutation_request(
                    "legacy-16",
                    "session.start",
                    DirectOutcomeScopeV1::Workspace
                ),
                deadline(),
                || panic!("gen-16 write must not read clock"),
                |_| panic!("gen-16 write must not execute"),
            ),
            Err(DirectStoreErrorV1::Legacy {
                generation: Some(16),
                marker: None,
            })
        ));

        for (path, (bytes, dev, ino)) in tracked_files.iter().zip(before) {
            assert_eq!(
                fs::read(path).unwrap(),
                bytes,
                "checkpointed={checkpointed}"
            );
            assert_eq!(fs::metadata(path).unwrap().dev(), dev);
            assert_eq!(fs::metadata(path).unwrap().ino(), ino);
        }
        assert!(
            !direct.layout().shm().exists(),
            "classification and refusal must never create -shm (checkpointed={checkpointed})"
        );
    }
}

#[test]
fn xrefs003_newer_generation_is_classified_newer_without_opening_sqlite_or_creating_shm() {
    let newer_generation = DIRECT_SCHEMA_GENERATION_V1 + 1;
    for checkpointed in [true, false] {
        let root = TempDir::new().unwrap();
        let staging = TempDir::new().unwrap();
        let direct = store_for(root.path());

        let staged_db = staging.path().join("state.sqlite3");
        let connection = Connection::open(&staged_db).unwrap();
        connection
            .execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
        if !checkpointed {
            connection
                .execute_batch(
                    "CREATE TABLE _seed(x INT); DROP TABLE _seed; PRAGMA wal_checkpoint(TRUNCATE);",
                )
                .unwrap();
        }
        connection
            .execute_batch(&format!(
                "CREATE TABLE future_state(id INTEGER PRIMARY KEY); PRAGMA user_version = {newer_generation};"
            ))
            .unwrap();
        if checkpointed {
            connection
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .unwrap();
        }

        fs::create_dir_all(direct.layout().runtime_directory()).unwrap();
        let mut tracked_files = vec![direct.layout().database()];
        fs::copy(&staged_db, direct.layout().database()).unwrap();
        let staged_wal = staging.path().join("state.sqlite3-wal");
        if staged_wal.exists() {
            fs::copy(&staged_wal, direct.layout().wal()).unwrap();
            tracked_files.push(direct.layout().wal());
        }
        drop(connection);

        let before: Vec<_> = tracked_files
            .iter()
            .map(|path| (fs::read(path).unwrap(), fs::metadata(path).unwrap().ino()))
            .collect();

        assert_eq!(
            classify_direct_store_v1(direct.layout()).unwrap(),
            DirectStoreClassificationV1::Newer {
                generation: newer_generation
            },
            "checkpointed={checkpointed}"
        );
        assert!(matches!(
            require_destructive_generation_v1(direct.layout()),
            Err(DirectStoreErrorV1::UnsupportedGeneration { generation }) if generation == newer_generation
        ));
        assert!(matches!(
            direct.read::<()>(deadline(), |_| panic!("newer-gen read must not open")),
            Err(DirectStoreErrorV1::UnsupportedGeneration { generation }) if generation == newer_generation
        ));

        for (path, (bytes, ino)) in tracked_files.iter().zip(before) {
            assert_eq!(fs::read(path).unwrap(), bytes);
            assert_eq!(fs::metadata(path).unwrap().ino(), ino);
        }
        assert!(!direct.layout().shm().exists());
    }
}

#[test]
fn xrefs003_session_context_refs_bounds_constraints_immutability_and_digest_invariance() {
    let (base, base_digest, sources) = minimal_base();
    let workspace = WorkspaceId::new("00000000-0000-4000-8000-000000000001").unwrap();
    let session_id = SessionId::new("00000000-0000-4000-8000-000000000010").unwrap();
    let created_at = UnixMillis::new(200);

    // Compare exact persisted record_json & record_digest across 0, 1, and 16 refs.
    let mut session_records: Vec<(String, String)> = Vec::new();
    for count in [0usize, 1, 16] {
        let root = temp_root();
        let direct = bootstrap_v17(root.path(), &workspace);
        let refs = make_refs(count, "order");
        let state = ExecutionSessionV3::prepared(
            session_id.clone(),
            base.clone(),
            base_digest.clone(),
            created_at,
        );
        direct
            .mutate_typed(
                &mutation_request(
                    "start-refs",
                    "session.start",
                    DirectOutcomeScopeV1::Session(session_id.clone()),
                ),
                deadline(),
                || created_at,
                |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                    tx.now();
                    tx.create_successor_state_with_context_refs(
                        "Digest invariance check",
                        &state,
                        &sources,
                        &refs,
                    )?;
                    assert_eq!(tx.successor_context_refs(&session_id)?, refs);
                    Ok(ok_response("session.start", &workspace, 2))
                },
            )
            .unwrap();

        let loaded = direct
            .read(deadline(), |snapshot| {
                Ok(snapshot.successor_context_refs(&session_id).unwrap())
            })
            .unwrap();
        assert_eq!(loaded, refs, "count={count}");
        assert_eq!(
            raw_context_ref_count(&direct.layout().database(), Some(&session_id)),
            count as i64
        );

        let conn = Connection::open(direct.layout().database()).unwrap();
        let record: (String, String) = conn
            .query_row(
                "SELECT record_json, record_digest FROM successor_sessions WHERE session_id = ?1",
                [session_id.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        session_records.push(record);
    }
    assert_eq!(session_records[0], session_records[1]);
    assert_eq!(session_records[0], session_records[2]);

    // Verify immutability, SQL CHECK/UNIQUE/FK constraints, and fail-closed read corruption.
    let root = temp_root();
    let direct = bootstrap_v17(root.path(), &workspace);
    let initial_refs = make_refs(2, "immut");
    let state = ExecutionSessionV3::prepared(
        session_id.clone(),
        base.clone(),
        base_digest.clone(),
        created_at,
    );
    direct
        .mutate_typed(
            &mutation_request(
                "start-immut",
                "session.start",
                DirectOutcomeScopeV1::Session(session_id.clone()),
            ),
            deadline(),
            || created_at,
            |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                tx.now();
                tx.create_successor_state_with_context_refs(
                    "Constraint check",
                    &state,
                    &sources,
                    &initial_refs,
                )?;
                Ok(ok_response("session.start", &workspace, 2))
            },
        )
        .unwrap();

    let conn = Connection::open(direct.layout().database()).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();

    // Immutability at transaction API boundary: creating a second session with refs while a
    // session already exists fails closed (direct insert_session_context_refs_v1 immutability is
    // pub(crate) and covered by unit tests in context_refs.rs).
    let second_err = direct
        .mutate_typed(
            &mutation_request(
                "start-immut-second",
                "session.start",
                DirectOutcomeScopeV1::Session(session_id.clone()),
            ),
            deadline(),
            || created_at,
            |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                tx.now();
                tx.create_successor_state_with_context_refs(
                    "Duplicate create",
                    &state,
                    &sources,
                    &make_refs(1, "second"),
                )?;
                Ok(ok_response("session.start", &workspace, 3))
            },
        )
        .unwrap_err();
    assert!(matches!(
        second_err,
        podway_store::direct_store::DirectMutationFailureV1::Callback(CandidateStoreError::Direct(
            DirectStoreErrorV1::InvalidInput { .. }
        ))
    ));

    // SQL constraints: ordinal 0, ordinal 17, duplicate ref, <8 bytes, >256 bytes, unknown FK.
    assert!(
        conn.execute(
            "INSERT INTO successor_session_context_refs VALUES (?1, 0, 'aq:a:b:valid')",
            [session_id.as_str()],
        )
        .is_err()
    );
    assert!(
        conn.execute(
            "INSERT INTO successor_session_context_refs VALUES (?1, 17, 'aq:a:b:valid')",
            [session_id.as_str()],
        )
        .is_err()
    );
    assert!(
        conn.execute(
            "INSERT INTO successor_session_context_refs VALUES (?1, 3, ?2)",
            params![session_id.as_str(), initial_refs.as_slice()[0].as_str()],
        )
        .is_err()
    );
    assert!(
        conn.execute(
            "INSERT INTO successor_session_context_refs VALUES (?1, 3, 'aq:a:b:')",
            [session_id.as_str()],
        )
        .is_err()
    );
    let oversize = format!("aq:a:b:{}", "x".repeat(250));
    assert_eq!(oversize.len(), 257);
    assert!(
        conn.execute(
            "INSERT INTO successor_session_context_refs VALUES (?1, 3, ?2)",
            params![session_id.as_str(), oversize],
        )
        .is_err()
    );
    assert!(
        conn.execute(
            "INSERT INTO successor_session_context_refs VALUES ('00000000-0000-4000-8000-ffffffffffff', 1, 'aq:a:b:valid')",
            [],
        )
        .is_err()
    );

    // Corrupt ordinal gap (1, 4) -> load_session_context_refs_v1 fails closed.
    conn.execute(
        "INSERT INTO successor_session_context_refs VALUES (?1, 4, 'aq:gul:task:gap-row')",
        [session_id.as_str()],
    )
    .unwrap();
    conn.execute(
        "DELETE FROM successor_session_context_refs WHERE session_id = ?1 AND ordinal = 2",
        [session_id.as_str()],
    )
    .unwrap();
    assert!(matches!(
        load_session_context_refs_v1(&conn, &session_id),
        Err(CandidateStoreError::Corrupt(_))
    ));

    // Corrupt grammar (passes SQLite length check 8..=256, violates ContextRefV1::parse) -> fails closed.
    conn.execute(
        "DELETE FROM successor_session_context_refs WHERE session_id = ?1",
        [session_id.as_str()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO successor_session_context_refs VALUES (?1, 1, 'not-a-valid-context-ref')",
        [session_id.as_str()],
    )
    .unwrap();
    assert!(matches!(
        load_session_context_refs_v1(&conn, &session_id),
        Err(CandidateStoreError::Corrupt(_))
    ));
}

#[test]
fn xrefs003_context_refs_survive_archival_and_cascade_on_every_removal_path() {
    let (base, base_digest, sources) = minimal_base();
    let workspace = WorkspaceId::new("00000000-0000-4000-8000-000000000002").unwrap();
    let root = temp_root();
    let direct = bootstrap_v17(root.path(), &workspace);

    let s1 = SessionId::new("00000000-0000-4000-8000-000000000101").unwrap();
    let s2 = SessionId::new("00000000-0000-4000-8000-000000000102").unwrap();
    let s3 = SessionId::new("00000000-0000-4000-8000-000000000103").unwrap();
    let refs1 = ContextRefListV1::from_explicit(["aq:gul:task:T-1", "aq:gul:epic:E-1"]).unwrap();
    let refs2 = ContextRefListV1::from_explicit(["aq:gul:task:T-2"]).unwrap();
    let refs3 =
        ContextRefListV1::from_explicit(["aq:gul:task:T-3", "aq:git:commit:abcdef1"]).unwrap();

    // 1. Start session 1 with refs1, begin, and cancel so it is terminal.
    let mut state1 = ExecutionSessionV3::prepared(
        s1.clone(),
        base.clone(),
        base_digest.clone(),
        UnixMillis::new(200),
    );
    direct
        .mutate_typed(
            &mutation_request(
                "s1-start",
                "session.start",
                DirectOutcomeScopeV1::Session(s1.clone()),
            ),
            deadline(),
            || UnixMillis::new(200),
            |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                tx.now();
                tx.create_successor_state_with_context_refs(
                    "Session 1",
                    &state1,
                    &sources,
                    &refs1,
                )?;
                Ok(ok_response("session.start", &workspace, 2))
            },
        )
        .unwrap();

    let attempt1 = AttemptId::new("00000000-0000-4000-9000-000000000101").unwrap();
    state1
        .begin_prepared(&state1.fence(), None, attempt1, UnixMillis::new(210))
        .unwrap();
    direct
        .mutate_typed(
            &mutation_request(
                "s1-begin",
                "session.begin",
                DirectOutcomeScopeV1::Session(s1.clone()),
            ),
            deadline(),
            || UnixMillis::new(210),
            |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                tx.now();
                tx.write_successor_state(Revision::ZERO, &state1, &sources)?;
                Ok(ok_response("session.begin", &workspace, 3))
            },
        )
        .unwrap();

    state1
        .cancel(
            &state1.fence(),
            ReasonV2::new("Done for archival").unwrap(),
            UnixMillis::new(220),
        )
        .unwrap();
    direct
        .mutate_typed(
            &mutation_request(
                "s1-cancel",
                "session.cancel",
                DirectOutcomeScopeV1::Session(s1.clone()),
            ),
            deadline(),
            || UnixMillis::new(220),
            |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                tx.now();
                tx.write_successor_state(Revision::new(1), &state1, &sources)?;
                Ok(ok_response("session.cancel", &workspace, 4))
            },
        )
        .unwrap();

    // 2. Archive session 1 (superseded) and create session 2 with refs2 in one transaction.
    let disp1 = TerminalDispositionV2::superseded(
        s1.clone(),
        Revision::new(2),
        "Superseded by session 2",
        s2.clone(),
        None,
        UnixMillis::new(230),
    )
    .unwrap();
    let state2 = ExecutionSessionV3::prepared(
        s2.clone(),
        base.clone(),
        base_digest.clone(),
        UnixMillis::new(230),
    );
    direct
        .mutate_typed(
            &mutation_request(
                "s2-replace-preserve",
                "session.start_replace",
                DirectOutcomeScopeV1::Session(s2.clone()),
            ),
            deadline(),
            || UnixMillis::new(230),
            |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                tx.now();
                tx.archive_superseded_and_create_successor_with_context_refs(
                    &disp1,
                    "Session 2",
                    &state2,
                    &sources,
                    &refs2,
                )?;
                Ok(ok_response("session.start_replace", &workspace, 5))
            },
        )
        .unwrap();

    // Verify archived session 1 kept refs1 AND current session 2 has refs2!
    let (loaded1, loaded2) = direct
        .read(deadline(), |snapshot| {
            let r1 = snapshot.successor_context_refs(&s1).unwrap();
            let r2 = snapshot.successor_context_refs(&s2).unwrap();
            // Also verify verify_successor_integrity validates context refs on both current and archived sessions.
            snapshot
                .verify_successor_integrity(|_| Ok(CandidateDefinition::Base(base.clone())))
                .unwrap();
            Ok((r1, r2))
        })
        .unwrap();
    assert_eq!(loaded1, refs1);
    assert_eq!(loaded2, refs2);

    // 3. Replacement deletion (delete s2, create s3 with refs3): s2's refs cascade-delete, s1's survive!
    let state3 = ExecutionSessionV3::prepared(
        s3.clone(),
        base.clone(),
        base_digest.clone(),
        UnixMillis::new(240),
    );
    direct
        .mutate_typed(
            &mutation_request(
                "s3-replace-delete",
                "session.start_replace",
                DirectOutcomeScopeV1::Session(s3.clone()),
            ),
            deadline(),
            || UnixMillis::new(240),
            |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                tx.now();
                tx.delete_successor_session(&s2, Revision::ZERO)?;
                tx.create_successor_state_with_context_refs(
                    "Session 3",
                    &state3,
                    &sources,
                    &refs3,
                )?;
                Ok(ok_response("session.start_replace", &workspace, 6))
            },
        )
        .unwrap();
    assert_eq!(
        raw_context_ref_count(&direct.layout().database(), Some(&s2)),
        0
    );
    assert_eq!(
        raw_context_ref_count(&direct.layout().database(), Some(&s1)),
        2
    );
    assert_eq!(
        raw_context_ref_count(&direct.layout().database(), Some(&s3)),
        2
    );

    // 4. Session reset (delete current s3): s3's refs cascade-delete, s1's survive!
    direct
        .mutate_typed(
            &mutation_request("s3-reset", "session.reset", DirectOutcomeScopeV1::Workspace),
            deadline(),
            || UnixMillis::new(250),
            |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                tx.now();
                tx.delete_successor_session(&s3, Revision::ZERO)?;
                Ok(ok_response("session.reset", &workspace, 7))
            },
        )
        .unwrap();
    assert_eq!(
        raw_context_ref_count(&direct.layout().database(), Some(&s3)),
        0
    );
    assert_eq!(
        raw_context_ref_count(&direct.layout().database(), Some(&s1)),
        2
    );

    // 5. Archive purge (purge archived s1): s1's refs cascade-delete -> 0 ref rows remain!
    direct
        .mutate_typed(
            &mutation_request(
                "s1-purge",
                "session.archive_purge",
                DirectOutcomeScopeV1::Workspace,
            ),
            deadline(),
            || UnixMillis::new(260),
            |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                tx.now();
                tx.purge_successor_archive(&s1, Revision::new(2))?;
                Ok(ok_response("session.archive_purge", &workspace, 8))
            },
        )
        .unwrap();
    assert_eq!(raw_context_ref_count(&direct.layout().database(), None), 0);

    // 6. Runtime reset and workspace removal eliminate the Store and any ref rows.
    let s4 = SessionId::new("00000000-0000-4000-8000-000000000104").unwrap();
    let state4 = ExecutionSessionV3::prepared(
        s4.clone(),
        base.clone(),
        base_digest.clone(),
        UnixMillis::new(270),
    );
    let refs4 = ContextRefListV1::from_explicit(["aq:gul:task:T-4"]).unwrap();
    direct
        .mutate_typed(
            &mutation_request(
                "s4-start",
                "session.start",
                DirectOutcomeScopeV1::Session(s4.clone()),
            ),
            deadline(),
            || UnixMillis::new(270),
            |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                tx.now();
                tx.create_successor_state_with_context_refs(
                    "Session 4",
                    &state4,
                    &sources,
                    &refs4,
                )?;
                Ok(ok_response("session.start", &workspace, 9))
            },
        )
        .unwrap();
    assert_eq!(raw_context_ref_count(&direct.layout().database(), None), 1);

    // Runtime reset replaces runtime files with a fresh generation-17 Store.
    fs::remove_dir_all(direct.layout().runtime_directory()).unwrap();
    let fresh_workspace = WorkspaceId::new("00000000-0000-4000-8000-000000000003").unwrap();
    let reset_store = bootstrap_v17(root.path(), &fresh_workspace);
    assert_eq!(
        raw_context_ref_count(&reset_store.layout().database(), None),
        0
    );
    assert_eq!(
        reset_store
            .read(deadline(), |snapshot| Ok(snapshot
                .successor_context_refs(&s4)
                .unwrap()))
            .unwrap(),
        ContextRefListV1::empty()
    );

    // Verify verify_successor_integrity fails closed on corrupt context refs on BOTH current
    // and archived sessions (L2).
    {
        let root_corrupt = temp_root();
        let direct_corrupt = bootstrap_v17(root_corrupt.path(), &workspace);
        let cur_id = SessionId::new("00000000-0000-4000-8000-000000000201").unwrap();
        let arch_id = SessionId::new("00000000-0000-4000-8000-000000000202").unwrap();
        let mut arch_state = ExecutionSessionV3::prepared(
            arch_id.clone(),
            base.clone(),
            base_digest.clone(),
            UnixMillis::new(300),
        );
        direct_corrupt
            .mutate_typed(
                &mutation_request(
                    "corrupt-arch-start",
                    "session.start",
                    DirectOutcomeScopeV1::Session(arch_id.clone()),
                ),
                deadline(),
                || UnixMillis::new(300),
                |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                    tx.now();
                    tx.create_successor_state_with_context_refs(
                        "Archived for integrity check",
                        &arch_state,
                        &sources,
                        &make_refs(1, "arch"),
                    )?;
                    Ok(ok_response("session.start", &workspace, 2))
                },
            )
            .unwrap();
        let att = AttemptId::new("00000000-0000-4000-9000-000000000202").unwrap();
        arch_state
            .begin_prepared(&arch_state.fence(), None, att, UnixMillis::new(310))
            .unwrap();
        direct_corrupt
            .mutate_typed(
                &mutation_request(
                    "corrupt-arch-begin",
                    "session.begin",
                    DirectOutcomeScopeV1::Session(arch_id.clone()),
                ),
                deadline(),
                || UnixMillis::new(310),
                |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                    tx.now();
                    tx.write_successor_state(Revision::ZERO, &arch_state, &sources)?;
                    Ok(ok_response("session.begin", &workspace, 3))
                },
            )
            .unwrap();
        arch_state
            .cancel(
                &arch_state.fence(),
                ReasonV2::new("Cancel for archive integrity test").unwrap(),
                UnixMillis::new(320),
            )
            .unwrap();
        direct_corrupt
            .mutate_typed(
                &mutation_request(
                    "corrupt-arch-cancel",
                    "session.cancel",
                    DirectOutcomeScopeV1::Session(arch_id.clone()),
                ),
                deadline(),
                || UnixMillis::new(320),
                |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                    tx.now();
                    tx.write_successor_state(Revision::new(1), &arch_state, &sources)?;
                    Ok(ok_response("session.cancel", &workspace, 4))
                },
            )
            .unwrap();
        let disp = TerminalDispositionV2::superseded(
            arch_id.clone(),
            Revision::new(2),
            "Superseded for integrity test",
            cur_id.clone(),
            None,
            UnixMillis::new(330),
        )
        .unwrap();
        let cur_state = ExecutionSessionV3::prepared(
            cur_id.clone(),
            base.clone(),
            base_digest.clone(),
            UnixMillis::new(330),
        );
        direct_corrupt
            .mutate_typed(
                &mutation_request(
                    "corrupt-cur-start",
                    "session.start_replace",
                    DirectOutcomeScopeV1::Session(cur_id.clone()),
                ),
                deadline(),
                || UnixMillis::new(330),
                |tx| -> Result<CanonicalExecutionJsonV1, CandidateStoreError> {
                    tx.now();
                    tx.archive_superseded_and_create_successor_with_context_refs(
                        &disp,
                        "Current for integrity check",
                        &cur_state,
                        &sources,
                        &make_refs(1, "cur"),
                    )?;
                    Ok(ok_response("session.start_replace", &workspace, 5))
                },
            )
            .unwrap();

        // Corrupt current session's ref grammar -> verify_successor_integrity fails closed.
        let corrupt_conn = Connection::open(direct_corrupt.layout().database()).unwrap();
        corrupt_conn
            .execute(
                "UPDATE successor_session_context_refs SET ref_value = 'invalid-current-ref' WHERE session_id = ?1",
                [cur_id.as_str()],
            )
            .unwrap();
        let cur_integrity = direct_corrupt
            .read(deadline(), |snapshot| {
                Ok(snapshot
                    .verify_successor_integrity(|_| Ok(CandidateDefinition::Base(base.clone()))))
            })
            .unwrap();
        assert!(matches!(
            cur_integrity,
            Err(CandidateStoreError::Corrupt(_))
        ));

        // Restore current session's ref and corrupt archived session's ordinal -> fails closed.
        corrupt_conn
            .execute(
                "UPDATE successor_session_context_refs SET ref_value = 'aq:gul:task:cur-01' WHERE session_id = ?1",
                [cur_id.as_str()],
            )
            .unwrap();
        corrupt_conn
            .execute(
                "UPDATE successor_session_context_refs SET ordinal = 3 WHERE session_id = ?1",
                [arch_id.as_str()],
            )
            .unwrap();
        let arch_integrity = direct_corrupt
            .read(deadline(), |snapshot| {
                Ok(snapshot
                    .verify_successor_integrity(|_| Ok(CandidateDefinition::Base(base.clone()))))
            })
            .unwrap();
        assert!(matches!(
            arch_integrity,
            Err(CandidateStoreError::Corrupt(_))
        ));
    }

    // Workspace removal deletes `.podway/` completely.
    fs::remove_dir_all(reset_store.layout().podway_directory()).unwrap();
    assert!(!reset_store.layout().database().exists());
    assert_eq!(
        classify_direct_store_v1(reset_store.layout()).unwrap(),
        DirectStoreClassificationV1::Missing
    );
}
