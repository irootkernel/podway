//! XREFS-005 real CLI end-to-end verification for `podway context show` (`session.context`):
//! - Current (empty & populated) and archived (`--session <UUID> --archived`) reads in both
//!   Contract Generation 1 and Contract Generation 2, validated against closed Output v4 and
//!   `podway.session-context-result/v1`.
//! - Targeting & fence refusals (`--archived` without `--session`, invalid UUID, `--context-ref`
//!   rejected exit-2 without raw value echo, missing/non-current/non-archived session, stale
//!   `--if-workspace-uuid` / `--if-session-id`).
//! - Write-free Store invariance and `AQUARIUM_CONTEXT` non-reading (zero stderr even on invalid
//!   or non-UTF-8 ambient bytes).
//! - R5-05 mixed-ref sensitivity fixture (safe correlation refs + `aq:haepari:lock-request:...`).
//! - R5-11 capability handshake in `podway version --json --read-schemas` (36 active / 15 remote).
//! - Human renderer, `--quiet`, `help context`, `help context show`, `help session.context`, and
//!   shell completions (`bash`, `zsh`, `fish`).

use std::{
    ffi::OsString,
    fs,
    os::unix::ffi::OsStringExt,
    path::Path,
    process::{Command, Output, Stdio},
};

use podway_core::ContextRefV1;
use podway_protocol::{ErrorEnvelopeV2, OutputEnvelopeV4, validate_command_result_v2};
use rusqlite::Connection;
use serde_json::{Value, json};

use super::cli_fixture::{Fixture, podway_binary};

fn run_with_ambient(dir: &Path, args: &[&str], ambient: Option<&[u8]>) -> Output {
    let mut command = Command::new(podway_binary());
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
    command.output().unwrap()
}

fn run_local(dir: &Path, args: &[&str]) -> Output {
    Command::new(podway_binary())
        .args(args)
        .current_dir(dir)
        .env_remove("HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("AQUARIUM_CONTEXT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn parse_success(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "expected exit 0, got {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(
        output.stderr.is_empty(),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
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
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(refs, expected_refs);
}

#[test]
fn xrefs005_cli_context_show_current_and_archived_both_generations_and_write_free() {
    let fixture = Fixture::new();
    let init = fixture.run(&["init", "--idempotency-key", "init-ctx"]);
    let workspace_uuid = init["workspace"]["uuid"].as_str().unwrap().to_owned();

    // 1. Start session with zero refs.
    let first = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Empty refs session",
        "--idempotency-key",
        "start-empty-ctx",
    ]);
    let first_id = first["session"]["id"].as_str().unwrap().to_owned();

    for generation in ["1", "2"] {
        let out = run_with_ambient(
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
                &first_id,
            ],
            None,
        );
        let env = parse_success(&out);
        assert_context_result(&env, &workspace_uuid, &first_id, "current", &[]);
    }

    // 2. Begin first session, then supersede with populated refs so first becomes archived.
    fixture.run(&["begin", "--idempotency-key", "begin-first-ctx"]);
    let second = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Populated refs session",
        "--on-existing",
        "preserve",
        "--supersede-reason",
        "move first to archive",
        "--context-ref",
        "aq:gul:task:T-101",
        "--context-ref",
        "aq:gul:epic:XREFS",
        "--idempotency-key",
        "start-populated-ctx",
    ]);
    let second_id = second["session"]["id"].as_str().unwrap().to_owned();

    // Begin second and supersede again so populated session is archived and third is current.
    fixture.run(&["begin", "--idempotency-key", "begin-second-ctx"]);
    let third = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Current session",
        "--on-existing",
        "preserve",
        "--supersede-reason",
        "move second to archive",
        "--context-ref",
        "aq:gul:task:T-202",
        "--idempotency-key",
        "start-third-ctx",
    ]);
    let third_id = third["session"]["id"].as_str().unwrap().to_owned();

    // Checkpoint WAL and snapshot Store bytes to prove strictly write-free reads.
    let db_path = fixture.0.join(".podway/runtime/state.sqlite3");
    {
        let conn = Connection::open(&db_path).unwrap();
        let _: (i64, i64, i64) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
    }
    let db_before = fs::read(&db_path).unwrap();
    let wal_path = fixture.0.join(".podway/runtime/state.sqlite3-wal");
    let wal_before = fs::read(&wal_path).ok();

    // Invalid, oversized, and non-UTF-8 AQUARIUM_CONTEXT values MUST be completely unread (zero stderr).
    let invalid_ambient: &[u8] = b"\xff\xfe{not-json-CANARY-AMBIENT-IGNORED}";

    for generation in ["1", "2"] {
        // Current default.
        let out = run_with_ambient(
            &fixture.0,
            &[
                "--contract-generation",
                generation,
                "--json",
                "context",
                "show",
            ],
            Some(invalid_ambient),
        );
        let env = parse_success(&out);
        assert_context_result(
            &env,
            &workspace_uuid,
            &third_id,
            "current",
            &["aq:gul:task:T-202"],
        );

        // Explicit current --session.
        let out = run_with_ambient(
            &fixture.0,
            &[
                "--contract-generation",
                generation,
                "--json",
                "context",
                "show",
                "--session",
                &third_id,
            ],
            Some(invalid_ambient),
        );
        let env = parse_success(&out);
        assert_context_result(
            &env,
            &workspace_uuid,
            &third_id,
            "current",
            &["aq:gul:task:T-202"],
        );

        // Archived populated session.
        let out = run_with_ambient(
            &fixture.0,
            &[
                "--contract-generation",
                generation,
                "--json",
                "context",
                "show",
                "--session",
                &second_id,
                "--archived",
                "--if-workspace-uuid",
                &workspace_uuid,
                "--if-session-id",
                &second_id,
            ],
            Some(invalid_ambient),
        );
        let env = parse_success(&out);
        assert_context_result(
            &env,
            &workspace_uuid,
            &second_id,
            "archived",
            &["aq:gul:task:T-101", "aq:gul:epic:XREFS"],
        );

        // Archived empty session.
        let out = run_with_ambient(
            &fixture.0,
            &[
                "--contract-generation",
                generation,
                "--json",
                "context",
                "show",
                "--session",
                &first_id,
                "--archived",
            ],
            Some(invalid_ambient),
        );
        let env = parse_success(&out);
        assert_context_result(&env, &workspace_uuid, &first_id, "archived", &[]);
    }

    assert_eq!(fs::read(&db_path).unwrap(), db_before);
    assert_eq!(fs::read(&wal_path).ok(), wal_before);
}

#[test]
fn xrefs005_cli_context_show_rejects_invalid_flags_fences_and_missing_targets() {
    const SECRET_CANARY: &str = "SECRET-CONTEXT-SHOW-CANARY-559";
    let fixture = Fixture::new();
    let init = fixture.run(&["init", "--idempotency-key", "init-refusals"]);
    let workspace_uuid = init["workspace"]["uuid"].as_str().unwrap().to_owned();
    let wrong_uuid = "00000000-0000-4000-8000-00000000dead";

    // 1. --archived without --session -> exit 2 REQUEST_INVALID.
    let out = run_with_ambient(
        &fixture.0,
        &["--json", "context", "show", "--archived"],
        None,
    );
    let err = parse_error(&out, 2, "REQUEST_INVALID");
    assert_eq!(err["command"], "session.context");

    // 2. --context-ref rejected exit 2 REQUEST_INVALID without echoing raw value.
    let secret_ref = format!("aq:gul:task:{SECRET_CANARY}");
    for args in [
        vec!["--json", "context", "show", "--context-ref", &secret_ref],
        vec!["context", "show", "--context-ref", &secret_ref],
    ] {
        let out = run_with_ambient(&fixture.0, &args, None);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
        let stdout_text = String::from_utf8_lossy(&out.stdout);
        let stderr_text = String::from_utf8_lossy(&out.stderr);
        assert!(!stdout_text.contains(SECRET_CANARY));
        assert!(!stderr_text.contains(SECRET_CANARY));
        if args[0] == "--json" {
            let err = parse_error(&out, 2, "REQUEST_INVALID");
            assert_eq!(err["command"], "session.context");
        }
    }

    // 3. Invalid --session UUID -> exit 2 REQUEST_INVALID.
    let out = run_with_ambient(
        &fixture.0,
        &["--json", "context", "show", "--session", "not-a-uuid"],
        None,
    );
    parse_error(&out, 2, "REQUEST_INVALID");

    // 4. No active session -> exit 1 SESSION_NOT_FOUND.
    let out = run_with_ambient(&fixture.0, &["--json", "context", "show"], None);
    parse_error(&out, 1, "SESSION_NOT_FOUND");

    // Start + archive one session, start a second current session.
    let archived = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Archived",
        "--idempotency-key",
        "start-arch",
    ]);
    let archived_id = archived["session"]["id"].as_str().unwrap().to_owned();
    fixture.run(&["begin", "--idempotency-key", "begin-arch"]);
    let current = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Current",
        "--on-existing",
        "preserve",
        "--supersede-reason",
        "supersede",
        "--idempotency-key",
        "start-curr",
    ]);
    let current_id = current["session"]["id"].as_str().unwrap().to_owned();

    // 5. Archived session without --archived -> exit 4 SESSION_ID_MISMATCH.
    let out = run_with_ambient(
        &fixture.0,
        &["--json", "context", "show", "--session", &archived_id],
        None,
    );
    parse_error(&out, 4, "SESSION_ID_MISMATCH");

    // 6. Current session with --archived -> exit 1 SESSION_ARCHIVE_NOT_FOUND.
    let out = run_with_ambient(
        &fixture.0,
        &[
            "--json",
            "context",
            "show",
            "--session",
            &current_id,
            "--archived",
        ],
        None,
    );
    parse_error(&out, 1, "SESSION_ARCHIVE_NOT_FOUND");

    // 7. Missing session with --archived -> exit 1 SESSION_ARCHIVE_NOT_FOUND.
    let out = run_with_ambient(
        &fixture.0,
        &[
            "--json",
            "context",
            "show",
            "--session",
            wrong_uuid,
            "--archived",
        ],
        None,
    );
    parse_error(&out, 1, "SESSION_ARCHIVE_NOT_FOUND");

    // 8. Mismatched --if-workspace-uuid -> exit 4 WORKSPACE_UUID_MISMATCH.
    let out = run_with_ambient(
        &fixture.0,
        &[
            "--json",
            "context",
            "show",
            "--if-workspace-uuid",
            wrong_uuid,
        ],
        None,
    );
    parse_error(&out, 4, "WORKSPACE_UUID_MISMATCH");

    // 9. Mismatched --if-session-id on current and archived -> exit 4 SESSION_ID_MISMATCH.
    let out = run_with_ambient(
        &fixture.0,
        &[
            "--json",
            "context",
            "show",
            "--if-workspace-uuid",
            &workspace_uuid,
            "--if-session-id",
            wrong_uuid,
        ],
        None,
    );
    parse_error(&out, 4, "SESSION_ID_MISMATCH");

    let out = run_with_ambient(
        &fixture.0,
        &[
            "--json",
            "context",
            "show",
            "--session",
            &archived_id,
            "--archived",
            "--if-session-id",
            wrong_uuid,
        ],
        None,
    );
    parse_error(&out, 4, "SESSION_ID_MISMATCH");
}

#[test]
fn xrefs005_cli_r5_05_mixed_ref_sensitivity_and_r5_11_read_profile_handshake() {
    const HANDLE_REF: &str = "aq:haepari:lock-request:req-01948a7b-host-handle";
    const UNKNOWN_KIND_REF: &str = "aq:customtool:opaque-handle:unknown-kind-42";
    let mixed = [
        "aq:gul:task:XREFS-005",
        "aq:git:commit:0123456789abcdef0123456789abcdef01234567",
        HANDLE_REF,
        UNKNOWN_KIND_REF,
    ];

    let fixture = Fixture::new();

    // 1. Verify R5-11 capability signal in `podway version --json --read-schemas`.
    let handshake_out = run_local(&fixture.0, &["version", "--json", "--read-schemas"]);
    let handshake_env = parse_success(&handshake_out);
    let reads = handshake_env["result"]["read_schemas"].as_array().unwrap();
    assert_eq!(reads.len(), 36);
    assert_eq!(reads.iter().filter(|row| row["remote"] == true).count(), 15);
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

    // 2. Record mixed refs (safe correlation refs + handle-bearing foreign ref) and read via CLI.
    let init = fixture.run(&["init", "--idempotency-key", "init-r5-05"]);
    let workspace_uuid = init["workspace"]["uuid"].as_str().unwrap().to_owned();
    let started = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "R5-05 mixed sensitivity",
        "--context-ref",
        mixed[0],
        "--context-ref",
        mixed[1],
        "--context-ref",
        mixed[2],
        "--context-ref",
        mixed[3],
        "--idempotency-key",
        "start-r5-05",
    ]);
    let session_id = started["session"]["id"].as_str().unwrap().to_owned();

    let out = run_with_ambient(
        &fixture.0,
        &["--contract-generation", "2", "--json", "context", "show"],
        None,
    );
    let env = parse_success(&out);
    assert_context_result(&env, &workspace_uuid, &session_id, "current", &mixed);

    // 3. Test-local observer reference projection per observer-consumer-contract.md:
    // default every `context_refs[]` entry to host-only (**H**) unless `(tool, kind)` is on
    // an example consumer-owned **T** allowlist, withholding handle-bearing and unrecognized entries.
    let native_refs = env["result"]["context_refs"].as_array().unwrap();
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
    assert_eq!(withheld, vec![HANDLE_REF, UNKNOWN_KIND_REF]);
    assert_eq!(remote_refs, vec![mixed[0], mixed[1]]);
    let remote_projection = json!({
        "schema": env["result"]["schema"],
        "workspace": env["result"]["workspace"],
        "session": env["result"]["session"],
        "session_location": env["result"]["session_location"],
        "session_ref": env["result"]["session_ref"],
        "context_refs": remote_refs,
    });
    let remote_text = serde_json::to_string(&remote_projection).unwrap();
    assert!(!remote_text.contains(HANDLE_REF));
    assert!(!remote_text.contains("haepari:lock-request"));
    assert!(!remote_text.contains(UNKNOWN_KIND_REF));
}

#[test]
fn xrefs005_cli_human_quiet_help_and_shell_completions() {
    let fixture = Fixture::new();
    fixture.run(&["init", "--idempotency-key", "init-human"]);
    let started = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Human context show",
        "--context-ref",
        "aq:gul:task:HUMAN-1",
        "--context-ref",
        "aq:gul:epic:XREFS",
        "--idempotency-key",
        "start-human",
    ]);
    let session_id = started["session"]["id"].as_str().unwrap().to_owned();

    // Human output with populated refs.
    let human = run_with_ambient(&fixture.0, &["context", "show"], None);
    assert!(human.status.success(), "{human:?}");
    assert!(human.stderr.is_empty());
    let stdout = String::from_utf8(human.stdout).unwrap();
    assert!(stdout.contains(&format!("session: {session_id} (current)")));
    assert!(stdout.contains(&format!("session_ref: aq:podway:session:{session_id}")));
    assert!(stdout.contains("context_refs:\n  - aq:gul:task:HUMAN-1\n  - aq:gul:epic:XREFS"));

    // --quiet suppresses human stdout completely.
    let quiet = run_with_ambient(&fixture.0, &["--quiet", "context", "show"], None);
    assert!(quiet.status.success(), "{quiet:?}");
    assert!(quiet.stdout.is_empty());
    assert!(quiet.stderr.is_empty());

    // Begin and supersede with empty refs to verify empty human output + archived human output.
    fixture.run(&["begin", "--idempotency-key", "begin-human"]);
    let next_started = fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Empty human session",
        "--on-existing",
        "preserve",
        "--supersede-reason",
        "check empty human output",
        "--idempotency-key",
        "start-empty-human",
    ]);
    let next_id = next_started["session"]["id"].as_str().unwrap().to_owned();

    let empty_human = run_with_ambient(&fixture.0, &["context", "show"], None);
    assert!(empty_human.status.success());
    let empty_stdout = String::from_utf8(empty_human.stdout).unwrap();
    assert!(empty_stdout.contains(&format!("session: {next_id} (current)")));
    assert!(empty_stdout.contains("context_refs: (none)"));

    let archived_human = run_with_ambient(
        &fixture.0,
        &["context", "show", "--session", &session_id, "--archived"],
        None,
    );
    assert!(archived_human.status.success());
    let archived_stdout = String::from_utf8(archived_human.stdout).unwrap();
    assert!(archived_stdout.contains(&format!("session: {session_id} (archived)")));
    assert!(archived_stdout.contains("  - aq:gul:task:HUMAN-1"));

    // Help topics: `help context`, `help context show`, `help session.context`.
    let group_help = run_local(&fixture.0, &["help", "context"]);
    assert!(group_help.status.success(), "{group_help:?}");
    let group_text = String::from_utf8(group_help.stdout).unwrap();
    assert!(group_text.contains("context show -> session.context"));

    for args in [
        vec!["help", "context", "show"],
        vec!["help", "session.context"],
    ] {
        let out = run_local(&fixture.0, &args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains("podway context show [--session <uuid> [--archived]]"));
        assert!(text.contains("podway.session-context-result/v1"));
    }

    // Shell completions for bash, zsh, and fish.
    for shell in ["bash", "zsh", "fish"] {
        let out = run_local(&fixture.0, &["completions", shell]);
        assert!(out.status.success(), "{shell}: {out:?}");
        let script = String::from_utf8(out.stdout).unwrap();
        assert!(
            script.contains("context show"),
            "{shell} completion omits `context show`"
        );
        let session_flag = match shell {
            "bash" | "zsh" => "--session",
            "fish" => "-l session",
            _ => unreachable!(),
        };
        let archived_flag = match shell {
            "bash" | "zsh" => "--archived",
            "fish" => "-l archived",
            _ => unreachable!(),
        };
        assert!(
            script.contains(session_flag),
            "{shell} omits {session_flag}"
        );
        assert!(
            script.contains(archived_flag),
            "{shell} omits {archived_flag}"
        );
    }
}
