//! XREFS-005 Engine integration tests: `session.context` (`context show`) read semantics,
//! current & archived targeting in both Contract Generation 1 and Generation 2, workspace
//! and session fences, write-free Store invariance, fail-closed corruption detection, and
//! ADR-0046 R5-05 mixed-ref observer remote-projection sensitivity fixture.

use std::{
    fs,
    time::{Duration, Instant},
};

use podway_core::{
    ContextRefListV1, ContextRefV1, ReasonV2, Revision, SessionId, Sha256Digest, UnixMillis,
    WorkspaceId,
};
use podway_engine::{
    direct_api::{
        DirectCommandV1, DirectRequestV1, DirectResponseV1, execute_direct_preflight_facts_v1,
        execute_direct_v1,
    },
    direct_execution::{
        DirectPreflightFactsRequestV1, DirectPreflightFactsResponseV1, DirectReadCommandV1,
        NativeDirectIdSourceV1,
    },
    direct_start::DirectStartCommandV1,
    execution::ExecutionClockV1,
    successor_execution::{DirectSuccessorMutationV1, SuccessorCursor, SuccessorCursorMutation},
    workspace::DirectWorkspaceResolverV1,
};
use podway_git::{
    DiagnosticPathDisplayV1, LosslessPathV1, NativeGitResolverV1, WORKTREE_SELECTOR_VERSION_V1,
    WorktreeSelectorV1,
};
use podway_protocol::{
    ContractGenerationV1, MAX_DIRECT_OUTPUT_BYTES_V1, OutputEnvelopeV4, RequestIdV1,
    Rfc3339MillisV1, SessionDeletionModeV1, SessionIdentityPreconditionsWireV1,
    SessionStartCommandV1, SessionStartReplaceV1, SessionStartSourceV1, SessionStartV1,
    build_identity_v1, serialized_json_len_v1, validate_command_result_v2,
};
use podway_store::IdempotencyKeyV1;
use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::TempDir;

struct FixedClock(u64);

impl ExecutionClockV1 for FixedClock {
    fn now(&self) -> UnixMillis {
        UnixMillis::new(self.0)
    }
}

struct Xrefs005Engine {
    temporary: TempDir,
    selector: WorktreeSelectorV1,
    resolver: DirectWorkspaceResolverV1<NativeGitResolverV1>,
    workspace_id: WorkspaceId,
}

impl Xrefs005Engine {
    fn new() -> Self {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "--quiet"])
                .arg(&root)
                .status()
                .unwrap()
                .success()
        );
        let display = DiagnosticPathDisplayV1::new(root.to_string_lossy().into_owned()).unwrap();
        let path_bytes = std::os::unix::ffi::OsStrExt::as_bytes(root.as_os_str());
        let selector = WorktreeSelectorV1::new(
            WORKTREE_SELECTOR_VERSION_V1,
            None,
            LosslessPathV1::from_raw_bytes(path_bytes, display).unwrap(),
        )
        .unwrap();
        let manifest =
            Sha256Digest::new(build_identity_v1().contract_manifest_digest().to_owned()).unwrap();
        let resolver = DirectWorkspaceResolverV1::new(NativeGitResolverV1::new(), manifest);

        let mut engine = Self {
            temporary,
            selector,
            resolver,
            workspace_id: WorkspaceId::new("00000000-0000-4000-8000-000000000001").unwrap(),
        };
        let init = engine.expect_ok(
            DirectCommandV1::WorkspaceInit {
                repair: false,
                workspace_kind: podway_core::WorkspaceKindV1::GitWorktree,
            },
            Some("init-xrefs005"),
            None,
            ContractGenerationV1::Generation1,
        );
        let uuid = init["workspace"]["uuid"].as_str().unwrap().to_owned();
        engine.workspace_id = WorkspaceId::new(uuid).unwrap();
        engine
    }

    fn db_path(&self) -> std::path::PathBuf {
        self.temporary.path().join(".podway/runtime/state.sqlite3")
    }

    fn execute(
        &self,
        command: DirectCommandV1,
        key: Option<&str>,
        expected_workspace_id: Option<WorkspaceId>,
        generation: ContractGenerationV1,
    ) -> DirectResponseV1 {
        let request = DirectRequestV1 {
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            selector: self.selector.clone(),
            expected_workspace_id,
            command,
            idempotency_key: key.map(|k| IdempotencyKeyV1::new(k).unwrap()),
            deadline: Instant::now() + Duration::from_secs(10),
            observed_at: Rfc3339MillisV1::new("2026-12-07T12:00:00.000Z").unwrap(),
            timeout_ms: 10_000,
            generation,
            return_observation: false,
        };
        execute_direct_v1(
            &self.resolver,
            request,
            &FixedClock(1_765_108_800_000),
            &NativeDirectIdSourceV1,
        )
        .unwrap()
    }

    fn expect_ok(
        &self,
        command: DirectCommandV1,
        key: Option<&str>,
        expected_workspace_id: Option<WorkspaceId>,
        generation: ContractGenerationV1,
    ) -> Value {
        match self.execute(command, key, expected_workspace_id, generation) {
            DirectResponseV1::Success(envelope) => {
                assert!(
                    serialized_json_len_v1(envelope.as_value()).unwrap()
                        <= MAX_DIRECT_OUTPUT_BYTES_V1
                );
                envelope.into_value()
            }
            DirectResponseV1::Failure(error) => {
                panic!("expected success, got failure: {}", error.as_value())
            }
        }
    }

    fn expect_err(
        &self,
        command: DirectCommandV1,
        expected_workspace_id: Option<WorkspaceId>,
        generation: ContractGenerationV1,
    ) -> Value {
        match self.execute(command, None, expected_workspace_id, generation) {
            DirectResponseV1::Failure(error) => error.into_value(),
            DirectResponseV1::Success(envelope) => {
                panic!("expected failure, got success: {}", envelope.as_value())
            }
        }
    }

    fn start_plain(&self, key: &str, title: &str, refs: ContextRefListV1) -> SessionId {
        let response = self.expect_ok(
            DirectCommandV1::Start {
                command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                    start: SessionStartV1 {
                        source: SessionStartSourceV1::Preset {
                            preset: "small-change-v3".to_owned(),
                        },
                        expected_procedure_digest: None,
                        task_title: title.to_owned(),
                        dry_run: false,
                    },
                    preconditions: None,
                }),
                context_refs: refs,
            },
            Some(key),
            Some(self.workspace_id.clone()),
            ContractGenerationV1::Generation2,
        );
        SessionId::new(response["session"]["id"].as_str().unwrap().to_owned()).unwrap()
    }

    fn observe_cursor(&self) -> SuccessorCursor {
        let request = DirectPreflightFactsRequestV1 {
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            selector: self.selector.clone(),
            expected_workspace_id: Some(self.workspace_id.clone()),
            expected_session_id: None,
            deadline: Instant::now() + Duration::from_secs(10),
            observed_at: Rfc3339MillisV1::new("2026-12-07T12:00:00.000Z").unwrap(),
            timeout_ms: 10_000,
            generation: ContractGenerationV1::Generation2,
        };
        match execute_direct_preflight_facts_v1(
            &self.resolver,
            request,
            &FixedClock(1_765_108_800_000),
        )
        .unwrap()
        {
            DirectPreflightFactsResponseV1::Facts(facts) => *facts.successor_cursor.unwrap(),
            DirectPreflightFactsResponseV1::Failure(error) => {
                panic!("preflight facts failed: {error:?}")
            }
        }
    }

    fn begin_current(&self, key: &str) {
        let cursor = self.observe_cursor();
        self.expect_ok(
            DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
                cursor,
                operation: SuccessorCursorMutation::Begin(None),
                actor: None,
            }),
            Some(key),
            Some(self.workspace_id.clone()),
            ContractGenerationV1::Generation2,
        );
    }

    fn supersede_with_new(&self, key: &str, title: &str, refs: ContextRefListV1) -> SessionId {
        let observed = self.expect_ok(
            DirectCommandV1::Read {
                command: DirectReadCommandV1::Observe,
                expected_session_id: None,
            },
            None,
            Some(self.workspace_id.clone()),
            ContractGenerationV1::Generation2,
        );
        let session =
            SessionId::new(observed["session"]["id"].as_str().unwrap().to_owned()).unwrap();
        let revision = Revision::new(
            observed["result"]["cursor"]["session_revision"]
                .as_u64()
                .unwrap(),
        );
        let response = self.expect_ok(
            DirectCommandV1::Start {
                command: DirectStartCommandV1::Replace(SessionStartReplaceV1 {
                    start: SessionStartV1 {
                        source: SessionStartSourceV1::Preset {
                            preset: "small-change-v3".to_owned(),
                        },
                        expected_procedure_digest: None,
                        task_title: title.to_owned(),
                        dry_run: false,
                    },
                    mode: SessionDeletionModeV1::Supersede {
                        reason: "superseded for archive test".to_owned(),
                        actor: None,
                    },
                    preconditions: SessionIdentityPreconditionsWireV1 {
                        expected_session_id: session,
                        expected_session_revision: revision,
                    },
                }),
                context_refs: refs,
            },
            Some(key),
            Some(self.workspace_id.clone()),
            ContractGenerationV1::Generation2,
        );
        SessionId::new(response["session"]["id"].as_str().unwrap().to_owned()).unwrap()
    }

    fn read_context(
        &self,
        session_id: Option<SessionId>,
        archived: bool,
        expected_workspace_id: Option<WorkspaceId>,
        expected_session_id: Option<SessionId>,
        generation: ContractGenerationV1,
    ) -> DirectResponseV1 {
        self.execute(
            DirectCommandV1::Read {
                command: DirectReadCommandV1::SessionContext {
                    session_id,
                    archived,
                },
                expected_session_id,
            },
            None,
            expected_workspace_id,
            generation,
        )
    }

    fn cancel_current(&self, key: &str) {
        let cursor = self.observe_cursor();
        self.expect_ok(
            DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
                cursor,
                operation: SuccessorCursorMutation::Cancel(
                    ReasonV2::new("cancelled for fixture").unwrap(),
                ),
                actor: None,
            }),
            Some(key),
            Some(self.workspace_id.clone()),
            ContractGenerationV1::Generation2,
        );
    }
}

fn make_refs(raw: &[&str]) -> ContextRefListV1 {
    ContextRefListV1::from_explicit(raw.iter().copied()).unwrap()
}

fn assert_valid_context_envelope(
    envelope: &Value,
    expected_workspace: &WorkspaceId,
    expected_session: &SessionId,
    expected_location: &str,
    expected_refs: &[&str],
) {
    // Re-validate through closed OutputEnvelopeV4 and command result contract.
    OutputEnvelopeV4::from_value(envelope.clone()).expect("closed Output v4 validation");
    validate_command_result_v2("session.context", &envelope["result"])
        .expect("closed podway.session-context-result/v1 validation");

    assert_eq!(envelope["schema"], "podway.output/v4");
    assert_eq!(envelope["command"], "session.context");
    assert!(envelope.get("session").is_none());
    assert_eq!(envelope["workspace"]["uuid"], expected_workspace.as_str());

    let result = &envelope["result"];
    assert_eq!(result["schema"], "podway.session-context-result/v1");
    assert_eq!(result["workspace"], expected_workspace.as_str());
    assert_eq!(result["session"], expected_session.as_str());
    assert_eq!(result["session_location"], expected_location);
    assert_eq!(
        result["session_ref"],
        ContextRefV1::for_session(expected_session).as_str()
    );
    let actual_refs: Vec<&str> = result["context_refs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry.as_str().unwrap())
        .collect();
    assert_eq!(actual_refs, expected_refs);
}

#[test]
fn xrefs005_context_read_serves_current_empty_populated_and_archived_in_both_generations() {
    let engine = Xrefs005Engine::new();

    // 1. Empty current session refs.
    let empty_session = engine.start_plain("start-empty", "Empty refs", ContextRefListV1::empty());
    for generation in [
        ContractGenerationV1::Generation1,
        ContractGenerationV1::Generation2,
    ] {
        let DirectResponseV1::Success(env) = engine.read_context(
            None,
            false,
            Some(engine.workspace_id.clone()),
            Some(empty_session.clone()),
            generation,
        ) else {
            panic!("expected success for empty current session");
        };
        assert_valid_context_envelope(
            env.as_value(),
            &engine.workspace_id,
            &empty_session,
            "current",
            &[],
        );

        // Explicit --session matching current session succeeds identically.
        let DirectResponseV1::Success(explicit_env) = engine.read_context(
            Some(empty_session.clone()),
            false,
            Some(engine.workspace_id.clone()),
            Some(empty_session.clone()),
            generation,
        ) else {
            panic!("expected success for explicit current session");
        };
        assert_valid_context_envelope(
            explicit_env.as_value(),
            &engine.workspace_id,
            &empty_session,
            "current",
            &[],
        );
    }

    // 2. Begin and supersede so first session becomes archived, while new session has 16 ordered refs.
    engine.begin_current("begin-empty");
    let full_refs_owned: Vec<String> = (1..=16)
        .map(|index| format!("aq:gul:task:T-{index:02}"))
        .collect();
    let full_refs_str: Vec<&str> = full_refs_owned.iter().map(String::as_str).collect();
    let populated_session = engine.supersede_with_new(
        "start-populated",
        "Populated 16 refs",
        make_refs(&full_refs_str),
    );
    engine.begin_current("begin-populated");

    // Supersede again so `populated_session` moves to archive and `latest_session` is current.
    let latest_refs = ["aq:gul:epic:XREFS", "aq:gul:task:XREFS-005"];
    let latest_session =
        engine.supersede_with_new("start-latest", "Latest current", make_refs(&latest_refs));

    // Read current (`latest_session`) and archived (`populated_session` and `empty_session`) in both generations.
    for generation in [
        ContractGenerationV1::Generation1,
        ContractGenerationV1::Generation2,
    ] {
        let DirectResponseV1::Success(current_env) =
            engine.read_context(None, false, None, None, generation)
        else {
            panic!("expected current context success");
        };
        assert_valid_context_envelope(
            current_env.as_value(),
            &engine.workspace_id,
            &latest_session,
            "current",
            &latest_refs,
        );

        let DirectResponseV1::Success(archived_populated) = engine.read_context(
            Some(populated_session.clone()),
            true,
            Some(engine.workspace_id.clone()),
            Some(populated_session.clone()),
            generation,
        ) else {
            panic!("expected archived populated context success");
        };
        assert_valid_context_envelope(
            archived_populated.as_value(),
            &engine.workspace_id,
            &populated_session,
            "archived",
            &full_refs_str,
        );

        let DirectResponseV1::Success(archived_empty) =
            engine.read_context(Some(empty_session.clone()), true, None, None, generation)
        else {
            panic!("expected archived empty context success");
        };
        assert_valid_context_envelope(
            archived_empty.as_value(),
            &engine.workspace_id,
            &empty_session,
            "archived",
            &[],
        );
    }
}

#[test]
fn xrefs005_context_read_targeting_and_fence_refusals() {
    let engine = Xrefs005Engine::new();
    let other_workspace = WorkspaceId::new("00000000-0000-4000-8000-0000000000ff").unwrap();
    let missing_session = SessionId::new("00000000-0000-4000-8000-00000000feed").unwrap();

    // 1. `--archived` without `--session` fails with REQUEST_INVALID (exit 2).
    let err = engine.expect_err(
        DirectCommandV1::Read {
            command: DirectReadCommandV1::SessionContext {
                session_id: None,
                archived: true,
            },
            expected_session_id: None,
        },
        None,
        ContractGenerationV1::Generation2,
    );
    assert_eq!(err["code"], "REQUEST_INVALID");
    assert_eq!(err["exit_code"], 2);

    // 2. No current session: default read -> SESSION_NOT_FOUND (exit 1).
    let err = engine.expect_err(
        DirectCommandV1::Read {
            command: DirectReadCommandV1::SessionContext {
                session_id: None,
                archived: false,
            },
            expected_session_id: None,
        },
        None,
        ContractGenerationV1::Generation2,
    );
    assert_eq!(err["code"], "SESSION_NOT_FOUND");
    assert_eq!(err["exit_code"], 1);

    // 3. No current session with explicit `--session` -> SESSION_ID_MISMATCH (exit 4).
    let err = engine.expect_err(
        DirectCommandV1::Read {
            command: DirectReadCommandV1::SessionContext {
                session_id: Some(missing_session.clone()),
                archived: false,
            },
            expected_session_id: None,
        },
        None,
        ContractGenerationV1::Generation2,
    );
    assert_eq!(err["code"], "SESSION_ID_MISMATCH");
    assert_eq!(err["exit_code"], 4);

    // 4. Start first session, begin, supersede -> first is archived, second is current.
    let archived_id =
        engine.start_plain("start-first", "First", make_refs(&["aq:gul:task:FIRST-1"]));
    engine.begin_current("begin-first");
    let current_id = engine.supersede_with_new(
        "start-second",
        "Second",
        make_refs(&["aq:gul:task:SECOND-1"]),
    );

    // 5. Archived session targeted WITHOUT `--archived` -> SESSION_ID_MISMATCH (exit 4).
    let err = engine.expect_err(
        DirectCommandV1::Read {
            command: DirectReadCommandV1::SessionContext {
                session_id: Some(archived_id.clone()),
                archived: false,
            },
            expected_session_id: None,
        },
        None,
        ContractGenerationV1::Generation2,
    );
    assert_eq!(err["code"], "SESSION_ID_MISMATCH");
    assert_eq!(err["exit_code"], 4);

    // 6. Current session targeted WITH `--archived` -> SESSION_ARCHIVE_NOT_FOUND (exit 1).
    let err = engine.expect_err(
        DirectCommandV1::Read {
            command: DirectReadCommandV1::SessionContext {
                session_id: Some(current_id.clone()),
                archived: true,
            },
            expected_session_id: None,
        },
        None,
        ContractGenerationV1::Generation2,
    );
    assert_eq!(err["code"], "SESSION_ARCHIVE_NOT_FOUND");
    assert_eq!(err["exit_code"], 1);

    // 7a. Missing archive with `--archived` (no mismatched fence) -> SESSION_ARCHIVE_NOT_FOUND (exit 1).
    let err = engine.expect_err(
        DirectCommandV1::Read {
            command: DirectReadCommandV1::SessionContext {
                session_id: Some(missing_session.clone()),
                archived: true,
            },
            expected_session_id: None,
        },
        None,
        ContractGenerationV1::Generation2,
    );
    assert_eq!(err["code"], "SESSION_ARCHIVE_NOT_FOUND");
    assert_eq!(err["exit_code"], 1);

    // 7b. Missing archive with mismatched `--if-session-id` checks the fence first (matching
    //     `ArchiveShow`) -> SESSION_ID_MISMATCH (exit 4).
    let err = engine.expect_err(
        DirectCommandV1::Read {
            command: DirectReadCommandV1::SessionContext {
                session_id: Some(missing_session.clone()),
                archived: true,
            },
            expected_session_id: Some(current_id.clone()),
        },
        None,
        ContractGenerationV1::Generation2,
    );
    assert_eq!(err["code"], "SESSION_ID_MISMATCH");
    assert_eq!(err["exit_code"], 4);

    // 8. Mismatched `--if-workspace-uuid` -> WORKSPACE_UUID_MISMATCH (exit 4).
    let err = engine.expect_err(
        DirectCommandV1::Read {
            command: DirectReadCommandV1::SessionContext {
                session_id: None,
                archived: false,
            },
            expected_session_id: None,
        },
        Some(other_workspace),
        ContractGenerationV1::Generation2,
    );
    assert_eq!(err["code"], "WORKSPACE_UUID_MISMATCH");
    assert_eq!(err["exit_code"], 4);

    // 9. Mismatched `--if-session-id` on current and archived reads -> SESSION_ID_MISMATCH (exit 4).
    for (session_id, archived) in [
        (None, false),
        (Some(current_id.clone()), false),
        (Some(archived_id.clone()), true),
    ] {
        let err = engine.expect_err(
            DirectCommandV1::Read {
                command: DirectReadCommandV1::SessionContext {
                    session_id,
                    archived,
                },
                expected_session_id: Some(missing_session.clone()),
            },
            Some(engine.workspace_id.clone()),
            ContractGenerationV1::Generation2,
        );
        assert_eq!(err["code"], "SESSION_ID_MISMATCH");
        assert_eq!(err["exit_code"], 4);
    }

    // Cancel current to verify context read still works on terminal current session in both generations.
    engine.begin_current("begin-second");
    engine.cancel_current("cancel-second");
    for generation in [
        ContractGenerationV1::Generation1,
        ContractGenerationV1::Generation2,
    ] {
        let DirectResponseV1::Success(terminal_env) = engine.read_context(
            None,
            false,
            Some(engine.workspace_id.clone()),
            Some(current_id.clone()),
            generation,
        ) else {
            panic!("expected terminal current session context read to succeed");
        };
        assert_valid_context_envelope(
            terminal_env.as_value(),
            &engine.workspace_id,
            &current_id,
            "current",
            &["aq:gul:task:SECOND-1"],
        );
    }
}

#[test]
fn xrefs005_context_read_is_write_free_and_fails_closed_on_corrupt_ref_rows() {
    let engine = Xrefs005Engine::new();
    let session_id = engine.start_plain(
        "start-wf",
        "Write-free check",
        make_refs(&["aq:gul:task:WF-1", "aq:gul:epic:WF-E"]),
    );

    // Checkpoint WAL so the main SQLite file captures all committed state cleanly.
    {
        let conn = Connection::open(engine.db_path()).unwrap();
        let _: (i64, i64, i64) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
    }

    let db_before = fs::read(engine.db_path()).unwrap();
    let wal_path = engine
        .temporary
        .path()
        .join(".podway/runtime/state.sqlite3-wal");
    let wal_before = fs::read(&wal_path).ok();
    let (seq_before, journal_before, outcomes_before): (i64, i64, i64) = {
        let conn = Connection::open(engine.db_path()).unwrap();
        (
            conn.query_row(
                "SELECT next_workspace_sequence FROM workspace_state",
                [],
                |row| row.get(0),
            )
            .unwrap(),
            conn.query_row("SELECT COUNT(*) FROM operational_journal", [], |row| {
                row.get(0)
            })
            .unwrap(),
            conn.query_row("SELECT COUNT(*) FROM mutation_outcomes", [], |row| {
                row.get(0)
            })
            .unwrap(),
        )
    };

    for generation in [
        ContractGenerationV1::Generation1,
        ContractGenerationV1::Generation2,
    ] {
        let DirectResponseV1::Success(env) =
            engine.read_context(None, false, None, None, generation)
        else {
            panic!("context read should succeed");
        };
        assert_eq!(
            env.as_value()["workspace"]["latest_workspace_sequence"].as_i64(),
            Some(seq_before)
        );
    }

    assert_eq!(fs::read(engine.db_path()).unwrap(), db_before);
    assert_eq!(fs::read(&wal_path).ok(), wal_before);
    let (seq_after, journal_after, outcomes_after): (i64, i64, i64) = {
        let conn = Connection::open(engine.db_path()).unwrap();
        (
            conn.query_row(
                "SELECT next_workspace_sequence FROM workspace_state",
                [],
                |row| row.get(0),
            )
            .unwrap(),
            conn.query_row("SELECT COUNT(*) FROM operational_journal", [], |row| {
                row.get(0)
            })
            .unwrap(),
            conn.query_row("SELECT COUNT(*) FROM mutation_outcomes", [], |row| {
                row.get(0)
            })
            .unwrap(),
        )
    };
    assert_eq!(
        (seq_after, journal_after, outcomes_after),
        (seq_before, journal_before, outcomes_before)
    );

    // Corrupt ordinal gap (delete ordinal 1, leaving ordinal 2) -> fail closed with WORKSPACE_STATE_UNREADABLE (exit 5).
    {
        let conn = Connection::open(engine.db_path()).unwrap();
        conn.execute(
            "DELETE FROM successor_session_context_refs WHERE session_id = ?1 AND ordinal = 1",
            [session_id.as_str()],
        )
        .unwrap();
    }
    let err = engine.expect_err(
        DirectCommandV1::Read {
            command: DirectReadCommandV1::SessionContext {
                session_id: None,
                archived: false,
            },
            expected_session_id: None,
        },
        None,
        ContractGenerationV1::Generation2,
    );
    assert_eq!(err["code"], "WORKSPACE_STATE_UNREADABLE");
    assert_eq!(err["exit_code"], 5);
}

/// Test-local R5-05 observer reference projection helper matching
/// `docs/specs/interfaces/observer-consumer-contract.md`:
/// - `schema`, `workspace`, `session`, `session_location`, and `session_ref` are **S** (safe display).
/// - Under the observer contract's fail-closed default, every `context_refs[]` entry stays host-only
///   (**H**) on the Mac unless an example consumer-owned remote-projection contract allowlists its
///   `(tool, kind)` as **T**; handle-bearing foreign refs (for example
///   `aq:haepari:lock-request:<request-id>`, ADR-0046 R5-05) and unrecognized kinds stay **H**.
fn project_session_context_for_remote_observer(native_result: &Value) -> (Value, Vec<String>) {
    fn is_example_consumer_allowlisted_ref(context_ref: &str) -> bool {
        let parsed = ContextRefV1::parse(context_ref).expect("native ref is valid");
        matches!(
            (parsed.tool(), parsed.kind()),
            ("gul", "task") | ("gul", "epic") | ("git", "commit") | ("mulgae", "run")
        )
    }

    let mut withheld_host_only = Vec::new();
    let mut allowlisted_refs = Vec::new();
    for entry in native_result["context_refs"].as_array().unwrap() {
        let raw = entry.as_str().unwrap();
        if is_example_consumer_allowlisted_ref(raw) {
            allowlisted_refs.push(raw.to_owned());
        } else {
            withheld_host_only.push(raw.to_owned());
        }
    }
    let remote_dto = json!({
        "schema": native_result["schema"],
        "workspace": native_result["workspace"],
        "session": native_result["session"],
        "session_location": native_result["session_location"],
        "session_ref": native_result["session_ref"],
        "context_refs": allowlisted_refs,
    });
    (remote_dto, withheld_host_only)
}

#[test]
fn xrefs005_r5_05_mixed_ref_sensitivity_fixture_returns_exact_native_and_withholds_handles() {
    const HANDLE_REF: &str = "aq:haepari:lock-request:req-01948a7b-host-handle";
    const UNKNOWN_KIND_REF: &str = "aq:customtool:opaque-handle:unknown-kind-42";
    let mixed = [
        "aq:gul:task:XREFS-005",
        "aq:gul:epic:XREFS",
        HANDLE_REF,
        "aq:git:commit:0123456789abcdef0123456789abcdef01234567",
        UNKNOWN_KIND_REF,
        "aq:mulgae:run:run-2026-12-07",
    ];

    let engine = Xrefs005Engine::new();
    let session_id = engine.start_plain("start-r5-05", "Mixed refs R5-05", make_refs(&mixed));

    for generation in [
        ContractGenerationV1::Generation1,
        ContractGenerationV1::Generation2,
    ] {
        let DirectResponseV1::Success(env) = engine.read_context(
            None,
            false,
            Some(engine.workspace_id.clone()),
            Some(session_id.clone()),
            generation,
        ) else {
            panic!("expected native session.context success");
        };
        // Native result preserves all refs verbatim in exact stored order.
        assert_valid_context_envelope(
            env.as_value(),
            &engine.workspace_id,
            &session_id,
            "current",
            &mixed,
        );

        // Test-local observer remote-projection boundary defaults entries to host-only (**H**),
        // withholding both handle-bearing foreign refs and unrecognized `(tool, kind)` entries.
        let (remote_dto, withheld) =
            project_session_context_for_remote_observer(&env.as_value()["result"]);
        assert_eq!(
            withheld,
            vec![HANDLE_REF.to_owned(), UNKNOWN_KIND_REF.to_owned()]
        );
        let serialized_remote = serde_json::to_string(&remote_dto).unwrap();
        assert!(
            !serialized_remote.contains(HANDLE_REF),
            "handle-bearing foreign ref leaked into remote projection: {serialized_remote}"
        );
        assert!(
            !serialized_remote.contains("haepari:lock-request"),
            "haepari lock-request namespace leaked into remote projection: {serialized_remote}"
        );
        assert!(
            !serialized_remote.contains(UNKNOWN_KIND_REF),
            "unrecognized ref kind leaked into remote projection: {serialized_remote}"
        );
        assert_eq!(
            remote_dto["session_ref"],
            ContextRefV1::for_session(&session_id).as_str()
        );
        assert_eq!(
            remote_dto["context_refs"],
            json!([
                "aq:gul:task:XREFS-005",
                "aq:gul:epic:XREFS",
                "aq:git:commit:0123456789abcdef0123456789abcdef01234567",
                "aq:mulgae:run:run-2026-12-07",
            ])
        );
    }
}
