//! XREFS-004 real CLI end-to-end verification for `--context-ref`, ambient `AQUARIUM_CONTEXT`,
//! fail-closed explicit validation before workspace access, dry-run ambient suppression, fixed
//! ref-free `stderr` diagnostics, bidirectional exact replay invariance (ADR-0046 R5-09),
//! recording across every session-creating `start` branch including interactive replacement
//! resolutions (R5-10), and help/completion coverage.

use std::{
    ffi::OsString,
    fs,
    io::{Read, Write},
    os::unix::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use podway_protocol::{ErrorEnvelopeV2, OutputEnvelopeV4};
use rusqlite::Connection;
use serde_json::Value;

use super::cli_fixture::{Fixture, podway_binary};

struct OwnedTempDir(PathBuf);

impl OwnedTempDir {
    fn new() -> Self {
        let root =
            std::env::temp_dir().join(format!("podway-xrefs004-nongit-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        Self(root.canonicalize().unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for OwnedTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct PtyGuard(Option<Child>, nix::unistd::Pid);

impl Drop for PtyGuard {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = nix::sys::signal::killpg(self.1, nix::sys::signal::Signal::SIGKILL);
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn run_podway_in_dir(
    dir: &Path,
    with_worktree_flag: bool,
    args: &[&str],
    ambient: Option<&[u8]>,
) -> Output {
    let mut command = Command::new(podway_binary());
    if with_worktree_flag {
        command.arg("--worktree").arg(dir);
    }
    command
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

fn stored_refs(fixture: &Fixture, session_id: &str) -> Vec<String> {
    let db = fixture.0.join(".podway/runtime/state.sqlite3");
    let connection = Connection::open(db).unwrap();
    let mut statement = connection
        .prepare(
            "SELECT ref_value FROM successor_session_context_refs \
             WHERE session_id = ?1 ORDER BY ordinal ASC",
        )
        .unwrap();
    statement
        .query_map([session_id], |row| row.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn total_stored_ref_rows(fixture: &Fixture) -> i64 {
    let db = fixture.0.join(".podway/runtime/state.sqlite3");
    let connection = Connection::open(db).unwrap();
    connection
        .query_row(
            "SELECT COUNT(*) FROM successor_session_context_refs",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn current_session_id(fixture: &Fixture) -> String {
    let observed = fixture.run(&["observe"]);
    observed["session"]["id"].as_str().unwrap().to_owned()
}

fn run_start_in_pty(
    fixture: &Fixture,
    args: &[&str],
    ambient: Option<&[u8]>,
    responses: &[(&[u8], &[u8])],
) -> (Output, String) {
    let limit = Instant::now() + Duration::from_secs(20);
    let mut command = Command::new("/usr/bin/script");
    command
        .args([
            "-q",
            "/dev/null",
            "/bin/sh",
            "-c",
            r#""$@"; podway_pty_exit=$?; printf '\npodway-test-pty-exit:%s\n' "$podway_pty_exit"; exit "$podway_pty_exit""#,
            "podway-pty-test",
        ])
        .arg(podway_binary())
        .arg("--worktree")
        .arg(&fixture.0)
        .args(args)
        .process_group(0)
        .current_dir(&fixture.0)
        .env_remove("HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("AQUARIUM_CONTEXT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(raw) = ambient {
        command.env("AQUARIUM_CONTEXT", OsString::from_vec(raw.to_vec()));
    }
    let child = command.spawn().unwrap();
    let group = nix::unistd::Pid::from_raw(i32::try_from(child.id()).unwrap());
    let mut guard = PtyGuard(Some(child), group);
    let mut stdin = guard.0.as_mut().unwrap().stdin.take().unwrap();
    let stdout = guard.0.as_mut().unwrap().stdout.take().unwrap();
    let stderr = guard.0.as_mut().unwrap().stderr.take().unwrap();
    let (send, receive) = mpsc::channel();
    let stdout_thread = thread::spawn(move || {
        let mut stdout = stdout.take(1_048_578);
        let mut bytes = Vec::new();
        let mut chunk = [0_u8; 256];
        loop {
            let count = stdout.read(&mut chunk).unwrap();
            if count == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..count]);
            let _ = send.send(chunk[..count].to_vec());
        }
        bytes
    });
    let stderr_thread = thread::spawn(move || {
        let mut stderr = stderr.take(1_048_578);
        let mut bytes = Vec::new();
        stderr.read_to_end(&mut bytes).unwrap();
        bytes
    });

    let mut seen = Vec::new();
    let mut scan_offset = 0usize;
    for (prompt, reply) in responses {
        while !seen[scan_offset..]
            .windows(prompt.len())
            .any(|window| window == *prompt)
        {
            let remaining = limit.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "timed out waiting for PTY prompt {:?}; output so far:\n{}",
                String::from_utf8_lossy(prompt),
                String::from_utf8_lossy(&seen)
            );
            let chunk = receive.recv_timeout(remaining).unwrap_or_else(|_| {
                panic!(
                    "PTY closed before prompt {:?}; output so far:\n{}",
                    String::from_utf8_lossy(prompt),
                    String::from_utf8_lossy(&seen)
                )
            });
            seen.extend_from_slice(&chunk);
        }
        scan_offset = seen.len();
        stdin.write_all(reply).unwrap();
        stdin.flush().unwrap();
    }
    drop(stdin);

    let status = loop {
        if let Some(status) = guard.0.as_mut().unwrap().try_wait().unwrap() {
            guard.0 = None;
            break status;
        }
        assert!(Instant::now() < limit, "PTY child timed out");
        thread::sleep(Duration::from_millis(10));
    };
    let stdout_bytes = stdout_thread.join().unwrap();
    let stderr_bytes = stderr_thread.join().unwrap();
    let rendered = String::from_utf8_lossy(&stdout_bytes).into_owned();
    let output = Output {
        status,
        stdout: stdout_bytes,
        stderr: stderr_bytes,
    };
    (output, rendered)
}

#[test]
fn xrefs004_non_start_routes_reject_context_ref_with_exit_2_without_echo() {
    const CANARY: &str = "SECRET-NONSTART-CANARY-771";
    let fixture = Fixture::new();
    fixture.run(&["init", "--idempotency-key", "init-nonstart"]);
    fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Non-start rejection fixture",
        "--idempotency-key",
        "start-nonstart",
    ]);

    let secret_ref = format!("aq:gul:task:{CANARY}");
    let cases: Vec<Vec<&str>> = vec![
        vec!["status", "--context-ref", &secret_ref],
        vec!["observe", "--context-ref", &secret_ref],
        vec!["next", "--context-ref", &secret_ref],
        vec![
            "begin",
            "--idempotency-key",
            "k",
            "--context-ref",
            &secret_ref,
        ],
        vec![
            "complete",
            "--idempotency-key",
            "k",
            "--context-ref",
            &secret_ref,
        ],
        vec!["archive", "list", "--context-ref", &secret_ref],
        vec![
            "init",
            "--idempotency-key",
            "k",
            "--context-ref",
            &secret_ref,
        ],
        vec!["reset", "--dry-run", "--context-ref", &secret_ref],
        vec!["doctor", "--context-ref", &secret_ref],
        vec!["workspace", "show", "--context-ref", &secret_ref],
        vec![
            "outcome",
            "lookup",
            "--idempotency-key",
            "k",
            "--context-ref",
            &secret_ref,
        ],
    ];

    for case in cases {
        let mut json_args = vec!["--json"];
        json_args.extend_from_slice(&case);
        let out = fixture.raw_output(&json_args);
        assert_eq!(out.status.code(), Some(2), "{case:?}: {out:?}");
        assert!(out.stderr.is_empty(), "{case:?}: {out:?}");
        let stdout_text = String::from_utf8(out.stdout.clone()).unwrap();
        assert!(!stdout_text.contains(CANARY), "echoed canary on {case:?}");
        let err = serde_json::from_slice::<ErrorEnvelopeV2>(&out.stdout).unwrap();
        assert_eq!(err.as_value()["code"], "REQUEST_INVALID", "{case:?}");

        let human = fixture.raw_output(&case);
        assert_eq!(human.status.code(), Some(2), "human {case:?}: {human:?}");
        assert!(human.stdout.is_empty(), "human {case:?}: {human:?}");
        let stderr_text = String::from_utf8(human.stderr).unwrap();
        assert!(
            !stderr_text.contains(CANARY),
            "human stderr echoed canary on {case:?}: {stderr_text}"
        );
    }
}

#[test]
fn xrefs004_explicit_context_ref_fails_closed_before_workspace_access_and_ambient_read() {
    const EXPLICIT_CANARY: &str = "EXPLICIT-CANARY-SECRET-882";
    const AMBIENT_CANARY: &str = "AMBIENT-CANARY-SECRET-993";

    // Plain non-Git temporary directory (no .git, no .podway) AND an uninitialized Git worktree.
    let non_git = OwnedTempDir::new();
    let uninit_git = Fixture::new();
    let bad_ambient = format!("{{not-json-{AMBIENT_CANARY}");

    let oversize = format!("aq:a:b:{}", "x".repeat(250));
    assert!(oversize.len() > 256);
    let malformed = format!("not-a-ref-{EXPLICIT_CANARY}");

    for (dir_label, dir, with_worktree_flag) in [
        ("non-git", non_git.path(), false),
        ("uninit-git", uninit_git.0.as_path(), true),
    ] {
        // 1. Malformed explicit ref (plain start, --dry-run, and --on-existing preserve).
        for (extra, expected_route) in [
            (vec![], "session.start"),
            (vec!["--dry-run"], "session.start"),
            (
                vec!["--on-existing", "preserve", "--supersede-reason", "r"],
                "session.start_replace",
            ),
        ] {
            let mut args = vec![
                "--json",
                "start",
                "--preset",
                "small-change-v3",
                "--task",
                "Fail closed",
                "--idempotency-key",
                "k-malformed",
                "--context-ref",
                &malformed,
            ];
            if extra.contains(&"--dry-run") {
                args.retain(|arg| *arg != "--idempotency-key" && *arg != "k-malformed");
            }
            args.extend_from_slice(&extra);

            let out =
                run_podway_in_dir(dir, with_worktree_flag, &args, Some(bad_ambient.as_bytes()));
            assert_eq!(out.status.code(), Some(2), "{dir_label} {extra:?}: {out:?}");
            assert!(
                out.stderr.is_empty(),
                "explicit failure must never read AQUARIUM_CONTEXT or emit stderr ({dir_label} {extra:?}): {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let stdout_text = String::from_utf8(out.stdout.clone()).unwrap();
            assert!(!stdout_text.contains(EXPLICIT_CANARY));
            assert!(!stdout_text.contains(AMBIENT_CANARY));
            let err = serde_json::from_slice::<ErrorEnvelopeV2>(&out.stdout).unwrap();
            assert_eq!(err.as_value()["code"], "REQUEST_INVALID");
            assert_eq!(err.as_value()["command"], expected_route);
            assert!(
                err.as_value()["message"]
                    .as_str()
                    .unwrap()
                    .contains("--context-ref <REF>"),
                "message must use trusted grammar label: {}",
                err.as_value()["message"]
            );
        }

        // 2. Oversize (>256-byte) explicit ref.
        let out = run_podway_in_dir(
            dir,
            with_worktree_flag,
            &[
                "--json",
                "start",
                "--preset",
                "small-change-v3",
                "--task",
                "Oversize ref",
                "--idempotency-key",
                "k-oversize",
                "--context-ref",
                &oversize,
            ],
            Some(bad_ambient.as_bytes()),
        );
        assert_eq!(out.status.code(), Some(2), "{dir_label}: {out:?}");
        assert!(out.stderr.is_empty(), "{dir_label}: {out:?}");
        let err = serde_json::from_slice::<ErrorEnvelopeV2>(&out.stdout).unwrap();
        assert_eq!(err.as_value()["code"], "REQUEST_INVALID");
        assert_eq!(err.as_value()["command"], "session.start");
        assert!(!String::from_utf8_lossy(&out.stdout).contains(&oversize));

        // 3. 17 explicit flags — even when ALL 17 are identical duplicates of one valid ref!
        let mut args_17_dups = vec![
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "17 duplicate explicit flags",
            "--idempotency-key",
            "k-17-dups",
        ];
        for _ in 0..17 {
            args_17_dups.push("--context-ref");
            args_17_dups.push("aq:gul:task:DUP-EXPLICIT");
        }
        let out = run_podway_in_dir(
            dir,
            with_worktree_flag,
            &args_17_dups,
            Some(bad_ambient.as_bytes()),
        );
        assert_eq!(out.status.code(), Some(2), "{dir_label}: {out:?}");
        assert!(out.stderr.is_empty(), "{dir_label}: {out:?}");
        let err = serde_json::from_slice::<ErrorEnvelopeV2>(&out.stdout).unwrap();
        assert_eq!(err.as_value()["code"], "REQUEST_INVALID");
        assert_eq!(err.as_value()["command"], "session.start");
        assert!(!String::from_utf8_lossy(&out.stdout).contains("DUP-EXPLICIT"));
    }
}

#[test]
fn xrefs004_dry_run_validates_explicit_refs_and_never_reads_ambient() {
    let fixture = Fixture::new();
    let init = fixture.run(&["init", "--idempotency-key", "init-dryrun"]);
    let ws_uuid = init["workspace"]["uuid"].as_str().unwrap().to_owned();
    let bad_ambient = br#"{"v":999,"refs":"not-an-array"}"#;

    // 1. Plain dry-run (offline preview) with valid explicit refs and invalid AQUARIUM_CONTEXT.
    let plain_dry = run_podway_in_dir(
        &fixture.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Plain dry-run",
            "--dry-run",
            "--context-ref",
            "aq:gul:task:DRY-1",
        ],
        Some(bad_ambient),
    );
    assert_eq!(plain_dry.status.code(), Some(0), "{plain_dry:?}");
    assert!(
        plain_dry.stderr.is_empty(),
        "plain dry-run must never read AQUARIUM_CONTEXT or emit stderr: {}",
        String::from_utf8_lossy(&plain_dry.stderr)
    );
    let parsed = serde_json::from_slice::<OutputEnvelopeV4>(&plain_dry.stdout).unwrap();
    assert_eq!(parsed.as_value()["result"]["dry_run"], true);
    assert_eq!(parsed.as_value()["warnings"], serde_json::json!([]));
    assert_eq!(total_stored_ref_rows(&fixture), 0);

    // 2. Fenced dry-run (--if-workspace-uuid -> goes through Engine read path) with invalid AQUARIUM_CONTEXT.
    let fenced_dry = run_podway_in_dir(
        &fixture.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Fenced dry-run",
            "--dry-run",
            "--if-workspace-uuid",
            &ws_uuid,
            "--context-ref",
            "aq:gul:task:DRY-2",
        ],
        Some(bad_ambient),
    );
    assert_eq!(fenced_dry.status.code(), Some(0), "{fenced_dry:?}");
    assert!(
        fenced_dry.stderr.is_empty(),
        "fenced dry-run must never read AQUARIUM_CONTEXT or emit stderr: {}",
        String::from_utf8_lossy(&fenced_dry.stderr)
    );
    let parsed = serde_json::from_slice::<OutputEnvelopeV4>(&fenced_dry.stdout).unwrap();
    assert_eq!(parsed.as_value()["result"]["dry_run"], true);
    assert_eq!(total_stored_ref_rows(&fixture), 0);

    // 3. Fenced dry-run with malformed explicit ref fails closed with exit 2 and zero stderr.
    let bad_fenced_dry = run_podway_in_dir(
        &fixture.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Bad fenced dry-run",
            "--dry-run",
            "--if-workspace-uuid",
            &ws_uuid,
            "--context-ref",
            "bad-explicit-ref",
        ],
        Some(bad_ambient),
    );
    assert_eq!(bad_fenced_dry.status.code(), Some(2), "{bad_fenced_dry:?}");
    assert!(bad_fenced_dry.stderr.is_empty());
    let err = serde_json::from_slice::<ErrorEnvelopeV2>(&bad_fenced_dry.stdout).unwrap();
    assert_eq!(err.as_value()["code"], "REQUEST_INVALID");

    // 4. Policy dry-run (--on-existing delete --dry-run) validates explicit refs and never reads AQUARIUM_CONTEXT.
    fixture.run(&[
        "start",
        "--preset",
        "small-change-v3",
        "--task",
        "Existing prepared for policy dry-run",
        "--idempotency-key",
        "start-for-policy-dryrun",
    ]);
    let policy_dry = run_podway_in_dir(
        &fixture.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Policy dry-run",
            "--on-existing",
            "delete",
            "--dry-run",
            "--context-ref",
            "aq:gul:task:DRY-POLICY",
        ],
        Some(bad_ambient),
    );
    assert_eq!(policy_dry.status.code(), Some(0), "{policy_dry:?}");
    assert!(
        policy_dry.stderr.is_empty(),
        "policy dry-run must never read AQUARIUM_CONTEXT or emit stderr: {}",
        String::from_utf8_lossy(&policy_dry.stderr)
    );
    let parsed = serde_json::from_slice::<OutputEnvelopeV4>(&policy_dry.stdout).unwrap();
    assert_eq!(parsed.as_value()["command"], "session.start_replace");
    assert_eq!(parsed.as_value()["result"]["dry_run"], true);
    assert_eq!(total_stored_ref_rows(&fixture), 0);

    // 5. Policy dry-run with malformed explicit ref fails closed before workspace access or ambient read.
    let bad_policy_dry = run_podway_in_dir(
        &fixture.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Bad policy dry-run",
            "--on-existing",
            "delete",
            "--dry-run",
            "--context-ref",
            "bad:policy:ref",
        ],
        Some(bad_ambient),
    );
    assert_eq!(bad_policy_dry.status.code(), Some(2), "{bad_policy_dry:?}");
    assert!(
        bad_policy_dry.stderr.is_empty(),
        "malformed explicit ref on policy dry-run must never read AQUARIUM_CONTEXT: {}",
        String::from_utf8_lossy(&bad_policy_dry.stderr)
    );
    let err = serde_json::from_slice::<ErrorEnvelopeV2>(&bad_policy_dry.stdout).unwrap();
    assert_eq!(err.as_value()["code"], "REQUEST_INVALID");
    assert!(!String::from_utf8_lossy(&bad_policy_dry.stdout).contains("bad:policy:ref"));
}

#[test]
fn xrefs004_merge_order_dedup_overflow_unknown_keys_and_fixed_stderr_diagnostic() {
    // Part A: Explicit-then-ambient merge order, first-occurrence dedup, and unknown top-level keys (0 stderr).
    let fixture_a = Fixture::new();
    fixture_a.run(&["init", "--idempotency-key", "init-a"]);
    let ambient_a = br#"{"v":1,"unknown_future_key":{"nested":true},"refs":["aq:gul:task:E2","aq:gul:epic:A1","aq:gul:task:E1","aq:gul:epic:A1","aq:git:commit:1234567"]}"#;
    let out_a = run_podway_in_dir(
        &fixture_a.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Merge order and unknown keys",
            "--idempotency-key",
            "start-a",
            "--context-ref",
            "aq:gul:task:E1",
            "--context-ref",
            "aq:gul:task:E2",
            "--context-ref",
            "aq:gul:task:E1",
        ],
        Some(ambient_a),
    );
    assert_eq!(out_a.status.code(), Some(0), "{out_a:?}");
    assert!(
        out_a.stderr.is_empty(),
        "unknown top-level keys and silent dedup must emit 0 stderr: {}",
        String::from_utf8_lossy(&out_a.stderr)
    );
    let env_a = serde_json::from_slice::<OutputEnvelopeV4>(&out_a.stdout).unwrap();
    assert_eq!(env_a.as_value()["warnings"], serde_json::json!([]));
    let session_a = env_a.as_value()["session"]["id"].as_str().unwrap();
    assert_eq!(
        stored_refs(&fixture_a, session_a),
        vec![
            "aq:gul:task:E1",
            "aq:gul:task:E2",
            "aq:gul:epic:A1",
            "aq:git:commit:1234567",
        ]
    );

    // Part B: 16-slot overflow + non-string + invalid ambient entries with canary secret (JSON + human + --quiet).
    const SECRET_CANARY: &str = "CANARY-AMBIENT-SECRET-VALUE-555";
    let fixture_b = Fixture::new();
    fixture_b.run(&["init", "--idempotency-key", "init-b"]);
    let mut ambient_entries: Vec<Value> = vec![
        serde_json::json!(42),
        serde_json::json!(null),
        serde_json::json!(format!("bad-ref-{SECRET_CANARY}")),
    ];
    for idx in 1..=16 {
        ambient_entries.push(serde_json::json!(format!("aq:gul:task:AMB-{idx:02}")));
    }
    let ambient_b = serde_json::json!({
        "v": 1,
        "refs": ambient_entries,
    })
    .to_string();

    let out_b = run_podway_in_dir(
        &fixture_b.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Overflow and drops",
            "--idempotency-key",
            "start-b",
            "--context-ref",
            "aq:gul:task:EXP-01",
            "--context-ref",
            "aq:gul:task:EXP-02",
        ],
        Some(ambient_b.as_bytes()),
    );
    assert_eq!(out_b.status.code(), Some(0), "{out_b:?}");
    let stderr_b = String::from_utf8(out_b.stderr.clone()).unwrap();
    assert_eq!(
        stderr_b,
        "podway: dropped AQUARIUM_CONTEXT refs (non_string=2, invalid=1, overflow=2)\n"
    );
    assert!(!stderr_b.contains(SECRET_CANARY));
    let stdout_b = String::from_utf8(out_b.stdout.clone()).unwrap();
    assert!(stdout_b.ends_with('\n'));
    assert_eq!(stdout_b.lines().count(), 1);
    assert!(!stdout_b.contains(SECRET_CANARY));
    let env_b = serde_json::from_slice::<OutputEnvelopeV4>(&out_b.stdout).unwrap();
    assert_eq!(env_b.as_value()["warnings"], serde_json::json!([]));
    let session_b = env_b.as_value()["session"]["id"].as_str().unwrap();
    let expected_b: Vec<String> = std::iter::once("aq:gul:task:EXP-01".to_owned())
        .chain(std::iter::once("aq:gul:task:EXP-02".to_owned()))
        .chain((1..=14).map(|idx| format!("aq:gul:task:AMB-{idx:02}")))
        .collect();
    assert_eq!(stored_refs(&fixture_b, session_b), expected_b);

    // Part C: Whole-value ignore (non-UTF-8 bytes, invalid JSON, >4096 bytes) in human, --json, and --quiet modes.
    let invalid_utf8: &[u8] = b"\xff\xfeCANARY-RAW-BYTES";
    let oversize_ambient = format!(r#"{{"v":1,"pad":"{}","refs":[]}}"#, "a".repeat(4100));
    for (mode_label, extra_flags, ambient_bytes, expected_reason) in [
        ("human-invalid-utf8", vec![], invalid_utf8, "invalid_utf8"),
        (
            "quiet-human-invalid-utf8",
            vec!["--quiet"],
            invalid_utf8,
            "invalid_utf8",
        ),
        (
            "json-quiet-oversize",
            vec!["--json", "--quiet"],
            oversize_ambient.as_bytes(),
            "exceeds_max_bytes",
        ),
    ] {
        let fixture_c = Fixture::new();
        fixture_c.run(&["init", "--idempotency-key", "init-c"]);
        let mut args = extra_flags;
        args.extend_from_slice(&[
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Whole-value ignore mode test",
            "--idempotency-key",
            "start-c",
            "--context-ref",
            "aq:gul:task:KEEP-EXPLICIT",
        ]);
        let out_c = run_podway_in_dir(&fixture_c.0, true, &args, Some(ambient_bytes));
        assert_eq!(out_c.status.code(), Some(0), "{mode_label}: {out_c:?}");
        let stderr_c = String::from_utf8(out_c.stderr.clone()).unwrap();
        assert_eq!(
            stderr_c,
            format!("podway: ignored AQUARIUM_CONTEXT (reason={expected_reason})\n"),
            "{mode_label}"
        );
        assert!(!stderr_c.contains("CANARY-RAW-BYTES"));
        if args.contains(&"--json") {
            let env_c = serde_json::from_slice::<OutputEnvelopeV4>(&out_c.stdout).unwrap();
            assert_eq!(env_c.as_value()["warnings"], serde_json::json!([]));
        }
        let sid = current_session_id(&fixture_c);
        assert_eq!(
            stored_refs(&fixture_c, &sid),
            vec!["aq:gul:task:KEEP-EXPLICIT"]
        );
    }
}

#[test]
fn xrefs004_bidirectional_exact_replay_preserves_stdout_and_first_refs() {
    // Direction A (ADR-0046 R5-09):
    // First start has invalid AQUARIUM_CONTEXT (emits 1 stderr line, commits stdout A & explicit refs)
    // -> Exact retry has valid AQUARIUM_CONTEXT and different explicit ref (0 stderr lines,
    //    stdout byte-identical to A, stored refs unchanged!).
    let fixture_a = Fixture::new();
    fixture_a.run(&["init", "--idempotency-key", "init-dir-a"]);
    let first_a = run_podway_in_dir(
        &fixture_a.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Replay direction A",
            "--idempotency-key",
            "replay-dir-a",
            "--context-ref",
            "aq:gul:task:DIR-A-FIRST",
        ],
        Some(b"{broken-json"),
    );
    assert_eq!(first_a.status.code(), Some(0), "{first_a:?}");
    assert_eq!(
        String::from_utf8(first_a.stderr.clone()).unwrap(),
        "podway: ignored AQUARIUM_CONTEXT (reason=invalid_json)\n"
    );
    let env_a = serde_json::from_slice::<OutputEnvelopeV4>(&first_a.stdout).unwrap();
    let session_a = env_a.as_value()["session"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        stored_refs(&fixture_a, &session_a),
        vec!["aq:gul:task:DIR-A-FIRST"]
    );

    let retry_a = run_podway_in_dir(
        &fixture_a.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Replay direction A",
            "--idempotency-key",
            "replay-dir-a",
            "--context-ref",
            "aq:gul:task:DIR-A-RETRY-DIFFERENT",
        ],
        Some(br#"{"v":1,"refs":["aq:gul:epic:DIR-A-RETRY-AMBIENT"]}"#),
    );
    assert_eq!(retry_a.status.code(), Some(0), "{retry_a:?}");
    assert!(
        retry_a.stderr.is_empty(),
        "valid ambient on retry must emit 0 stderr lines: {}",
        String::from_utf8_lossy(&retry_a.stderr)
    );
    assert_eq!(
        retry_a.stdout, first_a.stdout,
        "Direction A replay stdout must be byte-identical to original committed stdout"
    );
    assert_eq!(
        stored_refs(&fixture_a, &session_a),
        vec!["aq:gul:task:DIR-A-FIRST"],
        "Direction A replay must leave first recorded refs unchanged"
    );

    // Direction B (ADR-0046 R5-09):
    // First start has valid AQUARIUM_CONTEXT (0 stderr lines, commits stdout B & merged refs)
    // -> Exact retry has invalid AQUARIUM_CONTEXT and different explicit ref (emits 1 stderr line,
    //    stdout byte-identical to B, stored refs unchanged!).
    let fixture_b = Fixture::new();
    fixture_b.run(&["init", "--idempotency-key", "init-dir-b"]);
    let first_b = run_podway_in_dir(
        &fixture_b.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Replay direction B",
            "--idempotency-key",
            "replay-dir-b",
            "--context-ref",
            "aq:gul:task:DIR-B-FIRST",
        ],
        Some(br#"{"v":1,"refs":["aq:gul:epic:DIR-B-AMBIENT"]}"#),
    );
    assert_eq!(first_b.status.code(), Some(0), "{first_b:?}");
    assert!(first_b.stderr.is_empty(), "{first_b:?}");
    let env_b = serde_json::from_slice::<OutputEnvelopeV4>(&first_b.stdout).unwrap();
    let session_b = env_b.as_value()["session"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        stored_refs(&fixture_b, &session_b),
        vec!["aq:gul:task:DIR-B-FIRST", "aq:gul:epic:DIR-B-AMBIENT"]
    );

    let retry_b = run_podway_in_dir(
        &fixture_b.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Replay direction B",
            "--idempotency-key",
            "replay-dir-b",
            "--context-ref",
            "aq:gul:task:DIR-B-RETRY-DIFFERENT",
        ],
        Some(b"not-valid-json"),
    );
    assert_eq!(retry_b.status.code(), Some(0), "{retry_b:?}");
    assert_eq!(
        String::from_utf8(retry_b.stderr.clone()).unwrap(),
        "podway: ignored AQUARIUM_CONTEXT (reason=invalid_json)\n"
    );
    assert_eq!(
        retry_b.stdout, first_b.stdout,
        "Direction B replay stdout must be byte-identical to original committed stdout"
    );
    assert_eq!(
        stored_refs(&fixture_b, &session_b),
        vec!["aq:gul:task:DIR-B-FIRST", "aq:gul:epic:DIR-B-AMBIENT"],
        "Direction B replay must leave first recorded refs unchanged"
    );
}

#[test]
fn xrefs004_all_cli_start_branches_and_interactive_replacement_record_refs() {
    let fixture = Fixture::new();
    fixture.run(&["init", "--idempotency-key", "init-branches"]);

    // 1. Plain start.
    let s1_out = run_podway_in_dir(
        &fixture.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "CLI branch 1 plain",
            "--idempotency-key",
            "cli-b1",
            "--context-ref",
            "aq:gul:task:CLI-S1",
        ],
        Some(br#"{"v":1,"refs":["aq:gul:epic:CLI-E1"]}"#),
    );
    assert_eq!(s1_out.status.code(), Some(0), "{s1_out:?}");
    let s1 = serde_json::from_slice::<OutputEnvelopeV4>(&s1_out.stdout)
        .unwrap()
        .as_value()["session"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        stored_refs(&fixture, &s1),
        vec!["aq:gul:task:CLI-S1", "aq:gul:epic:CLI-E1"]
    );

    // 2. Plain start auto-archiving a disposed terminal current session.
    fixture.run(&["begin", "--idempotency-key", "cli-b2-begin"]);
    fixture.run(&[
        "cancel",
        "--reason",
        "Complete S1 for auto-archive.",
        "--idempotency-key",
        "cli-b2-cancel",
    ]);
    fixture.run(&[
        "disposition",
        "not-required",
        "--reason",
        "No external handoff.",
        "--idempotency-key",
        "cli-b2-dispose",
    ]);
    let s2_out = run_podway_in_dir(
        &fixture.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "CLI branch 2 auto-archive",
            "--idempotency-key",
            "cli-b2-start",
            "--context-ref",
            "aq:gul:task:CLI-S2",
        ],
        None,
    );
    assert_eq!(s2_out.status.code(), Some(0), "{s2_out:?}");
    let s2 = serde_json::from_slice::<OutputEnvelopeV4>(&s2_out.stdout)
        .unwrap()
        .as_value()["session"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(s1, s2);
    assert_eq!(stored_refs(&fixture, &s2), vec!["aq:gul:task:CLI-S2"]);
    assert_eq!(
        stored_refs(&fixture, &s1),
        vec!["aq:gul:task:CLI-S1", "aq:gul:epic:CLI-E1"]
    );

    // 3. start --on-existing preserve on a running session.
    fixture.run(&["begin", "--idempotency-key", "cli-b3-begin"]);
    let s3_out = run_podway_in_dir(
        &fixture.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "CLI branch 3 preserve",
            "--on-existing",
            "preserve",
            "--supersede-reason",
            "Superseding S2 with S3.",
            "--idempotency-key",
            "cli-b3-start",
            "--context-ref",
            "aq:gul:task:CLI-S3",
        ],
        Some(br#"{"v":1,"refs":["aq:gul:epic:CLI-E3"]}"#),
    );
    assert_eq!(s3_out.status.code(), Some(0), "{s3_out:?}");
    let s3 = serde_json::from_slice::<OutputEnvelopeV4>(&s3_out.stdout)
        .unwrap()
        .as_value()["session"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        stored_refs(&fixture, &s3),
        vec!["aq:gul:task:CLI-S3", "aq:gul:epic:CLI-E3"]
    );
    assert_eq!(stored_refs(&fixture, &s2), vec!["aq:gul:task:CLI-S2"]);

    // 4. start --on-existing delete on a prepared session (cascades S3's refs).
    let s4_out = run_podway_in_dir(
        &fixture.0,
        true,
        &[
            "--json",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "CLI branch 4 delete",
            "--on-existing",
            "delete",
            "--idempotency-key",
            "cli-b4-start",
            "--context-ref",
            "aq:gul:task:CLI-S4",
        ],
        None,
    );
    assert_eq!(s4_out.status.code(), Some(0), "{s4_out:?}");
    let s4 = serde_json::from_slice::<OutputEnvelopeV4>(&s4_out.stdout)
        .unwrap()
        .as_value()["session"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(stored_refs(&fixture, &s4), vec!["aq:gul:task:CLI-S4"]);
    assert!(
        stored_refs(&fixture, &s3).is_empty(),
        "deleted S3's refs must be removed"
    );

    // 5. Interactive continuation on prepared S4 with invalid AQUARIUM_CONTEXT:
    //    emits exactly 1 fixed diagnostic line, creates no new session, leaves S4 & refs intact.
    let (cont_out, cont_rendered) = run_start_in_pty(
        &fixture,
        &[
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Interactive continue",
            "--idempotency-key",
            "cli-b5-continue",
            "--context-ref",
            "aq:gul:task:NEVER-PERSISTED",
        ],
        Some(b"{not-json"),
        &[(b"Choose [1]: ", b"\n")],
    );
    assert!(cont_out.status.success(), "{cont_out:?}");
    assert_eq!(
        cont_rendered.matches("podway-test-pty-exit:0").count(),
        1,
        "{cont_rendered}"
    );
    assert!(
        cont_rendered.contains("No new session was created"),
        "interactive continuation must confirm no new session was created:\n{cont_rendered}"
    );
    assert_eq!(
        cont_rendered
            .matches("podway: ignored AQUARIUM_CONTEXT (reason=invalid_json)")
            .count(),
        1,
        "interactive continue must emit exactly one fixed ambient diagnostic:\n{cont_rendered}"
    );
    assert_eq!(current_session_id(&fixture), s4);
    assert_eq!(stored_refs(&fixture, &s4), vec!["aq:gul:task:CLI-S4"]);

    // 6. Interactive dispose-and-archive of an undisposed terminal session (R5-10):
    //    dispatches session.start_replace without --on-existing, records merged refs on new S5,
    //    and leaves archived S4's refs intact!
    fixture.run(&["begin", "--idempotency-key", "cli-b6-begin"]);
    fixture.run(&[
        "cancel",
        "--reason",
        "Leave S4 as undisposed terminal.",
        "--idempotency-key",
        "cli-b6-cancel",
    ]);
    let (dispose_out, dispose_rendered) = run_start_in_pty(
        &fixture,
        &[
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "CLI branch 6 interactive dispose-archive",
            "--idempotency-key",
            "cli-b6-start",
            "--context-ref",
            "aq:gul:task:CLI-S5-INTERACTIVE",
        ],
        Some(br#"{"v":1,"refs":["aq:gul:epic:CLI-E5-AMBIENT"]}"#),
        &[
            (b"Choose [1]: ", b"3\n"),
            (
                b"No-handoff reason (EOF cancels): ",
                b"Interactive disposal for XREFS-004.\n",
            ),
            (b"Actor (optional) (EOF cancels): ", b"\n"),
        ],
    );
    assert!(
        dispose_out.status.success(),
        "interactive dispose-and-archive failed: {dispose_out:?}\n{dispose_rendered}"
    );
    assert_eq!(
        dispose_rendered.matches("podway-test-pty-exit:0").count(),
        1,
        "{dispose_rendered}"
    );
    let s5 = current_session_id(&fixture);
    assert_ne!(s5, s4);
    assert_eq!(
        stored_refs(&fixture, &s5),
        vec![
            "aq:gul:task:CLI-S5-INTERACTIVE",
            "aq:gul:epic:CLI-E5-AMBIENT",
        ]
    );
    assert_eq!(
        stored_refs(&fixture, &s4),
        vec!["aq:gul:task:CLI-S4"],
        "archived undisposed-then-disposed predecessor S4 must keep its refs intact"
    );
    assert_eq!(stored_refs(&fixture, &s2), vec!["aq:gul:task:CLI-S2"]);
    assert_eq!(
        stored_refs(&fixture, &s1),
        vec!["aq:gul:task:CLI-S1", "aq:gul:epic:CLI-E1"]
    );

    // 7. Interactive preserve replacement on running S5 with malformed AQUARIUM_CONTEXT emits
    //    exactly one diagnostic line across the prompt round-trip, records explicit refs on S6,
    //    and leaves archived predecessor S5's refs intact.
    fixture.run(&["begin", "--idempotency-key", "cli-b7-begin"]);
    let bad_interactive_ambient = br#"{"v":2,"refs":["aq:gul:task:IGNORED"]}"#;
    let (bad_int_out, bad_int_rendered) = run_start_in_pty(
        &fixture,
        &[
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "Interactive preserve with invalid ambient",
            "--idempotency-key",
            "cli-b7-interactive-preserve",
            "--context-ref",
            "aq:gul:task:CLI-S6-INTERACTIVE-EXPLICIT",
        ],
        Some(bad_interactive_ambient),
        &[
            (b"Choose [1]: ", b"2\n"),
            (
                b"Supersede reason (EOF cancels): ",
                b"Interactive preserve with invalid ambient\n",
            ),
            (b"Actor (optional) (EOF cancels): ", b"\n"),
        ],
    );
    assert!(
        bad_int_out.status.success(),
        "interactive preserve with bad ambient failed: {bad_int_out:?}\n{bad_int_rendered}"
    );
    assert_eq!(
        bad_int_rendered.matches("podway-test-pty-exit:0").count(),
        1,
        "{bad_int_rendered}"
    );
    assert_eq!(
        bad_int_rendered
            .matches("podway: ignored AQUARIUM_CONTEXT (reason=unsupported_version)")
            .count(),
        1,
        "expected exactly one ambient diagnostic line across interactive replacement:\n{bad_int_rendered}"
    );
    let s6 = current_session_id(&fixture);
    assert_ne!(s6, s5);
    assert_eq!(
        stored_refs(&fixture, &s6),
        vec!["aq:gul:task:CLI-S6-INTERACTIVE-EXPLICIT"]
    );
    assert_eq!(
        stored_refs(&fixture, &s5),
        vec![
            "aq:gul:task:CLI-S5-INTERACTIVE",
            "aq:gul:epic:CLI-E5-AMBIENT",
        ],
        "preserved predecessor S5 must keep its refs intact"
    );
}

#[test]
fn xrefs004_closed_stderr_pipe_still_succeeds_and_replays_with_invalid_ambient() {
    let fixture = Fixture::new();
    fixture.run(&["init", "--idempotency-key", "init-broken-stderr"]);

    let run_with_closed_stderr = |key: &str, explicit_ref: &str| {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let child = Command::new(podway_binary())
            .arg("--worktree")
            .arg(&fixture.0)
            .args([
                "--json",
                "start",
                "--preset",
                "small-change-v3",
                "--task",
                "Broken stderr start",
                "--idempotency-key",
                key,
                "--context-ref",
                explicit_ref,
            ])
            .current_dir(&fixture.0)
            .env_remove("HOME")
            .env_remove("XDG_CONFIG_HOME")
            .env("AQUARIUM_CONTEXT", "{broken-ambient-json")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(writer))
            .spawn()
            .unwrap();
        child.wait_with_output().unwrap()
    };

    let first = run_with_closed_stderr("closed-stderr-start", "aq:gul:task:STDERR-1");
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    let first_env = serde_json::from_slice::<OutputEnvelopeV4>(&first.stdout).unwrap();
    assert_eq!(first_env.as_value()["command"], "session.start");
    let sid = current_session_id(&fixture);
    assert_eq!(stored_refs(&fixture, &sid), vec!["aq:gul:task:STDERR-1"]);

    // Exact retry with closed stderr and a different explicit ref replays byte-identically.
    let replay = run_with_closed_stderr("closed-stderr-start", "aq:gul:task:STDERR-2");
    assert_eq!(replay.status.code(), Some(0), "{replay:?}");
    assert_eq!(replay.stdout, first.stdout);
    assert_eq!(stored_refs(&fixture, &sid), vec!["aq:gul:task:STDERR-1"]);
}

#[test]
fn xrefs004_help_and_completions_include_context_ref_on_start_only() {
    let fixture = Fixture::new();

    for topic in [
        &["help", "start"][..],
        &["help", "session.start"],
        &["help", "session.start_replace"],
    ] {
        let out = fixture.run(topic);
        let text = out["result"]["text"].as_str().unwrap();
        assert!(
            text.contains("--context-ref"),
            "{topic:?} help omits --context-ref:\n{text}"
        );
    }

    for shell in ["bash", "zsh", "fish"] {
        let out = fixture.raw_output(&["completions", shell]);
        assert!(out.status.success(), "{shell}: {out:?}");
        let script = String::from_utf8(out.stdout).unwrap();
        match shell {
            "bash" | "zsh" => {
                let start_block = script
                    .split("\"start\")\n")
                    .nth(1)
                    .unwrap()
                    .split(";;")
                    .next()
                    .unwrap();
                assert!(start_block.contains("--context-ref"), "{shell} start block");
                for other_route in [
                    "status",
                    "observe",
                    "next",
                    "begin",
                    "complete",
                    "archive list",
                    "reset",
                ] {
                    let other_block = script
                        .split(&format!("\"{other_route}\")\n"))
                        .nth(1)
                        .unwrap()
                        .split(";;")
                        .next()
                        .unwrap();
                    assert!(
                        !other_block.contains("--context-ref"),
                        "{shell} route `{other_route}` must not complete --context-ref"
                    );
                }
            }
            "fish" => {
                let matches: Vec<&str> = script
                    .lines()
                    .filter(|line| line.contains("-l context-ref"))
                    .collect();
                assert_eq!(
                    matches.len(),
                    1,
                    "fish must complete context-ref on start only"
                );
                assert!(matches[0].contains("__podway_route_is \"start\""));
            }
            _ => unreachable!(),
        }
    }
}
