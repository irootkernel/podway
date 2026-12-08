//! Engine-owned maintenance markers, exclusion and exact retry in disposable worktrees.
use podway_core::{
    AttemptId, BlockerId, DelegationReceiptIdV1, ProcedureSnapshotId, SessionId, Sha256Digest,
    UnixMillis, WorkspaceId,
};
use podway_engine::{
    direct_execution::{DirectIdSourceV1, NativeDirectIdSourceV1},
    direct_maintenance::{
        DirectMaintenanceBoundaryV1 as Boundary, DirectMaintenanceErrorV1 as Error,
        DirectMaintenanceRequestV1 as Request, remove_workspace_v1,
        remove_workspace_with_boundary_observer_v1, reset_all_v1,
        reset_all_with_boundary_observer_v1,
    },
    direct_workspace::{
        DirectWorkspaceErrorV1, DirectWorkspaceMutationRequestV1, initialize_workspace_v1,
    },
    execution::ExecutionClockV1,
    workspace::DirectWorkspaceResolverV1,
};
use podway_git::{
    DiagnosticPathDisplayV1, LosslessPathV1, NativeGitResolverV1, WORKTREE_SELECTOR_VERSION_V1,
    WorktreeSelectorV1,
};
use podway_protocol::{RequestIdV1, validate_daemon_free_document_v1};
use podway_store::{
    IdempotencyKeyV1,
    direct_store::{DirectStoreErrorV1, DirectTransactionBoundaryV1, SharedMaintenanceLeaseV1},
};
use sha2::{Digest as _, Sha256};
use std::{
    collections::BTreeMap,
    os::unix::ffi::OsStrExt,
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tempfile::TempDir;
const RESPONSE: &str = "00000000-0000-4000-8000-000000000001";
const OTHER: &str = "00000000-0000-4000-8000-000000000002";

#[test]
fn maintenance_recovery_snapshot_replacement_keeps_read_only_refusal() {
    use podway_engine::direct_api::{
        DirectCommandV1, DirectRequestV1, DirectResponseV1, execute_direct_v1,
    };
    use podway_git::{GitResolveErrorV1, GitResolverContractV1, ValidatedWorktreeV1};
    use podway_protocol::Rfc3339MillisV1;
    use std::{fs, path::PathBuf};

    struct ReplaceRecoveryRoot {
        root: PathBuf,
        retired: PathBuf,
        after_discovery: bool,
        calls: AtomicUsize,
    }
    impl ReplaceRecoveryRoot {
        fn replace(&self) {
            fs::rename(&self.root, &self.retired).unwrap();
            fs::create_dir(&self.root).unwrap();
            fs::rename(self.retired.join(".git"), self.root.join(".git")).unwrap();
        }
    }
    impl GitResolverContractV1 for ReplaceRecoveryRoot {
        fn resolve(
            &self,
            selector: WorktreeSelectorV1,
        ) -> Result<ValidatedWorktreeV1, GitResolveErrorV1> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            if !self.after_discovery && call == 3 {
                self.replace();
            }
            let resolved = NativeGitResolverV1::new().resolve(selector)?;
            if self.after_discovery && call == 2 {
                self.replace();
            }
            Ok(resolved)
        }
    }

    for after_discovery in [false, true] {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("worktree");
        let retired = parent.path().join("retired");
        fs::create_dir(&root).unwrap();
        assert!(
            Command::new("git")
                .args(["init", "--quiet"])
                .arg(&root)
                .status()
                .unwrap()
                .success()
        );
        let original = initialize(&root);
        let base = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
        let mut removal = request(&root, "diagnostic-race-remove", Some(original));
        removal.force = true;
        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            remove_workspace_with_boundary_observer_v1(&base, removal, &Clock, |boundary| {
                if boundary == Boundary::MarkerPublished {
                    panic!("retain the real admitted removal marker");
                }
            })
            .unwrap();
        }));
        assert!(interrupted.is_err());
        let before = files(&root.join(".podway"));
        let resolver = DirectWorkspaceResolverV1::for_v15_fixture(
            ReplaceRecoveryRoot {
                root: root.clone(),
                retired: retired.clone(),
                after_discovery,
                calls: AtomicUsize::new(0),
            },
            digest(),
        );
        let response = execute_direct_v1(
            &resolver,
            DirectRequestV1 {
                selector: selector(&root),
                expected_workspace_id: None,
                request_id: RequestIdV1::new(OTHER).unwrap(),
                idempotency_key: None,
                command: DirectCommandV1::WorkspaceShow,
                observed_at: Rfc3339MillisV1::new("2026-10-12T00:00:00.000Z").unwrap(),
                timeout_ms: 5000,
                deadline: deadline(),
                generation: podway_protocol::ContractGenerationV1::Generation1,
                return_observation: false,
            },
            &NoEffects,
            &NoEffects,
        )
        .unwrap();
        let DirectResponseV1::Failure(error) = response else {
            panic!("maintenance diagnostic admitted an ordinary read");
        };
        let value = error.as_value();
        assert_eq!(value["code"], "WORKSPACE_MAINTENANCE");
        assert_eq!(
            value["details"]["boundary"],
            if after_discovery {
                "maintenance_lock"
            } else {
                "removal_marker"
            }
        );
        assert_eq!(
            value["details"]["recovery"]["argv"],
            serde_json::json!(["podway", "--json", "version", "--identity"])
        );
        assert_eq!(
            value["details"]["recovery"]["requires_explicit_authorization"],
            false
        );
        assert!(validate_daemon_free_document_v1("podway.error/v2", value));
        assert_eq!(files(&retired.join(".podway")), before);
        assert!(!root.join(".podway").exists());
    }
}

#[test]
fn typed_removal_without_cli_authorization_preserves_the_interactive_retry_identity() {
    use podway_engine::direct_api::{
        DirectCommandV1, DirectRequestV1, DirectResponseV1, execute_direct_v1,
    };
    use podway_protocol::Rfc3339MillisV1;
    for (fenced, force) in [(false, false), (false, true), (true, false)] {
        let root = fixture();
        let old = initialize(root.path());
        let resolver =
            DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
        let mut original = request(root.path(), "typed-remove", fenced.then_some(old));
        original.force = force;
        let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            remove_workspace_with_boundary_observer_v1(
                &resolver,
                original.clone(),
                &Clock,
                |boundary| {
                    if boundary == Boundary::MarkerPublished {
                        panic!("stop at the admitted marker");
                    }
                },
            )
            .unwrap();
        }));
        assert!(stopped.is_err());
        let before = files(&root.path().join(".podway"));
        let response = execute_direct_v1(
            &resolver,
            DirectRequestV1 {
                selector: selector(root.path()),
                expected_workspace_id: None,
                request_id: RequestIdV1::new(OTHER).unwrap(),
                idempotency_key: None,
                command: DirectCommandV1::WorkspaceShow,
                observed_at: Rfc3339MillisV1::new("2026-10-08T00:00:00.000Z").unwrap(),
                timeout_ms: 5000,
                deadline: deadline(),
                generation: podway_protocol::ContractGenerationV1::Generation1,
                return_observation: false,
            },
            &NoEffects,
            &NoEffects,
        )
        .unwrap();
        let DirectResponseV1::Failure(error) = response else {
            panic!("ordinary read admitted");
        };
        assert_eq!(error.as_value()["details"]["boundary"], "removal_marker");
        let recipe = &error.as_value()["details"]["recovery"];
        assert_eq!(recipe["command"], "workspace.remove");
        assert_eq!(recipe["requires_explicit_authorization"], true);
        let mut expected = vec!["podway", "workspace", "remove"];
        if force {
            expected.push("--force");
        }
        if let Some(workspace) = original.expected_workspace_id.as_ref() {
            expected.extend(["--yes", "--if-workspace-uuid", workspace.as_str()]);
        }
        expected.extend(["--idempotency-key", "typed-remove"]);
        assert_eq!(recipe["argv"], serde_json::json!(expected));
        assert!(!recipe["reason"].as_str().unwrap().is_empty());
        assert_eq!(files(&root.path().join(".podway")), before);
        remove_workspace_v1(&resolver, original, &NoEffects).unwrap();
        assert!(!root.path().join(".podway").exists());
    }
}

#[test]
fn marked_removal_config_read_failure_stays_maintenance_without_opening_store() {
    use podway_engine::direct_api::{
        DirectCommandV1, DirectRequestV1, DirectResponseV1, execute_direct_v1,
    };
    use podway_protocol::Rfc3339MillisV1;
    let root = fixture();
    let original = initialize(root.path());
    let base = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    let mut removal = request(root.path(), "marked-config-remove", Some(original.clone()));
    removal.force = true;
    let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        remove_workspace_with_boundary_observer_v1(&base, removal.clone(), &Clock, |boundary| {
            if boundary == Boundary::MarkerPublished {
                panic!("isolate the admitted removal marker");
            }
        })
        .unwrap();
    }));
    assert!(interrupted.is_err());
    let config = root.path().join(".podway/config.yaml");
    let original_config = std::fs::read(&config).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let outside_config = outside.path().join("config.yaml");
    std::fs::write(&outside_config, &original_config).unwrap();
    std::fs::remove_file(&config).unwrap();
    std::os::unix::fs::symlink(&outside_config, &config).unwrap();
    let before = files(&root.path().join(".podway"));
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest())
        .with_store_boundary_observer_v1(|_| panic!("marked config failure opened Store"));
    let response = execute_direct_v1(
        &resolver,
        DirectRequestV1 {
            selector: selector(root.path()),
            expected_workspace_id: None,
            request_id: RequestIdV1::new(OTHER).unwrap(),
            idempotency_key: None,
            command: DirectCommandV1::WorkspaceShow,
            observed_at: Rfc3339MillisV1::new("2026-10-08T00:00:00.000Z").unwrap(),
            timeout_ms: 5000,
            deadline: deadline(),
            generation: podway_protocol::ContractGenerationV1::Generation1,
            return_observation: false,
        },
        &NoEffects,
        &NoEffects,
    )
    .unwrap();
    let DirectResponseV1::Failure(error) = response else {
        panic!("marked config failure admitted an ordinary read");
    };
    let value = error.as_value();
    assert_eq!(value["code"], "WORKSPACE_MAINTENANCE");
    assert_eq!(value["details"]["boundary"], "removal_marker");
    assert_eq!(
        value["details"]["recovery"]["argv"]
            .as_array()
            .unwrap()
            .last()
            .unwrap(),
        "marked-config-remove"
    );
    assert_eq!(files(&root.path().join(".podway")), before);
    assert_eq!(std::fs::read(&outside_config).unwrap(), original_config);
    std::fs::remove_file(&config).unwrap();
    std::fs::write(&config, original_config).unwrap();
    let removed = remove_workspace_v1(&base, removal, &NoEffects).unwrap();
    assert_eq!(
        removed.as_value()["result"]["workspace_uuid"],
        original.as_str()
    );
    assert!(!root.path().join(".podway").exists());
}

#[test]
fn qualified_retirement_observer_reads_the_actual_generation_under_its_native_lease() {
    use podway_engine::direct_maintenance::{
        remove_workspace_with_lease_observers_v1, reset_all_with_lease_observers_v1,
    };
    let root = fixture();
    let original = initialize(root.path());
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    podway_engine::direct_workspace::repair_workspace_v1(
        &resolver,
        DirectWorkspaceMutationRequestV1 {
            selector: selector(root.path()),
            expected_workspace_id: Some(original.clone()),
            request_id: RequestIdV1::new(OTHER).unwrap(),
            key: IdempotencyKeyV1::new("qualified-repair").unwrap(),
            deadline: deadline(),
        },
        &Clock,
    )
    .unwrap();
    let retired = Arc::new(Mutex::new(Vec::new()));
    let acquisitions = Arc::new(Mutex::new(Vec::new()));
    let callback = |retired: Arc<Mutex<Vec<WorkspaceId>>>,
                    acquisitions: Arc<Mutex<Vec<Duration>>>| {
        move |boundary: Boundary,
              store: &podway_store::direct_store::DirectStoreV1,
              lease: &podway_store::direct_store::ExclusiveMaintenanceLeaseV1| {
            match boundary {
                Boundary::LeaseAcquired { wait } => acquisitions.lock().unwrap().push(wait),
                Boundary::BeforeRuntimeDestruction => {
                    let uuid=store.read_under_exclusive_lease(lease,deadline(),|snapshot| {
                        assert!(snapshot.latest_outcome()?.is_some());
                        let keys=snapshot.retained_outcome_keys_for_qualification_v1(2)?;
                        assert!(!keys.is_empty());
                        for key in &keys {assert!(snapshot.outcome(key)?.is_some());}
                        assert!(matches!(snapshot.retained_outcome_keys_for_qualification_v1(0),
                            Err(podway_store::direct_store::DirectStoreErrorV1::InvalidInput {..})));
                        if keys.len()==2 {
                            assert_eq!(keys.iter().map(IdempotencyKeyV1::as_str).collect::<Vec<_>>(),vec!["init","qualified-repair"]);
                            assert!(matches!(snapshot.retained_outcome_keys_for_qualification_v1(1),
                                Err(podway_store::direct_store::DirectStoreErrorV1::InvalidInput {..})));
                        }
                        Ok(snapshot.binding().workspace_uuid().clone())
                    }).unwrap();
                    retired.lock().unwrap().push(uuid);
                }
                _ => panic!("unexpected qualified boundary"),
            }
        }
    };
    let reset = reset_all_with_lease_observers_v1(
        &resolver,
        request(root.path(), "qualified-reset", Some(original.clone())),
        &Clock,
        &NativeDirectIdSourceV1,
        |_| {},
        callback(retired.clone(), acquisitions.clone()),
    )
    .unwrap();
    let next = WorkspaceId::new(reset.as_value()["workspace"]["uuid"].as_str().unwrap()).unwrap();
    remove_workspace_with_lease_observers_v1(
        &resolver,
        request(root.path(), "qualified-remove", Some(next.clone())),
        &Clock,
        |_| {},
        callback(retired.clone(), acquisitions.clone()),
    )
    .unwrap();
    assert_eq!(*retired.lock().unwrap(), vec![original, next]);
    assert_eq!(acquisitions.lock().unwrap().len(), 2);
    assert!(!root.path().join(".podway").exists());
}

struct Clock;
impl ExecutionClockV1 for Clock {
    fn now(&self) -> UnixMillis {
        UnixMillis::new(1_700_000_000_100)
    }
}
struct CountingClock(AtomicUsize);
impl ExecutionClockV1 for CountingClock {
    fn now(&self) -> UnixMillis {
        self.0.fetch_add(1, Ordering::SeqCst);
        Clock.now()
    }
}
struct NoEffects;
impl ExecutionClockV1 for NoEffects {
    fn now(&self) -> UnixMillis {
        panic!("replay/rejection read clock")
    }
}
impl DirectIdSourceV1 for NoEffects {
    fn next_workspace_id(&self) -> WorkspaceId {
        panic!("replay/rejection generated workspace")
    }
    fn next_session_id(&self) -> SessionId {
        panic!("unexpected session")
    }
    fn next_attempt_id(&self) -> AttemptId {
        panic!("unexpected attempt")
    }
    fn next_blocker_id(&self) -> BlockerId {
        panic!("unexpected blocker")
    }
    fn next_procedure_snapshot_id(&self) -> ProcedureSnapshotId {
        panic!("unexpected snapshot")
    }
    fn next_delegation_receipt_id(&self) -> DelegationReceiptIdV1 {
        panic!("unexpected receipt")
    }
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}
fn digest() -> Sha256Digest {
    Sha256Digest::new(format!("sha256:{}", "a".repeat(64))).unwrap()
}
fn selector(path: &std::path::Path) -> WorktreeSelectorV1 {
    // Temporary roots can have symlinked parents, including macOS /var.
    let path = std::fs::canonicalize(path).expect("canonical fixture worktree");
    WorktreeSelectorV1::new(
        WORKTREE_SELECTOR_VERSION_V1,
        None,
        LosslessPathV1::from_raw_bytes(
            path.as_os_str().as_bytes(),
            DiagnosticPathDisplayV1::new(path.to_string_lossy()).unwrap(),
        )
        .unwrap(),
    )
    .unwrap()
}
fn fixture() -> TempDir {
    let root = tempfile::tempdir().unwrap();
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .arg(root.path())
            .status()
            .unwrap()
            .success()
    );
    root
}
fn initialize(root: &std::path::Path) -> WorkspaceId {
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    let output = initialize_workspace_v1(
        &resolver,
        DirectWorkspaceMutationRequestV1 {
            selector: selector(root),
            expected_workspace_id: None,
            request_id: RequestIdV1::new(RESPONSE).unwrap(),
            key: IdempotencyKeyV1::new("init").unwrap(),
            deadline: deadline(),
        },
        false,
        &Clock,
        &NativeDirectIdSourceV1,
    )
    .unwrap();
    WorkspaceId::new(output.as_value()["workspace"]["uuid"].as_str().unwrap()).unwrap()
}
fn request(root: &std::path::Path, key: &str, expected: Option<WorkspaceId>) -> Request {
    Request {
        selector: selector(root),
        expected_workspace_id: expected,
        request_id: RequestIdV1::new(OTHER).unwrap(),
        key: IdempotencyKeyV1::new(key).unwrap(),
        confirmed: true,
        force: false,
        explicit_target: false,
        deadline: deadline(),
    }
}
fn files(root: &std::path::Path) -> BTreeMap<String, String> {
    fn visit(root: &std::path::Path, path: &std::path::Path, out: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                visit(root, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    format!("{:x}", Sha256::digest(std::fs::read(path).unwrap())),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}
#[test]
fn admitted_reset_finishes_after_the_wait_budget_expires() {
    // An idle admission must not contend with other tests' process-local gate.
    if std::env::var_os("PODWAY_RESET_DEADLINE_CHILD").is_none() {
        struct OwnedChild(std::process::Child);
        impl Drop for OwnedChild {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut child = OwnedChild(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "int_v2dfc006_maintenance::admitted_reset_finishes_after_the_wait_budget_expires",
                    "--nocapture",
                ])
                .env("PODWAY_RESET_DEADLINE_CHILD", "1")
                .spawn()
                .unwrap(),
        );
        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                return;
            }
            assert!(Instant::now() < limit, "isolated reset test timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let root = fixture();
    let old = initialize(root.path());
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    let mut input = request(root.path(), "expired-reset", Some(old.clone()));
    input.deadline = Instant::now() + Duration::from_millis(500);
    let budget = input.deadline;
    let observed = Arc::new(Mutex::new(false));
    let observer = observed.clone();
    let output = reset_all_with_boundary_observer_v1(
        &resolver,
        input.clone(),
        &Clock,
        &NativeDirectIdSourceV1,
        move |boundary| {
            if boundary == Boundary::MarkerPublished {
                *observer.lock().unwrap() = true;
                std::thread::sleep(
                    budget.saturating_duration_since(Instant::now()) + Duration::from_millis(20),
                );
            }
        },
    )
    .unwrap();
    assert!(*observed.lock().unwrap());
    assert!(Instant::now() > budget);
    assert_ne!(output.as_value()["workspace"]["uuid"], old.as_str());
    assert_eq!(
        reset_all_v1(&resolver, input, &NoEffects, &NoEffects).unwrap(),
        output
    );
    assert!(validate_daemon_free_document_v1(
        "podway.output/v4",
        output.as_value()
    ));
    let (_, store) = resolver
        .resolve_existing(selector(root.path()), None, deadline())
        .unwrap();
    assert!(!store.layout().intent_marker().exists());
    assert!(!store.layout().reset_marker().exists());
}

#[test]
fn reset_all_replaces_generation_and_replays_before_old_workspace_fences() {
    let root = fixture();
    let old = initialize(root.path());
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    let input = request(root.path(), "reset", Some(old.clone()));
    let output = reset_all_v1(&resolver, input.clone(), &Clock, &NativeDirectIdSourceV1).unwrap();
    assert!(validate_daemon_free_document_v1(
        "podway.output/v4",
        output.as_value()
    ));
    let fresh = WorkspaceId::new(output.as_value()["workspace"]["uuid"].as_str().unwrap()).unwrap();
    assert_ne!(fresh, old);
    assert_eq!(
        output.as_value()["workspace"]["latest_workspace_sequence"],
        1
    );
    assert_eq!(
        reset_all_v1(&resolver, input.clone(), &NoEffects, &NoEffects).unwrap(),
        output
    );
    for expected in [
        None,
        Some(WorkspaceId::new(OTHER).unwrap()),
        Some(fresh.clone()),
    ] {
        let mut changed = input.clone();
        changed.expected_workspace_id = expected;
        assert!(matches!(
            reset_all_v1(&resolver, changed, &NoEffects, &NoEffects),
            Err(Error::Workspace(
                podway_engine::direct_workspace::DirectWorkspaceErrorV1::Store(
                    podway_store::direct_store::DirectStoreErrorV1::IdempotencyKeyReused
                )
            ))
        ));
    }
    let (_, store) = resolver
        .resolve_existing(selector(root.path()), Some(&fresh), deadline())
        .unwrap();
    store
        .read(deadline(), |snapshot| {
            assert!(snapshot.current_graph()?.is_none());
            assert!(
                snapshot
                    .outcome(&IdempotencyKeyV1::new("init").unwrap())?
                    .is_none()
            );
            assert!(
                snapshot
                    .outcome(&IdempotencyKeyV1::new("reset").unwrap())?
                    .is_some()
            );
            Ok(())
        })
        .unwrap();
    assert!(!store.layout().intent_marker().exists());
    assert!(!store.layout().reset_marker().exists());
}

#[test]
fn maintenance_fixture_resolves_a_symlinked_temporary_parent() {
    let parent = tempfile::tempdir().unwrap();
    let root = fixture();
    let alias = parent.path().join("temporary-parent");
    std::os::unix::fs::symlink(root.path().parent().unwrap(), &alias).unwrap();
    let selected = alias.join(root.path().file_name().unwrap());
    let old = initialize(&selected);
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    let input = request(&selected, "reset", Some(old.clone()));
    let output = reset_all_v1(&resolver, input.clone(), &Clock, &NativeDirectIdSourceV1).unwrap();
    assert_eq!(
        reset_all_v1(&resolver, input, &NoEffects, &NoEffects).unwrap(),
        output
    );
    let fresh = WorkspaceId::new(output.as_value()["workspace"]["uuid"].as_str().unwrap()).unwrap();
    assert_ne!(fresh, old);
    remove_workspace_v1(&resolver, request(&selected, "remove", Some(fresh)), &Clock).unwrap();
    assert!(!root.path().join(".podway").exists());
}
#[test]
fn reset_selector_workspace_assertion_survives_replacement_and_cannot_be_dropped_or_conflicted() {
    let root = fixture();
    let old = initialize(root.path());
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    let (resolved, _) = resolver
        .resolve_existing(selector(root.path()), Some(&old), deadline())
        .unwrap();
    let selected = WorktreeSelectorV1::new(
        WORKTREE_SELECTOR_VERSION_V1,
        Some(resolved.worktree().identity().clone()),
        selector(root.path()).path().clone(),
    )
    .unwrap();
    let mut original = request(root.path(), "selector-reset", None);
    original.selector = selected.clone();
    let output =
        reset_all_v1(&resolver, original.clone(), &Clock, &NativeDirectIdSourceV1).unwrap();
    assert_eq!(
        reset_all_v1(&resolver, original, &NoEffects, &NoEffects).unwrap(),
        output
    );
    // The CLI can express the same normalized assertion with its explicit UUID flag.
    assert_eq!(
        reset_all_v1(
            &resolver,
            request(root.path(), "selector-reset", Some(old.clone())),
            &NoEffects,
            &NoEffects
        )
        .unwrap(),
        output
    );
    assert!(matches!(
        reset_all_v1(
            &resolver,
            request(root.path(), "selector-reset", None),
            &NoEffects,
            &NoEffects
        ),
        Err(Error::Workspace(
            podway_engine::direct_workspace::DirectWorkspaceErrorV1::Store(
                podway_store::direct_store::DirectStoreErrorV1::IdempotencyKeyReused
            )
        ))
    ));
    let identity = selected.durable_identity().unwrap();
    let wrong = podway_git::DurableWorktreeIdentityV1::new_with_root_directory_fingerprint(
        WorkspaceId::new(OTHER).unwrap(),
        identity.common_directory_fingerprint().clone(),
        identity.worktree_administration_fingerprint().clone(),
        identity.root_directory_fingerprint().unwrap().clone(),
        identity.last_validated_root().clone(),
    );
    let mut conflicting = request(root.path(), "selector-reset", Some(old));
    conflicting.selector = WorktreeSelectorV1::new(
        WORKTREE_SELECTOR_VERSION_V1,
        Some(wrong),
        selected.path().clone(),
    )
    .unwrap();
    assert!(reset_all_v1(&resolver, conflicting, &NoEffects, &NoEffects).is_err());
}

#[test]
fn destructive_guards_and_shared_exclusion_reject_without_clock_identifiers_or_byte_changes() {
    let root = fixture();
    let old = initialize(root.path());
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    let before = files(&root.path().join(".podway"));
    let mut input = request(root.path(), "reset", Some(old.clone()));
    input.confirmed = false;
    assert!(matches!(
        reset_all_v1(&resolver, input, &NoEffects, &NoEffects),
        Err(Error::ConfirmationRequired)
    ));
    let input = request(root.path(), "wrong", Some(WorkspaceId::new(OTHER).unwrap()));
    assert!(matches!(
        remove_workspace_v1(&resolver, input, &NoEffects),
        Err(Error::Workspace(_))
    ));
    let (_, store) = resolver
        .resolve_existing(selector(root.path()), Some(&old), deadline())
        .unwrap();
    let shared = SharedMaintenanceLeaseV1::acquire(store.layout(), deadline()).unwrap();
    let mut input = request(root.path(), "blocked", Some(old));
    input.deadline = Instant::now() + Duration::from_millis(30);
    assert!(matches!(
        reset_all_v1(&resolver, input, &NoEffects, &NoEffects),
        Err(Error::Workspace(_))
    ));
    drop(shared);
    assert_eq!(files(&root.path().join(".podway")), before);
}
#[test]
fn legacy_markers_are_deleted_only_by_confirmed_reset_all_without_conversion() {
    for marker in [
        "reset.marker",
        "workspace-removal.marker",
        "development-v2.marker",
        "../mode-switch.json",
    ] {
        let root = fixture();
        initialize(root.path());
        std::fs::write(
            root.path().join(".podway/runtime").join(marker),
            "daemon-era marker",
        )
        .unwrap();
        let resolver =
            DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
        let before = files(&root.path().join(".podway"));
        assert!(matches!(
            remove_workspace_v1(&resolver, request(root.path(), "remove", None), &NoEffects),
            Err(Error::Workspace(_))
        ));
        assert_eq!(files(&root.path().join(".podway")), before);
        let output = reset_all_v1(
            &resolver,
            request(root.path(), "reset", None),
            &Clock,
            &NativeDirectIdSourceV1,
        )
        .unwrap();
        assert!(validate_daemon_free_document_v1(
            "podway.output/v4",
            output.as_value()
        ));
        assert!(!root.path().join(".podway/runtime").join(marker).exists());
        let (_, store) = resolver
            .resolve_existing(selector(root.path()), None, deadline())
            .unwrap();
        store.verify_integrity(deadline()).unwrap();
    }
}
#[test]
fn maintenance_crash_child() {
    let Some(path) = std::env::var_os("PODWAY_MAINTENANCE_FIXTURE") else {
        return;
    };
    let action = std::env::var("PODWAY_MAINTENANCE_ACTION").unwrap();
    let phase = std::env::var("PODWAY_MAINTENANCE_PHASE").unwrap();
    let uuid = WorkspaceId::new(std::env::var("PODWAY_MAINTENANCE_UUID").unwrap()).unwrap();
    let expected_uuid = (std::env::var_os("PODWAY_MAINTENANCE_UNFENCED").is_none()).then_some(uuid);
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    let observer = move |actual| {
        let expected = match phase.as_str() {
            "intent" => Boundary::IntentPublished,
            "marker" => Boundary::MarkerPublished,
            "cleared" => Boundary::RuntimeCleared,
            "phase" => Boundary::PhaseAdvanced,
            "final" => Boundary::BeforeFinalRemoval,
            "first-marker" => Boundary::AfterFirstRemovalMarker,
            "before_begin" => Boundary::StoreBoundary(DirectTransactionBoundaryV1::BeforeBegin),
            "before_outcome" => {
                Boundary::StoreBoundary(DirectTransactionBoundaryV1::AfterStateBeforeOutcome)
            }
            "before_publication" => {
                Boundary::StoreBoundary(DirectTransactionBoundaryV1::BeforeMaintenancePublication)
            }
            "after_publication" => {
                Boundary::StoreBoundary(DirectTransactionBoundaryV1::AfterCommitBeforeOutput)
            }
            _ => panic!("unknown owned maintenance crash phase"),
        };
        if actual == expected {
            if phase == "first-marker" {
                let ready = std::env::var_os("PODWAY_MAINTENANCE_READY").unwrap();
                std::fs::write(ready, b"paused").unwrap();
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
            std::process::exit(77);
        }
    };
    if action == "reset" {
        reset_all_with_boundary_observer_v1(
            &resolver,
            request(std::path::Path::new(&path), "reset", expected_uuid),
            &Clock,
            &NativeDirectIdSourceV1,
            observer,
        )
        .unwrap();
    } else {
        remove_workspace_with_boundary_observer_v1(
            &resolver,
            request(std::path::Path::new(&path), "remove", expected_uuid),
            &Clock,
            observer,
        )
        .unwrap();
    }
    panic!("actual maintenance boundary was not reached");
}
fn crash(root: &std::path::Path, uuid: &WorkspaceId, action: &str, phase: &str) {
    if phase == "first-marker" {
        use std::os::unix::process::ExitStatusExt;
        let ready = root.join("removal-paused");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "int_v2dfc006_maintenance::maintenance_crash_child",
                "--nocapture",
            ])
            .env("PODWAY_MAINTENANCE_FIXTURE", root)
            .env("PODWAY_MAINTENANCE_UUID", uuid.as_str())
            .env("PODWAY_MAINTENANCE_ACTION", action)
            .env("PODWAY_MAINTENANCE_PHASE", phase)
            .env("PODWAY_MAINTENANCE_READY", &ready)
            .spawn()
            .unwrap();
        let limit = deadline();
        while !ready.exists() {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("removal exited before the marker barrier: {status}");
            }
            if Instant::now() >= limit {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("removal did not reach the bounded marker barrier");
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        child.kill().unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(9));
        return;
    }
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "int_v2dfc006_maintenance::maintenance_crash_child",
            "--nocapture",
        ])
        .env("PODWAY_MAINTENANCE_FIXTURE", root)
        .env("PODWAY_MAINTENANCE_UUID", uuid.as_str())
        .env("PODWAY_MAINTENANCE_ACTION", action)
        .env("PODWAY_MAINTENANCE_PHASE", phase)
        .status()
        .unwrap();
    assert_eq!(
        status.code(),
        Some(77),
        "{action}/{phase}: owned Engine boundary was not reached"
    );
}
#[test]
fn exact_reset_retry_resumes_all_owned_marker_and_private_publication_windows() {
    for phase in [
        "intent",
        "marker",
        "cleared",
        "phase",
        "before_begin",
        "before_outcome",
        "before_publication",
        "after_publication",
    ] {
        let root = fixture();
        let old = initialize(root.path());
        crash(root.path(), &old, "reset", phase);
        let resolver =
            DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
        assert!(
            resolver
                .resolve_existing(selector(root.path()), None, deadline())
                .is_err()
        );
        assert!(matches!(
            reset_all_v1(
                &resolver,
                request(root.path(), "other", Some(old.clone())),
                &NoEffects,
                &NoEffects
            ),
            Err(Error::Workspace(_))
        ));
        let before = files(&root.path().join(".podway"));
        for changed in [None, Some(WorkspaceId::new(OTHER).unwrap())] {
            assert!(
                reset_all_v1(
                    &resolver,
                    request(root.path(), "reset", changed),
                    &NoEffects,
                    &NoEffects
                )
                .is_err(),
                "{phase}: changed original fence"
            );
            assert_eq!(files(&root.path().join(".podway")), before);
        }
        let input = request(root.path(), "reset", Some(old));
        let result = reset_all_v1(&resolver, input.clone(), &NoEffects, &NoEffects).unwrap();
        assert!(validate_daemon_free_document_v1(
            "podway.output/v4",
            result.as_value()
        ));
        assert_eq!(
            reset_all_v1(&resolver, input, &NoEffects, &NoEffects).unwrap(),
            result
        );
        let (_, store) = resolver
            .resolve_existing(selector(root.path()), None, deadline())
            .unwrap();
        store.verify_integrity(deadline()).unwrap();
    }
}
#[test]
fn exact_removal_retry_resumes_markers_then_absence_destroys_retention() {
    for phase in ["intent", "marker", "cleared", "phase", "final"] {
        let root = fixture();
        let old = initialize(root.path());
        crash(root.path(), &old, "remove", phase);
        let resolver =
            DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
        assert!(
            resolver
                .resolve_existing(selector(root.path()), None, deadline())
                .is_err()
        );
        assert!(matches!(
            remove_workspace_v1(
                &resolver,
                request(root.path(), "other", Some(old.clone())),
                &NoEffects
            ),
            Err(Error::Workspace(_))
        ));
        let before = files(&root.path().join(".podway"));
        for changed in [None, Some(WorkspaceId::new(OTHER).unwrap())] {
            assert!(
                remove_workspace_v1(
                    &resolver,
                    request(root.path(), "remove", changed),
                    &NoEffects
                )
                .is_err(),
                "{phase}: changed original fence"
            );
            assert_eq!(files(&root.path().join(".podway")), before);
        }
        let mut changed_force = request(root.path(), "remove", Some(old.clone()));
        changed_force.force = true;
        assert!(remove_workspace_v1(&resolver, changed_force, &NoEffects).is_err());
        assert_eq!(files(&root.path().join(".podway")), before);
        let input = request(root.path(), "remove", Some(old.clone()));
        let result = remove_workspace_v1(&resolver, input.clone(), &NoEffects).unwrap();
        assert!(validate_daemon_free_document_v1(
            "podway.output/v4",
            result.as_value()
        ));
        assert_eq!(result.as_value()["result"]["workspace_uuid"], old.as_str());
        assert_eq!(result.as_value()["result"]["already_absent"], false);
        assert!(!root.path().join(".podway").exists());
        let absent = remove_workspace_v1(&resolver, input, &Clock).unwrap();
        assert_eq!(
            absent.as_value()["result"]["workspace_uuid"],
            serde_json::Value::Null
        );
        assert_eq!(absent.as_value()["result"]["already_absent"], true);
    }
}
#[test]
fn interrupted_removal_refuses_changed_explicit_and_selector_workspace_fences() {
    use podway_git::DurableWorktreeIdentityV1;
    use podway_store::direct_store::DirectStoreErrorV1;
    for phase in [
        "intent",
        "marker",
        "cleared",
        "phase",
        "final",
        "first-marker",
    ] {
        for selector_fence in [false, true] {
            let root = fixture();
            let original = initialize(root.path());
            let resolver =
                DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
            let (resolved, _) = resolver.resolve_candidate(selector(root.path())).unwrap();
            let identity = resolved.identity().clone();
            crash(root.path(), &original, "remove", phase);
            let before = files(&root.path().join(".podway"));
            if phase == "first-marker" {
                assert_eq!(
                    before.keys().map(String::as_str).collect::<Vec<_>>(),
                    vec!["runtime/removal.marker"]
                );
            }
            let wrong = WorkspaceId::new(OTHER).unwrap();
            let mut retry = request(root.path(), "remove", Some(original.clone()));
            if selector_fence {
                retry.selector = WorktreeSelectorV1::new(
                    WORKTREE_SELECTOR_VERSION_V1,
                    Some(
                        DurableWorktreeIdentityV1::new_with_root_directory_fingerprint(
                            wrong.clone(),
                            identity.common_directory_fingerprint().clone(),
                            identity.worktree_administration_fingerprint().clone(),
                            identity.root_directory_fingerprint().unwrap().clone(),
                            identity.last_validated_root().clone(),
                        ),
                    ),
                    selector(root.path()).path().clone(),
                )
                .unwrap();
            } else {
                retry.expected_workspace_id = Some(wrong.clone());
            }
            let rejected = remove_workspace_v1(&resolver, retry, &NoEffects);
            assert!(
                matches!(rejected, Err(Error::Workspace(
                podway_engine::direct_workspace::DirectWorkspaceErrorV1::Store(
                    DirectStoreErrorV1::ExpectedWorkspaceUuidMismatch {expected, actual}
                )
            )) if expected == wrong && actual == original),
                "{phase}/{selector_fence}"
            );
            assert_eq!(files(&root.path().join(".podway")), before);
            let resumed = remove_workspace_v1(
                &resolver,
                request(root.path(), "remove", Some(original.clone())),
                &NoEffects,
            )
            .unwrap();
            assert_eq!(
                resumed.as_value()["result"]["workspace_uuid"],
                original.as_str()
            );
            assert!(!root.path().join(".podway").exists());
            assert!(root.path().join(".git").is_dir());
        }
    }
}

#[test]
fn sigkill_between_final_removal_markers_preserves_exact_retry_and_original_response() {
    use podway_core::canonicalize_json_v1;
    use std::os::unix::process::ExitStatusExt;
    let root = fixture();
    let old = initialize(root.path());
    let ready = root.path().join("removal-paused");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "int_v2dfc006_maintenance::maintenance_crash_child",
            "--nocapture",
        ])
        .env("PODWAY_MAINTENANCE_FIXTURE", root.path())
        .env("PODWAY_MAINTENANCE_UUID", old.as_str())
        .env("PODWAY_MAINTENANCE_ACTION", "remove")
        .env("PODWAY_MAINTENANCE_PHASE", "first-marker")
        .env("PODWAY_MAINTENANCE_READY", &ready)
        .spawn()
        .unwrap();
    let limit = deadline();
    while !ready.exists() {
        if let Some(status) = child.try_wait().unwrap() {
            panic!("removal exited before the marker barrier: {status}");
        }
        if Instant::now() >= limit {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("removal did not reach the bounded marker barrier");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    child.kill().unwrap();
    assert_eq!(child.wait().unwrap().signal(), Some(9));
    let marker_path = root.path().join(".podway/runtime/removal.marker");
    let original_bytes = std::fs::read(&marker_path).unwrap();
    let original: serde_json::Value = serde_json::from_slice(&original_bytes).unwrap();
    assert_eq!(
        canonicalize_json_v1(&original).unwrap().as_bytes(),
        original_bytes
    );
    assert_eq!(
        files(&root.path().join(".podway"))
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["runtime/removal.marker"]
    );
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    assert!(
        resolver
            .resolve_existing(selector(root.path()), None, deadline())
            .is_err()
    );
    assert!(matches!(
        remove_workspace_v1(
            &resolver,
            request(root.path(), "other", Some(old.clone())),
            &NoEffects
        ),
        Err(Error::Workspace(_))
    ));
    let wrong_manifest = DirectWorkspaceResolverV1::for_v15_fixture(
        NativeGitResolverV1::new(),
        Sha256Digest::new(format!("sha256:{}", "b".repeat(64))).unwrap(),
    );
    assert!(matches!(
        remove_workspace_v1(
            &wrong_manifest,
            request(root.path(), "remove", Some(old.clone())),
            &NoEffects
        ),
        Err(Error::Workspace(_))
    ));
    assert_eq!(std::fs::read(&marker_path).unwrap(), original_bytes);
    let mut retry = request(root.path(), "remove", Some(old.clone()));
    retry.request_id = RequestIdV1::new(RESPONSE).unwrap();
    let restored = Arc::new(Mutex::new(None));
    let observed = Arc::clone(&restored);
    let path = root.path().to_path_buf();
    let output =
        remove_workspace_with_boundary_observer_v1(&resolver, retry, &NoEffects, move |boundary| {
            if boundary == Boundary::BeforeFinalRemoval {
                *observed.lock().unwrap() = Some(
                    std::fs::read(path.join(".podway/runtime/maintenance-intent.json")).unwrap(),
                );
            }
        })
        .unwrap();
    let restored_bytes = restored.lock().unwrap().take().unwrap();
    let restored: serde_json::Value = serde_json::from_slice(&restored_bytes).unwrap();
    assert_eq!(
        canonicalize_json_v1(&restored).unwrap().as_bytes(),
        restored_bytes
    );
    assert_eq!(original["schema"], "podway.workspace-removal-marker/v3");
    assert_eq!(
        restored["schema"],
        "podway.workspace-maintenance-intent-marker/v2"
    );
    assert_eq!(original["phase"], "configuration_removed");
    assert!(restored.get("phase").is_none());
    // Compare every preserved member, including the original request data,
    // root/writer identity and recorded response/time, without rebuilding them.
    let mut original_fields = original.as_object().unwrap().clone();
    original_fields.remove("schema");
    original_fields.remove("phase");
    let mut restored_fields = restored.as_object().unwrap().clone();
    restored_fields.remove("schema");
    assert_eq!(restored_fields, original_fields);
    assert_eq!(
        canonicalize_json_v1(&restored_fields).unwrap(),
        canonicalize_json_v1(&original_fields).unwrap()
    );
    assert_eq!(output.as_value()["request_id"], OTHER);
    assert_eq!(
        output.as_value()["generated_at"],
        "2023-11-14T22:13:20.100Z"
    );
    assert_eq!(output.as_value()["result"]["workspace_uuid"], old.as_str());
    assert_eq!(output.as_value()["result"]["already_absent"], false);
    assert!(!root.path().join(".podway").exists());
}
#[test]
fn final_removal_contenders_cannot_recreate_unlinked_locks_or_replace_markers() {
    for paused in [
        Boundary::AfterFirstRemovalMarker,
        Boundary::AfterLastRemovalMarker,
    ] {
        for contender in ["init", "reset", "remove"] {
            let root = fixture();
            let old = initialize(root.path());
            let resolver =
                DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
            let path = root.path().to_path_buf();
            let saved = old.clone();
            let result = remove_workspace_with_boundary_observer_v1(
                &resolver,
                request(root.path(), "remove", Some(old)),
                &Clock,
                move |boundary| {
                    if boundary != paused {
                        return;
                    }
                    let before = files(&path.join(".podway"));
                    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(
                        NativeGitResolverV1::new(),
                        digest(),
                    );
                    match contender {
                        "init" => {
                            let result = initialize_workspace_v1(
                                &resolver,
                                DirectWorkspaceMutationRequestV1 {
                                    selector: selector(&path),
                                    expected_workspace_id: None,
                                    request_id: RequestIdV1::new(RESPONSE).unwrap(),
                                    key: IdempotencyKeyV1::new("contender-init").unwrap(),
                                    deadline: Instant::now(),
                                },
                                false,
                                &NoEffects,
                                &NoEffects,
                            );
                            assert!(result.is_err());
                        }
                        "reset" | "remove" => {
                            let mut input = request(&path, "remove", Some(saved.clone()));
                            input.deadline = Instant::now();
                            let result = if contender == "reset" {
                                reset_all_v1(&resolver, input, &NoEffects, &NoEffects)
                            } else {
                                remove_workspace_v1(&resolver, input, &NoEffects)
                            };
                            assert!(result.is_err(), "{contender} entered final removal");
                        }
                        _ => unreachable!(),
                    }
                    assert_eq!(
                        files(&path.join(".podway")),
                        before,
                        "{contender} recreated files during final removal"
                    );
                },
            );
            result.unwrap();
            assert!(!root.path().join(".podway").exists());
        }
    }
}

#[test]
fn concurrent_fresh_init_after_last_marker_survives_final_removal_and_old_uuid_retry() {
    for _ in 0..8 {
        let root = fixture();
        let old = initialize(root.path());
        let resolver =
            DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
        let fresh = Arc::new(Mutex::new(None));
        let saved = fresh.clone();
        let init_request = DirectWorkspaceMutationRequestV1 {
            selector: selector(root.path()),
            expected_workspace_id: None,
            request_id: RequestIdV1::new(RESPONSE).unwrap(),
            key: IdempotencyKeyV1::new("init").unwrap(),
            deadline: deadline(),
        };
        let contender_request = init_request.clone();
        let clock = Arc::new(CountingClock(AtomicUsize::new(0)));
        let contender_clock = clock.clone();
        let result = remove_workspace_with_boundary_observer_v1(
            &resolver,
            request(root.path(), "remove", Some(old.clone())),
            &Clock,
            move |boundary| {
                if boundary == Boundary::AfterLastRemovalMarker {
                    let input = contender_request.clone();
                    let clock = contender_clock.clone();
                    *saved.lock().unwrap() = Some(std::thread::spawn(move || {
                        let resolver = DirectWorkspaceResolverV1::for_v15_fixture(
                            NativeGitResolverV1::new(),
                            digest(),
                        );
                        initialize_workspace_v1(
                            &resolver,
                            input,
                            false,
                            clock.as_ref(),
                            &NativeDirectIdSourceV1,
                        )
                    }));
                }
            },
        );
        // Reaping the contender precedes checking the original result, including
        // fail-closed retention if a fresh runtime repopulates the old parent.
        let fresh = fresh.lock().unwrap().take().unwrap().join().unwrap();
        match result {
            Ok(_) => {}
            Err(Error::Filesystem(
                podway_engine::workspace::WorkspaceRemovalFilesystemErrorV1::Path {
                    source, ..
                },
            )) if source.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
            other => panic!("unexpected final-removal result: {other:?}"),
        }
        let fresh = match fresh {
            Ok(output) => output,
            Err(DirectWorkspaceErrorV1::Store(DirectStoreErrorV1::Maintenance)) => {
                // Cold classification can lose its directory witnesses before
                // admission. Preserve that refusal and retry the same request
                // only after the remover and contender have both finished.
                assert_eq!(clock.0.load(Ordering::SeqCst), 0);
                assert!(
                    !root
                        .path()
                        .join(".podway/runtime/maintenance-intent.json")
                        .exists()
                );
                assert!(!root.path().join(".podway/runtime/state.sqlite3").exists());
                let mut retry = init_request;
                retry.deadline = deadline();
                initialize_workspace_v1(&resolver, retry, false, &Clock, &NativeDirectIdSourceV1)
                    .unwrap()
            }
            other => panic!("unexpected fresh-init result: {other:?}"),
        };
        let fresh =
            WorkspaceId::new(fresh.as_value()["workspace"]["uuid"].as_str().unwrap()).unwrap();
        assert_fresh_workspace_survives_old_retry(root.path(), &resolver, old, fresh);
    }
}

#[test]
fn fresh_init_before_old_parent_cleanup_survives_removal_failure_and_old_uuid_retry() {
    let root = fixture();
    let old = initialize(root.path());
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    let fresh = Arc::new(Mutex::new(None));
    let saved = fresh.clone();
    let path = root.path().to_path_buf();
    let result = remove_workspace_with_boundary_observer_v1(
        &resolver,
        request(root.path(), "remove", Some(old.clone())),
        &Clock,
        move |boundary| {
            if boundary == Boundary::AfterRuntimeDirectoryRemoval {
                *saved.lock().unwrap() = Some(initialize(&path));
            }
        },
    );
    assert!(matches!(&result, Err(Error::Filesystem(
        podway_engine::workspace::WorkspaceRemovalFilesystemErrorV1::Path { source, .. }
    )) if source.kind() == std::io::ErrorKind::DirectoryNotEmpty));
    let error = podway_engine::direct_error::render_direct_error_v1(
        &podway_engine::direct_execution::DirectExecutionErrorV1::Maintenance(result.unwrap_err()),
        &podway_engine::direct_error::DirectErrorContextV1 {
            request_id: RequestIdV1::new(RESPONSE).unwrap(),
            command: podway_protocol::CommandNameV1::new("workspace.remove").unwrap(),
            observed_at: podway_protocol::Rfc3339MillisV1::new("2023-11-14T22:13:20.000Z").unwrap(),
            idempotency_key: Some(IdempotencyKeyV1::new("remove").unwrap()),
            timeout_ms: 10_000,
            generation: podway_protocol::ContractGenerationV1::Generation1,
            successor_store: false,
            directory_target: false,
            maintenance: None,
        },
    )
    .unwrap();
    let recipe = &error.as_value()["details"]["recovery"];
    assert_eq!(error.as_value()["code"], "WORKSPACE_STATE_UNREADABLE");
    assert_eq!(recipe["action"], "diagnose_writer");
    assert_eq!(
        recipe["argv"],
        serde_json::json!(["podway", "--json", "version", "--identity"])
    );
    assert_eq!(recipe["requires_explicit_authorization"], false);
    let reason = recipe["reason"].as_str().unwrap();
    assert!(reason.contains("repopulated"), "{reason}");
    assert!(reason.contains("Preserve"), "{reason}");
    assert!(!reason.contains("discard"), "{reason}");
    let fresh = fresh.lock().unwrap().take().unwrap();
    assert_fresh_workspace_survives_old_retry(root.path(), &resolver, old, fresh);
}

fn assert_fresh_workspace_survives_old_retry(
    root: &std::path::Path,
    resolver: &DirectWorkspaceResolverV1<NativeGitResolverV1>,
    old: WorkspaceId,
    fresh: WorkspaceId,
) {
    assert_ne!(fresh, old);
    let before = files(&root.join(".podway"));
    assert!(matches!(
        remove_workspace_v1(resolver, request(root, "remove", Some(old)), &NoEffects),
        Err(Error::Workspace(_))
    ));
    assert_eq!(files(&root.join(".podway")), before);
    let (_, store) = resolver
        .resolve_existing(selector(root), Some(&fresh), deadline())
        .unwrap();
    store.verify_integrity(deadline()).unwrap();
}

#[test]
fn removal_force_and_original_workspace_fence_are_required_for_exact_marker_retry() {
    use podway_engine::direct_start::{
        DirectStartCommandV1, DirectStartRequestV1, start_session_v1,
    };
    use podway_protocol::{SessionStartCommandV1, SessionStartSourceV1, SessionStartV1};
    let root = fixture();
    let old = initialize(root.path());
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    start_session_v1(
        &resolver,
        DirectStartRequestV1 {
            selector: selector(root.path()),
            expected_workspace_id: None,
            request_id: RequestIdV1::new(RESPONSE).unwrap(),
            key: Some(IdempotencyKeyV1::new("start").unwrap()),
            deadline: deadline(),
            command: DirectStartCommandV1::Start(SessionStartCommandV1 {
                start: SessionStartV1 {
                    source: SessionStartSourceV1::Preset {
                        preset: "sw-dev-v2".into(),
                    },
                    expected_procedure_digest: None,
                    task_title: "Active removal authorization".into(),
                    dry_run: false,
                },
                preconditions: None,
            }),
            context_refs: podway_core::ContextRefListV1::empty(),
        },
        &Clock,
        &NativeDirectIdSourceV1,
    )
    .unwrap();
    let before = files(&root.path().join(".podway"));
    assert!(matches!(
        remove_workspace_v1(
            &resolver,
            request(root.path(), "remove", Some(old.clone())),
            &NoEffects
        ),
        Err(Error::ForceRequired)
    ));
    assert_eq!(files(&root.path().join(".podway")), before);
    // Stop immediately after the actual admitted marker, before any deletion.
    let path = root.path().to_path_buf();
    let saved = old.clone();
    let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut input = request(&path, "remove", Some(saved));
        input.force = true;
        remove_workspace_with_boundary_observer_v1(&resolver, input, &Clock, |boundary| {
            if boundary == Boundary::MarkerPublished {
                panic!("owned marker interruption");
            }
        })
    }));
    assert!(interrupted.is_err());
    let marked = files(&root.path().join(".podway"));
    for (expected, force) in [
        (None, true),
        (Some(old.clone()), false),
        (Some(WorkspaceId::new(OTHER).unwrap()), true),
    ] {
        let mut changed = request(root.path(), "remove", expected);
        changed.force = force;
        assert!(remove_workspace_v1(&resolver, changed, &NoEffects).is_err());
        assert_eq!(files(&root.path().join(".podway")), marked);
    }
    let mut exact = request(root.path(), "remove", Some(old.clone()));
    exact.force = true;
    let result = remove_workspace_v1(&resolver, exact, &NoEffects).unwrap();
    assert_eq!(result.as_value()["result"]["workspace_uuid"], old.as_str());
    assert!(!root.path().join(".podway").exists());
}
#[test]
fn reset_all_on_missing_workspace_creates_valid_layout_and_one_generation() {
    let root = fixture();
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    let output = reset_all_v1(
        &resolver,
        request(root.path(), "reset", None),
        &Clock,
        &NativeDirectIdSourceV1,
    )
    .unwrap();
    assert!(validate_daemon_free_document_v1(
        "podway.output/v4",
        output.as_value()
    ));
    assert!(root.path().join(".podway/config.yaml").is_file());
    assert!(root.path().join(".podway/procedures").is_dir());
    assert_eq!(
        std::fs::read_to_string(root.path().join(".podway/.gitignore")).unwrap(),
        "runtime/\n"
    );
    let (_, store) = resolver
        .resolve_existing(selector(root.path()), None, deadline())
        .unwrap();
    store.verify_integrity(deadline()).unwrap();
}

#[test]
fn integ002_home_root_init_and_removal_preserve_separate_user_settings() {
    use podway_engine::integration_settings::read_integration_settings_v1;
    use podway_git::GitResolverContractV1;
    let home = fixture();
    let separate = fixture();
    let user = home.path().join(".config/podway/config.yaml");
    std::fs::create_dir_all(user.parent().unwrap()).unwrap();
    let bytes = b"schema: podway.user-config/v1\nintegrations: {dolgorae: {enabled: true}}\n";
    std::fs::write(&user, bytes).unwrap();
    let id = initialize(home.path());
    assert_eq!(std::fs::read(&user).unwrap(), bytes);
    for root in [home.path(), separate.path()] {
        let git = NativeGitResolverV1::new().resolve(selector(root)).unwrap();
        assert!(
            read_integration_settings_v1(&git, Some(home.path().as_os_str()))
                .unwrap()
                .enabled
        );
    }
    let resolver = DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
    for enabled in [false, true] {
        std::fs::write(
            home.path().join(".podway/config.yaml"),
            format!(
                "schema: podway.workspace/v3\nintegrations: {{dolgorae: {{enabled: {enabled}}}}}\n"
            ),
        )
        .unwrap();
        std::fs::write(&user, b"invalid user settings").unwrap();
        resolver
            .resolve_existing(selector(home.path()), Some(&id), deadline())
            .unwrap();
        let git = NativeGitResolverV1::new()
            .resolve(selector(home.path()))
            .unwrap();
        assert!(read_integration_settings_v1(&git, Some(home.path().as_os_str())).is_err());
    }
    std::fs::write(&user, bytes).unwrap();
    remove_workspace_v1(
        &resolver,
        request(home.path(), "integ002-home-remove", Some(id)),
        &Clock,
    )
    .unwrap();
    assert!(!home.path().join(".podway").exists());
    assert_eq!(std::fs::read(&user).unwrap(), bytes);
    let git = NativeGitResolverV1::new()
        .resolve(selector(home.path()))
        .unwrap();
    assert!(
        read_integration_settings_v1(&git, Some(home.path().as_os_str()))
            .unwrap()
            .enabled
    );
}
