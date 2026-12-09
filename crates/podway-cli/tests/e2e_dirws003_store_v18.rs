//! DIRWS-003 real CLI end-to-end verification for Store generation 18, frozen
//! generation-17 refusal (checkpointed & WAL-only no-SHM), generation-19 refusal,
//! frozen prior-schema marker refusal before lease acquisition, and kind-tagged
//! v2/v3 reset/remove marker recovery.

use std::fs;

use podway_core::canonicalize_json_v1;
use podway_protocol::ErrorEnvelopeV2;
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::cli_fixture::Fixture;

const GEN17_POPULATED_SQL: &str =
    include_str!("../../../tests/fixtures/storage/direct-v17/generation-17-populated.sql");
const GEN17_INTERRUPTED_MARKERS_JSON: &str =
    include_str!("../../../tests/fixtures/storage/direct-v17/interrupted-markers.json");

fn materialize_gen17_witness(fixture: &Fixture, checkpointed: bool) {
    let staging = Fixture::new();
    let staged_db = staging.0.join("state.sqlite3");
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
    connection.execute_batch(GEN17_POPULATED_SQL).unwrap();
    if checkpointed {
        let checkpoint: (i64, i64, i64) = connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!(checkpoint, (0, 0, 0));
        let main_bytes = fs::read(&staged_db).unwrap();
        assert_eq!(
            u32::from_be_bytes(main_bytes[60..64].try_into().unwrap()),
            17
        );
    } else {
        let main_bytes = fs::read(&staged_db).unwrap();
        assert_eq!(
            u32::from_be_bytes(main_bytes[60..64].try_into().unwrap()),
            0
        );
    }

    let runtime = fixture.0.join(".podway/runtime");
    fs::create_dir_all(&runtime).unwrap();
    fs::copy(&staged_db, runtime.join("state.sqlite3")).unwrap();
    let staged_wal = staging.0.join("state.sqlite3-wal");
    if staged_wal.exists() {
        fs::copy(&staged_wal, runtime.join("state.sqlite3-wal")).unwrap();
    } else {
        assert!(checkpointed);
    }
    drop(connection);
    assert!(!runtime.join("state.sqlite3-shm").exists());
}

fn base64url_no_pad(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((bytes.len() * 4).div_ceil(3));
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        out.push(TABLE[b0 >> 2] as char);
        out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((b1 & 0x0f) << 2) | (b2 >> 6)] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[b2 & 0x3f] as char);
        }
    }
    out
}

fn sha256_canonical(value: &Value) -> String {
    let canonical = canonicalize_json_v1(value).unwrap();
    format!("sha256:{:x}", Sha256::digest(canonical.as_bytes()))
}

#[test]
fn dirws003_cli_refuses_frozen_generation_17_checkpointed_and_wal_only_and_recovers_via_reset() {
    for checkpointed in [true, false] {
        let fixture = Fixture::new();
        materialize_gen17_witness(&fixture, checkpointed);
        let before = fixture.podway_snapshot();

        for args in [
            &["--json", "status"][..],
            &["--json", "observe"][..],
            &["--json", "context", "show"][..],
            &["--json", "doctor"][..],
            &["--json", "workspace", "show"][..],
            &[
                "--json",
                "start",
                "--preset",
                "small-change-v3",
                "--task",
                "Refused on gen-17",
                "--idempotency-key",
                "dirws003-start-gen17-refused",
            ][..],
        ] {
            let output = fixture.raw_output(args);
            assert_eq!(
                output.status.code(),
                Some(5),
                "checkpointed={checkpointed} {args:?}: {output:?}"
            );
            let error: ErrorEnvelopeV2 = serde_json::from_slice(&output.stdout).unwrap();
            let err = error.as_value();
            assert_eq!(err["code"], "LEGACY_RUNTIME_STATE_UNSUPPORTED");
            assert_eq!(
                err["details"]["schema"],
                "podway.legacy-runtime-state-unsupported-details/v4"
            );
            assert_eq!(err["details"]["store_schema_version"], 17);
            fixture.assert_podway_snapshot(&before);
            assert!(!fixture.0.join(".podway/runtime/state.sqlite3-shm").exists());
            assert!(!fixture.0.join(".podway/runtime/maintenance.lock").exists());
            assert!(
                !fixture
                    .0
                    .join(".podway/runtime/maintenance-intent.lock")
                    .exists()
            );
        }

        // Human `status` also refuses unchanged without SHM and surfaces generation-17 guidance.
        let human = fixture.raw_output(&["status"]);
        assert_eq!(human.status.code(), Some(5));
        let human_stderr = String::from_utf8_lossy(&human.stderr);
        assert!(
            human_stderr.contains("LEGACY_RUNTIME_STATE_UNSUPPORTED")
                && human_stderr.contains("stored Store generation: 17"),
            "checkpointed={checkpointed}: {human_stderr}"
        );
        fixture.assert_podway_snapshot(&before);
        assert!(!fixture.0.join(".podway/runtime/state.sqlite3-shm").exists());

        // Explicit confirmed reset creates a fresh generation-18 git_worktree Store.
        let reset = fixture.run(&[
            "reset",
            "--all",
            "--yes",
            "--idempotency-key",
            "dirws003-reset-gen17",
        ]);
        assert_eq!(reset["command"], "workspace.reset_all");

        let db_path = fixture.0.join(".podway/runtime/state.sqlite3");
        let conn = Connection::open(&db_path).unwrap();
        let version: u32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 18);
        let (kind, common, admin, dir_fp): (String, Option<String>, Option<String>, Option<String>) =
            conn.query_row(
                "SELECT workspace_kind, git_common_fingerprint, git_worktree_fingerprint, directory_root_fingerprint FROM workspace_state WHERE singleton = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(kind, "git_worktree");
        assert!(common.is_some());
        assert!(admin.is_some());
        assert!(dir_fp.is_none());
        drop(conn);

        let started = fixture.run(&[
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Fresh generation 18 session",
            "--idempotency-key",
            "dirws003-start-gen18",
        ]);
        assert_eq!(started["command"], "session.start");
        let doctor = fixture.run(&["doctor"]);
        assert_eq!(doctor["result"]["healthy"], true);
    }
}

#[test]
fn dirws003_cli_refuses_generation_19_with_v4_details_without_shm() {
    for checkpointed in [true, false] {
        let fixture = Fixture::new();
        let staging = Fixture::new();
        let staged_db = staging.0.join("state.sqlite3");
        let conn = Connection::open(&staged_db).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
        if !checkpointed {
            conn.execute_batch(
                "CREATE TABLE _seed(x INT); DROP TABLE _seed; PRAGMA wal_checkpoint(TRUNCATE);",
            )
            .unwrap();
        }
        conn.execute_batch("CREATE TABLE future(x INT); PRAGMA user_version = 19;")
            .unwrap();
        if checkpointed {
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .unwrap();
        }
        let runtime = fixture.0.join(".podway/runtime");
        fs::create_dir_all(&runtime).unwrap();
        fs::copy(&staged_db, runtime.join("state.sqlite3")).unwrap();
        let staged_wal = staging.0.join("state.sqlite3-wal");
        if staged_wal.exists() {
            fs::copy(&staged_wal, runtime.join("state.sqlite3-wal")).unwrap();
        }
        drop(conn);

        let before = fixture.podway_snapshot();
        for args in [
            &["--json", "status"][..],
            &["--json", "doctor"][..],
            &[
                "--json",
                "reset",
                "--all",
                "--yes",
                "--idempotency-key",
                "dirws003-reset-gen19-refused",
            ][..],
            &[
                "--json",
                "workspace",
                "remove",
                "--force",
                "--yes",
                "--if-workspace-uuid",
                "00000000-0000-4000-8000-000000000001",
                "--idempotency-key",
                "dirws003-remove-gen19-refused",
            ][..],
        ] {
            let output = fixture.raw_output(args);
            assert_eq!(output.status.code(), Some(5), "{args:?}: {output:?}");
            let error: ErrorEnvelopeV2 = serde_json::from_slice(&output.stdout).unwrap();
            let err = error.as_value();
            assert_eq!(err["code"], "WORKSPACE_SCHEMA_UNSUPPORTED");
            assert_eq!(
                err["details"]["schema"],
                "podway.workspace-schema-unsupported-details/v4"
            );
            assert_eq!(err["details"]["store_schema_version"], 19);
            assert_eq!(err["details"]["supported_store_schema_version"], 18);
            fixture.assert_podway_snapshot(&before);
            assert!(!runtime.join("state.sqlite3-shm").exists());
        }
    }
}

#[test]
fn dirws003_cli_refuses_frozen_generation_17_prior_schema_markers_before_lease_with_diagnose_writer()
 {
    let markers_doc: Value = serde_json::from_str(GEN17_INTERRUPTED_MARKERS_JSON).unwrap();
    let markers = markers_doc["markers"].as_object().unwrap();

    for (filename, expected_boundary) in [
        ("maintenance-intent.json", "intent_marker"),
        ("reset-all.marker", "reset_marker"),
        ("removal.marker", "removal_marker"),
    ] {
        let fixture = Fixture::new();
        let runtime = fixture.0.join(".podway/runtime");
        fs::create_dir_all(&runtime).unwrap();
        let marker_bytes = canonicalize_json_v1(&markers[filename]).unwrap();
        fs::write(runtime.join(filename), marker_bytes.as_bytes()).unwrap();
        let before = fixture.podway_snapshot();

        for args in [
            &["--json", "status"][..],
            &["--json", "init", "--idempotency-key", "dirws003-prior-init"][..],
            &[
                "--json",
                "reset",
                "--all",
                "--yes",
                "--idempotency-key",
                "dirws003-prior-reset",
            ][..],
            &[
                "--json",
                "workspace",
                "remove",
                "--force",
                "--yes",
                "--if-workspace-uuid",
                "00000000-0000-4000-8000-000000000001",
                "--idempotency-key",
                "dirws003-prior-remove",
            ][..],
        ] {
            let output = fixture.raw_output(args);
            assert_eq!(
                output.status.code(),
                Some(4),
                "{filename} {args:?}: {output:?}"
            );
            let error: ErrorEnvelopeV2 = serde_json::from_slice(&output.stdout).unwrap();
            let err = error.as_value();
            assert_eq!(err["code"], "WORKSPACE_MAINTENANCE");
            assert_eq!(
                err["details"]["schema"],
                "podway.workspace-maintenance-details/v2"
            );
            assert_eq!(err["details"]["boundary"], expected_boundary);
            assert_eq!(err["details"]["recovery"]["action"], "diagnose_writer");
            assert_eq!(err["details"]["recovery"]["command"], "version");
            assert_eq!(
                err["details"]["recovery"]["argv"],
                json!(["podway", "--json", "version", "--identity"])
            );
            assert!(
                err["details"]["recovery"]["reason"]
                    .as_str()
                    .unwrap()
                    .contains("original Podway writer")
            );
            fixture.assert_podway_snapshot(&before);
            assert!(!runtime.join("maintenance.lock").exists());
            assert!(!runtime.join("maintenance-intent.lock").exists());
            assert!(!runtime.join("state.sqlite3-shm").exists());
        }
    }
}

#[test]
fn dirws003_cli_interrupted_reset_and_remove_recovery_with_kind_tagged_markers() {
    // 1. Interrupted kind-tagged v2 reset marker recovery.
    {
        let fixture = Fixture::new();
        let manifest_digest =
            fixture.run(&["version", "--identity"])["result"]["contract_manifest_digest"]
                .as_str()
                .unwrap()
                .to_owned();
        let init = fixture.run(&["init", "--idempotency-key", "dirws003-rec-reset-init"]);
        let ws_uuid = init["workspace"]["uuid"].as_str().unwrap().to_owned();
        let ws_root = init["workspace"]["root"].as_str().unwrap().to_owned();
        let ws_show = fixture.run(&["workspace", "show"])["result"].clone();

        let root_identity = json!({
            "workspace_kind": "git_worktree",
            "root_path_bytes_base64url": base64url_no_pad(ws_root.as_bytes()),
            "common_dir_identity": ws_show["git_common_fingerprint"],
            "worktree_admin_identity": ws_show["git_worktree_fingerprint"],
        });
        let req = json!({"workspace_uuid": ws_uuid, "force": false});
        let req_digest = sha256_canonical(&json!({
            "command": "workspace.reset_all",
            "root_identity": root_identity,
            "confirmed": true,
            "request": req,
        }));
        let target_uuid = "11111111-1111-4111-8111-111111111119";
        let intent_marker = json!({
            "schema": "podway.workspace-maintenance-intent-marker/v2",
            "operation_id": "22222222-2222-4222-8222-222222222221",
            "idempotency_key": "dirws003-resume-reset-key",
            "request_digest": req_digest,
            "response_request_id": "22222222-2222-4222-8222-222222222221",
            "workspace_uuid": target_uuid,
            "request": req,
            "root_identity": root_identity,
            "contract_manifest_digest": manifest_digest,
            "created_at": "2026-12-08T11:00:00.000Z",
            "command": "workspace.reset_all",
        });
        let reset_marker = json!({
            "schema": "podway.workspace-reset-marker/v2",
            "operation_id": "22222222-2222-4222-8222-222222222221",
            "idempotency_key": "dirws003-resume-reset-key",
            "request_digest": req_digest,
            "response_request_id": "22222222-2222-4222-8222-222222222221",
            "workspace_uuid": target_uuid,
            "request": req,
            "root_identity": root_identity,
            "contract_manifest_digest": manifest_digest,
            "created_at": "2026-12-08T11:00:00.000Z",
            "command": "workspace.reset_all",
            "phase": "prepared",
        });
        let runtime = fixture.0.join(".podway/runtime");
        fs::write(
            runtime.join("maintenance-intent.json"),
            canonicalize_json_v1(&intent_marker).unwrap(),
        )
        .unwrap();
        fs::write(
            runtime.join("reset-all.marker"),
            canonicalize_json_v1(&reset_marker).unwrap(),
        )
        .unwrap();

        let status_out = fixture.raw_output(&["--json", "status"]);
        assert_eq!(status_out.status.code(), Some(4));
        let err: ErrorEnvelopeV2 = serde_json::from_slice(&status_out.stdout).unwrap();
        assert_eq!(err.as_value()["code"], "WORKSPACE_MAINTENANCE");
        assert_eq!(err.as_value()["details"]["boundary"], "reset_marker");
        assert_eq!(
            err.as_value()["details"]["recovery"]["action"],
            "resume_maintenance"
        );

        let resumed = fixture.run(&[
            "reset",
            "--all",
            "--yes",
            "--if-workspace-uuid",
            &ws_uuid,
            "--idempotency-key",
            "dirws003-resume-reset-key",
        ]);
        assert_eq!(resumed["command"], "workspace.reset_all");
        assert_eq!(resumed["workspace"]["uuid"], target_uuid);
        assert!(!runtime.join("reset-all.marker").exists());
        assert!(!runtime.join("maintenance-intent.json").exists());
    }

    // 2. Interrupted kind-tagged v3 removal marker recovery.
    {
        let fixture = Fixture::new();
        let manifest_digest =
            fixture.run(&["version", "--identity"])["result"]["contract_manifest_digest"]
                .as_str()
                .unwrap()
                .to_owned();
        let init = fixture.run(&["init", "--idempotency-key", "dirws003-rec-remove-init"]);
        let ws_uuid = init["workspace"]["uuid"].as_str().unwrap().to_owned();
        let ws_root = init["workspace"]["root"].as_str().unwrap().to_owned();
        let ws_show = fixture.run(&["workspace", "show"])["result"].clone();

        let root_identity = json!({
            "workspace_kind": "git_worktree",
            "root_path_bytes_base64url": base64url_no_pad(ws_root.as_bytes()),
            "common_dir_identity": ws_show["git_common_fingerprint"],
            "worktree_admin_identity": ws_show["git_worktree_fingerprint"],
        });
        let req = json!({"workspace_uuid": ws_uuid, "force": true});
        let req_digest = sha256_canonical(&json!({
            "command": "workspace.remove",
            "root_identity": root_identity,
            "confirmed": true,
            "request": req,
        }));
        let removal_marker = json!({
            "schema": "podway.workspace-removal-marker/v3",
            "operation_id": "33333333-3333-4333-8333-333333333331",
            "idempotency_key": "dirws003-resume-remove-key",
            "request_digest": req_digest,
            "response_request_id": "33333333-3333-4333-8333-333333333331",
            "workspace_uuid": ws_uuid,
            "request": req,
            "root_identity": root_identity,
            "contract_manifest_digest": manifest_digest,
            "created_at": "2026-12-08T11:01:00.000Z",
            "command": "workspace.remove",
            "phase": "prepared",
        });
        let runtime = fixture.0.join(".podway/runtime");
        fs::write(
            runtime.join("removal.marker"),
            canonicalize_json_v1(&removal_marker).unwrap(),
        )
        .unwrap();

        let status_out = fixture.raw_output(&["--json", "status"]);
        assert_eq!(status_out.status.code(), Some(4));
        let err: ErrorEnvelopeV2 = serde_json::from_slice(&status_out.stdout).unwrap();
        assert_eq!(err.as_value()["code"], "WORKSPACE_MAINTENANCE");
        assert_eq!(err.as_value()["details"]["boundary"], "removal_marker");
        assert_eq!(
            err.as_value()["details"]["recovery"]["action"],
            "resume_maintenance"
        );

        let resumed = fixture.run(&[
            "workspace",
            "remove",
            "--force",
            "--yes",
            "--if-workspace-uuid",
            &ws_uuid,
            "--idempotency-key",
            "dirws003-resume-remove-key",
        ]);
        assert_eq!(resumed["command"], "workspace.remove");
        assert!(!fixture.0.join(".podway").exists());
    }
}

#[test]
fn dirws003_cli_prior_schema_marker_takes_precedence_over_generation_17_store_without_shm() {
    let markers_doc: Value = serde_json::from_str(GEN17_INTERRUPTED_MARKERS_JSON).unwrap();
    for checkpointed in [true, false] {
        let fixture = Fixture::new();
        materialize_gen17_witness(&fixture, checkpointed);
        let runtime = fixture.0.join(".podway/runtime");
        let marker_bytes =
            canonicalize_json_v1(&markers_doc["markers"]["reset-all.marker"]).unwrap();
        fs::write(runtime.join("reset-all.marker"), marker_bytes.as_bytes()).unwrap();
        let before = fixture.podway_snapshot();

        let output = fixture.raw_output(&["--json", "status"]);
        assert_eq!(
            output.status.code(),
            Some(4),
            "checkpointed={checkpointed}: {output:?}"
        );
        let error: ErrorEnvelopeV2 = serde_json::from_slice(&output.stdout).unwrap();
        let err = error.as_value();
        assert_eq!(err["code"], "WORKSPACE_MAINTENANCE");
        assert_eq!(
            err["details"]["schema"],
            "podway.workspace-maintenance-details/v2"
        );
        assert_eq!(err["details"]["boundary"], "reset_marker");
        assert_eq!(err["details"]["recovery"]["action"], "diagnose_writer");
        fixture.assert_podway_snapshot(&before);
        assert!(!runtime.join("state.sqlite3-shm").exists());
        assert!(!runtime.join("maintenance.lock").exists());
    }
}

#[test]
fn dirws003_cli_kind_conflict_directory_store_in_git_fixture_returns_workspace_id_conflict() {
    let fixture = Fixture::new();
    fixture.run(&["init", "--idempotency-key", "dirws003-kind-conflict-init"]);
    let db_path = fixture.0.join(".podway/runtime/state.sqlite3");
    let dir_fp = format!("sha256:{}", "f".repeat(64));
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute(
            "UPDATE workspace_state SET workspace_kind = 'directory', git_common_fingerprint = NULL, git_worktree_fingerprint = NULL, directory_root_fingerprint = ?1 WHERE singleton = 1",
            [dir_fp],
        )
        .unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    }

    let output = fixture.raw_output(&["--json", "status"]);
    assert_eq!(output.status.code(), Some(5));
    let error: ErrorEnvelopeV2 = serde_json::from_slice(&output.stdout).unwrap();
    let err = error.as_value();
    assert_eq!(err["code"], "WORKSPACE_ID_CONFLICT");
    assert!(
        err["message"]
            .as_str()
            .unwrap()
            .contains("Do not run reset --all"),
        "expected kind-conflict reset warning in message: {err}"
    );
}
