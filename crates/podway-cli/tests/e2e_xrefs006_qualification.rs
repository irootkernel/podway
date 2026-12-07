//! XREFS-006 integrated multi-process qualification suite:
//! 1. Neutral-directory handshake admission (`version --json --identity` + `--read-schemas`),
//!    pre-workspace fail-closed `--context-ref`, writer `start` with mixed explicit + ambient refs
//!    (safe, handle-bearing, unrecognized kind, duplicate dedup, invalid drop diagnostic),
//!    bidirectional exact replay invariance (ADR-0046 R5-09), write-free fenced observer reads in
//!    both Contract Generation 1 and Generation 2 with default-**H** remote sensitivity projection
//!    (R5-05), zero-leakage audit across public reads + SQLite `operational_journal` /
//!    `mutation_outcomes`, and full multi-session retention & cascade removal (`preserve`,
//!    `delete`, auto-archive + `archive purge`, `reset --all`, `workspace remove`).
//! 2. Frozen Store generation-16 upgrade qualification end-to-end: byte-identical no-SHM refusal
//!    across `status`, `--contract-generation 2 --json observe`, `--json context show`, and
//!    `--json start --context-ref ...` with tracked & untracked sentinel files untouched, followed
//!    by explicit `reset --all --yes` and fresh generation-17 ref recording + `context show`.

use std::{
    ffi::OsString,
    fs,
    os::unix::ffi::OsStringExt,
    path::Path,
    process::{Command, Output, Stdio},
};

use podway_core::ContextRefV1;
use podway_protocol::{ErrorEnvelopeV2, OutputEnvelopeV4, validate_command_result_v2};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

use super::cli_fixture::{
    Fixture, GuardedChild, assert_packaged_fixture, bounded_output, podway_binary,
};

const GEN16_POPULATED_SQL: &str =
    include_str!("../../../tests/fixtures/storage/direct-v16/generation-16-populated.sql");
const GEN16_FIXTURE_WORKSPACE_UUID: &str = "b3990993-c6c9-4cc0-81fb-64ee1bea7dfb";
const SMALL_CHANGE_V3_YAML: &str = include_str!("../../../assets/presets/small-change-v3.yaml");
const CONTRACT_MANIFEST_JSON: &str = include_str!("../../../contracts/contract-manifest-v2.json");

const DELEGATION_ROLE_DIGEST: &str =
    "sha256:1111111111111111111111111111111111111111111111111111111111111111";

fn clear_git_env(command: &mut Command) {
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(&key);
        }
    }
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
}

fn run_git_isolated(dir: &Path, args: &[&str]) {
    let mut command = Command::new("git");
    clear_git_env(&mut command);
    command
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Podway Qualification")
        .env("GIT_AUTHOR_EMAIL", "qual@podway.invalid")
        .env("GIT_COMMITTER_NAME", "Podway Qualification")
        .env("GIT_COMMITTER_EMAIL", "qual@podway.invalid")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = command.spawn().unwrap();
    let out = bounded_output(GuardedChild::new(child), args);
    assert!(
        out.status.success(),
        "isolated git {args:?} failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn run_local(dir: &Path, args: &[&str]) -> Output {
    assert_packaged_fixture(dir);
    let mut command = Command::new(podway_binary());
    clear_git_env(&mut command);
    let child = command
        .args(args)
        .current_dir(dir)
        .env_remove("HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("AQUARIUM_CONTEXT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    bounded_output(GuardedChild::new(child), args)
}

fn run_worktree(dir: &Path, args: &[&str], ambient: Option<&[u8]>) -> Output {
    assert_packaged_fixture(dir);
    let mut command = Command::new(podway_binary());
    clear_git_env(&mut command);
    command
        .arg("--worktree")
        .arg(dir)
        .args(args)
        .current_dir(dir)
        .env_remove("HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("AQUARIUM_CONTEXT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(raw) = ambient {
        command.env("AQUARIUM_CONTEXT", OsString::from_vec(raw.to_vec()));
    }
    let child = command.spawn().unwrap();
    bounded_output(GuardedChild::new(child), args)
}

fn audit_sqlite_zero_leakage(db_path: &Path, canaries: &[&str]) {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut journal_stmt = conn
        .prepare("SELECT event_name, summary, COALESCE(details_json, '') FROM operational_journal")
        .unwrap();
    let journal_rows: Vec<(String, String, String)> = journal_stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(!journal_rows.is_empty());
    for (event_name, summary, details_json) in &journal_rows {
        for canary in canaries {
            assert!(
                !event_name.contains(canary)
                    && !summary.contains(canary)
                    && !details_json.contains(canary),
                "operational_journal row leaked canary {canary:?}"
            );
        }
    }

    let mut outcome_stmt = conn
        .prepare("SELECT command_name, response_json FROM mutation_outcomes")
        .unwrap();
    let outcome_rows: Vec<(String, String)> = outcome_stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(!outcome_rows.is_empty());
    for (command_name, response_json) in &outcome_rows {
        for canary in canaries {
            assert!(
                !command_name.contains(canary) && !response_json.contains(canary),
                "mutation_outcomes row for {command_name} leaked canary {canary:?}"
            );
        }
    }
}

fn parse_success(output: &Output, expect_empty_stderr: bool) -> Value {
    assert_eq!(
        output.status.code(),
        Some(0),
        "expected exit 0, got {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    if expect_empty_stderr {
        assert!(
            output.stderr.is_empty(),
            "unexpected stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    OutputEnvelopeV4::from_value(value.clone()).expect("valid Output v4 envelope");
    value
}

fn parse_error(output: &Output, expected_exit: i32, expected_code: &str) -> Value {
    assert_eq!(
        output.status.code(),
        Some(expected_exit),
        "expected exit {expected_exit}, got {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(
        output.stderr.is_empty(),
        "unexpected stderr in JSON error mode: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    ErrorEnvelopeV2::from_value(value.clone()).expect("valid Error v2 envelope");
    assert_eq!(value["code"], expected_code, "{value}");
    value
}

fn assert_context_result(
    envelope: &Value,
    workspace_uuid: &str,
    session_id: &str,
    location: &str,
    expected_refs: &[&str],
) {
    assert_eq!(envelope["schema"], "podway.output/v4");
    assert_eq!(envelope["command"], "session.context");
    assert!(envelope.get("session").is_none());
    assert_eq!(envelope["workspace"]["uuid"], workspace_uuid);

    let result = &envelope["result"];
    validate_command_result_v2("session.context", result)
        .expect("closed podway.session-context-result/v1");
    assert_eq!(result["schema"], "podway.session-context-result/v1");
    assert_eq!(result["workspace"], workspace_uuid);
    assert_eq!(result["session"], session_id);
    assert_eq!(result["session_location"], location);
    assert_eq!(
        result["session_ref"],
        format!("aq:podway:session:{session_id}")
    );
    let refs: Vec<&str> = result["context_refs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry.as_str().unwrap())
        .collect();
    assert_eq!(refs, expected_refs);
}

fn read_store_counters(db_path: &Path) -> (i64, i64) {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let seq: i64 = conn
        .query_row(
            "SELECT next_workspace_sequence FROM workspace_state WHERE singleton = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let journal: i64 = conn
        .query_row("SELECT COUNT(*) FROM operational_journal", [], |row| {
            row.get(0)
        })
        .unwrap();
    (seq, journal)
}

fn stored_ref_count(db_path: &Path, session_id: Option<&str>) -> i64 {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    match session_id {
        Some(id) => conn
            .query_row(
                "SELECT COUNT(*) FROM successor_session_context_refs WHERE session_id = ?1",
                [id],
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
        assert_eq!(checkpoint, (0, 0, 0));
        let main_bytes = fs::read(&staged_db).unwrap();
        assert_eq!(
            u32::from_be_bytes(main_bytes[60..64].try_into().unwrap()),
            16
        );
    } else {
        let main_bytes = fs::read(&staged_db).unwrap();
        assert_eq!(
            u32::from_be_bytes(main_bytes[60..64].try_into().unwrap()),
            0
        );
    }

    let podway_dir = fixture.0.join(".podway");
    let runtime = podway_dir.join("runtime");
    fs::create_dir_all(&runtime).unwrap();
    fs::write(
        podway_dir.join("config.yaml"),
        "schema: podway.workspace/v3\nprocedure_paths:\n  - .podway/procedures\n",
    )
    .unwrap();
    fs::write(
        podway_dir.join(".gitignore"),
        "# generation-16 upgrade sentinel\nruntime/\n",
    )
    .unwrap();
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
fn xrefs006_integrated_writer_observer_lifecycle_and_sensitivity_qualification() {
    const SAFE_TASK_REF: &str = "aq:gul:task:QUAL-CANARY-TASK-006";
    const SAFE_COMMIT_REF: &str = "aq:git:commit:0123456789abcdef0123456789abcdef01234567";
    const HANDLE_REF: &str = "aq:haepari:lock-request:req-qual-001";
    const UNKNOWN_KIND_REF: &str = "aq:customtool:opaque-handle:qual-unknown-1";
    const INVALID_AMBIENT_CANARY: &str = "bad-ref-QUAL-DROPPED-CANARY-901";

    // 1. Neutral-directory handshake admission (`version --json --identity` + `--read-schemas`).
    let neutral_path =
        std::env::temp_dir().join(format!("podway-xrefs006-neutral-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&neutral_path).unwrap();
    let neutral = Fixture(neutral_path.canonicalize().unwrap());

    let identity_env = parse_success(
        &run_local(&neutral.0, &["version", "--json", "--identity"]),
        true,
    );
    let profile_env = parse_success(
        &run_local(&neutral.0, &["version", "--json", "--read-schemas"]),
        true,
    );
    assert_eq!(identity_env["command"], "version");
    assert_eq!(profile_env["command"], "version");
    assert!(identity_env.get("workspace").is_none());
    assert!(profile_env.get("workspace").is_none());

    let identity = &identity_env["result"];
    let profile = &profile_env["result"];
    assert_eq!(identity["schema"], "podway.version-result/v2");
    assert_eq!(profile["schema"], "podway.read-profile-result/v1");

    let manifest: Value = serde_json::from_str(CONTRACT_MANIFEST_JSON).unwrap();
    assert_eq!(identity["product"], manifest["product"]);
    assert_eq!(identity["version"], concat!("v", env!("CARGO_PKG_VERSION")));
    assert_eq!(
        identity["contract_manifest_schema"],
        manifest["schema_version"]
    );
    assert_eq!(identity["contract_manifest_digest"], manifest["digest"]);
    for field in [
        "product",
        "version",
        "contract_manifest_schema",
        "contract_manifest_digest",
    ] {
        assert_eq!(
            identity[field], profile[field],
            "handshake mismatch on {field}"
        );
    }

    let reads = profile["read_schemas"].as_array().unwrap();
    assert_eq!(reads.len(), 36, "expected 36 active read-profile rows");
    assert_eq!(
        reads.iter().filter(|row| row["remote"] == true).count(),
        15,
        "expected 15 remote-eligible read-profile rows"
    );
    let context_row = reads
        .iter()
        .find(|row| row["route"] == "session.context" && row["command"] == "context show")
        .expect("R5-11 capability signal (session.context, context show) must be enrolled");
    assert_eq!(
        *context_row,
        json!({
            "command": "context show",
            "route": "session.context",
            "target": "worktree",
            "remote": true,
            "local_effects": ["lock"],
            "selector": "contract_generation",
            "variants": [
                {
                    "schema": "podway.session-context-result/v1",
                    "selector_value": null
                }
            ]
        })
    );
    drop(neutral);

    // 2. Pre-workspace fail-closed explicit `--context-ref` rejection before `init`, then `init`.
    let fixture = Fixture::new();
    const PRE_INIT_CANARY: &str = "PRE-INIT-INVALID-CANARY-777";
    let pre_init_bad = run_worktree(
        &fixture.0,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Fail closed before init",
            "--context-ref",
            PRE_INIT_CANARY,
            "--idempotency-key",
            "qual-pre-init-bad",
        ],
        Some(b"{corrupt-ambient-must-not-be-read"),
    );
    let pre_init_err = parse_error(&pre_init_bad, 2, "REQUEST_INVALID");
    assert_eq!(pre_init_err["command"], "session.start");
    assert!(!String::from_utf8_lossy(&pre_init_bad.stdout).contains(PRE_INIT_CANARY));
    assert!(!fixture.0.join(".podway").exists());

    let init = fixture.run(&["init", "--idempotency-key", "qual-init"]);
    let workspace_uuid = init["workspace"]["uuid"].as_str().unwrap().to_owned();

    // Prepare a delegated variant of `small-change-v3` so step 6 exercises `delegation package`.
    let inspect_target = "    - id: inspect\n      use: inspect-change\n";
    assert_eq!(SMALL_CHANGE_V3_YAML.matches(inspect_target).count(), 1);
    let delegated_yaml = SMALL_CHANGE_V3_YAML.replacen(
        inspect_target,
        &format!(
            "{inspect_target}      delegation:\n        binding_ref: qual-binding\n        role_ref: qual-worker\n        role_snapshot_digest: {DELEGATION_ROLE_DIGEST}\n        max_rounds: 2\n        after_accept: release\n"
        ),
        1,
    );
    fs::write(
        fixture.0.join("delegated-small-change-v3.yaml"),
        &delegated_yaml,
    )
    .unwrap();
    let preview = fixture.run(&["procedure", "preview", "delegated-small-change-v3.yaml"]);
    let proc_digest = preview["result"]["digest"].as_str().unwrap().to_owned();

    // 3. Writer starts S1 with explicit `--context-ref` + ambient `AQUARIUM_CONTEXT` containing
    //    mixed refs: allowlisted safe refs, handle-bearing foreign ref, unrecognized (tool, kind),
    //    duplicate ref (silent dedup), and one invalid ambient entry.
    let s1_ambient = json!({
        "v": 1,
        "extra_ignored": true,
        "refs": [
            SAFE_COMMIT_REF,
            SAFE_TASK_REF,
            INVALID_AMBIENT_CANARY,
            UNKNOWN_KIND_REF
        ]
    })
    .to_string();

    let s1_out = run_worktree(
        &fixture.0,
        &[
            "--json",
            "start",
            "--procedure",
            "delegated-small-change-v3.yaml",
            "--expect-procedure-digest",
            &proc_digest,
            "--task",
            "Qualification S1",
            "--context-ref",
            SAFE_TASK_REF,
            "--context-ref",
            HANDLE_REF,
            "--context-ref",
            SAFE_TASK_REF,
            "--idempotency-key",
            "qual-start-s1",
        ],
        Some(s1_ambient.as_bytes()),
    );
    let s1_env = parse_success(&s1_out, false);
    assert_eq!(s1_env["command"], "session.start");
    assert_eq!(s1_env["warnings"], json!([]));
    assert!(
        s1_env["result"].get("context_refs").is_none(),
        "start stdout shape must remain unchanged"
    );
    let s1_stdout_text = String::from_utf8(s1_out.stdout.clone()).unwrap();
    assert_eq!(s1_stdout_text.lines().count(), 1);
    let s1_stderr_text = String::from_utf8(s1_out.stderr.clone()).unwrap();
    assert_eq!(
        s1_stderr_text,
        "podway: dropped AQUARIUM_CONTEXT refs (non_string=0, invalid=1, overflow=0)\n"
    );
    assert!(!s1_stderr_text.contains(INVALID_AMBIENT_CANARY));
    assert!(!s1_stderr_text.contains(HANDLE_REF));
    let s1_id = s1_env["session"]["id"].as_str().unwrap().to_owned();
    let expected_s1_refs = [SAFE_TASK_REF, HANDLE_REF, SAFE_COMMIT_REF, UNKNOWN_KIND_REF];

    // 4. Bidirectional exact replay on S1 with swapped/different refs & ambient inputs:
    //    4a. Replay with valid ambient + different explicit refs -> 0 stderr, byte-identical stdout.
    let replay_valid_out = run_worktree(
        &fixture.0,
        &[
            "--json",
            "start",
            "--procedure",
            "delegated-small-change-v3.yaml",
            "--expect-procedure-digest",
            &proc_digest,
            "--task",
            "Qualification S1",
            "--context-ref",
            "aq:gul:task:REPLAY-SWAPPED-1",
            "--idempotency-key",
            "qual-start-s1",
        ],
        Some(br#"{"v":1,"refs":["aq:gul:epic:REPLAY-AMBIENT-1"]}"#),
    );
    parse_success(&replay_valid_out, true);
    assert_eq!(
        replay_valid_out.stdout, s1_out.stdout,
        "replay with valid ambient must return byte-identical stdout"
    );

    //    4b. Replay with invalid ambient + different explicit ref -> 1 stderr line, byte-identical stdout.
    let replay_invalid_out = run_worktree(
        &fixture.0,
        &[
            "--json",
            "start",
            "--procedure",
            "delegated-small-change-v3.yaml",
            "--expect-procedure-digest",
            &proc_digest,
            "--task",
            "Qualification S1",
            "--context-ref",
            "aq:gul:task:REPLAY-SWAPPED-2",
            "--idempotency-key",
            "qual-start-s1",
        ],
        Some(b"{not-json-on-replay"),
    );
    parse_success(&replay_invalid_out, false);
    assert_eq!(
        String::from_utf8(replay_invalid_out.stderr.clone()).unwrap(),
        "podway: ignored AQUARIUM_CONTEXT (reason=invalid_json)\n"
    );
    assert_eq!(
        replay_invalid_out.stdout, s1_out.stdout,
        "replay with invalid ambient must return byte-identical stdout"
    );

    // 5. Observer reads `context show` in both Contract Generation 1 and Generation 2 (fenced, with
    //    corrupt `AQUARIUM_CONTEXT` in observer env -> zero stderr!), proving write-free invariance
    //    both BEFORE checkpointing (with WAL/SHM sidecars present) and AFTER checkpointing (with
    //    WAL/SHM absent), plus default-H observer remote projection per observer-consumer-contract.md.
    let db_path = fixture.0.join(".podway/runtime/state.sqlite3");
    let runtime_dir = fixture.0.join(".podway/runtime");
    let corrupt_observer_ambient: &[u8] = b"\xff\xfe{corrupt-observer-env-CANARY-IGNORED}";

    // 5a. Active-sidecar window (before checkpoint): confirm WAL/SHM exist and verify write-free
    //     bytes/timestamps across both generations.
    assert!(
        runtime_dir.join("state.sqlite3-wal").exists(),
        "expected active WAL sidecar before checkpoint"
    );
    assert!(
        runtime_dir.join("state.sqlite3-shm").exists(),
        "expected active SHM sidecar before checkpoint"
    );
    let podway_before_active = fixture.podway_snapshot_with_timestamps();
    for generation in ["1", "2"] {
        let out = run_worktree(
            &fixture.0,
            &[
                "--contract-generation",
                generation,
                "--json",
                "context",
                "show",
                "--if-workspace-uuid",
                &workspace_uuid,
                "--if-session-id",
                &s1_id,
            ],
            Some(corrupt_observer_ambient),
        );
        let env = parse_success(&out, true);
        assert_context_result(&env, &workspace_uuid, &s1_id, "current", &expected_s1_refs);
    }
    fixture.assert_podway_snapshot(&podway_before_active);

    // 5b. Quiet post-checkpoint window (WAL and SHM absent): verify unchanged bytes, timestamps,
    //     absent sidecars, workspace sequence, and operational journal count.
    let (seq_before, journal_before) = {
        let conn = Connection::open(&db_path).unwrap();
        let seq: i64 = conn
            .query_row(
                "SELECT next_workspace_sequence FROM workspace_state WHERE singleton = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let journal: i64 = conn
            .query_row("SELECT COUNT(*) FROM operational_journal", [], |row| {
                row.get(0)
            })
            .unwrap();
        let checkpoint: (i64, i64, i64) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!(checkpoint, (0, 0, 0));
        (seq, journal)
    };
    assert!(!runtime_dir.join("state.sqlite3-wal").exists());
    assert!(!runtime_dir.join("state.sqlite3-shm").exists());
    let podway_before = fixture.podway_snapshot_with_timestamps();

    let mut gen2_context_env = Value::Null;
    for generation in ["1", "2"] {
        let out = run_worktree(
            &fixture.0,
            &[
                "--contract-generation",
                generation,
                "--json",
                "context",
                "show",
                "--if-workspace-uuid",
                &workspace_uuid,
                "--if-session-id",
                &s1_id,
            ],
            Some(corrupt_observer_ambient),
        );
        let env = parse_success(&out, true);
        assert_context_result(&env, &workspace_uuid, &s1_id, "current", &expected_s1_refs);
        if generation == "2" {
            gen2_context_env = env;
        }
    }

    assert!(!runtime_dir.join("state.sqlite3-wal").exists());
    assert!(!runtime_dir.join("state.sqlite3-shm").exists());
    fixture.assert_podway_snapshot(&podway_before);
    assert_eq!(
        read_store_counters(&db_path),
        (seq_before, journal_before),
        "observer context reads must not advance workspace sequence or operational journal"
    );

    // Test-local default-H remote projection per observer-consumer-contract.md:
    // example consumer-owned **T** allowlist withholds handle-bearing refs (ADR-0046 R5-05) and unrecognized kinds.
    let native_refs = gen2_context_env["result"]["context_refs"]
        .as_array()
        .unwrap();
    let (remote_refs, withheld): (Vec<&str>, Vec<&str>) = native_refs
        .iter()
        .map(|entry| entry.as_str().unwrap())
        .partition(|raw| {
            let parsed = ContextRefV1::parse(raw).unwrap();
            matches!(
                (parsed.tool(), parsed.kind()),
                ("gul", "task") | ("gul", "epic") | ("git", "commit") | ("mulgae", "run")
            )
        });
    assert_eq!(remote_refs, vec![SAFE_TASK_REF, SAFE_COMMIT_REF]);
    assert_eq!(withheld, vec![HANDLE_REF, UNKNOWN_KIND_REF]);
    let remote_projection = json!({
        "schema": gen2_context_env["result"]["schema"],
        "workspace": gen2_context_env["result"]["workspace"],
        "session": gen2_context_env["result"]["session"],
        "session_location": gen2_context_env["result"]["session_location"],
        "session_ref": gen2_context_env["result"]["session_ref"],
        "context_refs": remote_refs,
    });
    let remote_text = serde_json::to_string(&remote_projection).unwrap();
    assert!(!remote_text.contains("req-qual-001"));
    assert!(!remote_text.contains("haepari:lock-request"));
    assert!(!remote_text.contains("qual-unknown-1"));
    assert!(!remote_text.contains("customtool"));

    // 6. Audit `observe` (gen 1 & gen 2), `status --verbose`, `next`, `delegation package`
    //    (after `begin`), and SQLite `operational_journal` / `mutation_outcomes` for zero canary leakage.
    fixture.run(&["begin", "--idempotency-key", "qual-begin-s1"]);

    let audit_commands: &[(&str, &[&str])] = &[
        (
            "observe-gen1",
            &["--contract-generation", "1", "--json", "observe"],
        ),
        (
            "observe-gen2",
            &["--contract-generation", "2", "--json", "observe"],
        ),
        (
            "status-verbose",
            &[
                "--contract-generation",
                "2",
                "--json",
                "status",
                "--verbose",
            ],
        ),
        ("next", &["--contract-generation", "2", "--json", "next"]),
        (
            "delegation-package",
            &[
                "--contract-generation",
                "2",
                "--json",
                "delegation",
                "package",
            ],
        ),
    ];
    let canaries = [
        SAFE_TASK_REF,
        "QUAL-CANARY-TASK-006",
        SAFE_COMMIT_REF,
        HANDLE_REF,
        "req-qual-001",
        "haepari:lock-request",
        UNKNOWN_KIND_REF,
        "qual-unknown-1",
        "customtool",
        INVALID_AMBIENT_CANARY,
        "REPLAY-SWAPPED-1",
        "REPLAY-AMBIENT-1",
        "REPLAY-SWAPPED-2",
    ];
    for (label, args) in audit_commands {
        let out = run_worktree(&fixture.0, args, None);
        parse_success(&out, true);
        let text = String::from_utf8(out.stdout).unwrap();
        for canary in canaries {
            assert!(
                !text.contains(canary),
                "public read surface {label} leaked canary {canary:?}"
            );
        }
    }

    audit_sqlite_zero_leakage(&db_path, &canaries);

    // 7. Full multi-session lifecycle retention & cascade removal through real CLI binaries:
    //    7a. Replace S1 with S2 (`--on-existing preserve`) -> S1 archived, S2 current.
    let s2 = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Qualification S2 preserve",
        "--on-existing",
        "preserve",
        "--supersede-reason",
        "Archive S1 for retention proof",
        "--context-ref",
        "aq:gul:task:QUAL-S2",
        "--idempotency-key",
        "qual-start-s2",
    ]);
    let s2_id = s2["session"]["id"].as_str().unwrap().to_owned();

    let s1_archived = parse_success(
        &run_worktree(
            &fixture.0,
            &[
                "--json",
                "context",
                "show",
                "--session",
                &s1_id,
                "--archived",
            ],
            None,
        ),
        true,
    );
    assert_context_result(
        &s1_archived,
        &workspace_uuid,
        &s1_id,
        "archived",
        &expected_s1_refs,
    );
    let s2_current = parse_success(
        &run_worktree(&fixture.0, &["--json", "context", "show"], None),
        true,
    );
    assert_context_result(
        &s2_current,
        &workspace_uuid,
        &s2_id,
        "current",
        &["aq:gul:task:QUAL-S2"],
    );
    // Audit SQLite operational_journal & mutation_outcomes before S3 deletes S2's outcomes.
    audit_sqlite_zero_leakage(
        &db_path,
        &[
            SAFE_TASK_REF,
            "QUAL-CANARY-TASK-006",
            HANDLE_REF,
            UNKNOWN_KIND_REF,
            "QUAL-S2",
        ],
    );

    //    7b. Replace S2 with S3 (`--on-existing delete --yes`) -> S2 cascade-deleted, S1 intact.
    let s3 = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Qualification S3 delete",
        "--on-existing",
        "delete",
        "--yes",
        "--context-ref",
        "aq:gul:task:QUAL-S3",
        "--idempotency-key",
        "qual-start-s3",
    ]);
    let s3_id = s3["session"]["id"].as_str().unwrap().to_owned();

    parse_error(
        &run_worktree(
            &fixture.0,
            &[
                "--json",
                "context",
                "show",
                "--session",
                &s2_id,
                "--archived",
            ],
            None,
        ),
        1,
        "SESSION_ARCHIVE_NOT_FOUND",
    );
    assert_eq!(stored_ref_count(&db_path, Some(&s2_id)), 0);
    let s1_still_archived = parse_success(
        &run_worktree(
            &fixture.0,
            &[
                "--json",
                "context",
                "show",
                "--session",
                &s1_id,
                "--archived",
            ],
            None,
        ),
        true,
    );
    assert_context_result(
        &s1_still_archived,
        &workspace_uuid,
        &s1_id,
        "archived",
        &expected_s1_refs,
    );
    let s3_current = parse_success(
        &run_worktree(&fixture.0, &["--json", "context", "show"], None),
        true,
    );
    assert_context_result(
        &s3_current,
        &workspace_uuid,
        &s3_id,
        "current",
        &["aq:gul:task:QUAL-S3"],
    );

    //    7c. Cancel + dispose S3, auto-archive S3 by plain-starting S4 -> S3 archived, then `archive purge` removes S3.
    fixture.run(&["begin", "--idempotency-key", "qual-begin-s3"]);
    fixture.run(&[
        "cancel",
        "--reason",
        "Terminate S3 for auto-archive qualification.",
        "--idempotency-key",
        "qual-cancel-s3",
    ]);
    fixture.run(&[
        "disposition",
        "not-required",
        "--reason",
        "No external handoff owed.",
        "--idempotency-key",
        "qual-dispose-s3",
    ]);
    let s4_out = run_worktree(
        &fixture.0,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Qualification S4 auto-archive",
            "--context-ref",
            "aq:gul:task:QUAL-S4",
            "--idempotency-key",
            "qual-start-s4",
        ],
        Some(br#"{"v":1,"refs":["aq:gul:epic:QUAL-E4"]}"#),
    );
    let s4 = parse_success(&s4_out, true);
    let s4_id = s4["session"]["id"].as_str().unwrap().to_owned();

    // Valid-initial -> invalid-ambient exact replay direction (ADR-0046 R5-09):
    // byte-identical stdout, exactly 1 fixed stderr line, and S4's first recorded refs preserved.
    let s4_replay_invalid = run_worktree(
        &fixture.0,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Qualification S4 auto-archive",
            "--context-ref",
            "aq:gul:task:REPLAY-S4-IGNORED",
            "--idempotency-key",
            "qual-start-s4",
        ],
        Some(b"{not-json-on-valid-initial-replay"),
    );
    parse_success(&s4_replay_invalid, false);
    assert_eq!(
        String::from_utf8(s4_replay_invalid.stderr.clone()).unwrap(),
        "podway: ignored AQUARIUM_CONTEXT (reason=invalid_json)\n"
    );
    assert_eq!(
        s4_replay_invalid.stdout, s4_out.stdout,
        "valid-initial -> invalid-ambient replay must return byte-identical stdout"
    );
    let s4_current = parse_success(
        &run_worktree(&fixture.0, &["--json", "context", "show"], None),
        true,
    );
    assert_context_result(
        &s4_current,
        &workspace_uuid,
        &s4_id,
        "current",
        &["aq:gul:task:QUAL-S4", "aq:gul:epic:QUAL-E4"],
    );

    let s3_archived = parse_success(
        &run_worktree(
            &fixture.0,
            &[
                "--json",
                "context",
                "show",
                "--session",
                &s3_id,
                "--archived",
            ],
            None,
        ),
        true,
    );
    assert_context_result(
        &s3_archived,
        &workspace_uuid,
        &s3_id,
        "archived",
        &["aq:gul:task:QUAL-S3"],
    );

    let archive_list = fixture.run(&["archive", "list", "--limit", "10"]);
    let s3_archive_rev = archive_list["result"]["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["session_id"] == s3_id)
        .expect("S3 must appear in archive list")["session_revision"]
        .as_u64()
        .unwrap()
        .to_string();

    let purged = fixture.run(&[
        "archive",
        "purge",
        "--yes",
        "--session-id",
        &s3_id,
        "--if-session-revision",
        &s3_archive_rev,
        "--if-workspace-uuid",
        &workspace_uuid,
        "--idempotency-key",
        "qual-purge-s3",
    ]);
    assert_eq!(purged["result"]["purged"], true);
    parse_error(
        &run_worktree(
            &fixture.0,
            &[
                "--json",
                "context",
                "show",
                "--session",
                &s3_id,
                "--archived",
            ],
            None,
        ),
        1,
        "SESSION_ARCHIVE_NOT_FOUND",
    );
    assert_eq!(stored_ref_count(&db_path, Some(&s3_id)), 0);

    // S1 archived and S4 current remain intact after S3 purge.
    let s1_after_purge = parse_success(
        &run_worktree(
            &fixture.0,
            &[
                "--json",
                "context",
                "show",
                "--session",
                &s1_id,
                "--archived",
            ],
            None,
        ),
        true,
    );
    assert_context_result(
        &s1_after_purge,
        &workspace_uuid,
        &s1_id,
        "archived",
        &expected_s1_refs,
    );
    let s4_after_purge = parse_success(
        &run_worktree(&fixture.0, &["--json", "context", "show"], None),
        true,
    );
    assert_context_result(
        &s4_after_purge,
        &workspace_uuid,
        &s4_id,
        "current",
        &["aq:gul:task:QUAL-S4", "aq:gul:epic:QUAL-E4"],
    );

    // Repeat SQLite zero-leakage audit across S1-S4 replacement, auto-archive, and purge rows.
    let all_lifecycle_canaries = [
        SAFE_TASK_REF,
        "QUAL-CANARY-TASK-006",
        SAFE_COMMIT_REF,
        HANDLE_REF,
        "req-qual-001",
        "haepari:lock-request",
        UNKNOWN_KIND_REF,
        "qual-unknown-1",
        "customtool",
        INVALID_AMBIENT_CANARY,
        "REPLAY-SWAPPED-1",
        "REPLAY-AMBIENT-1",
        "REPLAY-SWAPPED-2",
        "QUAL-S2",
        "QUAL-S3",
        "QUAL-S4",
        "QUAL-E4",
        "REPLAY-S4-IGNORED",
    ];
    audit_sqlite_zero_leakage(&db_path, &all_lifecycle_canaries);

    //    7d. `reset --all --yes` destroys all remaining refs (and starts a clean empty workspace).
    let reset = fixture.run(&[
        "reset",
        "--all",
        "--yes",
        "--idempotency-key",
        "qual-reset-all",
    ]);
    assert_eq!(reset["command"], "workspace.reset_all");
    let reset_workspace_uuid = reset["workspace"]["uuid"].as_str().unwrap().to_owned();
    assert_eq!(stored_ref_count(&db_path, None), 0);
    parse_error(
        &run_worktree(&fixture.0, &["--json", "context", "show"], None),
        1,
        "SESSION_NOT_FOUND",
    );
    parse_error(
        &run_worktree(
            &fixture.0,
            &[
                "--json",
                "context",
                "show",
                "--session",
                &s1_id,
                "--archived",
            ],
            None,
        ),
        1,
        "SESSION_ARCHIVE_NOT_FOUND",
    );

    //    7e. Start S5 with a recorded ref so `workspace remove --force --yes` destroys live ref
    //        rows along with `.podway`.
    let s5 = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Qualification S5 before remove",
        "--context-ref",
        "aq:gul:task:QUAL-S5-REMOVE",
        "--idempotency-key",
        "qual-start-s5-remove",
    ]);
    let s5_id = s5["session"]["id"].as_str().unwrap().to_owned();
    assert_eq!(stored_ref_count(&db_path, Some(&s5_id)), 1);

    let removed = fixture.run(&[
        "workspace",
        "remove",
        "--force",
        "--yes",
        "--if-workspace-uuid",
        &reset_workspace_uuid,
        "--idempotency-key",
        "qual-workspace-remove",
    ]);
    assert_eq!(removed["command"], "workspace.remove");
    assert!(!fixture.0.join(".podway").exists());
}

#[test]
fn xrefs006_frozen_generation_16_upgrade_qualification_end_to_end() {
    const TRACKED_CONTENT: &[u8] = b"tracked sentinel content for generation-16 upgrade QA\n";
    const UNTRACKED_CONTENT: &[u8] = b"untracked sentinel content for generation-16 upgrade QA\n";
    const EXPECTED_GEN16_HINTS: &str = concat!(
        "error: LEGACY_RUNTIME_STATE_UNSUPPORTED: Older workspace state requires an explicitly confirmed reset before initializing a current Store.\n",
        "reason: Replace <new-idempotency-key> with a fresh caller-owned key, then explicitly reset unsupported older runtime state.\n",
        "hint: stored Store generation: 16\n",
        "hint: to keep history, finish or abandon the session with its original writer: Podway v0.2.18 through v0.2.19\n",
        "hint: with a verified v0.2.19 binary, --contract-generation 2 --json observe may name the writer release; otherwise use retained provenance\n",
        "hint: reset --all destroys current and retained history and requires explicit authorization\n",
    );

    for checkpointed in [true, false] {
        // 1. Materialize frozen generation-16 fixture into a standalone Git worktree with tracked
        //    and untracked sentinel files.
        let fixture = Fixture::new();
        let tracked_path = fixture.0.join("tracked-sentinel.txt");
        let untracked_path = fixture.0.join("untracked-sentinel.txt");
        fs::write(&tracked_path, TRACKED_CONTENT).unwrap();
        run_git_isolated(&fixture.0, &["add", "tracked-sentinel.txt"]);
        run_git_isolated(
            &fixture.0,
            &["commit", "--quiet", "-m", "Add tracked sentinel"],
        );
        fs::write(&untracked_path, UNTRACKED_CONTENT).unwrap();

        materialize_gen16_witness(&fixture, checkpointed);
        let runtime = fixture.0.join(".podway/runtime");
        let config_path = fixture.0.join(".podway/config.yaml");
        let gitignore_path = fixture.0.join(".podway/.gitignore");
        let config_before = fs::read(&config_path).unwrap();
        let gitignore_before = fs::read(&gitignore_path).unwrap();

        // 2. Snapshot `.podway` tree bytes and verify no `-shm` exists.
        let before = fixture.podway_snapshot();
        assert!(!runtime.join("state.sqlite3-shm").exists());

        // 3. Candidate CLI refuses `status`, `--contract-generation 2 --json observe`,
        //    `--json context show`, and `--json start ... --context-ref ...` with exit 5,
        //    `LEGACY_RUNTIME_STATE_UNSUPPORTED`, `v3` details (`store_schema_version: 16`),
        //    unchanged `.podway` bytes, zero `-shm`, and untouched sentinel files.
        let human_status = run_worktree(&fixture.0, &["status"], None);
        assert_eq!(
            human_status.status.code(),
            Some(5),
            "checkpointed={checkpointed}: {human_status:?}"
        );
        assert!(human_status.stdout.is_empty());
        assert_eq!(
            String::from_utf8(human_status.stderr).unwrap(),
            EXPECTED_GEN16_HINTS,
            "checkpointed={checkpointed}"
        );
        fixture.assert_podway_snapshot(&before);
        assert!(!runtime.join("state.sqlite3-shm").exists());
        assert_eq!(fs::read(&tracked_path).unwrap(), TRACKED_CONTENT);
        assert_eq!(fs::read(&untracked_path).unwrap(), UNTRACKED_CONTENT);

        let blocked_json_commands: &[(&str, &[&str])] = &[
            (
                "session.observe",
                &["--contract-generation", "2", "--json", "observe"],
            ),
            ("session.context", &["--json", "context", "show"]),
            (
                "session.start",
                &[
                    "--json",
                    "start",
                    "--preset",
                    "small-change-v3",
                    "--task",
                    "Blocked",
                    "--context-ref",
                    "aq:gul:task:BLOCKED",
                    "--idempotency-key",
                    "blocked-1",
                ],
            ),
        ];
        for (expected_command, args) in blocked_json_commands {
            let out = run_worktree(&fixture.0, args, None);
            let err = parse_error(&out, 5, "LEGACY_RUNTIME_STATE_UNSUPPORTED");
            assert_eq!(
                err["command"], *expected_command,
                "checkpointed={checkpointed} {args:?}: {err}"
            );
            assert_eq!(
                err["details"]["schema"],
                "podway.legacy-runtime-state-unsupported-details/v3"
            );
            assert_eq!(err["details"]["store_schema_version"], 16);
            assert!(
                !String::from_utf8_lossy(&out.stdout).contains("BLOCKED"),
                "blocked start refusal must not echo context ref value"
            );
            fixture.assert_podway_snapshot(&before);
            assert!(!runtime.join("state.sqlite3-shm").exists());
            assert_eq!(fs::read(&tracked_path).unwrap(), TRACKED_CONTENT);
            assert_eq!(fs::read(&untracked_path).unwrap(), UNTRACKED_CONTENT);
        }

        // 4. Explicit `reset --all --yes` initializes fresh generation-17 Store with a fresh
        //    workspace UUID, replays byte-identically on exact retry, leaves no old session
        //    current, and preserves tracked/untracked sentinels plus `.podway/config.yaml` and
        //    `.podway/.gitignore`.
        let reset_args = [
            "--json",
            "reset",
            "--all",
            "--yes",
            "--idempotency-key",
            "qual-reset-gen16",
        ];
        let reset_out = run_worktree(&fixture.0, &reset_args, None);
        let reset = parse_success(&reset_out, true);
        assert_eq!(reset["command"], "workspace.reset_all");
        let workspace_uuid = reset["workspace"]["uuid"].as_str().unwrap().to_owned();
        assert_ne!(
            workspace_uuid, GEN16_FIXTURE_WORKSPACE_UUID,
            "explicit reset must allocate a fresh workspace UUID distinct from the gen-16 fixture"
        );
        let reset_replay_out = run_worktree(&fixture.0, &reset_args, None);
        parse_success(&reset_replay_out, true);
        assert_eq!(
            reset_replay_out.stdout, reset_out.stdout,
            "exact replay of explicit gen-16 reset must return byte-identical stdout"
        );
        assert_eq!(fs::read(&tracked_path).unwrap(), TRACKED_CONTENT);
        assert_eq!(fs::read(&untracked_path).unwrap(), UNTRACKED_CONTENT);
        assert_eq!(fs::read(&config_path).unwrap(), config_before);
        assert_eq!(fs::read(&gitignore_path).unwrap(), gitignore_before);

        // No old gen-16 session or outcome becomes current after reset.
        parse_error(
            &run_worktree(&fixture.0, &["--json", "status"], None),
            1,
            "SESSION_NOT_FOUND",
        );
        parse_error(
            &run_worktree(&fixture.0, &["--json", "context", "show"], None),
            1,
            "SESSION_NOT_FOUND",
        );

        let db_path = runtime.join("state.sqlite3");
        {
            let conn =
                Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
            let user_version: u32 = conn
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            assert_eq!(user_version, 17);
            let table_exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'successor_session_context_refs'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(table_exists, 1);
        }

        // 5. Start a new session with `--context-ref` + `AQUARIUM_CONTEXT` and verify
        //    `context show` serves the merged refs cleanly in both Generation 1 and Generation 2.
        let ambient = br#"{"v":1,"refs":["aq:gul:epic:XREFS","aq:git:commit:abcdef0123456789abcdef0123456789abcdef01"]}"#;
        let started_out = run_worktree(
            &fixture.0,
            &[
                "--json",
                "start",
                "--preset",
                "small-change-v3",
                "--task",
                "Fresh generation 17 session after upgrade reset",
                "--context-ref",
                "aq:gul:task:XREFS-006",
                "--idempotency-key",
                "qual-start-gen17",
            ],
            Some(ambient),
        );
        let started_env = parse_success(&started_out, true);
        let session_id = started_env["session"]["id"].as_str().unwrap().to_owned();

        let expected_refs = [
            "aq:gul:task:XREFS-006",
            "aq:gul:epic:XREFS",
            "aq:git:commit:abcdef0123456789abcdef0123456789abcdef01",
        ];
        for generation in ["1", "2"] {
            let ctx_out = run_worktree(
                &fixture.0,
                &[
                    "--contract-generation",
                    generation,
                    "--json",
                    "context",
                    "show",
                    "--if-workspace-uuid",
                    &workspace_uuid,
                    "--if-session-id",
                    &session_id,
                ],
                None,
            );
            let ctx_env = parse_success(&ctx_out, true);
            assert_context_result(
                &ctx_env,
                &workspace_uuid,
                &session_id,
                "current",
                &expected_refs,
            );
        }
    }
}
