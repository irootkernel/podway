//! XREFS-004 Engine integration tests: start request identity exclusion, exact replay
//! invariance, atomic recording across every session-creating start branch, and zero
//! leakage into operational journal, templates, recovery recipes, guidance, or delegation.

use std::time::{Duration, Instant};

use podway_core::{
    ContextRefListV1, MAX_CONTEXT_REFS_V1, ReasonV2, Revision, SessionId, Sha256Digest, UnixMillis,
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
    direct_sessions::DirectSessionCommandV1,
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
    ContractGenerationV1, RequestIdV1, Rfc3339MillisV1, SessionDeletionModeV1,
    SessionIdentityPreconditionsWireV1, SessionStartCommandV1, SessionStartReplaceV1,
    SessionStartSourceV1, SessionStartV1, SliceCommandV1, TerminalDispositionInputV1,
    build_identity_v1, canonical_direct_start_digest_with_observation_v1,
};
use podway_store::IdempotencyKeyV1;
use rusqlite::Connection;
use serde_json::Value;
use tempfile::TempDir;

struct FixedClock(u64);

impl ExecutionClockV1 for FixedClock {
    fn now(&self) -> UnixMillis {
        UnixMillis::new(self.0)
    }
}

struct Xrefs004Engine {
    temporary: TempDir,
    selector: WorktreeSelectorV1,
    resolver: DirectWorkspaceResolverV1<NativeGitResolverV1>,
    workspace_id: WorkspaceId,
}

impl Xrefs004Engine {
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
            Some("init-xrefs004"),
            ContractGenerationV1::Generation1,
            false,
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
        generation: ContractGenerationV1,
        return_observation: bool,
    ) -> DirectResponseV1 {
        let request = DirectRequestV1 {
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            selector: self.selector.clone(),
            expected_workspace_id: None,
            command,
            idempotency_key: key.map(|k| IdempotencyKeyV1::new(k).unwrap()),
            deadline: Instant::now() + Duration::from_secs(10),
            observed_at: Rfc3339MillisV1::new("2026-12-07T12:00:00.000Z").unwrap(),
            timeout_ms: 10_000,
            generation,
            return_observation,
        };
        execute_direct_v1(
            &self.resolver,
            request,
            &FixedClock(1_765_108_800_000),
            &NativeDirectIdSourceV1,
        )
        .unwrap()
    }

    fn execute_with_workspace(
        &self,
        command: DirectCommandV1,
        key: Option<&str>,
        generation: ContractGenerationV1,
        return_observation: bool,
    ) -> DirectResponseV1 {
        let request = DirectRequestV1 {
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            selector: self.selector.clone(),
            expected_workspace_id: Some(self.workspace_id.clone()),
            command,
            idempotency_key: key.map(|k| IdempotencyKeyV1::new(k).unwrap()),
            deadline: Instant::now() + Duration::from_secs(10),
            observed_at: Rfc3339MillisV1::new("2026-12-07T12:00:00.000Z").unwrap(),
            timeout_ms: 10_000,
            generation,
            return_observation,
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
        generation: ContractGenerationV1,
        return_observation: bool,
    ) -> Value {
        match self.execute(command, key, generation, return_observation) {
            DirectResponseV1::Success(output) => output.into_value(),
            DirectResponseV1::Failure(error) => panic!("expected success, got error: {error:?}"),
        }
    }

    fn expect_ok_bytes(
        &self,
        command: DirectCommandV1,
        key: Option<&str>,
        generation: ContractGenerationV1,
        return_observation: bool,
    ) -> Vec<u8> {
        match self.execute(command, key, generation, return_observation) {
            DirectResponseV1::Success(output) => serde_json::to_vec(&output).unwrap(),
            DirectResponseV1::Failure(error) => panic!("expected success, got error: {error:?}"),
        }
    }

    fn stored_refs(&self, session_id: &str) -> Vec<String> {
        let connection = Connection::open(self.db_path()).unwrap();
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

    fn outcome_request_digest(&self, key: &str) -> String {
        let connection = Connection::open(self.db_path()).unwrap();
        connection
            .query_row(
                "SELECT request_digest FROM mutation_outcomes WHERE idempotency_key = ?1",
                [key],
                |row| row.get(0),
            )
            .unwrap()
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

    fn begin_current(&self, key: &str) -> SuccessorCursor {
        let cursor = self.observe_cursor();
        match self.execute_with_workspace(
            DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
                cursor,
                operation: SuccessorCursorMutation::Begin(None),
                actor: None,
            }),
            Some(key),
            ContractGenerationV1::Generation2,
            false,
        ) {
            DirectResponseV1::Success(_) => self.observe_cursor(),
            DirectResponseV1::Failure(error) => panic!("begin failed: {error:?}"),
        }
    }

    fn cancel_current(&self, key: &str) -> SuccessorCursor {
        let cursor = self.observe_cursor();
        match self.execute_with_workspace(
            DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
                cursor,
                operation: SuccessorCursorMutation::Cancel(
                    ReasonV2::new("Finish session for start branch testing.").unwrap(),
                ),
                actor: None,
            }),
            Some(key),
            ContractGenerationV1::Generation2,
            false,
        ) {
            DirectResponseV1::Success(_) => self.observe_cursor(),
            DirectResponseV1::Failure(error) => panic!("cancel failed: {error:?}"),
        }
    }

    fn dispose_current(&self, session_id: &str, revision: u64, key: &str) {
        let command = DirectCommandV1::Procedure(
            podway_protocol::ProcedureV2MutationCommandV1::SessionTerminalDisposition(
                podway_protocol::SessionTerminalDispositionV1 {
                    disposition: TerminalDispositionInputV1::NotRequired {
                        reason: "Test fixture disposal.".to_owned(),
                    },
                    actor: None,
                    preconditions: SessionIdentityPreconditionsWireV1 {
                        expected_session_id: SessionId::new(session_id.to_owned()).unwrap(),
                        expected_session_revision: Revision::new(revision),
                    },
                },
            ),
        );
        match self.execute_with_workspace(
            command,
            Some(key),
            ContractGenerationV1::Generation1,
            false,
        ) {
            DirectResponseV1::Success(_) => {}
            DirectResponseV1::Failure(error) => panic!("disposition failed: {error:?}"),
        }
    }
}

fn plain_start_input(preset: &str, title: &str, dry_run: bool) -> SessionStartV1 {
    SessionStartV1 {
        source: SessionStartSourceV1::Preset {
            preset: preset.to_owned(),
        },
        expected_procedure_digest: None,
        task_title: title.to_owned(),
        dry_run,
    }
}

fn make_refs(raw: &[&str]) -> ContextRefListV1 {
    ContextRefListV1::from_explicit(raw).unwrap()
}

fn sixteen_refs(prefix: &str) -> ContextRefListV1 {
    let items: Vec<String> = (0..MAX_CONTEXT_REFS_V1)
        .map(|index| format!("aq:gul:task:{prefix}-{index:02}"))
        .collect();
    ContextRefListV1::from_explicit(items).unwrap()
}

#[test]
fn xrefs004_start_identity_digest_and_stored_request_digest_exclude_context_refs() {
    let start_cmd = SessionStartCommandV1 {
        start: plain_start_input("small-change-v3", "Identity exclusion check", false),
        preconditions: None,
    };
    let slice_cmd = SliceCommandV1::SessionStart(start_cmd.clone());
    let procedure_digest = podway_presets::lookup_v3("small-change-v3")
        .unwrap()
        .validate()
        .unwrap()
        .base
        .digest()
        .clone();

    let mut digests = Vec::new();
    for (label, refs) in [
        ("zero", ContextRefListV1::empty()),
        ("one", make_refs(&["aq:gul:task:T-1"])),
        ("sixteen", sixteen_refs("FULL")),
    ] {
        let engine = Xrefs004Engine::new();
        let expected_canonical = canonical_direct_start_digest_with_observation_v1(
            &slice_cmd,
            &engine.workspace_id,
            &procedure_digest,
            false,
        )
        .unwrap();
        let response = engine.expect_ok(
            DirectCommandV1::Start {
                command: DirectStartCommandV1::Start(start_cmd.clone()),
                context_refs: refs.clone(),
            },
            Some("id-check-key"),
            ContractGenerationV1::Generation1,
            false,
        );
        let session_id = response["session"]["id"].as_str().unwrap();
        let stored_digest = engine.outcome_request_digest("id-check-key");
        assert_eq!(
            stored_digest,
            expected_canonical.as_str(),
            "{label}: stored request_digest must equal canonical digest without refs"
        );
        let expected_strings: Vec<String> = refs.iter().map(|r| r.as_str().to_owned()).collect();
        assert_eq!(engine.stored_refs(session_id), expected_strings);
        digests.push((engine.workspace_id.clone(), stored_digest));
    }

    // Verify canonical start digest itself has no ref parameter and is deterministic for one workspace.
    let ws = &digests[0].0;
    let d1 =
        canonical_direct_start_digest_with_observation_v1(&slice_cmd, ws, &procedure_digest, false)
            .unwrap();
    let d2 =
        canonical_direct_start_digest_with_observation_v1(&slice_cmd, ws, &procedure_digest, false)
            .unwrap();
    assert_eq!(d1, d2);
    assert_eq!(d1.as_str(), digests[0].1);
}

#[test]
fn xrefs004_exact_replay_with_different_context_refs_preserves_response_and_first_refs() {
    let engine = Xrefs004Engine::new();
    let start_cmd = DirectStartCommandV1::Start(SessionStartCommandV1 {
        start: plain_start_input("small-change-v3", "Replay invariance", false),
        preconditions: None,
    });
    let first_refs = make_refs(&["aq:gul:task:T-FIRST", "aq:gul:epic:E-FIRST"]);
    let different_refs = make_refs(&["aq:gul:task:T-SECOND", "aq:git:commit:abcdef1"]);

    // 1. Plain session.start replay with different refs and empty refs.
    let first_bytes = engine.expect_ok_bytes(
        DirectCommandV1::Start {
            command: start_cmd.clone(),
            context_refs: first_refs.clone(),
        },
        Some("replay-plain-start"),
        ContractGenerationV1::Generation1,
        false,
    );
    let first_json: Value = serde_json::from_slice(&first_bytes).unwrap();
    let session_1 = first_json["session"]["id"].as_str().unwrap().to_owned();

    let replay_diff_bytes = engine.expect_ok_bytes(
        DirectCommandV1::Start {
            command: start_cmd.clone(),
            context_refs: different_refs.clone(),
        },
        Some("replay-plain-start"),
        ContractGenerationV1::Generation1,
        false,
    );
    assert_eq!(
        replay_diff_bytes, first_bytes,
        "exact replay with different context_refs must return byte-identical response"
    );

    let replay_empty_bytes = engine.expect_ok_bytes(
        DirectCommandV1::Start {
            command: start_cmd,
            context_refs: ContextRefListV1::empty(),
        },
        Some("replay-plain-start"),
        ContractGenerationV1::Generation1,
        false,
    );
    assert_eq!(
        replay_empty_bytes, first_bytes,
        "exact replay with empty context_refs must return byte-identical response"
    );
    assert_eq!(
        engine.stored_refs(&session_1),
        vec!["aq:gul:task:T-FIRST", "aq:gul:epic:E-FIRST"],
        "replay must leave first recorded refs intact"
    );

    // 2. session.start_replace (Supersede) replay with different refs.
    let running = engine.begin_current("begin-for-replace-replay");
    let replace_cmd = DirectStartCommandV1::Replace(SessionStartReplaceV1 {
        start: plain_start_input("small-change-v3", "Superseded replacement", false),
        mode: SessionDeletionModeV1::Supersede {
            reason: "Testing start_replace replay invariance.".to_owned(),
            actor: None,
        },
        preconditions: SessionIdentityPreconditionsWireV1 {
            expected_session_id: running.execution.session.clone(),
            expected_session_revision: running.execution.revision,
        },
    });
    let replace_first_refs = make_refs(&["aq:gul:task:T-REPLACE-1"]);
    let replace_second_refs = make_refs(&["aq:gul:task:T-REPLACE-2"]);

    let replace_first_bytes = engine.expect_ok_bytes(
        DirectCommandV1::Start {
            command: replace_cmd.clone(),
            context_refs: replace_first_refs,
        },
        Some("replay-replace-start"),
        ContractGenerationV1::Generation1,
        false,
    );
    let replace_first_json: Value = serde_json::from_slice(&replace_first_bytes).unwrap();
    let session_2 = replace_first_json["session"]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let replace_replay_bytes = engine.expect_ok_bytes(
        DirectCommandV1::Start {
            command: replace_cmd,
            context_refs: replace_second_refs,
        },
        Some("replay-replace-start"),
        ContractGenerationV1::Generation1,
        false,
    );
    assert_eq!(
        replace_replay_bytes, replace_first_bytes,
        "session.start_replace replay with different context_refs must stay byte-identical"
    );
    assert_eq!(
        engine.stored_refs(&session_2),
        vec!["aq:gul:task:T-REPLACE-1"]
    );
    assert_eq!(
        engine.stored_refs(&session_1),
        vec!["aq:gul:task:T-FIRST", "aq:gul:epic:E-FIRST"],
        "archived predecessor refs must remain unchanged"
    );
}

#[test]
fn xrefs004_all_session_creating_engine_start_branches_record_refs_on_new_session_only() {
    let engine = Xrefs004Engine::new();

    // Branch 1: Plain session.start (no existing session).
    let s1_out = engine.expect_ok(
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: plain_start_input("small-change-v3", "Session 1 plain", false),
                preconditions: None,
            }),
            context_refs: make_refs(&["aq:gul:task:S1-PLAIN", "aq:gul:epic:E-001"]),
        },
        Some("branch-1-plain"),
        ContractGenerationV1::Generation1,
        false,
    );
    let s1 = s1_out["session"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        engine.stored_refs(&s1),
        vec!["aq:gul:task:S1-PLAIN", "aq:gul:epic:E-001"]
    );

    // Branch 2: Plain session.start auto-archiving a disposed terminal current session.
    engine.begin_current("branch-2-begin-s1");
    let cancelled_s1 = engine.cancel_current("branch-2-cancel-s1");
    engine.dispose_current(
        &s1,
        cancelled_s1.execution.revision.get(),
        "branch-2-dispose-s1",
    );

    let s2_out = engine.expect_ok(
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: plain_start_input("small-change-v3", "Session 2 auto-archive", false),
                preconditions: None,
            }),
            context_refs: make_refs(&["aq:gul:task:S2-AUTO-ARCHIVE"]),
        },
        Some("branch-2-auto-archive"),
        ContractGenerationV1::Generation1,
        false,
    );
    let s2 = s2_out["session"]["id"].as_str().unwrap().to_owned();
    assert_ne!(s1, s2);
    assert_eq!(engine.stored_refs(&s2), vec!["aq:gul:task:S2-AUTO-ARCHIVE"]);
    assert_eq!(
        engine.stored_refs(&s1),
        vec!["aq:gul:task:S1-PLAIN", "aq:gul:epic:E-001"],
        "auto-archived predecessor must retain its own refs untouched"
    );

    // Branch 3: session.start_replace with Supersede (preserve running session).
    let running_s2 = engine.begin_current("branch-3-begin-s2");
    let s3_out = engine.expect_ok(
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Replace(SessionStartReplaceV1 {
                start: plain_start_input("small-change-v3", "Session 3 supersede", false),
                mode: SessionDeletionModeV1::Supersede {
                    reason: "Preserve S2 and start S3.".to_owned(),
                    actor: Some("operator".to_owned()),
                },
                preconditions: SessionIdentityPreconditionsWireV1 {
                    expected_session_id: running_s2.execution.session.clone(),
                    expected_session_revision: running_s2.execution.revision,
                },
            }),
            context_refs: make_refs(&["aq:gul:task:S3-PRESERVE"]),
        },
        Some("branch-3-preserve"),
        ContractGenerationV1::Generation1,
        false,
    );
    let s3 = s3_out["session"]["id"].as_str().unwrap().to_owned();
    assert_eq!(engine.stored_refs(&s3), vec!["aq:gul:task:S3-PRESERVE"]);
    assert_eq!(engine.stored_refs(&s2), vec!["aq:gul:task:S2-AUTO-ARCHIVE"]);
    assert_eq!(
        engine.stored_refs(&s1),
        vec!["aq:gul:task:S1-PLAIN", "aq:gul:epic:E-001"]
    );

    // Branch 4: session.start_replace with DisposeAndArchive (interactive terminal disposal path).
    engine.begin_current("branch-4-begin-s3");
    let cancelled_s3 = engine.cancel_current("branch-4-cancel-s3");
    let s4_out = engine.expect_ok(
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Replace(SessionStartReplaceV1 {
                start: plain_start_input("small-change-v3", "Session 4 dispose-archive", false),
                mode: SessionDeletionModeV1::DisposeAndArchive {
                    disposition: TerminalDispositionInputV1::NotRequired {
                        reason: "Disposed during replacement.".to_owned(),
                    },
                    actor: Some("operator".to_owned()),
                },
                preconditions: SessionIdentityPreconditionsWireV1 {
                    expected_session_id: cancelled_s3.execution.session.clone(),
                    expected_session_revision: cancelled_s3.execution.revision,
                },
            }),
            context_refs: make_refs(&["aq:gul:task:S4-DISPOSE-ARCHIVE"]),
        },
        Some("branch-4-dispose-archive"),
        ContractGenerationV1::Generation1,
        false,
    );
    let s4 = s4_out["session"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        engine.stored_refs(&s4),
        vec!["aq:gul:task:S4-DISPOSE-ARCHIVE"]
    );
    assert_eq!(engine.stored_refs(&s3), vec!["aq:gul:task:S3-PRESERVE"]);

    // Branch 5: session.start_replace with Delete (deletes S4 and cascades its refs).
    let s4_cursor = engine.observe_cursor();
    let s5_out = engine.expect_ok(
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Replace(SessionStartReplaceV1 {
                start: plain_start_input("small-change-v3", "Session 5 delete-replace", false),
                mode: SessionDeletionModeV1::Delete {
                    confirmed: true,
                    progress_summary: None,
                },
                preconditions: SessionIdentityPreconditionsWireV1 {
                    expected_session_id: s4_cursor.execution.session.clone(),
                    expected_session_revision: s4_cursor.execution.revision,
                },
            }),
            context_refs: make_refs(&["aq:gul:task:S5-DELETE-REPLACE"]),
        },
        Some("branch-5-delete-replace"),
        ContractGenerationV1::Generation1,
        false,
    );
    let s5 = s5_out["session"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        engine.stored_refs(&s5),
        vec!["aq:gul:task:S5-DELETE-REPLACE"]
    );
    assert!(
        engine.stored_refs(&s4).is_empty(),
        "deleted predecessor refs must cascade on start --on-existing delete"
    );
    // Archived predecessors S1, S2, S3 all remain intact.
    assert_eq!(
        engine.stored_refs(&s1),
        vec!["aq:gul:task:S1-PLAIN", "aq:gul:epic:E-001"]
    );
    assert_eq!(engine.stored_refs(&s2), vec!["aq:gul:task:S2-AUTO-ARCHIVE"]);
    assert_eq!(engine.stored_refs(&s3), vec!["aq:gul:task:S3-PRESERVE"]);

    // Branch 6: Dry-run start with refs records nothing and leaves current session untouched.
    let dry_out = engine.expect_ok(
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Replace(SessionStartReplaceV1 {
                start: plain_start_input("small-change-v3", "Dry run preview", true),
                mode: SessionDeletionModeV1::Delete {
                    confirmed: true,
                    progress_summary: None,
                },
                preconditions: SessionIdentityPreconditionsWireV1 {
                    expected_session_id: SessionId::new(s5.clone()).unwrap(),
                    expected_session_revision: Revision::ZERO,
                },
            }),
            context_refs: make_refs(&["aq:gul:task:NEVER-RECORDED"]),
        },
        None,
        ContractGenerationV1::Generation1,
        false,
    );
    assert_eq!(dry_out["result"]["dry_run"], true);
    assert_eq!(
        engine.stored_refs(&s5),
        vec!["aq:gul:task:S5-DELETE-REPLACE"]
    );
}

#[test]
fn xrefs004_zero_leakage_in_journal_templates_recipes_guidance_and_delegation() {
    const ROLE_DIGEST: &str =
        "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    const CANARY_TOKEN: &str = "CANARYXREFS004LEAKCHECK";
    const CANARY_TOOL: &str = "canarytool004";

    let engine = Xrefs004Engine::new();
    let base_yaml = include_str!("../../../assets/presets/small-change-v3.yaml");
    let target = "    - id: inspect\n      use: inspect-change\n";
    assert_eq!(base_yaml.matches(target).count(), 1);
    let delegated_base = base_yaml.replacen(
        target,
        &format!(
            "{target}      delegation:\n        binding_ref: fixture-binding\n        role_ref: fixture-worker\n        role_snapshot_digest: {ROLE_DIGEST}\n        max_rounds: 2\n        after_accept: release\n"
        ),
        1,
    );
    let proc_path = engine.temporary.path().join("delegated-base.yaml");
    std::fs::write(&proc_path, &delegated_base).unwrap();
    let admitted = podway_config::execution_groups::validate_successor_definition(
        podway_config::execution_groups::parse_successor_base_document(
            delegated_base.as_bytes(),
            podway_config::ProcedureDocumentFormat::Yaml,
        )
        .unwrap(),
    )
    .unwrap();
    let base_digest = admitted.digest().clone();

    let canary_refs = make_refs(&[
        &format!("aq:{CANARY_TOOL}:task:{CANARY_TOKEN}-1"),
        &format!("aq:{CANARY_TOOL}:epic:{CANARY_TOKEN}-2"),
    ]);

    let start_bytes = engine.expect_ok_bytes(
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Procedure {
                        procedure: "delegated-base.yaml".to_owned(),
                    },
                    expected_procedure_digest: Some(base_digest),
                    task_title: "Canary leakage audit".to_owned(),
                    dry_run: false,
                },
                preconditions: None,
            }),
            context_refs: canary_refs,
        },
        Some("canary-start-with-obs"),
        ContractGenerationV1::Generation2,
        true,
    );
    let start_str = std::str::from_utf8(&start_bytes).unwrap();
    assert!(!start_str.contains(CANARY_TOKEN));
    assert!(!start_str.contains(CANARY_TOOL));
    let start_json: Value = serde_json::from_slice(&start_bytes).unwrap();
    let session_id = start_json["session"]["id"].as_str().unwrap().to_owned();

    // Begin the delegated action so delegation.package, observe templates, next, and status are populated.
    let _running_cursor = engine.begin_current("canary-begin");

    // Collect every public read output (gen 1 + gen 2 observe, next, status, delegation.package)
    // and error envelopes (refused start without policy + stale-fenced start & reset recovery recipes).
    let mut surfaces: Vec<(&str, String)> = Vec::new();
    for (label, cmd, generation) in [
        (
            "observe-gen1",
            DirectCommandV1::Read {
                command: DirectReadCommandV1::Observe,
                expected_session_id: None,
            },
            ContractGenerationV1::Generation1,
        ),
        (
            "observe-gen2",
            DirectCommandV1::Read {
                command: DirectReadCommandV1::Observe,
                expected_session_id: None,
            },
            ContractGenerationV1::Generation2,
        ),
        (
            "next-gen2",
            DirectCommandV1::Read {
                command: DirectReadCommandV1::Next,
                expected_session_id: None,
            },
            ContractGenerationV1::Generation2,
        ),
        (
            "status-verbose",
            DirectCommandV1::Read {
                command: DirectReadCommandV1::Status {
                    tier: podway_engine::v2_read_service::GraphStatusTierV2::Verbose,
                    history_before: None,
                },
                expected_session_id: None,
            },
            ContractGenerationV1::Generation2,
        ),
        (
            "delegation-package",
            DirectCommandV1::Read {
                command: DirectReadCommandV1::DelegationPackage,
                expected_session_id: None,
            },
            ContractGenerationV1::Generation2,
        ),
    ] {
        let bytes = engine.expect_ok_bytes(cmd, None, generation, false);
        surfaces.push((label, String::from_utf8(bytes).unwrap()));
    }

    // Trigger a refusal (`SESSION_START_DECISION_REQUIRED`) carrying canary context refs.
    let refusal = engine.execute(
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: plain_start_input("small-change-v3", "Refused second start", false),
                preconditions: None,
            }),
            context_refs: make_refs(&[&format!("aq:{CANARY_TOOL}:task:{CANARY_TOKEN}-REFUSED")]),
        },
        Some("canary-refused-start"),
        ContractGenerationV1::Generation2,
        false,
    );
    let DirectResponseV1::Failure(error_env) = refusal else {
        panic!("expected start refusal (SESSION_START_DECISION_REQUIRED)");
    };
    assert_eq!(
        error_env.as_value()["code"],
        "SESSION_START_DECISION_REQUIRED"
    );
    surfaces.push((
        "refusal-decision-required",
        serde_json::to_string(&error_env).unwrap(),
    ));

    // Trigger a stale-fenced `Start` (`DirectStartCommandV1::Replace`) carrying canary refs
    // so a start-path `SESSION_REVISION_CONFLICT` with a structured `details.recovery` recipe is audited.
    let start_conflict = engine.execute(
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Replace(SessionStartReplaceV1 {
                start: plain_start_input("small-change-v3", "Stale fenced replace", false),
                mode: SessionDeletionModeV1::Supersede {
                    reason: "Audit stale-fenced start recovery recipe.".to_owned(),
                    actor: Some("operator".to_owned()),
                },
                preconditions: SessionIdentityPreconditionsWireV1 {
                    expected_session_id: SessionId::new(session_id.clone()).unwrap(),
                    expected_session_revision: Revision::ZERO,
                },
            }),
            context_refs: make_refs(&[&format!(
                "aq:{CANARY_TOOL}:task:{CANARY_TOKEN}-STALE-START"
            )]),
        },
        Some("canary-stale-start"),
        ContractGenerationV1::Generation2,
        false,
    );
    let DirectResponseV1::Failure(error_env) = start_conflict else {
        panic!("expected stale-fenced start conflict with recovery recipe");
    };
    assert_eq!(error_env.as_value()["code"], "SESSION_REVISION_CONFLICT");
    assert!(
        error_env.as_value()["details"]["recovery"].is_object(),
        "stale-fenced start conflict must include structured recovery recipe: {error_env:?}"
    );
    surfaces.push((
        "start-conflict-recovery",
        serde_json::to_string(&error_env).unwrap(),
    ));

    // Trigger a stale session reset conflict to inspect another recovery recipe path.
    let conflict = engine.execute(
        DirectCommandV1::Session(DirectSessionCommandV1::Reset(
            podway_protocol::SessionResetV1 {
                mode: SessionDeletionModeV1::Eligible,
                dry_run: false,
                preconditions: SessionIdentityPreconditionsWireV1 {
                    expected_session_id: SessionId::new(session_id.clone()).unwrap(),
                    expected_session_revision: Revision::ZERO,
                },
            },
        )),
        Some("canary-stale-reset"),
        ContractGenerationV1::Generation2,
        false,
    );
    let DirectResponseV1::Failure(error_env) = conflict else {
        panic!("expected stale session reset refusal with recovery recipe");
    };
    assert_eq!(error_env.as_value()["code"], "SESSION_REVISION_CONFLICT");
    assert!(
        error_env.as_value()["details"]["recovery"].is_object(),
        "stale reset conflict must include structured recovery recipe: {error_env:?}"
    );
    surfaces.push((
        "conflict-recovery",
        serde_json::to_string(&error_env).unwrap(),
    ));

    for (label, payload) in &surfaces {
        assert!(
            !payload.contains(CANARY_TOKEN) && !payload.contains(CANARY_TOOL),
            "surface `{label}` leaked context ref: {payload}"
        );
    }

    // Audit SQLite operational_journal and mutation_outcomes directly for zero leakage.
    let connection = Connection::open(engine.db_path()).unwrap();
    let mut journal_stmt = connection
        .prepare("SELECT event_name, summary, COALESCE(details_json, '') FROM operational_journal")
        .unwrap();
    let journal_rows: Vec<(String, String, String)> = journal_stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        !journal_rows.is_empty(),
        "expected operational_journal rows"
    );
    for (event_name, summary, details) in &journal_rows {
        assert!(
            !event_name.contains(CANARY_TOKEN)
                && !event_name.contains(CANARY_TOOL)
                && !summary.contains(CANARY_TOKEN)
                && !summary.contains(CANARY_TOOL)
                && !details.contains(CANARY_TOKEN)
                && !details.contains(CANARY_TOOL),
            "operational_journal leaked context ref: {event_name} / {summary} / {details}"
        );
    }

    let mut outcome_stmt = connection
        .prepare("SELECT command_name, request_digest, response_json FROM mutation_outcomes")
        .unwrap();
    let outcome_rows: Vec<(String, String, String)> = outcome_stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(!outcome_rows.is_empty(), "expected mutation_outcomes rows");
    for (cmd_name, req_digest, response_json) in &outcome_rows {
        assert!(
            !cmd_name.contains(CANARY_TOKEN)
                && !req_digest.contains(CANARY_TOKEN)
                && !response_json.contains(CANARY_TOKEN)
                && !response_json.contains(CANARY_TOOL),
            "mutation_outcomes leaked context ref in {cmd_name}"
        );
    }

    // Confirm the canary refs ARE present in successor_session_context_refs only.
    assert_eq!(
        engine.stored_refs(&session_id),
        vec![
            format!("aq:{CANARY_TOOL}:task:{CANARY_TOKEN}-1"),
            format!("aq:{CANARY_TOOL}:epic:{CANARY_TOKEN}-2"),
        ]
    );
}
