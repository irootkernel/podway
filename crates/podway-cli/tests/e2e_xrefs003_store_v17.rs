//! XREFS-003 real CLI end-to-end verification for Store generation 17 and frozen
//! generation-16 refusal (both checkpointed main-header and WAL-only no-SHM layouts).

use std::fs;

use podway_protocol::ErrorEnvelopeV2;
use rusqlite::Connection;

use super::cli_fixture::Fixture;

const GEN16_POPULATED_SQL: &str =
    include_str!("../../../tests/fixtures/storage/direct-v16/generation-16-populated.sql");

const LEGACY_STATUS_16_JSON: &str = concat!(
    r#"{"code":"LEGACY_RUNTIME_STATE_UNSUPPORTED","command":"session.status","details":{"markers":[],"recovery":{"action":"reset_legacy_state","argv":["podway","--json","reset","--all","--yes","--idempotency-key","<new-idempotency-key>"],"command":"workspace.reset_all","reason":"Replace <new-idempotency-key> with a fresh caller-owned key, then explicitly reset unsupported older runtime state.","requires_explicit_authorization":true},"schema":"podway.legacy-runtime-state-unsupported-details/v3","store_schema_version":16},"exit_code":5,"generated_at":"<generated_at>","message":"Older workspace state requires an explicitly confirmed reset before initializing a current Store.","request_id":"<request_id>","retryable":false,"schema":"podway.error/v2"}"#,
    "\n",
);

fn materialize_gen16_witness(fixture: &Fixture, checkpointed: bool) {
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
    connection.execute_batch(GEN16_POPULATED_SQL).unwrap();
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
        let staged_wal = staging.0.join("state.sqlite3-wal");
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

#[test]
fn xrefs003_cli_refuses_frozen_generation_16_fixture_byte_identically_without_shm() {
    for checkpointed in [true, false] {
        let fixture = Fixture::new();
        materialize_gen16_witness(&fixture, checkpointed);
        let runtime = fixture.0.join(".podway/runtime");
        let before = fixture.podway_snapshot();

        for args in [
            &["--json", "status"][..],
            &["--contract-generation", "2", "--json", "status"],
        ] {
            let output = fixture.raw_output(args);
            assert_eq!(
                output.status.code(),
                Some(5),
                "checkpointed={checkpointed} {args:?}: {output:?}"
            );
            assert!(
                output.stderr.is_empty(),
                "checkpointed={checkpointed} {args:?}: {output:?}"
            );
            let envelope = serde_json::from_slice::<ErrorEnvelopeV2>(&output.stdout).unwrap();
            let mut actual = String::from_utf8(output.stdout).unwrap();
            for field in ["request_id", "generated_at"] {
                let value = envelope.as_value()[field].as_str().unwrap();
                actual = actual.replace(
                    &format!(r#""{field}":"{value}""#),
                    &format!(r#""{field}":"<{field}>""#),
                );
            }
            assert_eq!(
                actual, LEGACY_STATUS_16_JSON,
                "checkpointed={checkpointed} {args:?}"
            );
            fixture.assert_podway_snapshot(&before);
            assert!(!runtime.join("state.sqlite3-shm").exists());
        }

        let human = fixture.raw_output(&["status"]);
        assert_eq!(human.status.code(), Some(5), "{human:?}");
        assert!(human.stdout.is_empty(), "{human:?}");
        fixture.assert_podway_snapshot(&before);
        assert!(!runtime.join("state.sqlite3-shm").exists());
        assert_eq!(
            String::from_utf8(human.stderr).unwrap(),
            concat!(
                "error: LEGACY_RUNTIME_STATE_UNSUPPORTED: Older workspace state requires an explicitly confirmed reset before initializing a current Store.\n",
                "reason: Replace <new-idempotency-key> with a fresh caller-owned key, then explicitly reset unsupported older runtime state.\n",
                "hint: stored Store generation: 16\n",
                "hint: to keep history, finish or abandon the session with its original writer: Podway v0.2.18 through v0.2.19\n",
                "hint: with a verified v0.2.19 binary, --contract-generation 2 --json observe may name the writer release; otherwise use retained provenance\n",
                "hint: reset --all destroys current and retained history and requires explicit authorization\n",
            ),
            "checkpointed={checkpointed}"
        );
    }
}

#[test]
fn xrefs003_cli_explicit_reset_replaces_frozen_generation_16_with_working_generation_17() {
    let fixture = Fixture::new();
    materialize_gen16_witness(&fixture, true);

    let reset = fixture.run(&[
        "reset",
        "--all",
        "--yes",
        "--idempotency-key",
        "xrefs003-reset-gen16",
    ]);
    assert_eq!(reset["command"], "workspace.reset_all");

    let db_path = fixture.0.join(".podway/runtime/state.sqlite3");
    let conn = Connection::open(&db_path).unwrap();
    let version: u32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 17);
    let table_exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'successor_session_context_refs'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(table_exists, 1);
    drop(conn);

    let started = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Fresh generation 17 session",
        "--idempotency-key",
        "xrefs003-start-gen17",
    ]);
    assert_eq!(started["command"], "session.start");
    let status = fixture.run(&["status"]);
    assert_eq!(status["session"]["lifecycle"], "prepared");
}

fn seed_gen17_workspace_with_current_and_archived_refs(fixture: &Fixture) -> String {
    let init = fixture.run(&["init", "--idempotency-key", "xrefs003-seed-init"]);
    let workspace_uuid = init["workspace"]["uuid"].as_str().unwrap().to_owned();

    let s1 = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Archived session with refs",
        "--idempotency-key",
        "xrefs003-seed-start-1",
    ]);
    let s1_id = s1["result"]["session_id"].as_str().unwrap().to_owned();
    fixture.run(&["begin", "--idempotency-key", "xrefs003-seed-begin-1"]);
    fixture.run(&[
        "cancel",
        "--reason",
        "Finish session 1 for archival.",
        "--idempotency-key",
        "xrefs003-seed-cancel-1",
    ]);
    fixture.run(&[
        "disposition",
        "not-required",
        "--reason",
        "No external handoff owed.",
        "--idempotency-key",
        "xrefs003-seed-disp-1",
    ]);

    let s2 = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Current session with refs",
        "--idempotency-key",
        "xrefs003-seed-start-2",
    ]);
    let s2_id = s2["result"]["session_id"].as_str().unwrap().to_owned();
    fixture.run(&["begin", "--idempotency-key", "xrefs003-seed-begin-2"]);

    let db_path = fixture.0.join(".podway/runtime/state.sqlite3");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    conn.execute(
        "INSERT INTO successor_session_context_refs (session_id, ordinal, ref_value) VALUES (?1, 1, 'aq:gul:task:ARCH-1')",
        [&s1_id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO successor_session_context_refs (session_id, ordinal, ref_value) VALUES (?1, 1, 'aq:gul:task:CUR-1')",
        [&s2_id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO successor_session_context_refs (session_id, ordinal, ref_value) VALUES (?1, 2, 'aq:gul:epic:XREFS')",
        [&s2_id],
    )
    .unwrap();
    let total: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM successor_session_context_refs",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(total, 3);
    drop(conn);

    // Confirm real CLI reads & doctor admit the populated generation-17 Store cleanly.
    let doctor = fixture.run(&["doctor"]);
    assert_eq!(doctor["command"], "workspace.doctor");
    assert_eq!(doctor["result"]["healthy"], true);
    workspace_uuid
}

#[test]
fn xrefs003_cli_runtime_reset_and_workspace_remove_destroy_context_refs() {
    // 1. Real CLI `reset --all --yes` destroys both current and archived context ref rows.
    let reset_fixture = Fixture::new();
    seed_gen17_workspace_with_current_and_archived_refs(&reset_fixture);
    let reset = reset_fixture.run(&[
        "reset",
        "--all",
        "--yes",
        "--idempotency-key",
        "xrefs003-real-reset-all",
    ]);
    assert_eq!(reset["command"], "workspace.reset_all");
    let db_path = reset_fixture.0.join(".podway/runtime/state.sqlite3");
    let conn = Connection::open(&db_path).unwrap();
    let version: u32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 17);
    let remaining_refs: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM successor_session_context_refs",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining_refs, 0);
    drop(conn);

    // 2. Real CLI `workspace remove --force --yes` destroys the workspace and all ref rows.
    let remove_fixture = Fixture::new();
    let ws_uuid = seed_gen17_workspace_with_current_and_archived_refs(&remove_fixture);
    let removed = remove_fixture.run(&[
        "workspace",
        "remove",
        "--force",
        "--yes",
        "--if-workspace-uuid",
        &ws_uuid,
        "--idempotency-key",
        "xrefs003-real-workspace-remove",
    ]);
    assert_eq!(removed["command"], "workspace.remove");
    assert!(!remove_fixture.0.join(".podway").exists());
}
