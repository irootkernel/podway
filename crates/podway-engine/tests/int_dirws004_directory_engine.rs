//! DIRWS-004 Engine integration tests: standalone `directory` workspace lifecycle,
//! Standalone directory maintenance matrix, ancestor/same-root `.git` conflict
//! guards & precommit TOCTOU recheck, move/copy refusal & unfenced recovery, interrupted
//! `directory` init/reset/remove `podway.recovery-recipe/v3` recovery, `integration show
//! dolgorae` on standalone directories and `G/.podway` ancestors, and `DF-058` overlapping
//! maintenance contention retry behavior.

use std::{
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use podway_core::{
    CheckResultInputBasisV2, ContextRefListV1, CriterionAssessmentReasonV2, CriterionId,
    CriterionStatusV2, GoalCriterionV2, GoalDefinitionV2, GoalStatementV2, ItemId, OptionId,
    ReasonV2, Revision, SessionId, Sha256Digest, UnixMillis, WorkspaceId, WorkspaceKindV1,
    canonicalize_json_v1,
    execution_groups::{ExecutionGoalV3, SuccessorCriterionInputV1},
};
use podway_engine::{
    direct_api::{
        DirectCommandV1, DirectRemovalPrecheckRequestV1, DirectRequestV1, DirectResponseV1,
        execute_direct_preflight_facts_v1, execute_direct_v1, execute_direct_with_home_v1,
        precheck_direct_removal_v1,
    },
    direct_execution::{
        DirectPreflightFactsRequestV1, DirectPreflightFactsResponseV1, DirectReadCommandV1,
        NativeDirectIdSourceV1,
    },
    direct_maintenance::{
        DirectMaintenanceBoundaryV1, DirectMaintenanceRequestV1,
        remove_workspace_with_boundary_observer_v1, reset_all_with_boundary_observer_v1,
    },
    direct_start::DirectStartCommandV1,
    direct_workspace::{
        DirectWorkspaceErrorV1, DirectWorkspaceMutationRequestV1,
        initialize_workspace_for_kind_with_boundary_observer_v1,
    },
    execution::ExecutionClockV1,
    integration_settings::{
        IntegrationSettingsReadErrorV1, read_directory_integration_settings_v1,
    },
    successor_execution::{
        DirectGroupActivationV1, DirectGroupSourceV1, DirectSuccessorMutationV1,
        DirectSuccessorWriteV1, SuccessorCursor, SuccessorCursorMutation,
    },
    workspace::{DirectWorkspaceResolverV1, WorkspaceResolutionErrorV1},
};
use podway_git::{
    DiagnosticPathDisplayV1, LosslessPathV1, NativeGitResolverV1, WORKTREE_SELECTOR_VERSION_V1,
    WorktreeSelectorV1,
};
use podway_protocol::{
    ContractGenerationV1, ItemRecordManyDispositionV1, ItemRecordManyOperationV1,
    ItemRecordValueV1, ProcedureV2MutationCommandV1, RequestIdV1, Rfc3339MillisV1,
    SessionArchiveV1, SessionDeletionModeV1, SessionIdentityPreconditionsWireV1,
    SessionStartCommandV1, SessionStartReplaceV1, SessionStartSourceV1, SessionStartV1,
    SessionTerminalDispositionV1, SliceCommandV1, TerminalDispositionInputV1, WorkspaceInitV1,
    build_identity_v1, canonical_direct_slice_mutation_identity_v1,
    validate_daemon_free_document_v1,
};
use podway_store::{
    CanonicalExecutionJsonV1, IdempotencyKeyV1, ValidatedWorkspaceRootV1,
    direct_store::{
        DirectMaintenanceMarkerKindV1, DirectMaintenanceMarkerV1, DirectTransactionBoundaryV1,
        DirectWorkspaceLayoutV1, ExclusiveMaintenanceLeaseV1,
    },
};
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tempfile::TempDir;

struct FixedClock(u64);

impl ExecutionClockV1 for FixedClock {
    fn now(&self) -> UnixMillis {
        UnixMillis::new(self.0)
    }
}

fn manifest_digest() -> Sha256Digest {
    Sha256Digest::new(build_identity_v1().contract_manifest_digest().to_owned()).unwrap()
}

fn resolver() -> DirectWorkspaceResolverV1<NativeGitResolverV1> {
    DirectWorkspaceResolverV1::new(NativeGitResolverV1::new(), manifest_digest())
}

fn default_directory_v4_bytes() -> Vec<u8> {
    podway_config::render_directory_workspace_config_yaml_v4(
        &podway_config::WorkspaceConfigV1::default_directory_v4(),
    )
    .unwrap()
}

fn lossless_path(path: &Path) -> LosslessPathV1 {
    let display = DiagnosticPathDisplayV1::new(path.to_string_lossy().into_owned()).unwrap();
    LosslessPathV1::from_raw_bytes(path.as_os_str().as_bytes(), display).unwrap()
}

fn selector_for(path: &Path) -> WorktreeSelectorV1 {
    WorktreeSelectorV1::new(WORKTREE_SELECTOR_VERSION_V1, None, lossless_path(path)).unwrap()
}

fn canonical_tempdir() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let canonical = dir.path().canonicalize().unwrap();
    (dir, canonical)
}

fn git_init(root: &Path) {
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .arg(root)
            .status()
            .unwrap()
            .success()
    );
}

fn git_init_bare(root: &Path) {
    assert!(
        Command::new("git")
            .args(["init", "--bare", "--quiet"])
            .arg(root)
            .status()
            .unwrap()
            .success()
    );
}

fn exec(
    resolver: &DirectWorkspaceResolverV1<NativeGitResolverV1>,
    path: &Path,
    command: DirectCommandV1,
    key: Option<&str>,
    expected_workspace_id: Option<WorkspaceId>,
) -> DirectResponseV1 {
    execute_direct_v1(
        resolver,
        DirectRequestV1 {
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            selector: selector_for(path),
            expected_workspace_id,
            command,
            idempotency_key: key.map(|k| IdempotencyKeyV1::new(k).unwrap()),
            deadline: Instant::now() + Duration::from_secs(10),
            observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
            timeout_ms: 10_000,
            generation: ContractGenerationV1::Generation1,
            return_observation: false,
        },
        &FixedClock(1_765_195_200_000),
        &NativeDirectIdSourceV1,
    )
    .unwrap()
}

fn expect_ok(
    resolver: &DirectWorkspaceResolverV1<NativeGitResolverV1>,
    path: &Path,
    command: DirectCommandV1,
    key: Option<&str>,
    expected_workspace_id: Option<WorkspaceId>,
) -> Value {
    match exec(resolver, path, command, key, expected_workspace_id) {
        DirectResponseV1::Success(output) => {
            assert!(
                validate_daemon_free_document_v1("podway.output/v4", output.as_value()),
                "output envelope failed schema validation: {}",
                output.as_value()
            );
            output.as_value().clone()
        }
        DirectResponseV1::Failure(error) => {
            panic!("expected success, got error: {}", error.as_value())
        }
    }
}

fn expect_err(
    resolver: &DirectWorkspaceResolverV1<NativeGitResolverV1>,
    path: &Path,
    command: DirectCommandV1,
    key: Option<&str>,
    expected_workspace_id: Option<WorkspaceId>,
) -> Value {
    match exec(resolver, path, command, key, expected_workspace_id) {
        DirectResponseV1::Failure(error) => {
            assert!(
                validate_daemon_free_document_v1("podway.error/v2", error.as_value()),
                "error envelope failed schema validation: {}",
                error.as_value()
            );
            error.as_value().clone()
        }
        DirectResponseV1::Success(output) => {
            panic!("expected error, got success: {}", output.as_value())
        }
    }
}

fn init_directory(
    resolver: &DirectWorkspaceResolverV1<NativeGitResolverV1>,
    root: &Path,
    key: &str,
) -> (WorkspaceId, Value) {
    let out = expect_ok(
        resolver,
        root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some(key),
        None,
    );
    let uuid = WorkspaceId::new(out["workspace"]["uuid"].as_str().unwrap()).unwrap();
    (uuid, out)
}

fn workspace_layout(root: &Path) -> DirectWorkspaceLayoutV1 {
    let store_root = ValidatedWorkspaceRootV1::from_path(root).unwrap();
    DirectWorkspaceLayoutV1::new(store_root).unwrap()
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir_recursive(&src_path, &dst_path);
        } else {
            fs::copy(&src_path, &dst_path).unwrap();
        }
    }
}

fn write_frozen_v17_store(db_path: &Path) {
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let fixture_sql = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/storage/direct-v17/generation-17-populated.sql");
    let sql = fs::read_to_string(&fixture_sql).unwrap();
    let conn = Connection::open(db_path).unwrap();
    conn.execute_batch(&sql).unwrap();
}

fn sha256_hex(input: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input);
    let bytes = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

const MINIMAL_V3_PROCEDURE_WITH_ARTIFACT: &str = r#"schema: podway.procedure/v3
id: dirws004-custom
version: "1"
name: Standalone Directory Artifact Procedure
purpose: Verifies local artifact hashing and revalidation on standalone directories.
description: Minimal standalone directory procedure with one required artifact item.
node_definitions:
  collect-report:
    type: action
    title: Collect artifact
    intent: Attach a local directory artifact.
    items:
      - id: report
        type: artifact
        prompt: Attach the local report file.
        required: true
        allowed_media_types:
          - text/plain
  closeout-step:
    type: action
    title: Closeout
    intent: Record final note.
    items:
      - id: note
        type: text
        prompt: Final note.
        required: true
        min_length: 1
        max_length: 200
graph:
  entry: work
  nodes:
    - id: work
      use: collect-report
      next: done
    - id: done
      use: closeout-step
      terminal: true
execution_group:
  anchor: work
  success_return: done
  plan_inputs:
    - report
  result_items:
    - id: summary
      type: text
      prompt: Summary.
      required: true
      min_length: 1
      max_length: 200
  replan_decisions: []
"#;

#[test]
fn dirws004_directory_full_lifecycle_show_repair_doctor_and_artifacts() {
    let (_dir, root) = canonical_tempdir();
    let resolver = resolver();

    // Pre-populate unrelated file, custom procedure under `.podway/procedures/`, and a stale
    // lock-file crash residual before `init --workspace-kind directory`.
    fs::write(root.join("notes.txt"), b"keep my standalone notes\n").unwrap();
    fs::write(root.join("evidence.txt"), b"standalone artifact bytes\n").unwrap();
    fs::create_dir_all(root.join(".podway/procedures")).unwrap();
    fs::write(
        root.join(".podway/procedures/dirws004-custom.yaml"),
        MINIMAL_V3_PROCEDURE_WITH_ARTIFACT,
    )
    .unwrap();
    fs::create_dir_all(root.join(".podway/runtime")).unwrap();
    fs::write(root.join(".podway/runtime/maintenance.lock"), b"").unwrap();

    // Initialize standalone directory workspace.
    let (workspace_id, init_out) = init_directory(&resolver, &root, "dir-init-1");
    assert_eq!(init_out["result"]["initialized"], true);
    assert!(
        !root.join(".podway/.gitignore").exists(),
        "directory init must not create .podway/.gitignore"
    );
    assert_eq!(
        fs::read(root.join(".podway/config.yaml")).unwrap(),
        default_directory_v4_bytes(),
        "directory config must be rendered via render_directory_workspace_config_yaml_v4"
    );
    assert_eq!(
        fs::read_to_string(root.join("notes.txt")).unwrap(),
        "keep my standalone notes\n"
    );
    assert!(
        root.join(".podway/procedures/dirws004-custom.yaml")
            .exists()
    );

    // Exact-key replay succeeds identically; new key without --repair refuses.
    let replay = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("dir-init-1"),
        None,
    );
    assert_eq!(replay["workspace"]["uuid"], init_out["workspace"]["uuid"]);
    let dup = expect_err(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("dir-init-2"),
        None,
    );
    assert_eq!(dup["code"], "WORKSPACE_ALREADY_INITIALIZED");

    // `workspace show` on directory emits `workspace_kind: "directory"`, directory fingerprint,
    // `stored_root`, `root_rebind_required: false`, and omits Git fields.
    let show = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceShow,
        None,
        Some(workspace_id.clone()),
    );
    let show_result = &show["result"];
    assert_eq!(show_result["workspace_kind"], "directory");
    assert_eq!(show_result["root_rebind_required"], false);
    assert_eq!(
        show_result["stored_root"].as_str().unwrap(),
        ValidatedWorkspaceRootV1::from_path(&root)
            .unwrap()
            .as_encoded()
    );
    let fp = show_result["directory_root_fingerprint"].as_str().unwrap();
    assert!(
        fp.starts_with("sha256:") && fp.len() == 71,
        "unexpected fingerprint: {fp}"
    );
    assert!(show_result.get("git_common_fingerprint").is_none());
    assert!(show_result.get("git_worktree_fingerprint").is_none());

    // Compare against `workspace show` on a Git worktree (additive `workspace_kind: "git_worktree"`).
    let (_git_dir, git_root) = canonical_tempdir();
    git_init(&git_root);
    let _ = expect_ok(
        &resolver,
        &git_root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::GitWorktree,
        },
        Some("git-init-1"),
        None,
    );
    let git_show = expect_ok(
        &resolver,
        &git_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(git_show["result"]["workspace_kind"], "git_worktree");
    assert!(git_show["result"].get("git_common_fingerprint").is_some());
    assert!(git_show["result"].get("git_worktree_fingerprint").is_some());
    assert!(
        git_show["result"]
            .get("directory_root_fingerprint")
            .is_none()
    );

    // `workspace repair` on unmoved directory succeeds idempotently.
    let repair_out = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceRepair,
        Some("dir-repair-1"),
        Some(workspace_id.clone()),
    );
    assert_eq!(repair_out["result"]["changed"], false);
    assert_eq!(repair_out["result"]["changes"], json!([]));
    let repair_replay = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceRepair,
        Some("dir-repair-1"),
        Some(workspace_id.clone()),
    );
    assert_eq!(repair_replay["result"], repair_out["result"]);

    // Full ordinary Engine workflow: start (local directory procedure + context ref), begin,
    // attach local directory artifact (proving directory-local hashing & revalidation), complete,
    // archive, session context show, doctor, and doctor --deep.
    let refs = ContextRefListV1::from_explicit(["aq:gul:task:DIRWS-004"]).unwrap();
    let dry_run_out = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Procedure {
                        procedure: ".podway/procedures/dirws004-custom.yaml".to_owned(),
                    },
                    expected_procedure_digest: None,
                    task_title: "Verify standalone directory workflow".to_owned(),
                    dry_run: true,
                },
                preconditions: None,
            }),
            context_refs: ContextRefListV1::empty(),
        },
        None,
        Some(workspace_id.clone()),
    );
    let procedure_digest = Sha256Digest::new(
        dry_run_out["result"]["procedure_digest"]
            .as_str()
            .or_else(|| dry_run_out["result"]["procedure"]["digest"].as_str())
            .unwrap()
            .to_owned(),
    )
    .unwrap();
    let start_out = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Procedure {
                        procedure: ".podway/procedures/dirws004-custom.yaml".to_owned(),
                    },
                    expected_procedure_digest: Some(procedure_digest),
                    task_title: "Verify standalone directory workflow".to_owned(),
                    dry_run: false,
                },
                preconditions: None,
            }),
            context_refs: refs,
        },
        Some("dir-start-1"),
        Some(workspace_id.clone()),
    );
    let session_id = SessionId::new(start_out["session"]["id"].as_str().unwrap()).unwrap();
    let observe_cursor = |ws: &WorkspaceId| -> SuccessorCursor {
        match execute_direct_preflight_facts_v1(
            &resolver,
            DirectPreflightFactsRequestV1 {
                request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
                selector: selector_for(&root),
                expected_workspace_id: Some(ws.clone()),
                expected_session_id: None,
                deadline: Instant::now() + Duration::from_secs(10),
                observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
                timeout_ms: 10_000,
                generation: ContractGenerationV1::Generation2,
            },
            &FixedClock(1_765_195_200_000),
        )
        .unwrap()
        {
            DirectPreflightFactsResponseV1::Facts(facts) => *facts.successor_cursor.unwrap(),
            DirectPreflightFactsResponseV1::Failure(error) => {
                panic!("preflight facts failed: {}", error.as_value())
            }
        }
    };

    let cursor = observe_cursor(&workspace_id);
    let _begin_out = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
            cursor,
            operation: SuccessorCursorMutation::Begin(None),
            actor: None,
        }),
        Some("dir-begin-1"),
        Some(workspace_id.clone()),
    );

    // Record local file `evidence.txt` inside standalone directory via atomic successor write.
    let cursor = observe_cursor(&workspace_id);
    let _attach_out = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::SuccessorWrite(DirectSuccessorWriteV1::Atomic {
            cursor,
            operations: vec![ItemRecordManyOperationV1 {
                item_id: ItemId::new("report").unwrap(),
                expected_item_revision: Revision::new(0),
                disposition: ItemRecordManyDispositionV1::Record {
                    record: ItemRecordValueV1::Artifact {
                        path: Some("evidence.txt".to_owned()),
                        reference: None,
                        digest: None,
                        size_bytes: None,
                        media_type: Some("text/plain".to_owned()),
                    },
                },
            }],
        }),
        Some("dir-attach-1"),
        Some(workspace_id.clone()),
    );

    // Doctor (shallow and deep) passes without modifying files.
    let doc_shallow = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceDoctor { deep: false },
        None,
        Some(workspace_id.clone()),
    );
    assert_eq!(doc_shallow["result"]["healthy"], true);
    let doc_deep = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceDoctor { deep: true },
        None,
        Some(workspace_id.clone()),
    );
    assert_eq!(doc_deep["result"]["healthy"], true);

    // Observe running session & context refs, then supersede via `start --replace` (archiving
    // the first session) and read archived context refs + history.
    let rev_running = observe_cursor(&workspace_id).execution.revision;

    let observe_out = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::Read {
            command: DirectReadCommandV1::Observe,
            expected_session_id: Some(session_id.clone()),
        },
        None,
        Some(workspace_id.clone()),
    );
    assert_eq!(observe_out["session"]["id"], session_id.as_str());

    let ctx_out = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::Read {
            command: DirectReadCommandV1::SessionContext {
                session_id: Some(session_id.clone()),
                archived: false,
            },
            expected_session_id: Some(session_id.clone()),
        },
        None,
        Some(workspace_id.clone()),
    );
    assert_eq!(
        ctx_out["result"]["context_refs"],
        json!(["aq:gul:task:DIRWS-004"])
    );

    let replaced_out = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Replace(SessionStartReplaceV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Preset {
                        preset: "small-change-v3".to_owned(),
                    },
                    expected_procedure_digest: None,
                    task_title: "Second standalone directory session".to_owned(),
                    dry_run: false,
                },
                mode: SessionDeletionModeV1::Supersede {
                    reason: "archive first standalone directory session".to_owned(),
                    actor: None,
                },
                preconditions: SessionIdentityPreconditionsWireV1 {
                    expected_session_id: session_id.clone(),
                    expected_session_revision: rev_running,
                },
            }),
            context_refs: ContextRefListV1::empty(),
        },
        Some("dir-replace-1"),
        Some(workspace_id.clone()),
    );
    assert_ne!(replaced_out["session"]["id"], session_id.as_str());

    let archived_ctx = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::Read {
            command: DirectReadCommandV1::SessionContext {
                session_id: Some(session_id.clone()),
                archived: true,
            },
            expected_session_id: None,
        },
        None,
        Some(workspace_id.clone()),
    );
    assert_eq!(
        archived_ctx["result"]["context_refs"],
        json!(["aq:gul:task:DIRWS-004"])
    );
}

#[test]
fn dirws004_directory_init_repair_reconstruction_and_config_matrix() {
    let (_dir, root) = canonical_tempdir();
    let resolver = resolver();

    // Row 1: non-Git directory with NO `.podway/`:
    // - ordinary `workspace show`, `reset --all`, implicit `workspace remove` -> NOT_A_GIT_WORKTREE
    // - `init --workspace-kind directory --repair` -> WORKSPACE_NOT_INITIALIZED (zero writes)
    // - explicit-target `workspace remove` -> converges already_absent: true with zero writes!
    for (cmd, key) in [
        (DirectCommandV1::WorkspaceShow, None),
        (
            DirectCommandV1::WorkspaceResetAll { confirmed: true },
            Some("r-absent"),
        ),
        (
            DirectCommandV1::WorkspaceRemove {
                confirmed: true,
                force: false,
                explicit_target: false,
            },
            Some("rm-implicit"),
        ),
    ] {
        let err = expect_err(&resolver, &root, cmd, key, None);
        assert_eq!(err["code"], "NOT_A_GIT_WORKTREE");
        assert!(!root.join(".podway").exists());
    }

    let repair_absent = expect_err(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceInit {
            repair: true,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("init-repair-absent"),
        None,
    );
    assert_eq!(repair_absent["code"], "WORKSPACE_NOT_INITIALIZED");
    assert!(!root.join(".podway").exists());

    let explicit_absent = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("rm-explicit-absent"),
        None,
    );
    assert_eq!(explicit_absent["result"]["already_absent"], true);
    assert_eq!(explicit_absent["result"]["podway_directory_removed"], false);
    assert!(explicit_absent["result"]["workspace_uuid"].is_null());
    assert!(!root.join(".podway").exists());

    // Initialize directory and customize `v4` config (`integrations.dolgorae.enabled: true`).
    let (workspace_id, _) = init_directory(&resolver, &root, "init-matrix");
    let custom_v4 = "\
schema: podway.workspace/v4
workspace_kind: directory
procedure_paths:
  - .podway/procedures
ui:
  show_stage_in_prompt: false
integrations:
  dolgorae:
    enabled: true
";
    fs::write(root.join(".podway/config.yaml"), custom_v4).unwrap();
    fs::remove_dir_all(root.join(".podway/procedures")).unwrap();

    // `init --workspace-kind directory --repair` restores `.podway/procedures/` without
    // overwriting custom `v4` config and without creating `.gitignore`.
    let repaired = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceInit {
            repair: true,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("init-repair-custom"),
        None,
    );
    assert_eq!(repaired["workspace"]["uuid"], workspace_id.as_str());
    assert!(root.join(".podway/procedures").is_dir());
    assert_eq!(
        fs::read_to_string(root.join(".podway/config.yaml")).unwrap(),
        custom_v4
    );
    assert!(!root.join(".podway/.gitignore").exists());

    // Delete `config.yaml` while Current Store 18 remains:
    // - plain `init` -> WORKSPACE_INIT_CONFLICT
    // - `init --repair` -> reconstructs default v4 via render_directory_workspace_config_yaml_v4
    fs::remove_file(root.join(".podway/config.yaml")).unwrap();
    let plain_missing = expect_err(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("init-plain-missing-cfg"),
        None,
    );
    assert_eq!(plain_missing["code"], "WORKSPACE_INIT_CONFLICT");
    assert!(!root.join(".podway/config.yaml").exists());

    let reconstructed = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceInit {
            repair: true,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("init-repair-reconstruct"),
        None,
    );
    assert_eq!(reconstructed["workspace"]["uuid"], workspace_id.as_str());
    assert_eq!(
        fs::read(root.join(".podway/config.yaml")).unwrap(),
        default_directory_v4_bytes()
    );

    // Corrupt `config.yaml` with Current Store -> `init --repair` refuses WORKSPACE_CONFIG_INVALID
    // without overwriting the corrupt file.
    fs::write(root.join(".podway/config.yaml"), "schema: [broken\n").unwrap();
    let repair_corrupt = expect_err(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceInit {
            repair: true,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("init-repair-corrupt"),
        None,
    );
    assert_eq!(repair_corrupt["code"], "WORKSPACE_CONFIG_INVALID");
    assert_eq!(
        fs::read_to_string(root.join(".podway/config.yaml")).unwrap(),
        "schema: [broken\n"
    );

    // Wrong-kind config (`v1` or `v4 git_worktree`) at non-Git root refuses ordinary, init,
    // init --repair, reset --all, and fenced remove, while allowing unfenced remove with Store.
    for wrong_cfg in [
        "schema: podway.workspace/v1\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\n",
        "schema: podway.workspace/v4\nworkspace_kind: git_worktree\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\n",
    ] {
        fs::write(root.join(".podway/config.yaml"), wrong_cfg).unwrap();
        for (cmd, key, fence) in [
            (DirectCommandV1::WorkspaceShow, None, None),
            (
                DirectCommandV1::WorkspaceInit {
                    repair: false,
                    workspace_kind: WorkspaceKindV1::Directory,
                },
                Some("wrong-init"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceInit {
                    repair: true,
                    workspace_kind: WorkspaceKindV1::Directory,
                },
                Some("wrong-init-repair"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceResetAll { confirmed: true },
                Some("wrong-reset"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceRemove {
                    confirmed: true,
                    force: false,
                    explicit_target: true,
                },
                Some("wrong-fenced-rm"),
                Some(workspace_id.clone()),
            ),
        ] {
            let err = expect_err(&resolver, &root, cmd, key, fence);
            assert_eq!(err["code"], "WORKSPACE_CONFIG_INVALID");
        }
    }

    // Unfenced `workspace remove` succeeds even with wrong-kind config when Store exists.
    let rm_out = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("wrong-unfenced-rm"),
        None,
    );
    assert_eq!(rm_out["result"]["podway_directory_removed"], true);
    assert!(!root.join(".podway").exists());

    // `.podway/` with absent/corrupt config and NO Store -> `reset --all` refuses
    // WORKSPACE_CONFIG_INVALID.
    fs::create_dir_all(root.join(".podway")).unwrap();
    let reset_missing_cfg = expect_err(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("reset-missing-cfg"),
        None,
    );
    assert_eq!(reset_missing_cfg["code"], "WORKSPACE_CONFIG_INVALID");
    fs::write(root.join(".podway/config.yaml"), "schema: [corrupt\n").unwrap();
    let reset_corrupt_no_store = expect_err(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("reset-corrupt-no-store"),
        None,
    );
    assert_eq!(reset_corrupt_no_store["code"], "WORKSPACE_CONFIG_INVALID");

    // Newer generation-19 Store at directory root -> `reset --all` refuses
    // WORKSPACE_SCHEMA_UNSUPPORTED.
    fs::create_dir_all(root.join(".podway/runtime")).unwrap();
    let newer_db = root.join(".podway/runtime/state.sqlite3");
    let conn = Connection::open(&newer_db).unwrap();
    conn.execute_batch("PRAGMA user_version = 19; CREATE TABLE t(x);")
        .unwrap();
    drop(conn);
    fs::write(
        root.join(".podway/config.yaml"),
        default_directory_v4_bytes(),
    )
    .unwrap();
    let reset_newer = expect_err(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("reset-newer-gen19"),
        None,
    );
    assert_eq!(reset_newer["code"], "WORKSPACE_SCHEMA_UNSUPPORTED");
}

#[test]
fn dirws004_directory_reset_all_and_remove_matrix() {
    let (_dir, root) = canonical_tempdir();
    let resolver = resolver();
    fs::write(root.join("keep.txt"), b"must survive reset and remove\n").unwrap();
    let (old_id, _) = init_directory(&resolver, &root, "init-rm-matrix");

    // 1. `reset --all` on Current Store preserves custom `v4` config and creates no `.gitignore`.
    let custom_v4 = "\
schema: podway.workspace/v4
workspace_kind: directory
procedure_paths:
  - .podway/procedures
ui:
  show_stage_in_prompt: false
integrations:
  dolgorae:
    enabled: true
";
    fs::write(root.join(".podway/config.yaml"), custom_v4).unwrap();
    let reset1 = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("reset-valid-1"),
        Some(old_id.clone()),
    );
    let new_id = WorkspaceId::new(reset1["workspace"]["uuid"].as_str().unwrap()).unwrap();
    assert_ne!(new_id, old_id);
    assert_eq!(
        fs::read_to_string(root.join(".podway/config.yaml")).unwrap(),
        custom_v4
    );
    assert!(!root.join(".podway/.gitignore").exists());

    // 2. `reset --all` with corrupt config + Current Store replaces corrupt config with default v4.
    fs::write(root.join(".podway/config.yaml"), "corrupt: [yaml\n").unwrap();
    let reset2 = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("reset-corrupt-2"),
        None,
    );
    let id_after_corrupt = WorkspaceId::new(reset2["workspace"]["uuid"].as_str().unwrap()).unwrap();
    assert_ne!(id_after_corrupt, new_id);
    assert_eq!(
        fs::read(root.join(".podway/config.yaml")).unwrap(),
        default_directory_v4_bytes()
    );
    assert!(!root.join(".podway/.gitignore").exists());

    // 3. Frozen generation-17 Store inside directory -> ordinary show refuses
    // LEGACY_RUNTIME_STATE_UNSUPPORTED; `reset --all` replaces cleanly with gen-18 directory Store.
    fs::remove_dir_all(root.join(".podway/runtime")).unwrap();
    write_frozen_v17_store(&root.join(".podway/runtime/state.sqlite3"));
    let legacy_err = expect_err(&resolver, &root, DirectCommandV1::WorkspaceShow, None, None);
    assert_eq!(legacy_err["code"], "LEGACY_RUNTIME_STATE_UNSUPPORTED");
    let reset_legacy = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("reset-legacy-3"),
        None,
    );
    let id_after_legacy =
        WorkspaceId::new(reset_legacy["workspace"]["uuid"].as_str().unwrap()).unwrap();
    let show_after_legacy = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceShow,
        None,
        Some(id_after_legacy.clone()),
    );
    assert_eq!(show_after_legacy["result"]["workspace_kind"], "directory");

    // 4. Invalid-current Store (foreign writer digest) -> fenced reset refuses
    // WORKSPACE_CONTRACT_MISMATCH, unfenced reset recovers cleanly.
    let foreign_resolver = DirectWorkspaceResolverV1::new(
        NativeGitResolverV1::new(),
        Sha256Digest::new(format!("sha256:{}", "f".repeat(64))).unwrap(),
    );
    let fenced_foreign = expect_err(
        &foreign_resolver,
        &root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("reset-foreign-fenced"),
        Some(id_after_legacy.clone()),
    );
    assert_eq!(fenced_foreign["code"], "WORKSPACE_CONTRACT_MISMATCH");
    let unfenced_foreign = expect_ok(
        &foreign_resolver,
        &root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("reset-foreign-unfenced"),
        None,
    );
    let foreign_id =
        WorkspaceId::new(unfenced_foreign["workspace"]["uuid"].as_str().unwrap()).unwrap();
    let reset_back = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("reset-back-prod"),
        None,
    );
    let prod_id = WorkspaceId::new(reset_back["workspace"]["uuid"].as_str().unwrap()).unwrap();
    assert_ne!(prod_id, foreign_id);

    // 5. `workspace remove` deletes `.podway/` while preserving `keep.txt`, and refuses
    // unrecognized non-empty residual when `.podway/runtime/` is absent.
    let rm_done = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("rm-clean-1"),
        Some(prod_id),
    );
    assert_eq!(rm_done["result"]["already_absent"], false);
    assert_eq!(rm_done["result"]["podway_directory_removed"], true);
    assert!(!root.join(".podway").exists());
    assert_eq!(
        fs::read_to_string(root.join("keep.txt")).unwrap(),
        "must survive reset and remove\n"
    );

    fs::create_dir_all(root.join(".podway")).unwrap();
    fs::write(root.join(".podway/extra.txt"), b"unrecognized").unwrap();
    let rm_residual = expect_err(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("rm-residual-1"),
        None,
    );
    assert_eq!(rm_residual["code"], "WORKSPACE_PATH_UNSAFE");
    assert!(root.join(".podway/extra.txt").exists());
    assert!(root.join("keep.txt").exists());
}

#[test]
fn dirws004_same_root_and_ancestor_git_conflicts_and_precommit_toctou() {
    let resolver = resolver();

    // 1. Clean Git worktree: `init --workspace-kind directory` -> WORKSPACE_INIT_CONFLICT with
    // ADR-0047 D-01 row 7 guidance, and zero `.podway/` created.
    let (_git_dir, git_root) = canonical_tempdir();
    git_init(&git_root);
    let in_git = expect_err(
        &resolver,
        &git_root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("dir-in-git"),
        None,
    );
    assert_eq!(in_git["code"], "WORKSPACE_INIT_CONFLICT");
    let guidance = in_git["details"]["guidance"].as_str().unwrap();
    assert!(
        guidance.contains("git_worktree") || guidance.contains("Git"),
        "expected D-01 row 7 guidance, got: {guidance}"
    );
    assert!(!git_root.join(".podway").exists());

    // 2. Bare Git repository -> BARE_GIT_REPOSITORY.
    let (_bare_dir, bare_root) = canonical_tempdir();
    git_init_bare(&bare_root);
    let in_bare = expect_err(
        &resolver,
        &bare_root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("dir-in-bare"),
        None,
    );
    assert_eq!(in_bare["code"], "BARE_GIT_REPOSITORY");

    // 3. Filesystem root `/` and nonexistent target -> WORKSPACE_PATH_UNSAFE.
    let fs_root_err = expect_err(
        &resolver,
        Path::new("/"),
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("dir-fs-root"),
        None,
    );
    assert_eq!(fs_root_err["code"], "WORKSPACE_PATH_UNSAFE");
    let missing_path = git_root
        .parent()
        .unwrap()
        .join("definitely-missing-dirws004");
    let missing_err = expect_err(
        &resolver,
        &missing_path,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("dir-missing"),
        None,
    );
    assert_eq!(missing_err["code"], "WORKSPACE_PATH_UNSAFE");

    // 4. Same-root `.git` added to existing `directory` workspace (Case A: v4 config present;
    // Case B: config deleted leaving Store 18 + lockfiles; Case C: config & lockfiles deleted
    // leaving Store 18 only; Case D: only a directory marker):
    // ALL commands refuse WORKSPACE_ID_CONFLICT with exact ADR-0047 D-01 same-root guidance
    // and create no new lockfiles/markers/SHM!
    const SAME_ROOT_D01: &str = "This root contains both .git metadata and a standalone directory workspace. Do not run reset --all; remove the unintended .git entry to restore standalone directory workspace access. If a Git worktree was intended instead, keep .git and update .podway/config.yaml or remove the misplaced .podway/ directory.";
    const ANCESTOR_D01: &str = "A standalone directory workspace conflicts with an enclosing ancestor Git repository. Podway refuses to redirect commands or run reset/remove onto the ancestor repository; remove the unintended ancestor .git metadata so the standalone directory workspace is outside Git.";

    for case in [
        "with_config",
        "store_only",
        "store_only_no_locks",
        "marker_only",
    ] {
        let (_dir, root) = canonical_tempdir();
        let (ws_id, _) = init_directory(&resolver, &root, "init-same-root");
        match case {
            "with_config" => {}
            "store_only" => {
                fs::remove_file(root.join(".podway/config.yaml")).unwrap();
            }
            "store_only_no_locks" => {
                fs::remove_file(root.join(".podway/config.yaml")).unwrap();
                let _ = fs::remove_file(root.join(".podway/runtime/maintenance.lock"));
                let _ = fs::remove_file(root.join(".podway/runtime/maintenance-intent.lock"));
            }
            "marker_only" => {
                let dir_ws = NativeGitResolverV1::new()
                    .resolve_directory(selector_for(&root))
                    .unwrap();
                fs::remove_file(root.join(".podway/config.yaml")).unwrap();
                fs::remove_file(root.join(".podway/runtime/state.sqlite3")).unwrap();
                let _ = fs::remove_file(root.join(".podway/runtime/state.sqlite3-wal"));
                let _ = fs::remove_file(root.join(".podway/runtime/state.sqlite3-shm"));
                let _ = fs::remove_file(root.join(".podway/runtime/maintenance.lock"));
                let _ = fs::remove_file(root.join(".podway/runtime/maintenance-intent.lock"));
                let identity_json = canonical_direct_slice_mutation_identity_v1(
                    &SliceCommandV1::WorkspaceInit(WorkspaceInitV1 {
                        repair: false,
                        workspace_kind: WorkspaceKindV1::Directory,
                    }),
                    &ws_id,
                )
                .unwrap();
                let marker = json!({
                    "schema": "podway.workspace-maintenance-intent-marker/v2",
                    "operation_id": "00000000-0000-4000-8000-000000000088",
                    "idempotency_key": "marker-only-same-root",
                    "request_digest": format!("sha256:{}", sha256_hex(identity_json.as_bytes())),
                    "response_request_id": "00000000-0000-4000-8000-000000000088",
                    "workspace_uuid": ws_id.as_str(),
                    "root_identity": {
                        "workspace_kind": "directory",
                        "root_path_bytes_base64url": dir_ws.root().path_bytes_base64url().as_str(),
                        "directory_root_identity": dir_ws.directory_root_identity().as_str(),
                    },
                    "contract_manifest_digest": manifest_digest().as_str(),
                    "created_at": "2026-12-08T12:00:00.000Z",
                    "command": "workspace.init",
                });
                assert!(
                    validate_daemon_free_document_v1(
                        "podway.workspace-maintenance-intent-marker/v2",
                        &marker
                    ),
                    "marker_only fixture must satisfy intent-marker/v2 schema: {marker}"
                );
                fs::write(
                    root.join(".podway/runtime/maintenance-intent.json"),
                    canonicalize_json_v1(&marker).unwrap(),
                )
                .unwrap();
            }
            _ => unreachable!(),
        }
        let _ = fs::remove_file(root.join(".podway/runtime/state.sqlite3-shm"));
        git_init(&root);

        for (cmd, key, fence) in [
            (DirectCommandV1::WorkspaceShow, None, None),
            (
                DirectCommandV1::WorkspaceInit {
                    repair: false,
                    workspace_kind: WorkspaceKindV1::GitWorktree,
                },
                Some("conflict-git-init"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceInit {
                    repair: false,
                    workspace_kind: WorkspaceKindV1::Directory,
                },
                Some("conflict-dir-init"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceInit {
                    repair: true,
                    workspace_kind: WorkspaceKindV1::Directory,
                },
                Some("conflict-dir-repair"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceResetAll { confirmed: true },
                Some("conflict-reset"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceRemove {
                    confirmed: true,
                    force: false,
                    explicit_target: true,
                },
                Some("conflict-fenced-rm"),
                Some(ws_id.clone()),
            ),
            (
                DirectCommandV1::WorkspaceRemove {
                    confirmed: true,
                    force: false,
                    explicit_target: true,
                },
                Some("conflict-unfenced-rm"),
                None,
            ),
        ] {
            let err = expect_err(&resolver, &root, cmd, key, fence);
            assert_eq!(
                err["code"], "WORKSPACE_ID_CONFLICT",
                "case={case} expected WORKSPACE_ID_CONFLICT, got: {err}"
            );
            assert_eq!(
                err["details"]["guidance"], SAME_ROOT_D01,
                "case={case} must emit exact ADR-0047 D-01 same-root guidance: {err}"
            );
            assert!(
                err["message"]
                    .as_str()
                    .unwrap_or("")
                    .contains("Do not run reset --all"),
                "case={case} message must carry same-root guidance: {err}"
            );
            assert!(
                !root.join(".podway/runtime/state.sqlite3-shm").exists(),
                "case={case} must not create SHM"
            );
            if matches!(case, "store_only_no_locks" | "marker_only") {
                assert!(
                    !root.join(".podway/runtime/maintenance.lock").exists(),
                    "case={case} must not create maintenance.lock before refusal"
                );
                assert!(
                    !root
                        .join(".podway/runtime/maintenance-intent.lock")
                        .exists(),
                    "case={case} must not create maintenance-intent.lock before refusal"
                );
            }
        }
    }

    // 5. Ancestor `.git` (`G != P`) created above existing `directory` workspace `P`
    // (both with `v4` config and with `config.yaml` + lockfiles deleted leaving only Store 18):
    // ALL commands targeting `P` refuse WORKSPACE_ID_CONFLICT (preceding WORKSPACE_INIT_CONFLICT!)
    // with exact ADR-0047 D-01 ancestor guidance and zero writes under `G/.podway` or `P/.podway`.
    for delete_config in [false, true] {
        let (_parent_dir, parent) = canonical_tempdir();
        let child = parent.join("initiative-alpha");
        fs::create_dir_all(&child).unwrap();
        let (ws_id, _) = init_directory(&resolver, &child, "init-child-dir");
        if delete_config {
            fs::remove_file(child.join(".podway/config.yaml")).unwrap();
            let _ = fs::remove_file(child.join(".podway/runtime/maintenance.lock"));
            let _ = fs::remove_file(child.join(".podway/runtime/maintenance-intent.lock"));
        }
        let _ = fs::remove_file(child.join(".podway/runtime/state.sqlite3-shm"));
        git_init(&parent);

        for (cmd, key, fence) in [
            (DirectCommandV1::WorkspaceShow, None, None),
            (
                DirectCommandV1::WorkspaceInit {
                    repair: false,
                    workspace_kind: WorkspaceKindV1::Directory,
                },
                Some("anc-dir-init"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceInit {
                    repair: false,
                    workspace_kind: WorkspaceKindV1::GitWorktree,
                },
                Some("anc-git-init"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceResetAll { confirmed: true },
                Some("anc-reset"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceRemove {
                    confirmed: true,
                    force: false,
                    explicit_target: true,
                },
                Some("anc-fenced-rm"),
                Some(ws_id.clone()),
            ),
            (
                DirectCommandV1::WorkspaceRemove {
                    confirmed: true,
                    force: false,
                    explicit_target: true,
                },
                Some("anc-unfenced-rm"),
                None,
            ),
        ] {
            let err = expect_err(&resolver, &child, cmd, key, fence);
            assert_eq!(
                err["code"], "WORKSPACE_ID_CONFLICT",
                "delete_config={delete_config} got: {err}"
            );
            assert_eq!(
                err["details"]["guidance"], ANCESTOR_D01,
                "delete_config={delete_config} must emit exact ADR-0047 D-01 ancestor guidance: {err}"
            );
            assert!(!parent.join(".podway").exists());
            assert!(!child.join(".podway/runtime/state.sqlite3-shm").exists());
            if delete_config {
                assert!(
                    !child.join(".podway/runtime/maintenance.lock").exists(),
                    "ancestor store-only refusal must not create maintenance.lock"
                );
                assert!(
                    !child
                        .join(".podway/runtime/maintenance-intent.lock")
                        .exists(),
                    "ancestor store-only refusal must not create maintenance-intent.lock"
                );
            }
        }
    }

    // 6. Precommit TOCTOU guard: inject ancestor `.git` right before Store bootstrap transaction
    // commits (`BeforeBegin`) and verify `init` aborts with `AncestorGitDirectoryConflict`.
    let (_toctou_dir, toctou_parent) = canonical_tempdir();
    let toctou_child = toctou_parent.join("sub");
    fs::create_dir_all(&toctou_child).unwrap();
    let injected = Arc::new(AtomicBool::new(false));
    let injected_flag = injected.clone();
    let parent_for_hook = toctou_parent.clone();
    let init_res = initialize_workspace_for_kind_with_boundary_observer_v1(
        &resolver,
        DirectWorkspaceMutationRequestV1 {
            selector: selector_for(&toctou_child),
            expected_workspace_id: None,
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            key: IdempotencyKeyV1::new("toctou-dir-init").unwrap(),
            deadline: Instant::now() + Duration::from_secs(10),
        },
        false,
        WorkspaceKindV1::Directory,
        &FixedClock(1_765_195_200_000),
        &NativeDirectIdSourceV1,
        move |boundary| {
            if boundary == DirectTransactionBoundaryV1::BeforeBegin
                && !injected_flag.swap(true, Ordering::SeqCst)
            {
                git_init(&parent_for_hook);
            }
        },
    );
    assert!(injected.load(Ordering::SeqCst));
    assert!(
        matches!(
            init_res,
            Err(DirectWorkspaceErrorV1::Resolution(
                podway_engine::workspace::DirectWorkspaceResolutionErrorV1::Resolution(
                    WorkspaceResolutionErrorV1::AncestorGitDirectoryConflict
                )
            ))
        ),
        "expected AncestorGitDirectoryConflict on TOCTOU race, got: {init_res:?}"
    );
    assert!(
        !toctou_child.join(".podway/runtime/state.sqlite3").exists(),
        "TOCTOU abort must not publish state.sqlite3"
    );
}

#[test]
fn dirws004_directory_move_and_copy_refuse_fenced_and_allow_unfenced_recovery() {
    let (_base_dir, base) = canonical_tempdir();
    let dir_a = base.join("ws-a");
    let dir_b = base.join("ws-b-moved");
    let dir_c = base.join("ws-c-copied");
    fs::create_dir_all(&dir_a).unwrap();
    fs::write(dir_a.join("user-doc.md"), b"important\n").unwrap();

    let resolver = resolver();
    let (orig_id, _) = init_directory(&resolver, &dir_a, "init-move-copy");

    // Copy A -> C, then move A -> B.
    copy_dir_recursive(&dir_a, &dir_c);
    fs::rename(&dir_a, &dir_b).unwrap();

    for target in [&dir_b, &dir_c] {
        // Ordinary read, `workspace repair`, `init --repair`, fenced `reset`, and fenced `remove`
        // all fail closed with `WORKSPACE_ID_CONFLICT` and ADR-0047 D-01 row 18 guidance.
        for (cmd, key, fence) in [
            (DirectCommandV1::WorkspaceShow, None, None),
            (
                DirectCommandV1::WorkspaceRepair,
                Some("repair-moved"),
                Some(orig_id.clone()),
            ),
            (
                DirectCommandV1::WorkspaceInit {
                    repair: true,
                    workspace_kind: WorkspaceKindV1::Directory,
                },
                Some("init-repair-moved"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceResetAll { confirmed: true },
                Some("fenced-reset-moved"),
                Some(orig_id.clone()),
            ),
            (
                DirectCommandV1::WorkspaceRemove {
                    confirmed: true,
                    force: false,
                    explicit_target: true,
                },
                Some("fenced-rm-moved"),
                Some(orig_id.clone()),
            ),
        ] {
            let err = expect_err(&resolver, target, cmd, key, fence);
            assert_eq!(err["code"], "WORKSPACE_ID_CONFLICT");
            assert_eq!(
                err["details"]["guidance"],
                "Standalone directory workspace identity conflicts with the stored root. Move-rebind is not supported for directory workspaces; move the directory back to its original path, or retire other writers and explicitly confirm an unfenced reset --all with a new idempotency key (or interactive workspace remove in a human terminal typing the exact canonical directory path).",
                "expected exact ADR-0047 D-01 move/copy guidance, got: {err}"
            );
        }
    }

    // Unfenced `reset --all` on moved `B` recovers with a new UUID and fresh fingerprint.
    let reset_b = expect_ok(
        &resolver,
        &dir_b,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("unfenced-reset-b"),
        None,
    );
    let new_b_id = WorkspaceId::new(reset_b["workspace"]["uuid"].as_str().unwrap()).unwrap();
    assert_ne!(new_b_id, orig_id);
    let show_b = expect_ok(
        &resolver,
        &dir_b,
        DirectCommandV1::WorkspaceShow,
        None,
        Some(new_b_id),
    );
    assert_eq!(show_b["result"]["workspace_kind"], "directory");
    assert_eq!(
        show_b["result"]["stored_root"].as_str().unwrap(),
        ValidatedWorkspaceRootV1::from_path(&dir_b)
            .unwrap()
            .as_encoded()
    );

    // Unfenced `workspace remove` on copied `C` discards `.podway/` while keeping `user-doc.md`.
    let rm_c = expect_ok(
        &resolver,
        &dir_c,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("unfenced-rm-c"),
        None,
    );
    assert_eq!(rm_c["result"]["already_absent"], false);
    assert_eq!(rm_c["result"]["podway_directory_removed"], true);
    assert!(rm_c["result"]["workspace_uuid"].is_null());
    assert!(!dir_c.join(".podway").exists());
    assert_eq!(
        fs::read_to_string(dir_c.join("user-doc.md")).unwrap(),
        "important\n"
    );
}

#[test]
fn dirws004_interrupted_directory_init_reset_remove_and_recovery_recipe_v3() {
    let resolver = resolver();

    // 1. Interrupted `directory init` (both `repair: false` and `repair: true`) emits
    // `podway.workspace-maintenance-details/v2` + `podway.recovery-recipe/v3` with exact
    // 7-item / 8-item path-free argv and `--workspace` reminder, and resumes cleanly.
    for repair in [false, true] {
        let (_dir, root) = canonical_tempdir();
        let key = if repair {
            "dir-init-repair-crash"
        } else {
            "dir-init-plain-crash"
        };
        // Seed a valid directory layout + interrupted `init --workspace-kind directory`
        // (`repair: false` and `repair: true`) intent marker cleanly without panicking inside
        // `connection_gate`.
        fs::create_dir_all(root.join(".podway/procedures")).unwrap();
        fs::write(
            root.join(".podway/config.yaml"),
            default_directory_v4_bytes(),
        )
        .unwrap();
        let dir_ws = NativeGitResolverV1::new()
            .resolve_directory(selector_for(&root))
            .unwrap();
        let layout = workspace_layout(&root);
        let lease = ExclusiveMaintenanceLeaseV1::acquire(
            &layout,
            Instant::now() + Duration::from_secs(5),
            true,
        )
        .unwrap();
        let ws_id = WorkspaceId::new("00000000-0000-4000-8000-000000000042").unwrap();
        let identity_json = canonical_direct_slice_mutation_identity_v1(
            &SliceCommandV1::WorkspaceInit(WorkspaceInitV1 {
                repair,
                workspace_kind: WorkspaceKindV1::Directory,
            }),
            &ws_id,
        )
        .unwrap();
        let request_digest = format!("sha256:{}", sha256_hex(identity_json.as_bytes()));
        let doc = json!({
            "schema": "podway.workspace-maintenance-intent-marker/v2",
            "operation_id": "00000000-0000-4000-8000-000000000099",
            "idempotency_key": key,
            "request_digest": request_digest,
            "response_request_id": "00000000-0000-4000-8000-000000000099",
            "workspace_uuid": ws_id.as_str(),
            "root_identity": {
                "workspace_kind": "directory",
                "root_path_bytes_base64url": dir_ws.root().path_bytes_base64url().as_str(),
                "directory_root_identity": dir_ws.directory_root_identity().as_str(),
            },
            "contract_manifest_digest": manifest_digest().as_str(),
            "created_at": "2026-12-08T12:00:00.000Z",
            "command": "workspace.init",
        });
        assert!(
            validate_daemon_free_document_v1("podway.workspace-maintenance-intent-marker/v2", &doc),
            "intent marker fixture must match schema: {doc}"
        );
        let canonical = canonicalize_json_v1(&doc).unwrap();
        let marker = DirectMaintenanceMarkerV1::new(
            DirectMaintenanceMarkerKindV1::Intent,
            CanonicalExecutionJsonV1::new(canonical).unwrap(),
        )
        .unwrap();
        lease.write_marker(&layout, &marker, None).unwrap();
        drop(lease);
        assert!(
            root.join(".podway/runtime/maintenance-intent.json")
                .exists()
        );

        // Competing command receives `WORKSPACE_MAINTENANCE` with `details/v2` + `recovery-recipe/v3`.
        let err = expect_err(
            &resolver,
            &root,
            DirectCommandV1::WorkspaceInit {
                repair,
                workspace_kind: WorkspaceKindV1::Directory,
            },
            Some("different-key"),
            None,
        );
        assert_eq!(err["code"], "WORKSPACE_MAINTENANCE");
        assert_eq!(
            err["details"]["schema"],
            "podway.workspace-maintenance-details/v2"
        );
        assert_eq!(err["details"]["boundary"], "intent_marker");
        let rec = &err["details"]["recovery"];
        assert!(
            validate_daemon_free_document_v1("podway.recovery-recipe/v3", rec),
            "recovery recipe must satisfy podway.recovery-recipe/v3: {rec}"
        );
        assert_eq!(rec["action"], "resume_maintenance");
        assert_eq!(rec["command"], "workspace.init");
        let expected_argv = if repair {
            json!([
                "podway",
                "--json",
                "init",
                "--workspace-kind",
                "directory",
                "--repair",
                "--idempotency-key",
                key
            ])
        } else {
            json!([
                "podway",
                "--json",
                "init",
                "--workspace-kind",
                "directory",
                "--idempotency-key",
                key
            ])
        };
        assert_eq!(rec["argv"], expected_argv);
        assert!(
            rec["reason"].as_str().unwrap().contains("--workspace"),
            "recovery reason must include --workspace reminder: {}",
            rec["reason"]
        );

        // Corrupt `config.yaml` during interrupted init:
        // - exact-key retry -> WORKSPACE_CONFIG_INVALID
        // - wrong-key retry -> WORKSPACE_MAINTENANCE
        let saved_cfg = fs::read(root.join(".podway/config.yaml")).unwrap();
        fs::write(root.join(".podway/config.yaml"), "broken: [cfg\n").unwrap();
        let exact_corrupt = expect_err(
            &resolver,
            &root,
            DirectCommandV1::WorkspaceInit {
                repair,
                workspace_kind: WorkspaceKindV1::Directory,
            },
            Some(key),
            None,
        );
        assert_eq!(exact_corrupt["code"], "WORKSPACE_CONFIG_INVALID");
        let wrong_corrupt = expect_err(
            &resolver,
            &root,
            DirectCommandV1::WorkspaceInit {
                repair,
                workspace_kind: WorkspaceKindV1::Directory,
            },
            Some("wrong-key-corrupt"),
            None,
        );
        assert_eq!(wrong_corrupt["code"], "WORKSPACE_MAINTENANCE");

        // Restore config and resume with exact key -> converges cleanly with the seeded UUID!
        fs::write(root.join(".podway/config.yaml"), saved_cfg).unwrap();
        let resumed = expect_ok(
            &resolver,
            &root,
            DirectCommandV1::WorkspaceInit {
                repair,
                workspace_kind: WorkspaceKindV1::Directory,
            },
            Some(key),
            None,
        );
        assert_eq!(resumed["result"]["initialized"], true);
        assert_eq!(
            resumed["workspace"]["uuid"],
            ws_id.as_str(),
            "resumed init must preserve marker workspace UUID"
        );
        assert!(
            !root
                .join(".podway/runtime/maintenance-intent.json")
                .exists()
        );
    }

    // 2. Interrupted directory `reset --all` and `workspace remove` emit v2/v3 recovery recipes
    // with exact argv and converge cleanly on exact-key retry (including when config.yaml is
    // absent or corrupt during reset/remove marker resume per Standalone directory maintenance matrix!).
    for config_mutation in ["intact", "absent", "corrupt"] {
        let (_reset_dir, reset_root) = canonical_tempdir();
        let (ws_id, _) = init_directory(&resolver, &reset_root, "init-reset-crash");
        let reset_key = format!("dir-reset-crash-{config_mutation}");
        let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = reset_all_with_boundary_observer_v1(
                &resolver,
                DirectMaintenanceRequestV1 {
                    selector: selector_for(&reset_root),
                    expected_workspace_id: Some(ws_id.clone()),
                    request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
                    key: IdempotencyKeyV1::new(&reset_key).unwrap(),
                    confirmed: true,
                    force: false,
                    explicit_target: true,
                    deadline: Instant::now() + Duration::from_secs(10),
                },
                &FixedClock(1_765_195_200_000),
                &NativeDirectIdSourceV1,
                |boundary| {
                    if boundary == DirectMaintenanceBoundaryV1::MarkerPublished {
                        panic!("simulated reset crash after reset marker published");
                    }
                },
            );
        }));
        assert!(crashed.is_err());
        match config_mutation {
            "absent" => fs::remove_file(reset_root.join(".podway/config.yaml")).unwrap(),
            "corrupt" => {
                fs::write(reset_root.join(".podway/config.yaml"), "broken: [cfg\n").unwrap()
            }
            _ => {}
        }
        let reset_maint = expect_err(
            &resolver,
            &reset_root,
            DirectCommandV1::WorkspaceShow,
            None,
            None,
        );
        assert_eq!(reset_maint["code"], "WORKSPACE_MAINTENANCE");
        assert_eq!(
            reset_maint["details"]["schema"],
            "podway.workspace-maintenance-details/v2"
        );
        assert!(
            validate_daemon_free_document_v1(
                "podway.recovery-recipe/v3",
                &reset_maint["details"]["recovery"]
            ),
            "reset recovery recipe must satisfy podway.recovery-recipe/v3: {}",
            reset_maint["details"]["recovery"]
        );
        assert_eq!(
            reset_maint["details"]["recovery"]["argv"],
            json!([
                "podway",
                "--json",
                "reset",
                "--all",
                "--yes",
                "--if-workspace-uuid",
                ws_id.as_str(),
                "--idempotency-key",
                reset_key.as_str(),
            ]),
            "reset recovery recipe argv mismatch for config_mutation={config_mutation}"
        );
        let reset_resumed = expect_ok(
            &resolver,
            &reset_root,
            DirectCommandV1::WorkspaceResetAll { confirmed: true },
            Some(&reset_key),
            Some(ws_id),
        );
        let post_reset_id =
            WorkspaceId::new(reset_resumed["workspace"]["uuid"].as_str().unwrap()).unwrap();
        assert!(!reset_root.join(".podway/runtime/reset-all.marker").exists());
        assert!(reset_root.join(".podway/config.yaml").exists());

        // Interrupt directory `workspace remove` after removal marker published and converge via retry.
        let rm_key = format!("dir-remove-crash-{config_mutation}");
        let crashed_rm = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = remove_workspace_with_boundary_observer_v1(
                &resolver,
                DirectMaintenanceRequestV1 {
                    selector: selector_for(&reset_root),
                    expected_workspace_id: Some(post_reset_id.clone()),
                    request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
                    key: IdempotencyKeyV1::new(&rm_key).unwrap(),
                    confirmed: true,
                    force: false,
                    explicit_target: true,
                    deadline: Instant::now() + Duration::from_secs(10),
                },
                &FixedClock(1_765_195_200_000),
                |boundary| {
                    if boundary == DirectMaintenanceBoundaryV1::MarkerPublished {
                        panic!("simulated removal crash after removal marker published");
                    }
                },
            );
        }));
        assert!(crashed_rm.is_err());
        match config_mutation {
            "absent" => {
                let _ = fs::remove_file(reset_root.join(".podway/config.yaml"));
            }
            "corrupt" => {
                fs::write(reset_root.join(".podway/config.yaml"), "broken: [cfg\n").unwrap();
            }
            _ => {}
        }
        let rm_maint = expect_err(
            &resolver,
            &reset_root,
            DirectCommandV1::WorkspaceShow,
            None,
            None,
        );
        assert_eq!(rm_maint["code"], "WORKSPACE_MAINTENANCE");
        assert_eq!(
            rm_maint["details"]["schema"],
            "podway.workspace-maintenance-details/v2"
        );
        assert!(
            validate_daemon_free_document_v1(
                "podway.recovery-recipe/v3",
                &rm_maint["details"]["recovery"]
            ),
            "remove recovery recipe must satisfy podway.recovery-recipe/v3: {}",
            rm_maint["details"]["recovery"]
        );
        assert_eq!(
            rm_maint["details"]["recovery"]["argv"],
            json!([
                "podway",
                "workspace",
                "remove",
                "--yes",
                "--if-workspace-uuid",
                post_reset_id.as_str(),
                "--idempotency-key",
                rm_key.as_str(),
            ]),
            "remove recovery recipe argv mismatch for config_mutation={config_mutation}"
        );
        let rm_resumed = expect_ok(
            &resolver,
            &reset_root,
            DirectCommandV1::WorkspaceRemove {
                confirmed: true,
                force: false,
                explicit_target: true,
            },
            Some(&rm_key),
            Some(post_reset_id),
        );
        assert_eq!(rm_resumed["result"]["podway_directory_removed"], true);
        assert!(!reset_root.join(".podway").exists());
    }
}

#[test]
fn dirws004_integration_show_dolgorae_on_directory_and_ancestor_git() {
    use std::os::unix::fs::PermissionsExt;

    let resolver = resolver();
    let (_home_dir, home) = canonical_tempdir();
    let (_dir, root) = canonical_tempdir();

    // Isolated helper: NEVER consult host `HOME` (`testing.md:1305`).
    let exec_integration_show = |target: &Path| -> DirectResponseV1 {
        execute_direct_with_home_v1(
            &resolver,
            DirectRequestV1 {
                request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
                selector: selector_for(target),
                expected_workspace_id: None,
                command: DirectCommandV1::IntegrationShow,
                idempotency_key: None,
                deadline: Instant::now() + Duration::from_secs(10),
                observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
                timeout_ms: 10_000,
                generation: ContractGenerationV1::Generation2,
                return_observation: false,
            },
            &FixedClock(1_765_195_200_000),
            &NativeDirectIdSourceV1,
            Some(home.as_os_str().to_os_string()),
        )
        .expect("direct integration show envelope")
    };
    let show_ok = |target: &Path| -> Value {
        match exec_integration_show(target) {
            DirectResponseV1::Success(out) => out.as_value().clone(),
            DirectResponseV1::Failure(err) => {
                panic!("expected integration show success, got: {}", err.as_value())
            }
        }
    };
    let show_err = |target: &Path| -> Value {
        match exec_integration_show(target) {
            DirectResponseV1::Failure(err) => err.as_value().clone(),
            DirectResponseV1::Success(out) => {
                panic!("expected integration show failure, got: {}", out.as_value())
            }
        }
    };

    // Create `$HOME/.config/podway/config.yaml` with dolgorae enabled = false.
    fs::create_dir_all(home.join(".config/podway")).unwrap();
    fs::write(
        home.join(".config/podway/config.yaml"),
        "schema: podway.user-config/v1\nintegrations:\n  dolgorae:\n    enabled: false\n",
    )
    .unwrap();

    // 1. Standalone directory with valid `v4` config and NO Store / NO runtime dir:
    // evaluates exact-root `v4` over isolated user settings without creating runtime/locks.
    fs::create_dir_all(root.join(".podway")).unwrap();
    fs::write(
        root.join(".podway/config.yaml"),
        "\
schema: podway.workspace/v4
workspace_kind: directory
procedure_paths:
  - .podway/procedures
ui:
  show_stage_in_prompt: false
integrations:
  dolgorae:
    enabled: true
",
    )
    .unwrap();
    let dir_ws = NativeGitResolverV1::new()
        .resolve_directory(selector_for(&root))
        .unwrap();
    let effective =
        read_directory_integration_settings_v1(&dir_ws, Some(home.as_os_str())).unwrap();
    assert!(effective.enabled);
    assert_eq!(
        effective.source,
        podway_config::IntegrationSettingsSourceV1::Project
    );
    assert!(!root.join(".podway/runtime").exists());

    // Direct API `IntegrationShow` (with isolated HOME) also succeeds without Store/runtime.
    let api_ok = show_ok(&root);
    assert_eq!(api_ok["result"]["enabled"], true);
    assert_eq!(api_ok["result"]["source"], "project");
    assert!(!root.join(".podway/runtime").exists());

    // 2. Absent config, `v1` config, and corrupt config at non-Git `.podway/` all refuse
    // `WORKSPACE_CONFIG_INVALID` with EMPTY `details: {}` (per `error-v2.schema.json`).
    for cfg in [
        None,
        Some(
            "schema: podway.workspace/v1\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\n",
        ),
        Some("schema: [corrupt\n"),
    ] {
        match cfg {
            Some(text) => fs::write(root.join(".podway/config.yaml"), text).unwrap(),
            None => fs::remove_file(root.join(".podway/config.yaml")).unwrap(),
        }
        let err = show_err(&root);
        assert_eq!(err["code"], "WORKSPACE_CONFIG_INVALID");
        assert_eq!(
            err["details"],
            json!({}),
            "integration.show WORKSPACE_CONFIG_INVALID must emit empty details object"
        );
        assert!(matches!(
            read_directory_integration_settings_v1(&dir_ws, Some(home.as_os_str())),
            Err(IntegrationSettingsReadErrorV1::ProjectConfigInvalid)
        ));
    }

    // 3. Under Git (`G != P`):
    // - intermediate `P/.podway` with `v4 directory` config -> WORKSPACE_ID_CONFLICT
    // - intermediate `P/.podway` with `v4 directory` config AND non-directory/symlink `P/.podway/runtime`
    //   STILL refuses WORKSPACE_ID_CONFLICT (M4 regression)!
    // - normal Git worktree with `chmod 000 .podway/runtime` STILL SUCCEEDS without
    //   `WORKSPACE_STATE_UNREADABLE` or legacy `reset --all` advice (M4 regression)!
    // - `G/.podway` with `v4 directory` config -> WORKSPACE_ID_CONFLICT
    // - `G/.podway` with ONLY a `directory` Store (no config, no markers) -> `integration show`
    //   does NOT open SQLite or take maintenance leases (documented ADR-0047 exception)!
    let (_g_dir, g_root) = canonical_tempdir();
    let p_child = g_root.join("sub-dir");
    fs::create_dir_all(&p_child).unwrap();
    let _ = init_directory(&resolver, &p_child, "init-p-integ");
    git_init(&g_root);
    let anc_err = show_err(&p_child);
    assert_eq!(anc_err["code"], "WORKSPACE_ID_CONFLICT");

    // Replace `P/.podway/runtime` with a regular file and then a symlink; conflict must still win!
    fs::remove_dir_all(p_child.join(".podway/runtime")).unwrap();
    fs::write(p_child.join(".podway/runtime"), b"not-a-dir").unwrap();
    let anc_file_runtime_err = show_err(&p_child);
    assert_eq!(
        anc_file_runtime_err["code"], "WORKSPACE_ID_CONFLICT",
        "intermediate P/.podway with regular-file runtime must still refuse WORKSPACE_ID_CONFLICT: {anc_file_runtime_err}"
    );
    fs::remove_file(p_child.join(".podway/runtime")).unwrap();
    std::os::unix::fs::symlink(g_root.as_path(), p_child.join(".podway/runtime")).unwrap();
    let anc_symlink_runtime_err = show_err(&p_child);
    assert_eq!(
        anc_symlink_runtime_err["code"], "WORKSPACE_ID_CONFLICT",
        "intermediate P/.podway with symlink runtime must still refuse WORKSPACE_ID_CONFLICT: {anc_symlink_runtime_err}"
    );

    // Normal Git worktree with mode 000 `.podway/runtime` must succeed on `integration show`!
    let (_g_perm_dir, g_perm_root) = canonical_tempdir();
    git_init(&g_perm_root);
    fs::create_dir_all(g_perm_root.join(".podway/runtime")).unwrap();
    fs::write(
        g_perm_root.join(".podway/config.yaml"),
        "schema: podway.workspace/v3\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\nintegrations:\n  dolgorae:\n    enabled: true\n",
    )
    .unwrap();
    fs::set_permissions(
        g_perm_root.join(".podway/runtime"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let perm_res = exec_integration_show(&g_perm_root);
    fs::set_permissions(
        g_perm_root.join(".podway/runtime"),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    let DirectResponseV1::Success(perm_out) = perm_res else {
        panic!("Git worktree integration show must ignore mode 000 .podway/runtime: {perm_res:?}");
    };
    assert_eq!(perm_out.as_value()["result"]["enabled"], true);
    assert_eq!(perm_out.as_value()["result"]["source"], "project");

    let (_g2_dir, g2_root) = canonical_tempdir();
    let _ = init_directory(&resolver, &g2_root, "init-g2-integ");
    let _ = fs::remove_file(g2_root.join(".podway/runtime/state.sqlite3-shm"));
    git_init(&g2_root);
    let g2_with_cfg = show_err(&g2_root);
    assert_eq!(g2_with_cfg["code"], "WORKSPACE_ID_CONFLICT");

    fs::remove_file(g2_root.join(".podway/config.yaml")).unwrap();
    let g2_store_only = show_ok(&g2_root);
    assert_eq!(g2_store_only["result"]["enabled"], false);
    assert_eq!(g2_store_only["result"]["source"], "user");
    assert!(
        !g2_root.join(".podway/runtime/state.sqlite3-shm").exists(),
        "integration show must never open Store or create SHM"
    );
}

#[test]
fn dirws004_df058_overlapping_maintenance_contention_retries_until_lease_releases() {
    let (_dir, root) = canonical_tempdir();
    let resolver = resolver();
    let (ws_id, _) = init_directory(&resolver, &root, "init-df058");
    let layout = workspace_layout(&root);

    // Part 1 (L11 + L-9 deterministic pre-lease scan race): deterministically replace
    // `.podway/runtime/` directory identity INSIDE both `has_prior_schema_marker` scans
    // (phase 0 pre-lock and phase 1 post-dir-lock) via `acquire_with_pre_lease_scan_observer`.
    // Without the DF-058 retry loop on BOTH scans, `has_prior_schema_marker`'s
    // `directories.revalidate(layout)` failure fails fast with `Maintenance` instead of
    // retrying cleanly!
    let (_churn_dir, churn_root) = canonical_tempdir();
    fs::create_dir_all(churn_root.join(".podway/runtime")).unwrap();
    let churn_layout = workspace_layout(&churn_root);
    let phase0_injected = Arc::new(AtomicBool::new(false));
    let phase1_injected = Arc::new(AtomicBool::new(false));
    let p0 = phase0_injected.clone();
    let p1 = phase1_injected.clone();
    let churn_path = churn_root.clone();
    let hook = move |phase: u8| {
        let should_replace = match phase {
            0 => !p0.swap(true, Ordering::SeqCst),
            1 => !p1.swap(true, Ordering::SeqCst),
            _ => false,
        };
        if should_replace {
            let runtime = churn_path.join(".podway/runtime");
            let swap = churn_path.join(format!(".podway/runtime-swap-{phase}"));
            fs::rename(&runtime, &swap).unwrap();
            fs::create_dir(&runtime).unwrap();
            fs::remove_dir_all(&swap).unwrap();
        }
    };
    let lease = ExclusiveMaintenanceLeaseV1::acquire_with_pre_lease_scan_observer(
        &churn_layout,
        Instant::now() + Duration::from_secs(5),
        true,
        &hook,
    )
    .expect("DF-058 pre-lease marker scans must deterministically retry directory replacement");
    drop(lease);
    assert!(
        phase0_injected.load(Ordering::SeqCst) && phase1_injected.load(Ordering::SeqCst),
        "deterministic hook must inject directory replacement in BOTH pre-lease marker scans"
    );

    // Part 2: Hold `ExclusiveMaintenanceLeaseV1` on the directory Store in a background thread for
    // 120 ms, then release it. A concurrent `reset --all` with a 10-second deadline must retry
    // inside the lease busy loop and succeed instead of failing immediately with Maintenance.
    let lease = ExclusiveMaintenanceLeaseV1::acquire(
        &layout,
        Instant::now() + Duration::from_secs(5),
        true,
    )
    .unwrap();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(120));
        drop(lease);
    });

    let started = Instant::now();
    let reset_out = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("df058-contended-reset"),
        Some(ws_id.clone()),
    );
    releaser.join().unwrap();
    assert!(
        started.elapsed() >= Duration::from_millis(100),
        "reset must have waited for the active exclusive lease instead of failing fast"
    );
    assert_ne!(reset_out["workspace"]["uuid"], ws_id.as_str());
}

const FULL_LIFECYCLE_V3_BASE: &str = r#"schema: podway.procedure/v3
id: dirws004-full-lifecycle
version: "1"
name: Standalone Directory Full Lifecycle Base
purpose: Covers goal, group activate/return, decision assessment, complete, and archive on directory.
description: Standalone directory base procedure with anchor, decision review, and terminal closeout.
goal_tracking: true
node_definitions:
  collect-plan:
    type: action
    title: Collect plan artifact
    intent: Attach local report artifact before activating group.
    items:
      - id: report
        type: artifact
        prompt: Attach local report file.
        required: true
        allowed_media_types:
          - text/plain
  review-step:
    type: decision
    title: Review returned group result
    objective: Assess goal criteria and advance to closeout.
    prompt: What is the outcome of the current session goal?
    options:
      - id: achieved
        label: Goal achieved
        criteria: Goal criteria are met and group result is ready.
      - id: not-achieved
        label: Goal not achieved
        criteria: Fresh evidence does not support the current goal revision.
      - id: superseded
        label: Goal superseded
        criteria: The current goal revision is no longer desired.
    reason:
      required: true
      prompt: Record decision reason.
    assessment:
      target: session_goal
      outcomes:
        achieved: achieved
        not-achieved: not_achieved
        superseded: superseded
  closeout-step:
    type: action
    title: Final closeout
    intent: Record final note and complete session.
    items:
      - id: note
        type: text
        prompt: Record final note.
        required: true
        min_length: 1
        max_length: 200
graph:
  entry: work
  nodes:
    - id: work
      use: collect-plan
      next: review
    - id: review
      use: review-step
      evidence_from:
        - scope: execution_result
          required: true
          items:
            - summary
      routes:
        achieved:
          to: done
          effect: advance
        not-achieved:
          to: done
          effect: advance
        superseded:
          to: done
          effect: advance
    - id: done
      use: closeout-step
      terminal: true
execution_group:
  anchor: work
  success_return: review
  plan_inputs:
    - report
  result_items:
    - id: summary
      type: text
      prompt: Group result summary.
      required: true
      min_length: 1
      max_length: 200
  replan_decisions: []
"#;

const FULL_LIFECYCLE_V1_GROUP: &str = r#"schema: podway.execution-group/v1
id: dirws004-full-group
version: "1"
name: Standalone Directory Minimal Group
purpose: Single terminal node group returning summary result.
node_definitions:
  produce-summary:
    type: action
    title: Produce summary
    intent: Record required summary output for base return.
    items:
      - id: summary
        type: text
        prompt: Group result summary.
        required: true
        min_length: 1
        max_length: 200
graph:
  entry: exec
  nodes:
    - id: exec
      use: produce-summary
      evidence_from:
        - scope: plan
          required: true
          items:
            - report
      terminal: true
plan_inputs:
  - id: report
    type: artifact
    prompt: Attach local report file.
    required: true
    allowed_media_types:
      - text/plain
"#;

#[test]
fn dirws004_r1_group_goal_complete_and_explicit_archive_lifecycle() {
    let (_dir, root) = canonical_tempdir();
    let resolver = resolver();
    fs::write(root.join("plan.txt"), b"standalone plan artifact\n").unwrap();
    fs::create_dir_all(root.join(".podway/procedures")).unwrap();
    fs::write(
        root.join(".podway/procedures/full.yaml"),
        FULL_LIFECYCLE_V3_BASE,
    )
    .unwrap();
    let (workspace_id, _) = init_directory(&resolver, &root, "init-full-lifecycle");

    let observe_cursor = |ws: &WorkspaceId| -> SuccessorCursor {
        match execute_direct_preflight_facts_v1(
            &resolver,
            DirectPreflightFactsRequestV1 {
                request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
                selector: selector_for(&root),
                expected_workspace_id: Some(ws.clone()),
                expected_session_id: None,
                deadline: Instant::now() + Duration::from_secs(10),
                observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
                timeout_ms: 10_000,
                generation: ContractGenerationV1::Generation2,
            },
            &FixedClock(1_765_195_200_000),
        )
        .unwrap()
        {
            DirectPreflightFactsResponseV1::Facts(facts) => *facts.successor_cursor.unwrap(),
            DirectPreflightFactsResponseV1::Failure(error) => {
                panic!("preflight facts failed: {}", error.as_value())
            }
        }
    };

    // 1. Discover base digest via dry_run, then start with context ref.
    let dry = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Procedure {
                        procedure: ".podway/procedures/full.yaml".to_owned(),
                    },
                    expected_procedure_digest: None,
                    task_title: "Full standalone directory lifecycle".to_owned(),
                    dry_run: true,
                },
                preconditions: None,
            }),
            context_refs: ContextRefListV1::empty(),
        },
        None,
        Some(workspace_id.clone()),
    );
    let base_digest = Sha256Digest::new(
        dry["result"]["procedure_digest"]
            .as_str()
            .unwrap()
            .to_owned(),
    )
    .unwrap();
    let start = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Procedure {
                        procedure: ".podway/procedures/full.yaml".to_owned(),
                    },
                    expected_procedure_digest: Some(base_digest.clone()),
                    task_title: "Full standalone directory lifecycle".to_owned(),
                    dry_run: false,
                },
                preconditions: None,
            }),
            context_refs: ContextRefListV1::from_explicit(["aq:gul:task:DIRWS-004-FULL"]).unwrap(),
        },
        Some("full-start"),
        Some(workspace_id.clone()),
    );
    let session_id = SessionId::new(start["session"]["id"].as_str().unwrap()).unwrap();

    // 2. Begin, define goal, record local artifact on anchor `work`.
    let _ = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
            cursor: observe_cursor(&workspace_id),
            operation: SuccessorCursorMutation::Begin(None),
            actor: None,
        }),
        Some("full-begin"),
        Some(workspace_id.clone()),
    );
    let _ = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
            cursor: observe_cursor(&workspace_id),
            operation: SuccessorCursorMutation::DefineGoal(ExecutionGoalV3 {
                statement: GoalStatementV2::new("Complete full standalone directory lifecycle")
                    .unwrap(),
                criteria: GoalDefinitionV2::new(vec![
                    GoalCriterionV2::new(
                        CriterionId::new("delivered").unwrap(),
                        "Group result returned and base completed.",
                    )
                    .unwrap(),
                ])
                .unwrap(),
            }),
            actor: None,
        }),
        Some("full-goal-define"),
        Some(workspace_id.clone()),
    );
    let _ = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::SuccessorWrite(DirectSuccessorWriteV1::Atomic {
            cursor: observe_cursor(&workspace_id),
            operations: vec![ItemRecordManyOperationV1 {
                item_id: ItemId::new("report").unwrap(),
                expected_item_revision: Revision::new(0),
                disposition: ItemRecordManyDispositionV1::Record {
                    record: ItemRecordValueV1::Artifact {
                        path: Some("plan.txt".to_owned()),
                        reference: None,
                        digest: None,
                        size_bytes: None,
                        media_type: Some("text/plain".to_owned()),
                    },
                },
            }],
        }),
        Some("full-record-report"),
        Some(workspace_id.clone()),
    );

    // 3. Activate execution group on standalone directory workspace.
    use podway_store::successor_store::SuccessorMutationStore as _;
    let parsed_group = podway_config::execution_groups::parse_successor_document(
        FULL_LIFECYCLE_V1_GROUP.as_bytes(),
        podway_config::ProcedureDocumentFormat::Yaml,
    )
    .unwrap();
    let validated_group =
        podway_config::execution_groups::validate_successor_definition(parsed_group).unwrap();
    let (_, store) = resolver
        .resolve_existing(
            selector_for(&root),
            Some(&workspace_id),
            Instant::now() + Duration::from_secs(10),
        )
        .unwrap();
    let mut adapter = podway_store::successor_store::NativeSuccessorStore::new(
        &store,
        Instant::now() + Duration::from_secs(10),
        |_| Ok(()),
    );
    let (state, _) = adapter
        .snapshot_for_transition(&workspace_id, &session_id, |raw| {
            let parsed = podway_config::execution_groups::parse_successor_document(
                raw.as_bytes(),
                podway_config::ProcedureDocumentFormat::Json,
            )
            .map_err(|_| podway_store::successor_store::CandidateStoreError::Corrupt("parse"))?;
            let admitted = podway_config::execution_groups::validate_successor_definition(parsed)
                .map_err(|_| {
                podway_store::successor_store::CandidateStoreError::Corrupt("validate")
            })?;
            Ok(match admitted.definition() {
                podway_config::execution_groups::SuccessorDefinition::Base(base) => {
                    podway_store::successor_store::CandidateDefinition::Base(base.clone())
                }
                podway_config::execution_groups::SuccessorDefinition::Group(group) => {
                    podway_store::successor_store::CandidateDefinition::Group(group.clone())
                }
            })
        })
        .unwrap();
    let plan = state.plan_binding().unwrap();
    let _ = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Activate {
            cursor: observe_cursor(&workspace_id),
            input: DirectGroupActivationV1 {
                group: DirectGroupSourceV1::Document {
                    source: FULL_LIFECYCLE_V1_GROUP.to_owned(),
                    format: podway_config::ProcedureDocumentFormat::Yaml,
                },
                expected_definition: validated_group.digest().clone(),
                plan,
                predecessor: None,
                working_copy_basis: CheckResultInputBasisV2::new(
                    "Standalone directory basis",
                    base_digest,
                )
                .unwrap(),
                prior_work: Vec::new(),
            },
        }),
        Some("full-group-activate"),
        Some(workspace_id.clone()),
    );

    // 4. Record group output on group terminal `exec`, then return to base `review`.
    let _ = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::SuccessorWrite(DirectSuccessorWriteV1::Atomic {
            cursor: observe_cursor(&workspace_id),
            operations: vec![ItemRecordManyOperationV1 {
                item_id: ItemId::new("summary").unwrap(),
                expected_item_revision: Revision::new(0),
                disposition: ItemRecordManyDispositionV1::Record {
                    record: ItemRecordValueV1::Text {
                        value: "Executed cleanly inside standalone directory group.".to_owned(),
                    },
                },
            }],
        }),
        Some("full-group-record"),
        Some(workspace_id.clone()),
    );
    let _ = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Return(observe_cursor(
            &workspace_id,
        ))),
        Some("full-group-return"),
        Some(workspace_id.clone()),
    );

    // 5. Assess goal criterion at base decision `review`, decide `finish`, record closeout `note`,
    // complete base terminal `done`, and explicitly archive the completed session!
    let _ = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
            cursor: observe_cursor(&workspace_id),
            operation: SuccessorCursorMutation::AssessCriterion {
                entry: SuccessorCriterionInputV1 {
                    criterion: CriterionId::new("delivered").unwrap(),
                    status: CriterionStatusV2::Satisfied,
                    reason: CriterionAssessmentReasonV2::new(
                        "Returned group summary satisfies criterion.",
                    )
                    .unwrap(),
                    citations: Vec::new(),
                },
                actor: None,
            },
            actor: None,
        }),
        Some("full-goal-assess"),
        Some(workspace_id.clone()),
    );
    let _ = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
            cursor: observe_cursor(&workspace_id),
            operation: SuccessorCursorMutation::DecideAssessed {
                option: OptionId::new("achieved").unwrap(),
                reason: ReasonV2::new("Proceeding to terminal closeout.").unwrap(),
            },
            actor: None,
        }),
        Some("full-decide"),
        Some(workspace_id.clone()),
    );
    let _ = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::SuccessorWrite(DirectSuccessorWriteV1::Atomic {
            cursor: observe_cursor(&workspace_id),
            operations: vec![ItemRecordManyOperationV1 {
                item_id: ItemId::new("note").unwrap(),
                expected_item_revision: Revision::new(0),
                disposition: ItemRecordManyDispositionV1::Record {
                    record: ItemRecordValueV1::Text {
                        value: "Standalone directory closeout complete.".to_owned(),
                    },
                },
            }],
        }),
        Some("full-record-note"),
        Some(workspace_id.clone()),
    );
    let _ = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
            cursor: observe_cursor(&workspace_id),
            operation: SuccessorCursorMutation::Complete,
            actor: None,
        }),
        Some("full-base-complete"),
        Some(workspace_id.clone()),
    );
    let completed_rev = observe_cursor(&workspace_id).execution.revision;
    let _ = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::Procedure(ProcedureV2MutationCommandV1::SessionTerminalDisposition(
            SessionTerminalDispositionV1 {
                disposition: TerminalDispositionInputV1::NotRequired {
                    reason: "Standalone directory verification session complete.".to_owned(),
                },
                actor: None,
                preconditions: SessionIdentityPreconditionsWireV1 {
                    expected_session_id: session_id.clone(),
                    expected_session_revision: completed_rev,
                },
            },
        )),
        Some("full-terminal-disposition"),
        Some(workspace_id.clone()),
    );
    let disposed_rev = observe_cursor(&workspace_id).execution.revision;
    let archived = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::Session(
            podway_engine::direct_sessions::DirectSessionCommandV1::Archive(SessionArchiveV1 {
                preconditions: SessionIdentityPreconditionsWireV1 {
                    expected_session_id: session_id.clone(),
                    expected_session_revision: disposed_rev,
                },
            }),
        ),
        Some("full-explicit-archive"),
        Some(workspace_id.clone()),
    );
    assert_eq!(archived["result"]["session_id"], session_id.as_str());

    let archived_ctx = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::Read {
            command: DirectReadCommandV1::SessionContext {
                session_id: Some(session_id),
                archived: true,
            },
            expected_session_id: None,
        },
        None,
        Some(workspace_id),
    );
    assert_eq!(
        archived_ctx["result"]["context_refs"],
        json!(["aq:gul:task:DIRWS-004-FULL"])
    );
}

#[test]
fn dirws004_r1_init_repair_idempotency_key_reused_does_not_mutate_layout() {
    let (_dir, root) = canonical_tempdir();
    let resolver = resolver();
    let (workspace_id, _) = init_directory(&resolver, &root, "reused-key-seed");

    // Delete `.podway/config.yaml` and `.podway/procedures/` while Current Store 18 remains.
    fs::remove_file(root.join(".podway/config.yaml")).unwrap();
    fs::remove_dir_all(root.join(".podway/procedures")).unwrap();

    // Reusing the prior plain-init idempotency key for `init --workspace-kind directory --repair`
    // MUST fail with `IDEMPOTENCY_KEY_REUSED` WITHOUT writing `.podway/config.yaml` or creating
    // `.podway/procedures/`!
    let reused = expect_err(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceInit {
            repair: true,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("reused-key-seed"),
        Some(workspace_id.clone()),
    );
    assert_eq!(reused["code"], "IDEMPOTENCY_KEY_REUSED");
    assert!(
        !root.join(".podway/config.yaml").exists(),
        "IDEMPOTENCY_KEY_REUSED must not reconstruct config.yaml before idempotency check"
    );
    assert!(
        !root.join(".podway/procedures").exists(),
        "IDEMPOTENCY_KEY_REUSED must not recreate procedures/ before idempotency check"
    );

    // With a fresh key, `init --workspace-kind directory --repair` reconstructs both cleanly.
    let ok = expect_ok(
        &resolver,
        &root,
        DirectCommandV1::WorkspaceInit {
            repair: true,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("fresh-repair-key"),
        Some(workspace_id),
    );
    assert_eq!(ok["result"]["initialized"], true);
    assert_eq!(
        fs::read(root.join(".podway/config.yaml")).unwrap(),
        default_directory_v4_bytes()
    );
    assert!(root.join(".podway/procedures").is_dir());
    assert!(!root.join(".podway/.gitignore").exists());
}

#[test]
fn dirws004_r1_successor_mutation_precommit_ancestor_git_preserves_d01_guidance() {
    let (_parent_dir, parent) = canonical_tempdir();
    let child = parent.join("ws-child");
    fs::create_dir_all(&child).unwrap();
    let base_resolver = resolver();
    let (workspace_id, _) = init_directory(&base_resolver, &child, "init-succ-toctou");

    // Start a prepared session cleanly.
    let _ = expect_ok(
        &base_resolver,
        &child,
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Preset {
                        preset: "small-change-v3".to_owned(),
                    },
                    expected_procedure_digest: None,
                    task_title: "Precommit TOCTOU test".to_owned(),
                    dry_run: false,
                },
                preconditions: None,
            }),
            context_refs: ContextRefListV1::empty(),
        },
        Some("succ-start"),
        Some(workspace_id.clone()),
    );
    let cursor = match execute_direct_preflight_facts_v1(
        &base_resolver,
        DirectPreflightFactsRequestV1 {
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            selector: selector_for(&child),
            expected_workspace_id: Some(workspace_id.clone()),
            expected_session_id: None,
            deadline: Instant::now() + Duration::from_secs(10),
            observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
            timeout_ms: 10_000,
            generation: ContractGenerationV1::Generation2,
        },
        &FixedClock(1_765_195_200_000),
    )
    .unwrap()
    {
        DirectPreflightFactsResponseV1::Facts(facts) => *facts.successor_cursor.unwrap(),
        DirectPreflightFactsResponseV1::Failure(error) => {
            panic!("preflight facts failed: {}", error.as_value())
        }
    };

    // Inject ancestor `.git` at `BeforeBegin` during `SuccessorMutation::Cursor { Begin }`!
    // `dispatch_successor_mutation` must preserve `AncestorGitDirectoryConflict` + D-01 guidance
    // instead of collapsing it to `BindingMismatch`.
    let injected = Arc::new(AtomicBool::new(false));
    let injected_flag = injected.clone();
    let parent_for_hook = parent.clone();
    let racing_resolver =
        DirectWorkspaceResolverV1::new(NativeGitResolverV1::new(), manifest_digest())
            .with_store_boundary_observer_v1(move |boundary| {
                if boundary == DirectTransactionBoundaryV1::BeforeBegin
                    && !injected_flag.swap(true, Ordering::SeqCst)
                {
                    git_init(&parent_for_hook);
                }
            });

    let err = expect_err(
        &racing_resolver,
        &child,
        DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
            cursor,
            operation: SuccessorCursorMutation::Begin(None),
            actor: None,
        }),
        Some("succ-begin-toctou"),
        Some(workspace_id),
    );
    assert!(injected.load(Ordering::SeqCst));
    assert_eq!(err["code"], "WORKSPACE_ID_CONFLICT");
    let guidance = err["details"]["guidance"].as_str().unwrap_or("");
    assert!(
        guidance.contains("enclosing ancestor Git repository")
            && guidance.contains("refuses to redirect"),
        "expected AncestorGitDirectoryConflict D-01 guidance (not collapsed BindingMismatch), got: {err}"
    );
}

#[test]
fn dirws004_r1_post_removal_ancestor_git_fence_and_subdir_same_root_conflict() {
    let resolver = resolver();

    // Part 1: Post-removal ancestor-`.git` UUID-fence protection.
    let (_parent_dir, parent) = canonical_tempdir();
    let child = parent.join("removed-child");
    fs::create_dir_all(&child).unwrap();
    let (old_dir_id, _) = init_directory(&resolver, &child, "init-post-rm");

    // Remove `child/.podway/`.
    let rm1 = expect_ok(
        &resolver,
        &child,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("rm-child-1"),
        Some(old_dir_id.clone()),
    );
    assert_eq!(rm1["result"]["podway_directory_removed"], true);
    assert!(!child.join(".podway").exists());

    // Now create an initialized ancestor Git worktree `G` at `parent` with its own UUID `U_G`.
    git_init(&parent);
    let git_init_out = expect_ok(
        &resolver,
        &parent,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::GitWorktree,
        },
        Some("init-ancestor-git"),
        None,
    );
    let git_ws_id = WorkspaceId::new(git_init_out["workspace"]["uuid"].as_str().unwrap()).unwrap();
    assert_ne!(git_ws_id, old_dir_id);

    // Retrying `workspace remove` targeting `child` with the old directory UUID fence MUST fail
    // closed with `WORKSPACE_UUID_MISMATCH` and preserve `G/.podway/`!
    let fenced_retry = expect_err(
        &resolver,
        &child,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("rm-child-retry-fenced"),
        Some(old_dir_id),
    );
    assert_eq!(fenced_retry["code"], "WORKSPACE_UUID_MISMATCH");
    assert!(parent.join(".podway/runtime/state.sqlite3").exists());

    // After removing `G/.podway/`, an unfenced explicit retry targeting `child` resolves to `G`
    // and converges with `already_absent: true` and `workspace.root == G`!
    let rm_git = expect_ok(
        &resolver,
        &parent,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("rm-ancestor-git"),
        Some(git_ws_id),
    );
    assert_eq!(rm_git["result"]["podway_directory_removed"], true);
    let absent_retry = expect_ok(
        &resolver,
        &child,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("rm-child-retry-absent"),
        None,
    );
    assert_eq!(absent_retry["result"]["already_absent"], true);
    assert_eq!(
        absent_retry["result"]["worktree_root"].as_str().unwrap(),
        parent.to_string_lossy()
    );

    // Part 2: Same-root `G/.podway` directory conflict reached from a subdirectory `P` beneath `G`
    // (`G != P`, no intermediate `P/.podway/`), both with `v4` config and with deleted config
    // & lockfiles (Store 18 only, M6).
    for delete_config in [false, true] {
        let (_g_dir, g_root) = canonical_tempdir();
        let nested_p = g_root.join("nested/sub");
        fs::create_dir_all(&nested_p).unwrap();
        let (dir_id, _) = init_directory(&resolver, &g_root, "init-g-dir");
        if delete_config {
            fs::remove_file(g_root.join(".podway/config.yaml")).unwrap();
            let _ = fs::remove_file(g_root.join(".podway/runtime/maintenance.lock"));
            let _ = fs::remove_file(g_root.join(".podway/runtime/maintenance-intent.lock"));
        }
        let _ = fs::remove_file(g_root.join(".podway/runtime/state.sqlite3-shm"));
        git_init(&g_root);

        for (cmd, key, fence) in [
            (DirectCommandV1::WorkspaceShow, None, None),
            (
                DirectCommandV1::WorkspaceInit {
                    repair: false,
                    workspace_kind: WorkspaceKindV1::Directory,
                },
                Some("sub-dir-init"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceResetAll { confirmed: true },
                Some("sub-reset"),
                None,
            ),
            (
                DirectCommandV1::WorkspaceRemove {
                    confirmed: true,
                    force: false,
                    explicit_target: true,
                },
                Some("sub-rm"),
                Some(dir_id),
            ),
        ] {
            let err = expect_err(&resolver, &nested_p, cmd, key, fence);
            assert_eq!(
                err["code"], "WORKSPACE_ID_CONFLICT",
                "delete_config={delete_config} from nested subdir P expected WORKSPACE_ID_CONFLICT, got: {err}"
            );
            assert!(
                !g_root.join(".podway/runtime/state.sqlite3-shm").exists(),
                "delete_config={delete_config} must not create SHM"
            );
            if delete_config {
                assert!(
                    !g_root.join(".podway/runtime/maintenance.lock").exists(),
                    "nested store-only refusal must not create maintenance.lock"
                );
                assert!(
                    !g_root
                        .join(".podway/runtime/maintenance-intent.lock")
                        .exists(),
                    "nested store-only refusal must not create maintenance-intent.lock"
                );
            }
        }
    }
}

#[test]
fn dirws004_r2_herdr_remediation_matrix_d01_toctou_and_hardening() {
    use std::os::unix::fs::PermissionsExt;

    let resolver = resolver();

    // 1. M1: `reset --all` with absent or corrupt config MUST refuse Legacy (gen 17),
    // Unrecognized, WriterMismatch, BindingMismatch (copied), and GitWorktree Store 18
    // without retyping into `v4 directory` or replacing runtime!
    for config_mode in ["absent", "corrupt"] {
        // 1a. Legacy gen-17 Store + absent/corrupt config.
        let (_leg_dir, leg_root) = canonical_tempdir();
        let _ = init_directory(&resolver, &leg_root, "init-m1-leg");
        let conn = Connection::open(leg_root.join(".podway/runtime/state.sqlite3")).unwrap();
        conn.execute_batch("PRAGMA user_version = 17;").unwrap();
        drop(conn);
        match config_mode {
            "absent" => fs::remove_file(leg_root.join(".podway/config.yaml")).unwrap(),
            "corrupt" => {
                fs::write(leg_root.join(".podway/config.yaml"), "broken: [yaml\n").unwrap()
            }
            _ => unreachable!(),
        }
        let leg_reset = expect_err(
            &resolver,
            &leg_root,
            DirectCommandV1::WorkspaceResetAll { confirmed: true },
            Some("m1-leg-reset"),
            None,
        );
        assert_eq!(leg_reset["code"], "WORKSPACE_CONFIG_INVALID");
        assert_eq!(
            leg_reset["details"]["guidance"],
            "Standalone directory workspace requires a valid podway.workspace/v4 config (workspace_kind: directory) before resetting legacy, unreadable, or mismatched runtime state. Restore a valid podway.workspace/v4 config, then retry reset --all."
        );
        if config_mode == "absent" {
            assert!(!leg_root.join(".podway/config.yaml").exists());
        }

        // 1b. Unrecognized Store + absent/corrupt config.
        let (_unrec_dir, unrec_root) = canonical_tempdir();
        let _ = init_directory(&resolver, &unrec_root, "init-m1-unrec");
        fs::write(
            unrec_root.join(".podway/runtime/state.sqlite3"),
            b"not-a-sqlite-database",
        )
        .unwrap();
        match config_mode {
            "absent" => fs::remove_file(unrec_root.join(".podway/config.yaml")).unwrap(),
            "corrupt" => {
                fs::write(unrec_root.join(".podway/config.yaml"), "broken: [yaml\n").unwrap()
            }
            _ => unreachable!(),
        }
        let unrec_reset = expect_err(
            &resolver,
            &unrec_root,
            DirectCommandV1::WorkspaceResetAll { confirmed: true },
            Some("m1-unrec-reset"),
            None,
        );
        assert_eq!(unrec_reset["code"], "WORKSPACE_CONFIG_INVALID");
        assert_eq!(
            unrec_reset["details"]["guidance"],
            "Standalone directory workspace requires a valid podway.workspace/v4 config (workspace_kind: directory) before resetting legacy, unreadable, or mismatched runtime state. Restore a valid podway.workspace/v4 config, then retry reset --all."
        );

        // 1c. WriterMismatch Store 18 + absent/corrupt config.
        let (_wm_dir, wm_root) = canonical_tempdir();
        let _ = init_directory(&resolver, &wm_root, "init-m1-wm");
        let other_digest = format!("sha256:{}", "a".repeat(64));
        let conn = Connection::open(wm_root.join(".podway/runtime/state.sqlite3")).unwrap();
        conn.execute(
            "UPDATE writer_contract SET contract_manifest_digest = ?1",
            [other_digest.as_str()],
        )
        .unwrap();
        drop(conn);
        match config_mode {
            "absent" => fs::remove_file(wm_root.join(".podway/config.yaml")).unwrap(),
            "corrupt" => fs::write(wm_root.join(".podway/config.yaml"), "broken: [yaml\n").unwrap(),
            _ => unreachable!(),
        }
        let wm_reset = expect_err(
            &resolver,
            &wm_root,
            DirectCommandV1::WorkspaceResetAll { confirmed: true },
            Some("m1-wm-reset"),
            None,
        );
        assert_eq!(wm_reset["code"], "WORKSPACE_CONFIG_INVALID");
        assert_eq!(
            wm_reset["details"]["guidance"],
            "Standalone directory workspace requires a valid podway.workspace/v4 config (workspace_kind: directory) before resetting legacy, unreadable, or mismatched runtime state. Restore a valid podway.workspace/v4 config, then retry reset --all."
        );

        // 1d. BindingMismatch (copied directory) + absent/corrupt config (L-1).
        let (_src_dir, src_root) = canonical_tempdir();
        let (_dst_dir, dst_root) = canonical_tempdir();
        let _ = init_directory(&resolver, &src_root, "init-m1-copy");
        copy_dir_recursive(&src_root.join(".podway"), &dst_root.join(".podway"));
        match config_mode {
            "absent" => fs::remove_file(dst_root.join(".podway/config.yaml")).unwrap(),
            "corrupt" => {
                fs::write(dst_root.join(".podway/config.yaml"), "broken: [yaml\n").unwrap()
            }
            _ => unreachable!(),
        }
        let copy_reset = expect_err(
            &resolver,
            &dst_root,
            DirectCommandV1::WorkspaceResetAll { confirmed: true },
            Some("m1-copy-reset"),
            None,
        );
        assert_eq!(copy_reset["code"], "WORKSPACE_CONFIG_INVALID");
        assert_eq!(
            copy_reset["details"]["guidance"],
            "Standalone directory workspace requires a valid podway.workspace/v4 config (workspace_kind: directory) before resetting legacy, unreadable, or mismatched runtime state. Restore a valid podway.workspace/v4 config, then retry reset --all."
        );
    }

    // Standalone directory maintenance matrix (absent/corrupt config + Current directory Store 18): `reset --all`
    // SUCCEEDS, writes default `v4` config without `.podway/.gitignore`, and issues a fresh UUID!
    let (_row5_dir, row5_root) = canonical_tempdir();
    let (row5_old_id, _) = init_directory(&resolver, &row5_root, "init-row5-absent-reset");
    fs::remove_file(row5_root.join(".podway/config.yaml")).unwrap();
    let row5_reset = expect_ok(
        &resolver,
        &row5_root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("row5-absent-reset"),
        None,
    );
    assert_ne!(row5_reset["workspace"]["uuid"], row5_old_id.as_str());
    assert!(row5_root.join(".podway/config.yaml").exists());
    assert!(!row5_root.join(".podway/.gitignore").exists());
    let row5_cfg = fs::read_to_string(row5_root.join(".podway/config.yaml")).unwrap();
    assert!(row5_cfg.contains("workspace_kind: directory"));

    // Note 3: `.podway/config.yaml` replaced with a directory fails closed BEFORE publishing
    // an intent or reset marker!
    let (_cfg_dir_tmp, cfg_dir_root) = canonical_tempdir();
    let _ = init_directory(&resolver, &cfg_dir_root, "init-cfg-dir");
    fs::remove_file(cfg_dir_root.join(".podway/config.yaml")).unwrap();
    fs::create_dir(cfg_dir_root.join(".podway/config.yaml")).unwrap();
    let cfg_dir_err = expect_err(
        &resolver,
        &cfg_dir_root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("reset-cfg-dir"),
        None,
    );
    assert_eq!(cfg_dir_err["code"], "WORKSPACE_CONFIG_INVALID");
    assert!(
        !cfg_dir_root
            .join(".podway/runtime/maintenance-intent.json")
            .exists(),
        "directory config.yaml must refuse before publishing intent marker"
    );

    // 2. M2 + L5: Real initialized Git worktree (real `git_worktree` Store 18) whose `.git` is
    // deleted — tested with BOTH `v1` config (Row 10) AND absent config (L5).
    for delete_config in [false, true] {
        let (_git_tmp, git_root) = canonical_tempdir();
        git_init(&git_root);
        fs::write(git_root.join("keep.txt"), b"preserve-me").unwrap();
        let git_init_out = expect_ok(
            &resolver,
            &git_root,
            DirectCommandV1::WorkspaceInit {
                repair: false,
                workspace_kind: WorkspaceKindV1::GitWorktree,
            },
            Some("init-real-git-store"),
            None,
        );
        let git_ws_id =
            WorkspaceId::new(git_init_out["workspace"]["uuid"].as_str().unwrap()).unwrap();
        fs::remove_dir_all(git_root.join(".git")).unwrap();
        if delete_config {
            fs::remove_file(git_root.join(".podway/config.yaml")).unwrap();
        }

        let expected_code = if delete_config {
            "WORKSPACE_ID_CONFLICT"
        } else {
            "WORKSPACE_CONFIG_INVALID"
        };
        let show_err = expect_err(
            &resolver,
            &git_root,
            DirectCommandV1::WorkspaceShow,
            None,
            None,
        );
        assert_eq!(show_err["code"], expected_code);
        let init_err = expect_err(
            &resolver,
            &git_root,
            DirectCommandV1::WorkspaceInit {
                repair: false,
                workspace_kind: WorkspaceKindV1::Directory,
            },
            Some("m2-dir-init"),
            None,
        );
        assert_eq!(init_err["code"], expected_code);
        let repair_err = expect_err(
            &resolver,
            &git_root,
            DirectCommandV1::WorkspaceInit {
                repair: true,
                workspace_kind: WorkspaceKindV1::Directory,
            },
            Some("m2-dir-repair"),
            None,
        );
        assert_eq!(repair_err["code"], expected_code);
        let reset_err = expect_err(
            &resolver,
            &git_root,
            DirectCommandV1::WorkspaceResetAll { confirmed: true },
            Some("m2-reset"),
            None,
        );
        assert_eq!(reset_err["code"], expected_code);
        let fenced_rm = expect_err(
            &resolver,
            &git_root,
            DirectCommandV1::WorkspaceRemove {
                confirmed: true,
                force: false,
                explicit_target: true,
            },
            Some("m2-fenced-rm"),
            Some(git_ws_id),
        );
        assert_eq!(fenced_rm["code"], expected_code);

        if delete_config {
            // L-4: With absent config (not Git-kind config), unfenced remove MUST fail closed
            // with `WORKSPACE_ID_CONFLICT` matching ADR-0047 Settlement D-01 & Standalone directory maintenance matrix (Git-kind config at non-Git root).
            let unfenced_rm_err = expect_err(
                &resolver,
                &git_root,
                DirectCommandV1::WorkspaceRemove {
                    confirmed: true,
                    force: false,
                    explicit_target: true,
                },
                Some("m2-unfenced-rm-absent-cfg"),
                None,
            );
            assert_eq!(unfenced_rm_err["code"], "WORKSPACE_ID_CONFLICT");
            assert!(git_root.join(".podway/runtime/state.sqlite3").exists());
        } else {
            // M2: Unfenced interactive `workspace remove` with `v1` Git-kind config MUST succeed
            // and delete `.podway/` only!
            let unfenced_rm = expect_ok(
                &resolver,
                &git_root,
                DirectCommandV1::WorkspaceRemove {
                    confirmed: true,
                    force: false,
                    explicit_target: true,
                },
                Some("m2-unfenced-rm"),
                None,
            );
            assert_eq!(unfenced_rm["result"]["already_absent"], false);
            assert_eq!(unfenced_rm["result"]["podway_directory_removed"], true);
            assert!(unfenced_rm["result"]["workspace_uuid"].is_null());
            assert!(!git_root.join(".podway").exists());
            assert_eq!(fs::read(git_root.join("keep.txt")).unwrap(), b"preserve-me");
        }
    }

    // 2b. L-3: M2 unfenced `workspace remove` with `v1` config + real `git_worktree` Store 18
    // containing an active (`Prepared`/`Running`) session MUST still require `--force`!
    let (_m2_active_tmp, m2_active_root) = canonical_tempdir();
    git_init(&m2_active_root);
    let m2_git_init = expect_ok(
        &resolver,
        &m2_active_root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::GitWorktree,
        },
        Some("init-m2-active-git"),
        None,
    );
    let m2_git_ws = WorkspaceId::new(m2_git_init["workspace"]["uuid"].as_str().unwrap()).unwrap();
    fs::write(
        m2_active_root.join(".podway/procedures/minimal.yaml"),
        MINIMAL_V3_PROCEDURE_WITH_ARTIFACT,
    )
    .unwrap();
    let m2_dry = expect_ok(
        &resolver,
        &m2_active_root,
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Procedure {
                        procedure: ".podway/procedures/minimal.yaml".to_owned(),
                    },
                    expected_procedure_digest: None,
                    task_title: "Active session for M2 L-3 force check".to_owned(),
                    dry_run: true,
                },
                preconditions: Default::default(),
            }),
            context_refs: ContextRefListV1::default(),
        },
        None,
        Some(m2_git_ws.clone()),
    );
    let m2_digest = Sha256Digest::new(
        m2_dry["result"]["procedure_digest"]
            .as_str()
            .or_else(|| m2_dry["result"]["procedure"]["digest"].as_str())
            .unwrap()
            .to_owned(),
    )
    .unwrap();
    let _ = expect_ok(
        &resolver,
        &m2_active_root,
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Procedure {
                        procedure: ".podway/procedures/minimal.yaml".to_owned(),
                    },
                    expected_procedure_digest: Some(m2_digest),
                    task_title: "Active session for M2 L-3 force check".to_owned(),
                    dry_run: false,
                },
                preconditions: Default::default(),
            }),
            context_refs: ContextRefListV1::default(),
        },
        Some("start-m2-active-git"),
        Some(m2_git_ws),
    );
    fs::remove_dir_all(m2_active_root.join(".git")).unwrap();
    let m2_no_force = expect_err(
        &resolver,
        &m2_active_root,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("m2-active-no-force"),
        None,
    );
    assert_eq!(
        m2_no_force["code"], "REQUEST_INVALID",
        "L-3: active session in M2 git_worktree Store must require --force: {m2_no_force}"
    );
    assert!(
        m2_active_root
            .join(".podway/runtime/state.sqlite3")
            .exists()
    );
    let m2_with_force = expect_ok(
        &resolver,
        &m2_active_root,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: true,
            explicit_target: true,
        },
        Some("m2-active-with-force"),
        None,
    );
    assert_eq!(m2_with_force["result"]["podway_directory_removed"], true);
    assert!(!m2_active_root.join(".podway").exists());

    // 3. L4: `WrongKindGitWorktree` (`v1` config) + `Unrecognized` Store on `directory init`
    // returns `WORKSPACE_CONFIG_INVALID` (not `WORKSPACE_STATE_UNREADABLE`).
    let (_l4_dir, l4_root) = canonical_tempdir();
    fs::create_dir_all(l4_root.join(".podway/runtime")).unwrap();
    fs::write(
        l4_root.join(".podway/config.yaml"),
        "schema: podway.workspace/v1\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\n",
    )
    .unwrap();
    fs::write(
        l4_root.join(".podway/runtime/state.sqlite3"),
        b"garbage-bytes",
    )
    .unwrap();
    let l4_err = expect_err(
        &resolver,
        &l4_root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("l4-init"),
        None,
    );
    assert_eq!(l4_err["code"], "WORKSPACE_CONFIG_INVALID");

    // 4. L3: `precheck_direct_removal_v1` honors `explicit_target` on absent-`.podway` non-Git dir.
    let (_l3_dir, l3_root) = canonical_tempdir();
    let precheck_explicit = precheck_direct_removal_v1(
        &resolver,
        DirectRemovalPrecheckRequestV1 {
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            selector: selector_for(&l3_root),
            explicit_target: true,
            observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
            timeout_ms: 5_000,
            generation: ContractGenerationV1::Generation2,
        },
    )
    .unwrap();
    assert!(
        precheck_explicit.is_none(),
        "explicit-target removal precheck on absent non-Git dir must admit confirmation"
    );
    let precheck_implicit = precheck_direct_removal_v1(
        &resolver,
        DirectRemovalPrecheckRequestV1 {
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            selector: selector_for(&l3_root),
            explicit_target: false,
            observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
            timeout_ms: 5_000,
            generation: ContractGenerationV1::Generation2,
        },
    )
    .unwrap()
    .expect("implicit removal precheck on absent non-Git dir must refuse");
    assert_eq!(precheck_implicit.as_value()["code"], "NOT_A_GIT_WORKTREE");

    // 5. M3: Verify ADR-0047 D-01 guidance strings across directory Store errors & Git metadata errors.
    // 5a. NOT_A_GIT_WORKTREE & BARE_GIT_REPOSITORY guidance.
    assert_eq!(
        precheck_implicit.as_value()["details"]["guidance"],
        "Path is not inside a Git worktree and is not an initialized standalone directory workspace. Run inside a Git worktree, pass --workspace <PATH> for an initialized standalone directory workspace, or opt in with podway init --workspace-kind directory --workspace <PATH>."
    );
    let (_bare_tmp, bare_root) = canonical_tempdir();
    let bare_status = Command::new("git")
        .args(["init", "--bare", "--quiet"])
        .current_dir(&bare_root)
        .status()
        .unwrap();
    assert!(bare_status.success());
    let bare_err = expect_err(
        &resolver,
        &bare_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(bare_err["code"], "BARE_GIT_REPOSITORY");
    assert_eq!(
        bare_err["details"]["guidance"],
        "Bare Git repositories are unsupported, including bare markers in enclosing directories. Choose a standalone directory outside any Git repository."
    );

    // 5b. Malformed, symlinked, and unreadable `.git` -> D-01 line 95 guidance!
    const D01_INVALID_GIT: &str = "Malformed or unreadable .git metadata prevents workspace resolution; Podway never falls back to directory mode. Repair or remove the invalid .git entry before retrying.";
    let (_mal_tmp, mal_root) = canonical_tempdir();
    fs::write(mal_root.join(".git"), b"not-a-gitdir-pointer\n").unwrap();
    let mal_err = expect_err(
        &resolver,
        &mal_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(mal_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(mal_err["details"]["guidance"], D01_INVALID_GIT);

    let (_sym_git_tmp, sym_git_root) = canonical_tempdir();
    std::os::unix::fs::symlink(bare_root.as_path(), sym_git_root.join(".git")).unwrap();
    let sym_git_err = expect_err(
        &resolver,
        &sym_git_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(sym_git_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(sym_git_err["details"]["guidance"], D01_INVALID_GIT);

    let (_unr_git_tmp, unr_git_root) = canonical_tempdir();
    fs::write(unr_git_root.join(".git"), b"gitdir: ./missing\n").unwrap();
    fs::set_permissions(unr_git_root.join(".git"), fs::Permissions::from_mode(0o000)).unwrap();
    let unr_git_err = expect_err(
        &resolver,
        &unr_git_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    fs::set_permissions(unr_git_root.join(".git"), fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(unr_git_err["code"], "WORKSPACE_STATE_UNREADABLE");
    assert_eq!(
        unr_git_err["details"]["recovery"]["reason"],
        D01_INVALID_GIT
    );

    // 5c. Non-empty unrecognized `.podway/` residual -> exact ADR-0047 D-01 line 103 text!
    let (_res_tmp, res_root) = canonical_tempdir();
    fs::create_dir_all(res_root.join(".podway")).unwrap();
    fs::write(res_root.join(".podway/stray.txt"), b"stray").unwrap();
    let residual_err = expect_err(
        &resolver,
        &res_root,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("m3-residual"),
        None,
    );
    assert_eq!(residual_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(
        residual_err["details"]["guidance"],
        "Residual files inside .podway/ are not recognized empty workspace artifacts. Inspect and remove unrecognized entries before retrying workspace remove."
    );

    // 5d. Directory Legacy, Newer, WriterMismatch, Unreadable -> `--workspace <PATH>` reminder!
    let (_d01_dir, d01_root) = canonical_tempdir();
    let _ = init_directory(&resolver, &d01_root, "init-d01-store-errors");
    // WriterMismatch
    let other_digest = format!("sha256:{}", "b".repeat(64));
    let conn = Connection::open(d01_root.join(".podway/runtime/state.sqlite3")).unwrap();
    conn.execute(
        "UPDATE writer_contract SET contract_manifest_digest = ?1",
        [other_digest.as_str()],
    )
    .unwrap();
    drop(conn);
    let wm_err = expect_err(
        &resolver,
        &d01_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(wm_err["code"], "WORKSPACE_CONTRACT_MISMATCH");
    assert!(
        wm_err["details"]["recovery"]["reason"]
            .as_str()
            .unwrap()
            .contains("--workspace <PATH>"),
        "directory writer mismatch must include --workspace <PATH>: {wm_err}"
    );
    // Legacy gen-17
    let conn = Connection::open(d01_root.join(".podway/runtime/state.sqlite3")).unwrap();
    conn.execute_batch("PRAGMA user_version = 17;").unwrap();
    drop(conn);
    let leg_err = expect_err(
        &resolver,
        &d01_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(leg_err["code"], "LEGACY_RUNTIME_STATE_UNSUPPORTED");
    assert!(
        leg_err["details"]["recovery"]["reason"]
            .as_str()
            .unwrap()
            .contains("--workspace <PATH>"),
        "directory legacy error must include --workspace <PATH>: {leg_err}"
    );
    // Newer gen-19
    let conn = Connection::open(d01_root.join(".podway/runtime/state.sqlite3")).unwrap();
    conn.execute_batch("PRAGMA user_version = 19;").unwrap();
    drop(conn);
    let newer_err = expect_err(
        &resolver,
        &d01_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(newer_err["code"], "WORKSPACE_SCHEMA_UNSUPPORTED");
    assert!(
        newer_err["details"]["guidance"]
            .as_str()
            .unwrap()
            .contains("--workspace <PATH>"),
        "directory newer-schema error must include --workspace <PATH>: {newer_err}"
    );

    // 6. M7: Unreadable/corrupt Store with valid `v4` config across all 5 matrix commands,
    // plus `init` preserving pre-existing custom `v4` config!
    fs::write(
        d01_root.join(".podway/runtime/state.sqlite3"),
        b"corrupt-unreadable-store",
    )
    .unwrap();
    let unr_show = expect_err(
        &resolver,
        &d01_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(unr_show["code"], "WORKSPACE_STATE_UNREADABLE");
    assert!(
        unr_show["details"]["recovery"]["reason"]
            .as_str()
            .unwrap()
            .contains("--workspace <PATH>"),
        "directory unreadable error must include --workspace <PATH>: {unr_show}"
    );
    let unr_init = expect_err(
        &resolver,
        &d01_root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("unr-init"),
        None,
    );
    assert_eq!(unr_init["code"], "WORKSPACE_STATE_UNREADABLE");
    let unr_repair = expect_err(
        &resolver,
        &d01_root,
        DirectCommandV1::WorkspaceInit {
            repair: true,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("unr-repair"),
        None,
    );
    assert_eq!(unr_repair["code"], "WORKSPACE_STATE_UNREADABLE");
    let unr_reset = expect_ok(
        &resolver,
        &d01_root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("unr-reset"),
        None,
    );
    assert!(unr_reset["workspace"]["uuid"].is_string());
    // Unrecognized (non-SQLite) bytes refuse `workspace remove` per existing contract,
    // while an invalid/corrupt current-gen (user_version = 18) Store admits unfenced remove!
    fs::write(
        d01_root.join(".podway/runtime/state.sqlite3"),
        b"corrupt-unreadable-store-2",
    )
    .unwrap();
    let unrec_rm = expect_err(
        &resolver,
        &d01_root,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("unrec-rm"),
        None,
    );
    assert_eq!(unrec_rm["code"], "WORKSPACE_STATE_UNREADABLE");
    let _ = expect_ok(
        &resolver,
        &d01_root,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("unr-reset-2"),
        None,
    );
    let conn = Connection::open(d01_root.join(".podway/runtime/state.sqlite3")).unwrap();
    conn.execute_batch("DROP TABLE workspace_state;").unwrap();
    drop(conn);
    let corrupt_cur_show = expect_err(
        &resolver,
        &d01_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(corrupt_cur_show["code"], "WORKSPACE_STATE_UNREADABLE");
    let unr_rm = expect_ok(
        &resolver,
        &d01_root,
        DirectCommandV1::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: true,
        },
        Some("unr-rm"),
        None,
    );
    assert_eq!(unr_rm["result"]["podway_directory_removed"], true);
    assert!(unr_rm["result"]["workspace_uuid"].is_null());
    assert!(!d01_root.join(".podway").exists());

    // Pre-existing custom `v4` config is preserved verbatim on `init`!
    let (_custom_dir, custom_root) = canonical_tempdir();
    fs::create_dir_all(custom_root.join(".podway")).unwrap();
    let custom_cfg = "\
schema: podway.workspace/v4
workspace_kind: directory
procedure_paths:
  - .podway/procedures
  - custom/procedures
ui:
  show_stage_in_prompt: true
integrations:
  dolgorae:
    enabled: true
";
    fs::write(custom_root.join(".podway/config.yaml"), custom_cfg).unwrap();
    let _ = init_directory(&resolver, &custom_root, "init-preserve-custom-v4");
    assert_eq!(
        fs::read_to_string(custom_root.join(".podway/config.yaml")).unwrap(),
        custom_cfg,
        "init must preserve pre-existing valid custom v4 directory config verbatim"
    );

    // 7. M7 + L10: TOCTOU ancestor `.git` injection on `reset --all`, `workspace remove`
    // (including `ResidualClassified`), and `init --repair`!
    // 7a. `reset --all` TOCTOU at `IntentPublished`.
    let (_t_reset_dir, t_reset_parent) = canonical_tempdir();
    let t_reset_child = t_reset_parent.join("sub");
    fs::create_dir_all(&t_reset_child).unwrap();
    let (t_reset_id, _) = init_directory(&resolver, &t_reset_child, "init-toctou-reset");
    let injected_reset = Arc::new(AtomicBool::new(false));
    let injected_reset_flag = injected_reset.clone();
    let parent_reset = t_reset_parent.clone();
    let reset_toctou = reset_all_with_boundary_observer_v1(
        &resolver,
        DirectMaintenanceRequestV1 {
            selector: selector_for(&t_reset_child),
            expected_workspace_id: Some(t_reset_id),
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            key: IdempotencyKeyV1::new("toctou-reset-key").unwrap(),
            confirmed: true,
            force: false,
            explicit_target: true,
            deadline: Instant::now() + Duration::from_secs(10),
        },
        &FixedClock(1_765_195_200_000),
        &NativeDirectIdSourceV1,
        move |boundary| {
            if boundary == DirectMaintenanceBoundaryV1::IntentPublished
                && !injected_reset_flag.swap(true, Ordering::SeqCst)
            {
                git_init(&parent_reset);
            }
        },
    );
    assert!(injected_reset.load(Ordering::SeqCst));
    assert!(
        matches!(
            reset_toctou,
            Err(
                podway_engine::direct_maintenance::DirectMaintenanceErrorV1::Workspace(
                    DirectWorkspaceErrorV1::Resolution(
                        podway_engine::workspace::DirectWorkspaceResolutionErrorV1::Resolution(
                            WorkspaceResolutionErrorV1::AncestorGitDirectoryConflict
                        )
                    )
                )
            )
        ),
        "reset TOCTOU must abort with AncestorGitDirectoryConflict: {reset_toctou:?}"
    );
    assert!(
        !t_reset_child
            .join(".podway/runtime/reset-all.marker")
            .exists(),
        "L-9: aborted reset TOCTOU must not publish reset-all.marker"
    );
    assert!(
        t_reset_child.join(".podway/runtime/state.sqlite3").exists(),
        "L-9: aborted reset TOCTOU must leave original Store intact"
    );

    // 7b. `workspace remove` TOCTOU during store-less empty residual removal (`ResidualClassified`, L10!).
    let (_t_res_dir, t_res_parent) = canonical_tempdir();
    let t_res_child = t_res_parent.join("sub");
    fs::create_dir_all(t_res_child.join(".podway/procedures")).unwrap();
    let injected_res = Arc::new(AtomicBool::new(false));
    let injected_res_flag = injected_res.clone();
    let parent_res = t_res_parent.clone();
    let res_toctou = remove_workspace_with_boundary_observer_v1(
        &resolver,
        DirectMaintenanceRequestV1 {
            selector: selector_for(&t_res_child),
            expected_workspace_id: None,
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            key: IdempotencyKeyV1::new("toctou-residual-rm").unwrap(),
            confirmed: true,
            force: false,
            explicit_target: true,
            deadline: Instant::now() + Duration::from_secs(10),
        },
        &FixedClock(1_765_195_200_000),
        move |boundary| {
            if boundary == DirectMaintenanceBoundaryV1::ResidualClassified
                && !injected_res_flag.swap(true, Ordering::SeqCst)
            {
                git_init(&parent_res);
            }
        },
    );
    assert!(injected_res.load(Ordering::SeqCst));
    assert!(
        matches!(
            res_toctou,
            Err(
                podway_engine::direct_maintenance::DirectMaintenanceErrorV1::Workspace(
                    DirectWorkspaceErrorV1::Resolution(
                        podway_engine::workspace::DirectWorkspaceResolutionErrorV1::Resolution(
                            WorkspaceResolutionErrorV1::AncestorGitDirectoryConflict
                        )
                    )
                )
            )
        ),
        "L10: residual removal TOCTOU must return AncestorGitDirectoryConflict (WORKSPACE_ID_CONFLICT), not UnsafePath: {res_toctou:?}"
    );
    assert!(
        t_res_child.join(".podway/procedures").exists(),
        "aborted residual removal must leave .podway intact"
    );

    // 7c. `init --repair` TOCTOU right before Store write commits (`BeforeBegin`).
    let (_t_rep_dir, t_rep_parent) = canonical_tempdir();
    let t_rep_child = t_rep_parent.join("sub");
    fs::create_dir_all(&t_rep_child).unwrap();
    let _ = init_directory(&resolver, &t_rep_child, "init-toctou-repair");
    fs::remove_file(t_rep_child.join(".podway/config.yaml")).unwrap();
    let injected_rep = Arc::new(AtomicBool::new(false));
    let injected_rep_flag = injected_rep.clone();
    let parent_rep = t_rep_parent.clone();
    let rep_resolver =
        DirectWorkspaceResolverV1::new(NativeGitResolverV1::new(), manifest_digest())
            .with_store_boundary_observer_v1(move |boundary| {
                if boundary == DirectTransactionBoundaryV1::BeforeBegin
                    && !injected_rep_flag.swap(true, Ordering::SeqCst)
                {
                    git_init(&parent_rep);
                }
            });
    let rep_toctou = expect_err(
        &rep_resolver,
        &t_rep_child,
        DirectCommandV1::WorkspaceInit {
            repair: true,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("toctou-repair-key"),
        None,
    );
    assert!(injected_rep.load(Ordering::SeqCst));
    assert_eq!(rep_toctou["code"], "WORKSPACE_ID_CONFLICT");
    assert!(
        !t_rep_child.join(".podway/config.yaml").exists(),
        "L-9: aborted init --repair TOCTOU must not write config.yaml"
    );

    // 7d. `session start` & `session archive` TOCTOU right before Store transaction begins!
    let (_t_sess_dir, t_sess_parent) = canonical_tempdir();
    let t_sess_child = t_sess_parent.join("sub");
    fs::create_dir_all(&t_sess_child).unwrap();
    let (t_sess_ws, _) = init_directory(&resolver, &t_sess_child, "init-toctou-sess");
    fs::write(
        t_sess_child.join(".podway/procedures/minimal.yaml"),
        MINIMAL_V3_PROCEDURE_WITH_ARTIFACT,
    )
    .unwrap();
    let dry_proc = expect_ok(
        &resolver,
        &t_sess_child,
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Procedure {
                        procedure: ".podway/procedures/minimal.yaml".to_owned(),
                    },
                    expected_procedure_digest: None,
                    task_title: "TOCTOU start check".to_owned(),
                    dry_run: true,
                },
                preconditions: Default::default(),
            }),
            context_refs: ContextRefListV1::default(),
        },
        None,
        Some(t_sess_ws.clone()),
    );
    let proc_digest = Sha256Digest::new(
        dry_proc["result"]["procedure_digest"]
            .as_str()
            .or_else(|| dry_proc["result"]["procedure"]["digest"].as_str())
            .unwrap()
            .to_owned(),
    )
    .unwrap();
    let injected_start = Arc::new(AtomicBool::new(false));
    let injected_start_flag = injected_start.clone();
    let parent_start = t_sess_parent.clone();
    let start_toctou_resolver =
        DirectWorkspaceResolverV1::new(NativeGitResolverV1::new(), manifest_digest())
            .with_store_boundary_observer_v1(move |boundary| {
                if boundary == DirectTransactionBoundaryV1::BeforeBegin
                    && !injected_start_flag.swap(true, Ordering::SeqCst)
                {
                    git_init(&parent_start);
                }
            });
    let start_toctou = expect_err(
        &start_toctou_resolver,
        &t_sess_child,
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Procedure {
                        procedure: ".podway/procedures/minimal.yaml".to_owned(),
                    },
                    expected_procedure_digest: Some(proc_digest.clone()),
                    task_title: "TOCTOU start check".to_owned(),
                    dry_run: false,
                },
                preconditions: Default::default(),
            }),
            context_refs: ContextRefListV1::default(),
        },
        Some("toctou-start-key"),
        Some(t_sess_ws),
    );
    assert!(injected_start.load(Ordering::SeqCst));
    assert_eq!(start_toctou["code"], "WORKSPACE_ID_CONFLICT");
    // L-9: Verify aborted `start` TOCTOU created no session after removing injected `.git`.
    fs::remove_dir_all(t_sess_parent.join(".git")).unwrap();
    let status_after_start_toctou = expect_err(
        &resolver,
        &t_sess_child,
        DirectCommandV1::Read {
            command: DirectReadCommandV1::Status {
                tier: podway_engine::v2_read_service::GraphStatusTierV2::Standard,
                history_before: None,
            },
            expected_session_id: None,
        },
        None,
        None,
    );
    assert_eq!(status_after_start_toctou["code"], "SESSION_NOT_FOUND");

    // 7e. `session archive` TOCTOU right before Store transaction begins!
    let (_t_arch_dir, t_arch_parent) = canonical_tempdir();
    let t_arch_child = t_arch_parent.join("sub");
    fs::create_dir_all(&t_arch_child).unwrap();
    let (t_arch_ws, _) = init_directory(&resolver, &t_arch_child, "init-toctou-arch");
    fs::write(
        t_arch_child.join(".podway/procedures/minimal.yaml"),
        MINIMAL_V3_PROCEDURE_WITH_ARTIFACT,
    )
    .unwrap();
    let started_arch = expect_ok(
        &resolver,
        &t_arch_child,
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Procedure {
                        procedure: ".podway/procedures/minimal.yaml".to_owned(),
                    },
                    expected_procedure_digest: Some(proc_digest),
                    task_title: "TOCTOU archive check".to_owned(),
                    dry_run: false,
                },
                preconditions: Default::default(),
            }),
            context_refs: ContextRefListV1::default(),
        },
        Some("start-for-arch-toctou"),
        Some(t_arch_ws.clone()),
    );
    let arch_sid = SessionId::new(started_arch["session"]["id"].as_str().unwrap()).unwrap();
    let arch_facts = execute_direct_preflight_facts_v1(
        &resolver,
        DirectPreflightFactsRequestV1 {
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            selector: selector_for(&t_arch_child),
            expected_workspace_id: Some(t_arch_ws.clone()),
            expected_session_id: Some(arch_sid.clone()),
            deadline: Instant::now() + Duration::from_secs(10),
            observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
            timeout_ms: 10_000,
            generation: ContractGenerationV1::Generation2,
        },
        &FixedClock(1_765_195_200_000),
    )
    .unwrap();
    let DirectPreflightFactsResponseV1::Facts(arch_facts) = arch_facts else {
        panic!("expected preflight facts for archive TOCTOU fixture");
    };
    let arch_cursor = *arch_facts.successor_cursor.unwrap();
    let _begun = expect_ok(
        &resolver,
        &t_arch_child,
        DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
            cursor: arch_cursor,
            operation: SuccessorCursorMutation::Begin(None),
            actor: None,
        }),
        Some("begin-for-arch-toctou"),
        Some(t_arch_ws.clone()),
    );
    let arch_facts = execute_direct_preflight_facts_v1(
        &resolver,
        DirectPreflightFactsRequestV1 {
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            selector: selector_for(&t_arch_child),
            expected_workspace_id: Some(t_arch_ws.clone()),
            expected_session_id: Some(arch_sid.clone()),
            deadline: Instant::now() + Duration::from_secs(10),
            observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
            timeout_ms: 10_000,
            generation: ContractGenerationV1::Generation2,
        },
        &FixedClock(1_765_195_200_000),
    )
    .unwrap();
    let DirectPreflightFactsResponseV1::Facts(arch_facts) = arch_facts else {
        panic!("expected preflight facts after begin for archive TOCTOU fixture");
    };
    let arch_cursor = *arch_facts.successor_cursor.unwrap();
    let _cancelled = expect_ok(
        &resolver,
        &t_arch_child,
        DirectCommandV1::SuccessorMutation(DirectSuccessorMutationV1::Cursor {
            cursor: arch_cursor,
            operation: SuccessorCursorMutation::Cancel(
                ReasonV2::new("cancel before archive toctou").unwrap(),
            ),
            actor: None,
        }),
        Some("cancel-for-arch-toctou"),
        Some(t_arch_ws.clone()),
    );
    let fetch_arch_rev = || -> Revision {
        let facts = execute_direct_preflight_facts_v1(
            &resolver,
            DirectPreflightFactsRequestV1 {
                request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
                selector: selector_for(&t_arch_child),
                expected_workspace_id: Some(t_arch_ws.clone()),
                expected_session_id: Some(arch_sid.clone()),
                deadline: Instant::now() + Duration::from_secs(10),
                observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
                timeout_ms: 10_000,
                generation: ContractGenerationV1::Generation2,
            },
            &FixedClock(1_765_195_200_000),
        )
        .unwrap();
        let DirectPreflightFactsResponseV1::Facts(facts) = facts else {
            panic!("expected preflight facts for archive revision");
        };
        facts.session_revision
    };
    let arch_rev = fetch_arch_rev();
    let _disposed = expect_ok(
        &resolver,
        &t_arch_child,
        DirectCommandV1::Procedure(ProcedureV2MutationCommandV1::SessionTerminalDisposition(
            SessionTerminalDispositionV1 {
                disposition: TerminalDispositionInputV1::NotRequired {
                    reason: "abandon before archive toctou".to_owned(),
                },
                actor: None,
                preconditions: SessionIdentityPreconditionsWireV1 {
                    expected_session_id: arch_sid.clone(),
                    expected_session_revision: arch_rev,
                },
            },
        )),
        Some("dispose-for-arch-toctou"),
        Some(t_arch_ws.clone()),
    );
    let arch_rev = fetch_arch_rev();
    let injected_arch = Arc::new(AtomicBool::new(false));
    let injected_arch_flag = injected_arch.clone();
    let parent_arch = t_arch_parent.clone();
    let arch_toctou_resolver =
        DirectWorkspaceResolverV1::new(NativeGitResolverV1::new(), manifest_digest())
            .with_store_boundary_observer_v1(move |boundary| {
                if boundary == DirectTransactionBoundaryV1::BeforeBegin
                    && !injected_arch_flag.swap(true, Ordering::SeqCst)
                {
                    git_init(&parent_arch);
                }
            });
    let arch_toctou = expect_err(
        &arch_toctou_resolver,
        &t_arch_child,
        DirectCommandV1::Session(
            podway_engine::direct_sessions::DirectSessionCommandV1::Archive(SessionArchiveV1 {
                preconditions: SessionIdentityPreconditionsWireV1 {
                    expected_session_id: arch_sid.clone(),
                    expected_session_revision: arch_rev,
                },
            }),
        ),
        Some("toctou-arch-key"),
        Some(t_arch_ws.clone()),
    );
    assert!(injected_arch.load(Ordering::SeqCst));
    assert_eq!(arch_toctou["code"], "WORKSPACE_ID_CONFLICT");
    // L-9: Verify archive TOCTOU left the Store unchanged (remove injected `.git` and confirm
    // the session is still unarchived at the exact same revision).
    fs::remove_dir_all(t_arch_parent.join(".git")).unwrap();
    assert_eq!(fetch_arch_rev(), arch_rev);

    // 8. R2-M1 exact literal guidance checks across all 4 misrouted error cases!
    // 8a. Empty `.git/` (missing HEAD/objects/refs) -> exact D-01 damaged/unreadable `.git` guidance (NEVER invalid `.podway`!).
    let (_empty_git_tmp, empty_git_root) = canonical_tempdir();
    fs::create_dir_all(empty_git_root.join(".git")).unwrap();
    let empty_git_err = expect_err(
        &resolver,
        &empty_git_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(empty_git_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(empty_git_err["details"]["guidance"], D01_INVALID_GIT);

    // 8b. Non-directory selector target (regular file on BOTH ordinary command and directory init)
    // -> exact D-01 non-directory target guidance (NEVER invalid `.podway` or `.git`!).
    const D01_TARGET_NOT_DIR: &str = "Target directory does not exist or is not a directory. Create a real directory outside any Git repository first, then run podway init --workspace-kind directory --workspace <PATH>.";
    let (_file_tmp, file_parent) = canonical_tempdir();
    let regular_target = file_parent.join("README.md");
    fs::write(&regular_target, b"# hello\n").unwrap();
    let file_show_err = expect_err(
        &resolver,
        &regular_target,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(file_show_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(file_show_err["details"]["guidance"], D01_TARGET_NOT_DIR);
    let file_dir_init_err = expect_err(
        &resolver,
        &regular_target,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("r2-m1-file-dir-init"),
        None,
    );
    assert_eq!(file_dir_init_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(file_dir_init_err["details"]["guidance"], D01_TARGET_NOT_DIR);

    // 8c. Missing target path (`--worktree /typo`) -> target-path guidance (NEVER `.git` guidance!).
    let missing_target = file_parent.join("does-not-exist-typo");
    let missing_show_err = expect_err(
        &resolver,
        &missing_target,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(missing_show_err["code"], "WORKSPACE_STATE_UNREADABLE");
    assert_eq!(
        missing_show_err["details"]["recovery"]["reason"],
        "Target directory path does not exist or could not be accessed. Verify the target path and permissions before retrying."
    );
    assert!(
        !missing_show_err["message"]
            .as_str()
            .unwrap()
            .contains(".git"),
        "missing target path must not blame .git: {missing_show_err}"
    );

    // 8d. Symlinked `.git/HEAD` -> exact D-01 damaged/unreadable `.git` guidance (NEVER standalone directory symlink guidance!).
    let (_sym_head_tmp, sym_head_root) = canonical_tempdir();
    git_init(&sym_head_root);
    let head_target = sym_head_root.join(".git/HEAD.real");
    fs::rename(sym_head_root.join(".git/HEAD"), &head_target).unwrap();
    std::os::unix::fs::symlink(&head_target, sym_head_root.join(".git/HEAD")).unwrap();
    let sym_head_err = expect_err(
        &resolver,
        &sym_head_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(sym_head_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(sym_head_err["details"]["guidance"], D01_INVALID_GIT);

    // 9. L-5: Intermediate `P/.podway` with Newer (gen 19) or Unrecognized Store and absent config
    // MUST fail closed instead of redirecting commands (including unfenced reset) to ancestor `G`!
    let (_l5_dir, l5_parent) = canonical_tempdir();
    git_init(&l5_parent);
    let _ = expect_ok(
        &resolver,
        &l5_parent,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::GitWorktree,
        },
        Some("l5-init-g"),
        None,
    );
    let l5_child = l5_parent.join("sub");
    fs::create_dir_all(l5_child.join(".podway/runtime")).unwrap();
    fs::write(
        l5_child.join(".podway/runtime/state.sqlite3"),
        b"unrecognized-intermediate-store",
    )
    .unwrap();
    let l5_unrec = expect_err(
        &resolver,
        &l5_child,
        DirectCommandV1::WorkspaceResetAll { confirmed: true },
        Some("l5-reset-unrec"),
        None,
    );
    assert_eq!(l5_unrec["code"], "WORKSPACE_STATE_UNREADABLE");
    assert!(
        l5_unrec["details"]["recovery"]["reason"]
            .as_str()
            .unwrap()
            .contains("intermediate subdirectory .podway"),
        "L-5/L-7: unreadable intermediate .podway must identify intermediate .podway without advising reset of G: {l5_unrec}"
    );
    // Newer generation 19 Store at intermediate `P/.podway` -> WORKSPACE_SCHEMA_UNSUPPORTED (never G!).
    let _ = fs::remove_file(l5_child.join(".podway/runtime/state.sqlite3"));
    let conn = Connection::open(l5_child.join(".podway/runtime/state.sqlite3")).unwrap();
    conn.execute_batch("PRAGMA user_version = 19;").unwrap();
    drop(conn);
    let l5_newer = expect_err(
        &resolver,
        &l5_child,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(l5_newer["code"], "WORKSPACE_SCHEMA_UNSUPPORTED");

    // 10. L-6: Planted valid `v1` Git config + `directory` Store 18 + absent lockfiles under `.git`
    // MUST immediately fail closed with `WORKSPACE_ID_CONFLICT` without waiting for deadline!
    let (_l6_dir, l6_root) = canonical_tempdir();
    let _ = init_directory(&resolver, &l6_root, "init-l6-dir");
    fs::write(
        l6_root.join(".podway/config.yaml"),
        "schema: podway.workspace/v1\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\n",
    )
    .unwrap();
    let _ = fs::remove_file(l6_root.join(".podway/runtime/maintenance.lock"));
    let _ = fs::remove_file(l6_root.join(".podway/runtime/maintenance-intent.lock"));
    let _ = fs::remove_file(l6_root.join(".podway/runtime/state.sqlite3-shm"));
    git_init(&l6_root);
    let l6_started = Instant::now();
    let l6_err = expect_err(
        &resolver,
        &l6_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(l6_err["code"], "WORKSPACE_ID_CONFLICT");
    assert!(
        l6_started.elapsed() < Duration::from_secs(3),
        "L-6: planted Git config + directory Store + absent lockfiles must refuse immediately, took {:?}",
        l6_started.elapsed()
    );
    assert!(!l6_root.join(".podway/runtime/maintenance.lock").exists());
    assert!(!l6_root.join(".podway/runtime/state.sqlite3-shm").exists());

    // 11. L-7: Standalone directory `integration show` with abnormal `.podway/runtime` (mode 000
    // and regular file) MUST still succeed using isolated HOME!
    let (_l7_home_dir, l7_home) = canonical_tempdir();
    let (_l7_dir, l7_root) = canonical_tempdir();
    fs::create_dir_all(l7_root.join(".podway/runtime")).unwrap();
    fs::write(
        l7_root.join(".podway/config.yaml"),
        "\
schema: podway.workspace/v4
workspace_kind: directory
procedure_paths:
  - .podway/procedures
ui:
  show_stage_in_prompt: false
integrations:
  dolgorae:
    enabled: true
",
    )
    .unwrap();
    fs::set_permissions(
        l7_root.join(".podway/runtime"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let l7_perm = execute_direct_with_home_v1(
        &resolver,
        DirectRequestV1 {
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            selector: selector_for(&l7_root),
            expected_workspace_id: None,
            command: DirectCommandV1::IntegrationShow,
            idempotency_key: None,
            deadline: Instant::now() + Duration::from_secs(5),
            observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
            timeout_ms: 5_000,
            generation: ContractGenerationV1::Generation2,
            return_observation: false,
        },
        &FixedClock(1_765_195_200_000),
        &NativeDirectIdSourceV1,
        Some(l7_home.as_os_str().to_os_string()),
    )
    .unwrap();
    fs::set_permissions(
        l7_root.join(".podway/runtime"),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    let DirectResponseV1::Success(l7_perm_out) = l7_perm else {
        panic!("L-7: directory integration show must ignore mode 000 .podway/runtime: {l7_perm:?}");
    };
    assert_eq!(l7_perm_out.as_value()["result"]["enabled"], true);
    fs::remove_dir_all(l7_root.join(".podway/runtime")).unwrap();
    fs::write(l7_root.join(".podway/runtime"), b"not-a-dir").unwrap();
    let l7_file = execute_direct_with_home_v1(
        &resolver,
        DirectRequestV1 {
            request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
            selector: selector_for(&l7_root),
            expected_workspace_id: None,
            command: DirectCommandV1::IntegrationShow,
            idempotency_key: None,
            deadline: Instant::now() + Duration::from_secs(5),
            observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
            timeout_ms: 5_000,
            generation: ContractGenerationV1::Generation2,
            return_observation: false,
        },
        &FixedClock(1_765_195_200_000),
        &NativeDirectIdSourceV1,
        Some(l7_home.as_os_str().to_os_string()),
    )
    .unwrap();
    let DirectResponseV1::Success(l7_file_out) = l7_file else {
        panic!(
            "L-7: directory integration show must ignore regular-file .podway/runtime: {l7_file:?}"
        );
    };
    assert_eq!(l7_file_out.as_value()["result"]["enabled"], true);

    // 12. Ordinal-3 remediation regressions (`R3-M1`, `R3-L1`+Note 2, `R3-L3`, `R3-L5`, `R3-L7`+Note 1).
    const PODWAY_LAYOUT_NON_DIR_GUIDANCE: &str = "A .podway layout entry (at the workspace root or an intermediate subdirectory) has an unsupported non-directory type. Inspect and fix or remove the invalid .podway entry before retrying.";

    // 12a. `R3-M1`: Root `.podway` and `.podway/runtime` regular files on BOTH Git worktrees and
    // standalone directories must emit `.podway` layout guidance, NEVER `D01_INVALID_GIT`.
    let (_m1_git_podway_tmp, m1_git_podway_root) = canonical_tempdir();
    git_init(&m1_git_podway_root);
    fs::write(m1_git_podway_root.join(".podway"), b"not-a-dir").unwrap();
    let m1_git_podway_err = expect_err(
        &resolver,
        &m1_git_podway_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(m1_git_podway_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(
        m1_git_podway_err["details"]["guidance"],
        PODWAY_LAYOUT_NON_DIR_GUIDANCE
    );
    assert_ne!(m1_git_podway_err["details"]["guidance"], D01_INVALID_GIT);

    let (_m1_git_rt_tmp, m1_git_rt_root) = canonical_tempdir();
    git_init(&m1_git_rt_root);
    fs::create_dir_all(m1_git_rt_root.join(".podway")).unwrap();
    fs::write(m1_git_rt_root.join(".podway/runtime"), b"not-a-dir").unwrap();
    let m1_git_rt_err = expect_err(
        &resolver,
        &m1_git_rt_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(m1_git_rt_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(
        m1_git_rt_err["details"]["guidance"],
        PODWAY_LAYOUT_NON_DIR_GUIDANCE
    );
    assert_ne!(m1_git_rt_err["details"]["guidance"], D01_INVALID_GIT);

    let (_m1_dir_podway_tmp, m1_dir_podway_root) = canonical_tempdir();
    fs::write(m1_dir_podway_root.join(".podway"), b"not-a-dir").unwrap();
    let m1_dir_podway_err = expect_err(
        &resolver,
        &m1_dir_podway_root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::Directory,
        },
        Some("r3-m1-dir-podway-file"),
        None,
    );
    assert_eq!(m1_dir_podway_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(
        m1_dir_podway_err["details"]["guidance"],
        PODWAY_LAYOUT_NON_DIR_GUIDANCE
    );
    assert_ne!(m1_dir_podway_err["details"]["guidance"], D01_INVALID_GIT);

    let (_m1_dir_rt_tmp, m1_dir_rt_root) = canonical_tempdir();
    fs::create_dir_all(m1_dir_rt_root.join(".podway")).unwrap();
    fs::write(
        m1_dir_rt_root.join(".podway/config.yaml"),
        "schema: podway.workspace/v4\nworkspace_kind: directory\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\n",
    )
    .unwrap();
    fs::write(m1_dir_rt_root.join(".podway/runtime"), b"not-a-dir").unwrap();
    let m1_dir_rt_err = expect_err(
        &resolver,
        &m1_dir_rt_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(m1_dir_rt_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(
        m1_dir_rt_err["details"]["guidance"],
        PODWAY_LAYOUT_NON_DIR_GUIDANCE
    );
    assert_ne!(m1_dir_rt_err["details"]["guidance"], D01_INVALID_GIT);

    // 12b. `R3-L1` + Note 2: Intermediate `P/.podway` inside Git worktree `G` with a legacy
    // generation-17 Store (predating `directory` workspaces) or with valid `v1` Git config +
    // stale maintenance marker must resolve ancestor `G` cleanly instead of blocking `G`.
    let (_r3l1_tmp, r3l1_git_root) = canonical_tempdir();
    git_init(&r3l1_git_root);
    let _ = expect_ok(
        &resolver,
        &r3l1_git_root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::GitWorktree,
        },
        Some("r3-l1-init-g"),
        None,
    );
    let r3l1_sub = r3l1_git_root.join("sub");
    fs::create_dir_all(r3l1_sub.join(".podway/runtime")).unwrap();
    let leg_conn = Connection::open(r3l1_sub.join(".podway/runtime/state.sqlite3")).unwrap();
    leg_conn.execute_batch("PRAGMA user_version = 17;").unwrap();
    drop(leg_conn);
    let r3l1_legacy_show = expect_ok(
        &resolver,
        &r3l1_sub,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(r3l1_legacy_show["result"]["workspace_kind"], "git_worktree");

    let r3l1_sub_git_maint = r3l1_git_root.join("sub-git-maint");
    fs::create_dir_all(r3l1_sub_git_maint.join(".podway/runtime")).unwrap();
    let maint_conn =
        Connection::open(r3l1_sub_git_maint.join(".podway/runtime/state.sqlite3")).unwrap();
    maint_conn
        .execute_batch("PRAGMA user_version = 18;")
        .unwrap();
    drop(maint_conn);
    fs::write(
        r3l1_sub_git_maint.join(".podway/config.yaml"),
        "schema: podway.workspace/v1\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\n",
    )
    .unwrap();
    fs::write(
        r3l1_sub_git_maint.join(".podway/runtime/reset-all.marker"),
        b"{\"schema\":\"podway.workspace-reset-marker/v2\",\"root_identity\":{\"workspace_kind\":\"git_worktree\"}}\n",
    )
    .unwrap();
    let r3l1_maint_show = expect_ok(
        &resolver,
        &r3l1_sub_git_maint,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(r3l1_maint_show["result"]["workspace_kind"], "git_worktree");
    // Removing the valid Git config from intermediate `P/.podway` must flip the exact same
    // `DirectStoreKindInspectionV1::Maintenance` observation to `WORKSPACE_MAINTENANCE`!
    fs::remove_file(r3l1_sub_git_maint.join(".podway/config.yaml")).unwrap();
    let r3l1_maint_no_cfg = expect_err(
        &resolver,
        &r3l1_sub_git_maint,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(r3l1_maint_no_cfg["code"], "WORKSPACE_MAINTENANCE");

    // 12c. `R3-L3`: Non-Git root with `v4(directory)` config + `git_worktree` Store 18 emits
    // actionable `WORKSPACE_ID_CONFLICT` guidance.
    let (_r3l3_tmp, r3l3_root) = canonical_tempdir();
    git_init(&r3l3_root);
    let _ = expect_ok(
        &resolver,
        &r3l3_root,
        DirectCommandV1::WorkspaceInit {
            repair: false,
            workspace_kind: WorkspaceKindV1::GitWorktree,
        },
        Some("r3-l3-init-git"),
        None,
    );
    fs::remove_dir_all(r3l3_root.join(".git")).unwrap();
    fs::write(
        r3l3_root.join(".podway/config.yaml"),
        "schema: podway.workspace/v4\nworkspace_kind: directory\nprocedure_paths:\n  - .podway/procedures\nui:\n  show_stage_in_prompt: false\n",
    )
    .unwrap();
    let r3l3_err = expect_err(
        &resolver,
        &r3l3_root,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(r3l3_err["code"], "WORKSPACE_ID_CONFLICT");
    assert_eq!(
        r3l3_err["details"]["guidance"],
        "This directory's .podway/runtime/ holds a git_worktree Store that conflicts with standalone directory mode. Restore the missing .git metadata, or restore a git_worktree .podway/config.yaml to allow interactive unfenced workspace remove, or remove .podway/ manually."
    );

    // 12d. `R3-L5` + `R4-L1`: Realistic submodule (`.git/modules/sub`, NO `commondir`, with
    // regular `HEAD`, `objects/`, `refs/`) and `--separate-git-dir` checkout (external admin dir
    // with regular `HEAD`, `objects/`, `refs/`, NO `commondir`) emit non-destructive
    // unsupported-administration guidance instead of `D01_INVALID_GIT`. A broken linked worktree
    // missing `commondir` (without `objects/` + `refs/`) retains `D01_INVALID_GIT`.
    const UNSUPPORTED_ADMIN_GUIDANCE: &str = "Submodules and separate-git-dir checkouts are unsupported; use a standard Git worktree or linked worktree.";
    let (_r3l5_tmp, r3l5_base) = canonical_tempdir();
    let r3l5_repo = r3l5_base.join("backing-repo");
    fs::create_dir_all(&r3l5_repo).unwrap();
    git_init(&r3l5_repo);

    // 12d(a): Realistic `.git/modules/sub` submodule layout (no `commondir`).
    let r3l5_mod_admin = r3l5_repo.join(".git/modules/sub");
    fs::create_dir_all(r3l5_mod_admin.join("objects")).unwrap();
    fs::create_dir_all(r3l5_mod_admin.join("refs")).unwrap();
    fs::write(r3l5_mod_admin.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let r3l5_submod = r3l5_base.join("submodule-checkout");
    fs::create_dir_all(&r3l5_submod).unwrap();
    fs::write(
        r3l5_submod.join(".git"),
        format!("gitdir: {}\n", r3l5_mod_admin.display()),
    )
    .unwrap();
    let r3l5_submod_err = expect_err(
        &resolver,
        &r3l5_submod,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(r3l5_submod_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(
        r3l5_submod_err["details"]["guidance"],
        UNSUPPORTED_ADMIN_GUIDANCE
    );
    assert_ne!(r3l5_submod_err["details"]["guidance"], D01_INVALID_GIT);

    // 12d(b): Realistic `--separate-git-dir` checkout (external standalone gitdir, no `commondir`).
    let r3l5_ext_gitdir = r3l5_base.join("external-git-dir");
    fs::create_dir_all(r3l5_ext_gitdir.join("objects")).unwrap();
    fs::create_dir_all(r3l5_ext_gitdir.join("refs")).unwrap();
    fs::write(r3l5_ext_gitdir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let r3l5_sep = r3l5_base.join("separate-gitdir-checkout");
    fs::create_dir_all(&r3l5_sep).unwrap();
    fs::write(
        r3l5_sep.join(".git"),
        format!("gitdir: {}\n", r3l5_ext_gitdir.display()),
    )
    .unwrap();
    let r3l5_sep_err = expect_err(
        &resolver,
        &r3l5_sep,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(r3l5_sep_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(
        r3l5_sep_err["details"]["guidance"],
        UNSUPPORTED_ADMIN_GUIDANCE
    );
    assert_ne!(r3l5_sep_err["details"]["guidance"], D01_INVALID_GIT);

    // 12d(c): Broken linked worktree missing `commondir` (without `objects/` and `refs/`) still
    // reports `D01_INVALID_GIT` (`MalformedCommonDirectory`).
    let r3l5_broken_admin = r3l5_repo.join(".git/worktrees/broken");
    fs::create_dir_all(&r3l5_broken_admin).unwrap();
    fs::write(r3l5_broken_admin.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let r3l5_broken_wt = r3l5_base.join("broken-linked-wt");
    fs::create_dir_all(&r3l5_broken_wt).unwrap();
    fs::write(
        r3l5_broken_wt.join(".git"),
        format!("gitdir: {}\n", r3l5_broken_admin.display()),
    )
    .unwrap();
    let r3l5_broken_err = expect_err(
        &resolver,
        &r3l5_broken_wt,
        DirectCommandV1::WorkspaceShow,
        None,
        None,
    );
    assert_eq!(r3l5_broken_err["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(r3l5_broken_err["details"]["guidance"], D01_INVALID_GIT);

    // 12e. `R3-L7` + Note 1: `MarkerChanged`/`MarkerMissing` directory rendering emits
    // `podway.workspace-maintenance-details/v2`, and `.git/.../.podway` symlink/permission errors
    // prioritize `.podway` guidance over `.git` guidance.
    let render_ctx = podway_engine::direct_error::DirectErrorContextV1 {
        request_id: RequestIdV1::new(uuid::Uuid::new_v4().to_string()).unwrap(),
        command: podway_protocol::CommandNameV1::new("workspace.remove").unwrap(),
        observed_at: Rfc3339MillisV1::new("2026-12-08T12:00:00.000Z").unwrap(),
        idempotency_key: Some(IdempotencyKeyV1::new("r3-l7-marker-key").unwrap()),
        timeout_ms: 5_000,
        generation: ContractGenerationV1::Generation2,
        successor_store: true,
        directory_target: true,
        maintenance: Some(
            podway_engine::direct_error::DirectMaintenanceRecoveryV1::Removal {
                boundary: "removal_marker",
                key: IdempotencyKeyV1::new("r3-l7-marker-key").unwrap(),
                workspace: None,
                force: false,
                workspace_kind: WorkspaceKindV1::Directory,
            },
        ),
    };
    let mut render_ctx_no_maint = render_ctx.clone();
    render_ctx_no_maint.maintenance = None;
    for marker_err in [
        podway_engine::workspace::WorkspaceRemovalFilesystemErrorV1::MarkerChanged,
        podway_engine::workspace::WorkspaceRemovalFilesystemErrorV1::MarkerMissing,
    ] {
        let exec_err = podway_engine::direct_execution::DirectExecutionErrorV1::Maintenance(
            podway_engine::direct_maintenance::DirectMaintenanceErrorV1::Filesystem(marker_err),
        );
        for ctx in [&render_ctx, &render_ctx_no_maint] {
            let env = podway_engine::direct_error::render_direct_error_v1(&exec_err, ctx).expect(
                "MarkerChanged/MarkerMissing directory error must render valid ErrorEnvelopeV2",
            );
            let val = env.as_value();
            assert!(validate_daemon_free_document_v1("podway.error/v2", val));
            assert_eq!(val["code"], "WORKSPACE_MAINTENANCE");
            assert_eq!(
                val["details"]["schema"],
                "podway.workspace-maintenance-details/v2"
            );
        }
    }

    let nested_podway_path = LosslessPathV1::from_raw_bytes(
        b"/tmp/repo/.git/worktree/.podway",
        DiagnosticPathDisplayV1::new("/tmp/repo/.git/worktree/.podway").unwrap(),
    )
    .unwrap();
    let sym_nested = podway_engine::direct_error::render_direct_error_v1(
        &podway_engine::direct_execution::DirectExecutionErrorV1::Layout(
            podway_git::WorkspaceLayoutErrorV1::Revalidation {
                source: podway_git::GitResolveErrorV1::SymlinkEscape {
                    path: nested_podway_path.clone(),
                },
            },
        ),
        &render_ctx,
    )
    .expect("nested .git/.../.podway symlink must render");
    assert_eq!(sym_nested.as_value()["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(
        sym_nested.as_value()["details"]["guidance"],
        "A .podway entry (at the workspace root or an intermediate subdirectory) is a symlink and cannot be traversed. Remove or replace the symlink before retrying."
    );
    assert_ne!(
        sym_nested.as_value()["details"]["guidance"],
        D01_INVALID_GIT
    );

    let perm_nested = podway_engine::direct_error::render_direct_error_v1(
        &podway_engine::direct_execution::DirectExecutionErrorV1::Layout(
            podway_git::WorkspaceLayoutErrorV1::Revalidation {
                source: podway_git::GitResolveErrorV1::PermissionDenied {
                    path: nested_podway_path,
                },
            },
        ),
        &render_ctx,
    )
    .expect("nested .git/.../.podway permission denied must render");
    assert_eq!(perm_nested.as_value()["code"], "WORKSPACE_STATE_UNREADABLE");
    assert_eq!(
        perm_nested.as_value()["details"]["recovery"]["reason"],
        "A .podway entry (at the workspace root or an intermediate subdirectory) could not be read due to permissions. Fix permissions or inspect the unreadable .podway entry before retrying."
    );

    // `R4-N1`: Reverse ordering (`/tmp/dir/.podway/repo/.git`) must classify `.git` as the
    // final offending segment and emit `D01_INVALID_GIT` for both SymlinkEscape and PermissionDenied.
    let nested_git_path = LosslessPathV1::from_raw_bytes(
        b"/tmp/dir/.podway/repo/.git",
        DiagnosticPathDisplayV1::new("/tmp/dir/.podway/repo/.git").unwrap(),
    )
    .unwrap();
    let sym_nested_git = podway_engine::direct_error::render_direct_error_v1(
        &podway_engine::direct_execution::DirectExecutionErrorV1::Layout(
            podway_git::WorkspaceLayoutErrorV1::Revalidation {
                source: podway_git::GitResolveErrorV1::SymlinkEscape {
                    path: nested_git_path.clone(),
                },
            },
        ),
        &render_ctx,
    )
    .expect("nested .podway/.../.git symlink must render");
    assert_eq!(sym_nested_git.as_value()["code"], "WORKSPACE_PATH_UNSAFE");
    assert_eq!(
        sym_nested_git.as_value()["details"]["guidance"],
        D01_INVALID_GIT
    );

    let perm_nested_git = podway_engine::direct_error::render_direct_error_v1(
        &podway_engine::direct_execution::DirectExecutionErrorV1::Layout(
            podway_git::WorkspaceLayoutErrorV1::Revalidation {
                source: podway_git::GitResolveErrorV1::PermissionDenied {
                    path: nested_git_path,
                },
            },
        ),
        &render_ctx,
    )
    .expect("nested .podway/.../.git permission denied must render");
    assert_eq!(
        perm_nested_git.as_value()["code"],
        "WORKSPACE_STATE_UNREADABLE"
    );
    assert_eq!(
        perm_nested_git.as_value()["details"]["recovery"]["reason"],
        D01_INVALID_GIT
    );
}
