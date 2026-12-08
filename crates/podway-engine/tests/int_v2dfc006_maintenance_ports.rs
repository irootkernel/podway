//! Retained destructive-maintenance predicates through real native direct fixtures.
use super::{
    int_v2dfc006_direct_execution::{Clock, deadline, digest, fixture},
    int_v2dfc006_fixture_ports::STATE_PROCEDURE,
    int_v2dfc006_runtime_ports::{Engine, NoClock},
};
use podway_core::WorkspaceId;
use podway_engine::{
    direct_api::{DirectCommandV1 as D, DirectResponseV1, execute_direct_v1},
    direct_execution::NativeDirectIdSourceV1,
    direct_maintenance::{
        DirectMaintenanceBoundaryV1 as B, DirectMaintenanceRequestV1,
        reset_all_with_boundary_observer_v1,
    },
    workspace::DirectWorkspaceResolverV1,
};
use podway_git::NativeGitResolverV1;
use podway_protocol::RequestIdV1;
use podway_store::IdempotencyKeyV1;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use std::{collections::BTreeMap, os::unix::fs::MetadataExt, path::Path};
fn engine() -> Engine {
    let (temporary, selector, store, _) = fixture();
    Engine {
        temporary,
        selector,
        store,
        resolver: DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest()),
    }
}
fn uuid(engine: &Engine) -> WorkspaceId {
    engine
        .store
        .read(deadline(), |s| Ok(s.binding().workspace_uuid().clone()))
        .unwrap()
}
fn marked_uuid(engine: &Engine) -> WorkspaceId {
    let lease = podway_store::direct_store::ExclusiveMaintenanceLeaseV1::acquire(
        engine.store.layout(),
        deadline(),
        true,
    )
    .unwrap();
    engine
        .store
        .read_under_exclusive_lease(&lease, deadline(), |s| {
            Ok(s.binding().workspace_uuid().clone())
        })
        .unwrap()
}
fn mismatched_selector(engine: &Engine, wrong: WorkspaceId) -> podway_git::WorktreeSelectorV1 {
    let (worktree, _) = engine
        .resolver
        .resolve_candidate(engine.selector.clone())
        .unwrap();
    let identity = worktree.identity();
    let durable = podway_git::DurableWorktreeIdentityV1::new_with_root_directory_fingerprint(
        wrong,
        identity.common_directory_fingerprint().clone(),
        identity.worktree_administration_fingerprint().clone(),
        identity.root_directory_fingerprint().unwrap().clone(),
        identity.last_validated_root().clone(),
    );
    podway_git::WorktreeSelectorV1::new(
        engine.selector.version(),
        Some(durable),
        engine.selector.path().clone(),
    )
    .unwrap()
}
fn files(path: &Path) -> BTreeMap<String, String> {
    fn visit(root: &Path, path: &Path, out: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                visit(root, &path, out);
            } else {
                let bytes = if kind.is_symlink() {
                    std::fs::read_link(&path)
                        .unwrap()
                        .as_os_str()
                        .as_encoded_bytes()
                        .to_vec()
                } else {
                    std::fs::read(&path).unwrap()
                };
                out.insert(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    format!("{:x}", Sha256::digest(&bytes)),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(path, path, &mut out);
    out
}
fn reject(
    engine: &Engine,
    request: podway_engine::direct_api::DirectRequestV1,
    code: &str,
) -> Value {
    let before = files(&engine.temporary.path().join(".podway"));
    let DirectResponseV1::Failure(error) = engine.execute(request, &Clock) else {
        panic!("expected {code}")
    };
    let error = error.into_value();
    assert_eq!(error["code"], code);
    assert_eq!(files(&engine.temporary.path().join(".podway")), before);
    error
}
fn maintenance(engine: &Engine, key: &str) -> DirectMaintenanceRequestV1 {
    DirectMaintenanceRequestV1 {
        selector: engine.selector.clone(),
        expected_workspace_id: Some(uuid(engine)),
        request_id: RequestIdV1::new("00000000-0000-4000-8000-000000000098").unwrap(),
        key: IdempotencyKeyV1::new(key).unwrap(),
        confirmed: true,
        force: false,
        explicit_target: false,
        deadline: deadline(),
    }
}
fn crash(engine: &Engine, action: &str, phase: &str) {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "int_v2dfc006_maintenance::maintenance_crash_child",
            "--nocapture",
        ])
        .env("PODWAY_MAINTENANCE_FIXTURE", engine.temporary.path())
        .env("PODWAY_MAINTENANCE_UUID", uuid(engine).as_str())
        .env("PODWAY_MAINTENANCE_ACTION", action)
        .env("PODWAY_MAINTENANCE_PHASE", phase)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(77),
        "owned {action}/{phase} boundary not reached: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
#[test]
fn missing_registry_reset_crash_boundaries_converge_on_cold_replay() {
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
        let mut engine = engine();
        let old = uuid(&engine);
        let outside = engine.temporary.path().join("preserved.txt");
        std::fs::write(&outside, "retain outside Podway").unwrap();
        crash(&engine, "reset", phase);
        let intent: Value =
            serde_json::from_slice(&std::fs::read(engine.store.layout().intent_marker()).unwrap())
                .unwrap();
        let planned = WorkspaceId::new(intent["workspace_uuid"].as_str().unwrap()).unwrap();
        assert_ne!(planned, old);
        match phase {
            "intent" | "marker" => assert_eq!(marked_uuid(&engine), old),
            "cleared" | "phase" | "before_begin" | "before_outcome" | "before_publication" => {
                assert!(!engine.store.layout().database().exists())
            }
            "after_publication" => assert_eq!(marked_uuid(&engine), planned),
            _ => unreachable!(),
        }
        engine.cold();
        let mut request = engine.request(D::WorkspaceResetAll { confirmed: true }, "reset");
        request.expected_workspace_id = Some(old);
        let output = engine.output(engine.execute(request.clone(), &NoClock));
        assert_eq!(output["workspace"]["uuid"], planned.as_str());
        assert!(!engine.store.layout().reset_marker().exists());
        assert!(!engine.store.layout().intent_marker().exists());
        engine.cold();
        assert_eq!(engine.output(engine.execute(request, &NoClock)), output);
        assert_eq!(uuid(&engine), planned);
        assert_eq!(
            engine.success(D::WorkspaceDoctor { deep: true }, "doctor")["result"]["healthy"],
            true
        );
        assert_eq!(
            std::fs::read_to_string(outside).unwrap(),
            "retain outside Podway"
        );
        assert!(engine.temporary.path().join(".git").is_dir());
    }
}
#[test]
fn every_removal_crash_boundary_converges_on_cold_replay() {
    for phase in ["intent", "marker", "cleared", "phase", "final"] {
        let mut engine = engine();
        let old = uuid(&engine);
        let outside = engine.temporary.path().join("preserved.txt");
        std::fs::write(&outside, "retain outside Podway").unwrap();
        crash(&engine, "remove", phase);
        engine.cold();
        let mut request = engine.request(
            D::WorkspaceRemove {
                confirmed: true,
                force: false,
                explicit_target: false,
            },
            "remove",
        );
        request.expected_workspace_id = Some(old.clone());
        let output = engine.output(engine.execute(request, &NoClock));
        assert_eq!(output["result"]["workspace_uuid"], old.as_str());
        assert_eq!(output["result"]["already_absent"], false);
        assert!(!engine.temporary.path().join(".podway").exists());
        assert!(engine.temporary.path().join(".git").is_dir());
        assert_eq!(
            std::fs::read_to_string(outside).unwrap(),
            "retain outside Podway"
        );
    }
}
#[test]
fn confirmed_reset_all_recovers_a_store_when_the_registry_entry_is_missing() {
    // There is no direct registry; a local authoritative Store is sufficient.
    let mut engine = engine();
    let old = uuid(&engine);
    let mut request = engine.request(D::WorkspaceResetAll { confirmed: true }, "reset");
    request.expected_workspace_id = Some(old.clone());
    let once = engine.output(engine.execute(request.clone(), &Clock));
    let new = WorkspaceId::new(once["workspace"]["uuid"].as_str().unwrap()).unwrap();
    assert_ne!(new, old);
    engine.cold();
    assert_eq!(engine.output(engine.execute(request, &NoClock)), once);
    assert_eq!(
        engine.success(D::WorkspaceShow, "show")["workspace"]["uuid"],
        new.as_str()
    );
    assert_eq!(
        engine.success(D::WorkspaceDoctor { deep: true }, "doctor")["result"]["healthy"],
        true
    );
}
#[test]
fn confirmed_unfenced_reset_recovers_a_copied_store_but_fenced_reset_refuses() {
    let source = engine();
    let mut target = engine();
    let old = uuid(&source);
    // An actual copied Store in an unrelated native Git root has foreign fingerprints.
    std::fs::copy(
        source.store.layout().database(),
        target.store.layout().database(),
    )
    .unwrap();
    let mut fenced = target.request(D::WorkspaceResetAll { confirmed: true }, "foreign-root");
    fenced.expected_workspace_id = Some(old.clone());
    reject(&target, fenced, "WORKSPACE_ID_CONFLICT");
    assert!(!target.store.layout().reset_marker().exists());
    assert!(!target.store.layout().intent_marker().exists());
    let request = target.request(D::WorkspaceResetAll { confirmed: true }, "foreign-root");
    let once = target.output(target.execute(request.clone(), &Clock));
    assert_ne!(once["workspace"]["uuid"], old.as_str());
    target.cold();
    assert_eq!(target.output(target.execute(request, &NoClock)), once);
    assert_eq!(
        target.success(D::WorkspaceDoctor { deep: true }, "doctor")["result"]["healthy"],
        true
    );
    assert!(
        target
            .store
            .read(deadline(), |snapshot| snapshot
                .outcome(&IdempotencyKeyV1::new("init").unwrap()))
            .unwrap()
            .is_none()
    );
}
#[test]
fn reset_rejects_a_local_store_uuid_registered_at_another_root_before_deletion() {
    // The registry conflict is retired. Preserve the actual local UUID fence and no deletion.
    let engine = engine();
    let mut request = engine.request(D::WorkspaceResetAll { confirmed: true }, "wrong-uuid");
    request.expected_workspace_id =
        Some(WorkspaceId::new("00000000-0000-4000-8000-000000049999").unwrap());
    reject(&engine, request, "WORKSPACE_UUID_MISMATCH");
    assert!(!engine.store.layout().reset_marker().exists());
}
#[test]
fn reset_all_recovers_when_full_store_openability_fails_internal_codec() {
    let mut engine = Engine::new(STATE_PROCEDURE);
    let old = uuid(&engine);
    podway_store::test_support::corrupt_current_session_cursor(&engine.store.layout().database())
        .unwrap();
    assert_eq!(
        engine.success(D::WorkspaceDoctor { deep: true }, "diagnose")["result"]["healthy"],
        false
    );
    let mut request = engine.request(D::WorkspaceResetAll { confirmed: true }, "codec-reset");
    request.expected_workspace_id = Some(old.clone());
    let once = engine.output(engine.execute(request.clone(), &Clock));
    let new = once["workspace"]["uuid"].as_str().unwrap();
    assert_ne!(new, old.as_str());
    engine.cold();
    assert_eq!(
        engine.success(D::WorkspaceShow, "show")["workspace"]["uuid"],
        new
    );
    assert_eq!(
        engine.success(D::WorkspaceDoctor { deep: true }, "doctor")["result"]["healthy"],
        true
    );
    assert_eq!(engine.output(engine.execute(request, &NoClock)), once);
    assert!(
        engine
            .store
            .read(deadline(), |s| s.current_graph())
            .unwrap()
            .is_none()
    );
    assert!(
        engine
            .store
            .read(deadline(), |s| s
                .outcome(&IdempotencyKeyV1::new("start").unwrap()))
            .unwrap()
            .is_none()
    );
}
#[test]
fn v2cut_legacy_schema_v3_rejects_then_confirmed_reset_all_replaces_and_cold_reopens() {
    use podway_store::test_support::legacy_fixture::{LegacyHeaderV1, write_legacy_store_v1};
    let mut engine = engine();
    let runtime = engine.store.layout().runtime_directory();
    let backup = engine.temporary.path().join("initial-runtime");
    std::fs::rename(&runtime, &backup).unwrap();
    std::fs::create_dir(&runtime).unwrap();
    let staging = engine.temporary.path().join("legacy-staging");
    std::fs::create_dir(&staging).unwrap();
    write_legacy_store_v1(&staging, &runtime, 3, LegacyHeaderV1::WalOnly).unwrap();
    let before = files(&runtime);
    let DirectResponseV1::Failure(error) =
        engine.execute(engine.request(D::WorkspaceShow, "legacy-show"), &Clock)
    else {
        panic!("legacy state must reject")
    };
    assert_eq!(
        error.into_value()["code"],
        "LEGACY_RUNTIME_STATE_UNSUPPORTED"
    );
    assert_eq!(files(&runtime), before);
    let request = engine.request(D::WorkspaceResetAll { confirmed: true }, "legacy-reset");
    let once = engine.output(engine.execute(request.clone(), &Clock));
    engine.cold();
    assert_eq!(
        engine.success(D::WorkspaceShow, "show")["workspace"]["uuid"],
        once["workspace"]["uuid"]
    );
    assert_eq!(
        engine.success(D::WorkspaceDoctor { deep: true }, "doctor")["result"]["healthy"],
        true
    );
    assert_eq!(engine.output(engine.execute(request, &NoClock)), once);
    let lookup = engine.success(
        D::OutcomeLookup {
            key: IdempotencyKeyV1::new("legacy-reset").unwrap(),
        },
        "lookup",
    );
    assert_eq!(lookup["result"]["found"], true);
    assert_eq!(lookup["result"]["outcome"]["response"], once);
}
#[test]
fn confirmed_unfenced_removal_reports_a_present_invalid_store_without_adopting_its_uuid() {
    let source = engine();
    let mut target = engine();
    let old = uuid(&source);
    std::fs::copy(
        source.store.layout().database(),
        target.store.layout().database(),
    )
    .unwrap();
    for command in [
        D::WorkspaceResetAll { confirmed: true },
        D::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: false,
        },
    ] {
        let mut fenced = target.request(command, "selector-fenced");
        fenced.selector = mismatched_selector(&target, old.clone());
        assert!(fenced.expected_workspace_id.is_none());
        reject(&target, fenced, "WORKSPACE_ID_CONFLICT");
    }
    let request = target.request(
        D::WorkspaceRemove {
            confirmed: true,
            force: false,
            explicit_target: false,
        },
        "invalid-remove",
    );
    let once = target.output(target.execute(request.clone(), &Clock));
    assert!(once["result"]["workspace_uuid"].is_null());
    assert_eq!(once["result"]["podway_directory_removed"], true);
    assert_eq!(once["result"]["already_absent"], false);
    assert!(!target.temporary.path().join(".podway").exists());
    assert!(target.temporary.path().join(".git").exists());
    assert_eq!(uuid(&source), old);
    target.cold();
    let absent = target.output(target.execute(request, &Clock));
    assert!(absent["result"]["workspace_uuid"].is_null());
    assert_eq!(absent["result"]["podway_directory_removed"], false);
    assert_eq!(absent["result"]["already_absent"], true);
}
#[test]
fn invalid_unfenced_removal_marker_survives_crash_and_requires_exact_retry() {
    let source = engine();
    let mut engine = engine();
    let old = uuid(&engine);
    std::fs::copy(
        source.store.layout().database(),
        engine.store.layout().database(),
    )
    .unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "int_v2dfc006_maintenance::maintenance_crash_child",
            "--nocapture",
        ])
        .env("PODWAY_MAINTENANCE_FIXTURE", engine.temporary.path())
        .env("PODWAY_MAINTENANCE_UUID", old.as_str())
        .env("PODWAY_MAINTENANCE_ACTION", "remove")
        .env("PODWAY_MAINTENANCE_PHASE", "marker")
        .env("PODWAY_MAINTENANCE_UNFENCED", "1")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(77), "{output:?}");
    let marker: Value =
        serde_json::from_slice(&std::fs::read(engine.store.layout().removal_marker()).unwrap())
            .unwrap();
    assert!(marker["workspace_uuid"].is_null());
    engine.cold();
    reject(
        &engine,
        engine.request(
            D::WorkspaceRemove {
                confirmed: true,
                force: false,
                explicit_target: false,
            },
            "wrong-key",
        ),
        "WORKSPACE_MAINTENANCE",
    );
    let result = engine.output(engine.execute(
        engine.request(
            D::WorkspaceRemove {
                confirmed: true,
                force: false,
                explicit_target: false,
            },
            "remove",
        ),
        &NoClock,
    ));
    assert!(result["result"]["workspace_uuid"].is_null());
    assert_eq!(result["result"]["already_absent"], false);
    assert_eq!(result["result"]["podway_directory_removed"], true);
    assert!(!engine.temporary.path().join(".podway").exists());
    assert!(engine.temporary.path().join(".git").is_dir());
}

#[test]
fn invalid_unfenced_recovery_does_not_override_a_shared_lease_or_foreign_intent() {
    use podway_store::direct_store::SharedMaintenanceLeaseV1;
    for foreign_intent in [false, true] {
        let source = engine();
        let engine = engine();
        let mut original = maintenance(&engine, "owned-intent");
        original.expected_workspace_id = None;
        let shared = if foreign_intent {
            None
        } else {
            Some(SharedMaintenanceLeaseV1::acquire(engine.store.layout(), deadline()).unwrap())
        };
        std::fs::copy(
            source.store.layout().database(),
            engine.store.layout().database(),
        )
        .unwrap();
        if foreign_intent {
            let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                reset_all_with_boundary_observer_v1(
                    &engine.resolver,
                    original,
                    &Clock,
                    &NativeDirectIdSourceV1,
                    |boundary| {
                        if boundary == B::IntentPublished {
                            panic!("interrupt at owned intent");
                        }
                    },
                )
                .unwrap();
            }));
            assert!(interrupted.is_err());
            assert!(engine.store.layout().intent_marker().exists());
        }
        for command in [
            D::WorkspaceResetAll { confirmed: true },
            D::WorkspaceRemove {
                confirmed: true,
                force: false,
                explicit_target: false,
            },
        ] {
            let mut request = engine.request(command, "foreign-request");
            request.deadline = std::time::Instant::now();
            request.timeout_ms = 0;
            reject(&engine, request, "WORKSPACE_MAINTENANCE");
        }
        drop(shared);
    }
}

#[test]
fn unfenced_valid_active_removal_still_requires_force_without_effects() {
    let engine = Engine::new(STATE_PROCEDURE);
    reject(
        &engine,
        engine.request(
            D::WorkspaceRemove {
                confirmed: true,
                force: false,
                explicit_target: false,
            },
            "no-force",
        ),
        "REQUEST_INVALID",
    );
}

#[test]
fn confirmed_removal_deletes_only_podway_and_converges_on_replay() {
    let mut engine = engine();
    let old = uuid(&engine);
    let outside = engine.temporary.path().join("preserved.txt");
    std::fs::write(&outside, "preserve the Git worktree\n").unwrap();
    let custom = engine
        .temporary
        .path()
        .join(".podway/custom/procedure.yaml");
    std::fs::create_dir_all(custom.parent().unwrap()).unwrap();
    std::fs::write(&custom, "schema: custom\n").unwrap();
    std::os::unix::fs::symlink(
        &outside,
        engine.temporary.path().join(".podway/outside-link"),
    )
    .unwrap();
    let mut request = engine.request(
        D::WorkspaceRemove {
            confirmed: true,
            force: true,
            explicit_target: false,
        },
        "remove",
    );
    request.expected_workspace_id = Some(old.clone());
    let once = engine.output(engine.execute(request.clone(), &Clock));
    assert_eq!(once["result"]["workspace_uuid"], old.as_str());
    assert_eq!(once["result"]["podway_directory_removed"], true);
    assert_eq!(once["result"]["already_absent"], false);
    assert!(!engine.temporary.path().join(".podway").exists());
    assert!(engine.temporary.path().join(".git").exists());
    assert_eq!(
        std::fs::read_to_string(&outside).unwrap(),
        "preserve the Git worktree\n"
    );
    engine.cold();
    let absent = engine.output(engine.execute(request, &Clock));
    assert!(absent["result"]["workspace_uuid"].is_null());
    assert_eq!(absent["result"]["podway_directory_removed"], false);
    assert_eq!(absent["result"]["already_absent"], true);
    let new = engine.success(
        D::WorkspaceInit {
            repair: false,
            workspace_kind: podway_core::WorkspaceKindV1::GitWorktree,
        },
        "reinitialize",
    );
    assert_ne!(new["workspace"]["uuid"], old.as_str());
}
#[test]
fn uuid_mismatch_rejects_removal_without_mutation() {
    let engine = engine();
    let wrong = WorkspaceId::new("00000000-0000-4000-8000-000000049999").unwrap();
    for selector_fence in [false, true] {
        let mut request = engine.request(
            D::WorkspaceRemove {
                confirmed: true,
                force: true,
                explicit_target: false,
            },
            "wrong-remove",
        );
        if selector_fence {
            request.selector = mismatched_selector(&engine, wrong.clone());
        } else {
            request.expected_workspace_id = Some(wrong.clone());
        }
        reject(&engine, request, "WORKSPACE_UUID_MISMATCH");
        assert!(engine.store.layout().database().is_file());
    }
}
#[test]
fn markerless_residual_exclusion_expires_without_recreating_names_and_then_converges() {
    let engine = engine();
    let old = uuid(&engine);
    engine.success(
        D::WorkspaceRemove {
            confirmed: true,
            force: true,
            explicit_target: false,
        },
        "remove-initial",
    );
    let podway = engine.temporary.path().join(".podway");
    let runtime = podway.join("runtime");
    std::fs::create_dir_all(&runtime).unwrap();
    let holder = std::fs::File::open(&runtime).unwrap();
    holder.try_lock().unwrap();
    let before = std::fs::metadata(&runtime).unwrap();
    let mut request = engine.request(
        D::WorkspaceRemove {
            confirmed: true,
            force: true,
            explicit_target: false,
        },
        "remove-residual",
    );
    request.expected_workspace_id = Some(old);
    request.deadline = std::time::Instant::now() + std::time::Duration::from_millis(30);
    let started = std::time::Instant::now();
    let error = reject(&engine, request.clone(), "WORKSPACE_MAINTENANCE");
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(error["exit_code"], 4);
    assert_eq!(error["details"]["boundary"], "maintenance_lock");
    assert_eq!(error["details"]["recovery"]["action"], "diagnose_writer");
    assert_eq!(error["details"]["recovery"]["command"], "version");
    let after = std::fs::metadata(&runtime).unwrap();
    assert_eq!((before.dev(), before.ino()), (after.dev(), after.ino()));
    assert_eq!(std::fs::read_dir(&runtime).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(&podway).unwrap().count(), 1);
    drop(holder);
    request.deadline = deadline();
    let removed = engine.output(engine.execute(request, &Clock));
    assert_eq!(removed["result"]["already_absent"], true);
    assert_eq!(removed["result"]["podway_directory_removed"], true);
    assert!(!podway.exists());
}

#[test]
fn markerless_residual_converges_only_when_descriptor_verified_empty() {
    let engine = engine();
    let old = uuid(&engine);
    engine.success(
        D::WorkspaceRemove {
            confirmed: true,
            force: true,
            explicit_target: false,
        },
        "remove-initial",
    );
    let podway = engine.temporary.path().join(".podway");
    std::fs::create_dir_all(podway.join("empty/leaf")).unwrap();
    let mut request = engine.request(
        D::WorkspaceRemove {
            confirmed: true,
            force: true,
            explicit_target: false,
        },
        "remove-residual",
    );
    request.expected_workspace_id = Some(old);
    let empty = engine.output(engine.execute(request.clone(), &Clock));
    assert_eq!(empty["result"]["already_absent"], true);
    assert_eq!(empty["result"]["podway_directory_removed"], true);
    assert!(!podway.exists());
    std::fs::create_dir(&podway).unwrap();
    std::fs::write(podway.join("ambiguous"), "retain without marker").unwrap();
    reject(&engine, request, "WORKSPACE_PATH_UNSAFE");
    assert_eq!(
        std::fs::read_to_string(podway.join("ambiguous")).unwrap(),
        "retain without marker"
    );
}

#[test]
fn concurrent_runtime_absent_residual_removals_converge_without_successor() {
    use podway_engine::direct_maintenance::remove_workspace_with_boundary_observer_v1;
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;

    for (case, boundary, nested, ambiguous_child) in [
        ("open-use", B::ResidualClassified, false, false),
        ("held-root", B::ResidualInspected, false, false),
        (
            "active-child",
            B::ResidualChildOpened { depth: 1 },
            true,
            true,
        ),
        (
            "final-unlink",
            B::BeforeResidualDirectoryRemoval { depth: 0 },
            false,
            false,
        ),
        ("nested-whole-target", B::ResidualInspected, true, false),
    ] {
        let engine = engine();
        let winner_request = maintenance(&engine, "residual-winner");
        let loser_request = maintenance(&engine, "residual-loser");
        engine.success(
            D::WorkspaceRemove {
                confirmed: true,
                force: true,
                explicit_target: false,
            },
            "remove-initial",
        );
        let podway = engine.temporary.path().join(".podway");
        std::fs::create_dir_all(if nested {
            podway.join("empty")
        } else {
            podway.clone()
        })
        .unwrap();
        let (ready_tx, ready_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            ready_rx.recv_timeout(Duration::from_secs(20)).unwrap();
            let resolver =
                DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
            let release_rx = Mutex::new(release_rx);
            let paused_tx = done_tx.clone();
            let result = remove_workspace_with_boundary_observer_v1(
                &resolver,
                winner_request,
                &Clock,
                move |b| {
                    if ambiguous_child && b == (B::BeforeResidualDirectoryRemoval { depth: 0 }) {
                        paused_tx.send(()).unwrap();
                        release_rx
                            .lock()
                            .unwrap()
                            .recv_timeout(Duration::from_secs(20))
                            .unwrap();
                    }
                },
            );
            if !ambiguous_child {
                done_tx.send(()).unwrap();
            }
            result
        });
        let done_rx = Mutex::new(done_rx);
        let result = remove_workspace_with_boundary_observer_v1(
            &engine.resolver,
            loser_request.clone(),
            &Clock,
            move |b| {
                if b == boundary {
                    ready_tx.send(()).unwrap();
                    done_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(20))
                        .unwrap();
                }
            },
        );
        // A missing child in a surviving original parent has no native unlink
        // proof on this filesystem. Retain refusal instead of adopting absence.
        let retained_parent =
            ambiguous_child.then(|| (podway.is_dir(), std::fs::read_dir(&podway).unwrap().count()));
        let _ = release_tx.send(());
        let winner = worker.join().unwrap().unwrap();
        assert_eq!(
            winner.as_value()["result"]["already_absent"],
            true,
            "{case}"
        );
        assert_eq!(
            winner.as_value()["result"]["podway_directory_removed"],
            true,
            "{case}"
        );
        if ambiguous_child {
            assert_eq!(retained_parent, Some((true, 0)), "{case}");
            let error = residual_public_error(result.unwrap_err(), &loser_request);
            assert_eq!(error["code"], "WORKSPACE_STATE_UNREADABLE", "{case}");
            assert_eq!(error["exit_code"], 5);
            assert_eq!(error["retryable"], false);
        } else {
            let loser = result.expect("same original whole-target disappearance converges");
            assert_eq!(loser.as_value()["result"]["already_absent"], true, "{case}");
            assert_eq!(
                loser.as_value()["result"]["podway_directory_removed"],
                false,
                "{case}"
            );
            assert_eq!(
                loser.as_value()["result"]["workspace_uuid"],
                Value::Null,
                "{case}"
            );
        }
        assert!(!podway.exists(), "{case}");
    }
}
fn residual_public_error(
    error: podway_engine::direct_maintenance::DirectMaintenanceErrorV1,
    request: &DirectMaintenanceRequestV1,
) -> Value {
    podway_engine::direct_error::render_direct_error_v1(
        &podway_engine::direct_execution::DirectExecutionErrorV1::Maintenance(error),
        &podway_engine::direct_error::DirectErrorContextV1 {
            request_id: request.request_id.clone(),
            command: podway_protocol::CommandNameV1::new("workspace.remove").unwrap(),
            observed_at: podway_protocol::Rfc3339MillisV1::new("2023-11-14T22:13:20.000Z").unwrap(),
            idempotency_key: Some(request.key.clone()),
            timeout_ms: 5000,
            generation: podway_protocol::ContractGenerationV1::Generation1,
            successor_store: false,
            directory_target: false,
            maintenance: None,
        },
    )
    .unwrap()
    .into_value()
}

// Snapshot names, physical identities and bytes without following symlinks.
type ResidualImage = BTreeMap<std::path::PathBuf, (u64, u64, u32, Option<Vec<u8>>)>;
fn residual_image(root: &Path) -> ResidualImage {
    fn visit(root: &Path, path: &Path, image: &mut ResidualImage) {
        let m = std::fs::symlink_metadata(path).unwrap();
        let bytes = if m.is_file() {
            Some(std::fs::read(path).unwrap())
        } else if m.file_type().is_symlink() {
            Some(
                std::fs::read_link(path)
                    .unwrap()
                    .as_os_str()
                    .as_encoded_bytes()
                    .to_vec(),
            )
        } else {
            None
        };
        image.insert(
            path.strip_prefix(root).unwrap().to_path_buf(),
            (m.dev(), m.ino(), m.mode(), bytes),
        );
        if m.is_dir() {
            for entry in std::fs::read_dir(path).unwrap() {
                visit(root, &entry.unwrap().path(), image);
            }
        }
    }
    let mut image = BTreeMap::new();
    visit(root, root, &mut image);
    image
}

#[test]
fn residual_removal_preserves_fresh_init_and_changed_ancestry() {
    use podway_engine::{
        direct_maintenance::{remove_workspace_v1, remove_workspace_with_boundary_observer_v1},
        direct_workspace::{
            DirectWorkspaceMutationRequestV1, initialize_workspace_with_boundary_observer_v1,
        },
    };
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    for (case, boundary) in [
        ("fresh-parent", B::ResidualClassified),
        ("fresh-runtime", B::ResidualClassified),
        ("empty-parent", B::ResidualInspected),
        ("root", B::ResidualInspected),
        ("git", B::ResidualInspected),
        ("moved-child", B::ResidualChildOpened { depth: 1 }),
        ("replaced-child", B::ResidualChildOpened { depth: 1 }),
        ("symlink-child", B::ResidualChildOpened { depth: 1 }),
        ("unknown", B::BeforeResidualDirectoryRemoval { depth: 0 }),
        ("config", B::BeforeResidualDirectoryRemoval { depth: 0 }),
        ("empty-runtime", B::ResidualClassified),
    ] {
        let engine = engine();
        let old = uuid(&engine);
        let request = maintenance(&engine, "old-residual");
        let winner_request = maintenance(&engine, "winner");
        let init_request = DirectWorkspaceMutationRequestV1 {
            selector: engine.selector.clone(),
            expected_workspace_id: None,
            request_id: request.request_id.clone(),
            key: IdempotencyKeyV1::new("fresh-init").unwrap(),
            deadline: deadline(),
        };
        engine.success(
            D::WorkspaceRemove {
                confirmed: true,
                force: true,
                explicit_target: false,
            },
            "remove-initial",
        );
        let root = engine.temporary.path().to_path_buf();
        let podway = root.join(".podway");
        let child_case = case.ends_with("child");
        std::fs::create_dir_all(if child_case {
            podway.join("child")
        } else {
            podway.clone()
        })
        .unwrap();
        let outside = tempfile::tempdir().unwrap();
        let worker_root = root.clone();
        let worker_outside = outside.path().to_path_buf();
        let (start_tx, start_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            start_rx.recv_timeout(Duration::from_secs(20)).unwrap();
            let resolver =
                DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest());
            let podway = worker_root.join(".podway");
            let release_rx = Mutex::new(release_rx);
            if matches!(case, "fresh-parent" | "fresh-runtime") {
                if case == "fresh-parent" {
                    remove_workspace_v1(&resolver, winner_request, &Clock).unwrap();
                }
                let observed_root = worker_root.clone();
                let observed_outside = worker_outside.clone();
                let paused_tx = ready_tx.clone();
                let output = initialize_workspace_with_boundary_observer_v1(&resolver, init_request, false, &Clock, &NativeDirectIdSourceV1, move |b| {
                    if case == "fresh-runtime" && b == podway_store::direct_store::DirectTransactionBoundaryV1::BeforeMaintenancePublication {
                        paused_tx.send((residual_image(&observed_root), residual_image(&observed_outside))).unwrap();
                        release_rx.lock().unwrap().recv_timeout(Duration::from_secs(20)).unwrap();
                    }
                }).unwrap();
                if case == "fresh-parent" {
                    ready_tx
                        .send((
                            residual_image(&worker_root),
                            residual_image(&worker_outside),
                        ))
                        .unwrap();
                }
                Some(output)
            } else {
                match case {
                    "empty-parent" => {
                        std::fs::rename(&podway, worker_outside.join("original-podway")).unwrap();
                        std::fs::create_dir(&podway).unwrap();
                    }
                    "root" => {
                        std::fs::rename(&worker_root, worker_outside.join("original-root"))
                            .unwrap();
                        std::fs::create_dir(&worker_root).unwrap();
                    }
                    "git" => {
                        std::fs::rename(
                            worker_root.join(".git"),
                            worker_outside.join("original-git"),
                        )
                        .unwrap();
                        std::fs::create_dir(worker_root.join(".git")).unwrap();
                    }
                    "moved-child" | "replaced-child" | "symlink-child" => {
                        let original = worker_outside.join("original-child");
                        std::fs::rename(podway.join("child"), &original).unwrap();
                        // Any traversal of the moved original would now encounter
                        // data outside the original ancestry; preserve it exactly.
                        std::fs::write(original.join("outside-data"), b"do not traverse").unwrap();
                        if case == "replaced-child" {
                            std::fs::create_dir(podway.join("child")).unwrap();
                        }
                        if case == "symlink-child" {
                            std::os::unix::fs::symlink(&original, podway.join("child")).unwrap();
                        }
                    }
                    "unknown" => {
                        std::fs::write(podway.join("unknown"), b"preserve late bytes").unwrap()
                    }
                    "config" => {
                        std::fs::write(podway.join("config.toml"), b"preserve late config").unwrap()
                    }
                    "empty-runtime" => std::fs::create_dir(podway.join("runtime")).unwrap(),
                    _ => unreachable!(),
                }
                ready_tx
                    .send((
                        residual_image(&worker_root),
                        residual_image(&worker_outside),
                    ))
                    .unwrap();
                None
            }
        });
        let before = Arc::new(Mutex::new(None));
        let saved = Arc::clone(&before);
        let ready_rx = Mutex::new(ready_rx);
        let result = remove_workspace_with_boundary_observer_v1(
            &engine.resolver,
            request.clone(),
            &NoClock,
            move |b| {
                if b == boundary {
                    start_tx.send(()).unwrap();
                    *saved.lock().unwrap() = Some(
                        ready_rx
                            .lock()
                            .unwrap()
                            .recv_timeout(Duration::from_secs(20))
                            .unwrap(),
                    );
                }
            },
        );
        // Capture while native init is still paused, then release and join it
        // before assertions. Its later admitted publication is an allowed effect.
        let after = (residual_image(&root), residual_image(outside.path()));
        let _ = release_tx.send(());
        let fresh = worker.join().unwrap();
        let error = residual_public_error(result.unwrap_err(), &request);
        assert_eq!(
            error["code"],
            if matches!(case, "moved-child" | "unknown" | "config") {
                "WORKSPACE_STATE_UNREADABLE"
            } else {
                "WORKSPACE_PATH_UNSAFE"
            },
            "{case}"
        );
        assert_eq!(error["exit_code"], 5, "{case}");
        assert_eq!(error["retryable"], false, "{case}");
        assert_eq!(
            before.lock().unwrap().as_ref().unwrap(),
            &after,
            "{case}: preserve names, inode and bytes"
        );
        if let Some(fresh) = fresh {
            let new_uuid =
                WorkspaceId::new(fresh.as_value()["workspace"]["uuid"].as_str().unwrap()).unwrap();
            assert_ne!(old, new_uuid, "{case}");
            let mut retry = engine.request(
                D::WorkspaceRemove {
                    confirmed: true,
                    force: true,
                    explicit_target: false,
                },
                "old-residual",
            );
            retry.expected_workspace_id = Some(old);
            reject(&engine, retry, "WORKSPACE_UUID_MISMATCH");
            let (_, store) = engine
                .resolver
                .resolve_existing(engine.selector.clone(), Some(&new_uuid), deadline())
                .unwrap();
            store.verify_integrity(deadline()).unwrap();
        }
        if case == "root" {
            std::fs::remove_dir(&root).unwrap();
            std::fs::rename(outside.path().join("original-root"), &root).unwrap();
        }
    }
}

#[test]
fn residual_repopulation_before_child_removal_preserves_complete_namespace() {
    use podway_engine::direct_maintenance::remove_workspace_with_boundary_observer_v1;
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;

    for name in ["unknown", "config.toml"] {
        let engine = engine();
        let request = maintenance(&engine, "repopulated-residual");
        engine.success(
            D::WorkspaceRemove {
                confirmed: true,
                force: true,
                explicit_target: false,
            },
            "remove-initial",
        );
        let podway = engine.temporary.path().join(".podway");
        std::fs::create_dir_all(podway.join("child")).unwrap();
        let worker_path = podway.clone();
        let (start_tx, start_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            start_rx.recv_timeout(Duration::from_secs(20)).unwrap();
            std::fs::write(
                worker_path.join(name),
                b"retain original child and late contents",
            )
            .unwrap();
            done_tx.send(residual_image(&worker_path)).unwrap();
        });
        let before = std::sync::Arc::new(Mutex::new(None));
        let saved = std::sync::Arc::clone(&before);
        let done_rx = Mutex::new(done_rx);
        let result = remove_workspace_with_boundary_observer_v1(
            &engine.resolver,
            request.clone(),
            &NoClock,
            move |b| {
                if b == B::ResidualInspected {
                    start_tx.send(()).unwrap();
                    *saved.lock().unwrap() = Some(
                        done_rx
                            .lock()
                            .unwrap()
                            .recv_timeout(Duration::from_secs(20))
                            .unwrap(),
                    );
                }
            },
        );
        worker.join().unwrap();
        assert_eq!(
            before.lock().unwrap().as_ref().unwrap(),
            &residual_image(&podway),
            "{name}: reject repopulation before deleting any original child"
        );
        let error = residual_public_error(result.unwrap_err(), &request);
        assert_eq!(error["code"], "WORKSPACE_PATH_UNSAFE");
        assert_eq!(error["exit_code"], 5);
        assert_eq!(error["retryable"], false);
    }
}

#[test]
fn reset_marker_resume_accepts_an_exact_root_with_detached_git_identity() {
    let engine = engine();
    let database = engine.store.layout().database();
    let request = maintenance(&engine, "detached-resume");
    let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        reset_all_with_boundary_observer_v1(
            &engine.resolver,
            request.clone(),
            &Clock,
            &NativeDirectIdSourceV1,
            |b| {
                if b == B::MarkerPublished {
                    panic!("owned marker interruption");
                }
            },
        )
    }));
    assert!(interrupted.is_err());
    podway_store::test_support::detach_git_identity(&database).unwrap();
    let mut retry = engine.request(D::WorkspaceResetAll { confirmed: true }, "detached-resume");
    retry.expected_workspace_id = request.expected_workspace_id;
    let output =
        execute_direct_v1(&engine.resolver, retry, &Clock, &NativeDirectIdSourceV1).unwrap();
    let DirectResponseV1::Success(output) = output else {
        panic!("exact reset retry rejected");
    };
    let output = output.as_value();
    assert_eq!(output["result"]["reset"], true);
    assert_eq!(
        engine.success(D::WorkspaceDoctor { deep: true }, "doctor")["result"]["healthy"],
        true
    );
}
#[test]
fn reset_rechecks_initially_absent_marker_uuids_after_marker_publication() {
    // No registry is involved. Preserve the required post-publication native root identity fence.
    let engine = engine();
    let request = maintenance(&engine, "post-marker");
    let database = engine.store.layout().database();
    let before = std::fs::metadata(&database).unwrap();
    let root = engine.temporary.path().to_path_buf();
    let moved = root.join("original-git");
    let saved_root = root.clone();
    let result = reset_all_with_boundary_observer_v1(
        &engine.resolver,
        request,
        &Clock,
        &NativeDirectIdSourceV1,
        move |b| {
            if b == B::MarkerPublished {
                std::fs::rename(saved_root.join(".git"), &moved).unwrap();
                assert!(
                    std::process::Command::new("git")
                        .args(["init", "--quiet"])
                        .arg(&saved_root)
                        .status()
                        .unwrap()
                        .success()
                );
            }
        },
    );
    assert!(
        result.is_err(),
        "a post-marker foreign Git identity must reject before destroying the predecessor"
    );
    let after = std::fs::metadata(&database).unwrap();
    assert_eq!(after.dev(), before.dev());
    assert_eq!(after.ino(), before.ino());
    assert!(engine.store.layout().reset_marker().exists());
    assert!(root.join("original-git").is_dir());
}

#[test]
fn maintenance_identity_fences_preserve_valid_and_invalid_store_admission() {
    use podway_engine::workspace::{workspace_identity_fences_v1, workspace_request_is_fenced_v1};
    for invalid in [false, true] {
        for remove in [false, true] {
            for (explicit, selected) in [(0, 0), (1, 0), (0, 1), (1, 1), (2, 0), (0, 2), (1, 2)] {
                let source = engine();
                let engine = engine();
                let actual = uuid(&engine);
                let wrong = WorkspaceId::new("00000000-0000-4000-8000-000000049999").unwrap();
                assert_ne!(actual, wrong);
                let command = if remove {
                    D::WorkspaceRemove {
                        confirmed: true,
                        force: false,
                        explicit_target: false,
                    }
                } else {
                    D::WorkspaceResetAll { confirmed: true }
                };
                let mut request = engine.request(command, "maintenance-fences");
                request.expected_workspace_id = match explicit {
                    0 => None,
                    1 => Some(actual.clone()),
                    _ => Some(wrong.clone()),
                };
                if selected != 0 {
                    request.selector =
                        mismatched_selector(&engine, if selected == 1 { actual } else { wrong });
                }
                let fenced = explicit != 0 || selected != 0;
                assert_eq!(
                    workspace_request_is_fenced_v1(
                        request.expected_workspace_id.as_ref(),
                        &request.selector
                    ),
                    fenced
                );
                assert_eq!(
                    workspace_identity_fences_v1(
                        request.expected_workspace_id.as_ref(),
                        &request.selector
                    )
                    .count(),
                    usize::from(explicit != 0) + usize::from(selected != 0)
                );
                if invalid {
                    std::fs::copy(
                        source.store.layout().database(),
                        engine.store.layout().database(),
                    )
                    .unwrap();
                }
                if invalid && fenced {
                    reject(&engine, request, "WORKSPACE_ID_CONFLICT");
                } else if !invalid && (explicit == 2 || selected == 2) {
                    reject(&engine, request, "WORKSPACE_UUID_MISMATCH");
                } else {
                    let once = engine.output(engine.execute(request, &Clock));
                    if remove {
                        assert_eq!(once["result"]["podway_directory_removed"], true);
                        assert!(!engine.temporary.path().join(".podway").exists());
                    } else {
                        assert!(once["workspace"]["uuid"].is_string());
                    }
                }
            }
        }
    }
}

#[test]
fn invalid_configuration_preserves_command_specific_compatibility_precedence() {
    use podway_engine::direct_execution::DirectReadCommandV1;
    use podway_engine::v2_read_service::GraphStatusTierV2;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    for kind in ["current", "newer", "maintenance", "classification-error"] {
        for operation in ["init", "status", "reset", "remove"] {
            let mut engine = engine();
            let layout = engine.store.layout();
            match kind {
                "newer" => {
                    let mut bytes = std::fs::read(layout.database()).unwrap();
                    bytes[60..64].copy_from_slice(
                        &(podway_store::direct_store::DIRECT_SCHEMA_GENERATION_V1 + 1)
                            .to_be_bytes(),
                    );
                    std::fs::write(layout.database(), bytes).unwrap();
                }
                "maintenance" => {
                    let mut original = maintenance(&engine, "interrupted-reset");
                    original.expected_workspace_id = None;
                    let interrupted =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            reset_all_with_boundary_observer_v1(
                                &engine.resolver,
                                original,
                                &Clock,
                                &NativeDirectIdSourceV1,
                                |boundary| {
                                    if boundary == B::IntentPublished {
                                        panic!("retain owned intent");
                                    }
                                },
                            )
                            .unwrap();
                        }));
                    assert!(interrupted.is_err());
                    assert!(layout.intent_marker().exists());
                }
                "classification-error" => {
                    let target = engine.temporary.path().join("outside-wal");
                    std::fs::write(&target, b"preserve outside target").unwrap();
                    if layout.wal().exists() {
                        std::fs::remove_file(layout.wal()).unwrap();
                    }
                    std::os::unix::fs::symlink(&target, layout.wal()).unwrap();
                }
                _ => {}
            }
            std::fs::write(
                engine.temporary.path().join(".podway/config.yaml"),
                b"invalid: [\n",
            )
            .unwrap();
            let opens = Arc::new(AtomicUsize::new(0));
            let observed = opens.clone();
            engine.resolver =
                DirectWorkspaceResolverV1::for_v15_fixture(NativeGitResolverV1::new(), digest())
                    .with_store_boundary_observer_v1(move |_| {
                        observed.fetch_add(1, Ordering::SeqCst);
                    });
            let command = match operation {
                "init" => D::WorkspaceInit {
                    repair: false,
                    workspace_kind: podway_core::WorkspaceKindV1::GitWorktree,
                },
                "status" => D::Read {
                    command: DirectReadCommandV1::Status {
                        tier: GraphStatusTierV2::Standard,
                        history_before: None,
                    },
                    expected_session_id: None,
                },
                "reset" => D::WorkspaceResetAll { confirmed: true },
                _ => D::WorkspaceRemove {
                    confirmed: true,
                    force: true,
                    explicit_target: false,
                },
            };
            let request = engine.request(command, "config-precedence");
            if kind == "current" && matches!(operation, "reset" | "remove") {
                let output = engine.output(engine.execute(request, &Clock));
                if operation == "remove" {
                    assert_eq!(output["result"]["podway_directory_removed"], true);
                } else {
                    assert!(output["workspace"]["uuid"].is_string());
                }
                continue;
            }
            let before = files(&engine.temporary.path().join(".podway"));
            let file_ids: Vec<_> = before
                .keys()
                .map(|path| {
                    let file = engine.temporary.path().join(".podway").join(path);
                    let metadata = std::fs::symlink_metadata(&file).unwrap();
                    (file, metadata.dev(), metadata.ino())
                })
                .collect();
            let DirectResponseV1::Failure(error) = engine.execute(request, &NoClock) else {
                panic!("{kind}/{operation} admitted");
            };
            let expected = match (kind, operation) {
                ("newer", _) => "WORKSPACE_SCHEMA_UNSUPPORTED",
                ("maintenance", _) => "WORKSPACE_MAINTENANCE",
                ("classification-error", "status") | ("current", _) => "WORKSPACE_CONFIG_INVALID",
                _ => "WORKSPACE_STATE_UNREADABLE",
            };
            assert_eq!(
                error.as_value()["code"],
                expected,
                "{kind}/{operation}: {error:?}"
            );
            assert_eq!(
                files(&engine.temporary.path().join(".podway")),
                before,
                "{kind}/{operation}"
            );
            assert_eq!(
                opens.load(Ordering::SeqCst),
                0,
                "{kind}/{operation} opened Store"
            );
            for (file, device, inode) in file_ids {
                let metadata = std::fs::symlink_metadata(file).unwrap();
                assert_eq!((metadata.dev(), metadata.ino()), (device, inode));
            }
            if kind == "classification-error" {
                assert_eq!(
                    std::fs::read(engine.temporary.path().join("outside-wal")).unwrap(),
                    b"preserve outside target"
                );
            }
        }
    }
}

#[test]
fn removal_precheck_is_advisory_and_exclusive_admission_rechecks_generation() {
    use podway_engine::direct_api::{DirectRemovalPrecheckRequestV1, precheck_direct_removal_v1};
    use podway_engine::direct_maintenance::remove_workspace_with_lease_observers_v1;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let engine = engine();
    let request = engine.request(
        D::WorkspaceRemove {
            confirmed: true,
            force: true,
            explicit_target: false,
        },
        "remove",
    );
    let before = files(&engine.temporary.path().join(".podway"));
    let probe = DirectRemovalPrecheckRequestV1 {
        request_id: request.request_id,
        selector: request.selector,
        explicit_target: false,
        observed_at: request.observed_at,
        timeout_ms: request.timeout_ms,
        generation: request.generation,
    };
    assert!(
        precheck_direct_removal_v1(&engine.resolver, probe.clone())
            .unwrap()
            .is_none()
    );
    assert_eq!(files(&engine.temporary.path().join(".podway")), before);
    // An invalid configuration is not normal existing-workspace admission here.
    std::fs::write(
        engine.temporary.path().join(".podway/config.yaml"),
        b"invalid: [\n",
    )
    .unwrap();
    let invalid = files(&engine.temporary.path().join(".podway"));
    assert!(
        precheck_direct_removal_v1(&engine.resolver, probe)
            .unwrap()
            .is_none()
    );
    assert_eq!(files(&engine.temporary.path().join(".podway")), invalid);
    let mut removal = maintenance(&engine, "remove");
    removal.force = true;
    let replaced = Arc::new(AtomicBool::new(false));
    let seen = replaced.clone();
    let error = remove_workspace_with_lease_observers_v1(
        &engine.resolver,
        removal,
        &NoClock,
        |_| {},
        move |boundary, store, _| {
            if matches!(boundary, B::LeaseAcquired { .. }) {
                let database = store.layout().database();
                let mut bytes = std::fs::read(&database).unwrap();
                let current = u32::from_be_bytes(bytes[60..64].try_into().unwrap());
                bytes[60..64].copy_from_slice(&(current + 1).to_be_bytes());
                std::fs::write(database, bytes).unwrap();
                seen.store(true, Ordering::SeqCst);
            }
        },
    )
    .unwrap_err();
    assert!(replaced.load(Ordering::SeqCst));
    assert!(
        matches!(
            error,
            podway_engine::direct_maintenance::DirectMaintenanceErrorV1::Workspace(
                podway_engine::direct_workspace::DirectWorkspaceErrorV1::Store(
                    podway_store::direct_store::DirectStoreErrorV1::UnsupportedGeneration { .. }
                )
            )
        ),
        "{error:?}"
    );
    assert!(engine.temporary.path().join(".podway/config.yaml").exists());
    assert!(
        !engine
            .store
            .layout()
            .runtime_directory()
            .join("removal.marker")
            .exists()
    );
}

#[test]
fn removal_force_guidance_observes_only_the_same_execution_typed_cause() {
    use podway_engine::direct_api::{DirectInvocationContextV1, execute_direct_with_context_v1};
    for generation in [
        podway_protocol::ContractGenerationV1::Generation1,
        podway_protocol::ContractGenerationV1::Generation2,
    ] {
        let engine = Engine::new(STATE_PROCEDURE);
        let mut context = DirectInvocationContextV1::default();
        let mut force = engine.request(
            D::WorkspaceRemove {
                confirmed: true,
                force: false,
                explicit_target: false,
            },
            "force",
        );
        force.generation = generation;
        let plain = execute_direct_v1(
            &engine.resolver,
            force.clone(),
            &NoClock,
            &NativeDirectIdSourceV1,
        )
        .unwrap();
        let observed = execute_direct_with_context_v1(
            &engine.resolver,
            force,
            &NoClock,
            &NativeDirectIdSourceV1,
            &mut context,
        )
        .unwrap();
        let (DirectResponseV1::Failure(plain), DirectResponseV1::Failure(observed)) =
            (plain, observed)
        else {
            panic!("active session must refuse unforced removal")
        };
        assert_eq!(plain.as_value(), observed.as_value());
        assert_eq!(observed.as_value()["code"], "REQUEST_INVALID");
        assert!(context.removal_force_required());
        let unrelated = engine.request(
            D::WorkspaceRemove {
                confirmed: false,
                force: false,
                explicit_target: false,
            },
            "confirmation",
        );
        let failure = execute_direct_with_context_v1(
            &engine.resolver,
            unrelated,
            &NoClock,
            &NativeDirectIdSourceV1,
            &mut context,
        )
        .unwrap();
        let DirectResponseV1::Failure(failure) = failure else {
            panic!("confirmation required")
        };
        assert_eq!(failure.as_value()["code"], "CONFIRMATION_REQUIRED");
        assert!(!context.removal_force_required());
        let mut same_code = engine.request(
            D::WorkspaceRemove {
                confirmed: true,
                force: false,
                explicit_target: false,
            },
            "missing-key",
        );
        same_code.idempotency_key = None;
        let failure = execute_direct_with_context_v1(
            &engine.resolver,
            same_code,
            &NoClock,
            &NativeDirectIdSourceV1,
            &mut context,
        )
        .unwrap();
        let DirectResponseV1::Failure(failure) = failure else {
            panic!("missing mutation key is invalid")
        };
        assert_eq!(failure.as_value()["code"], "REQUEST_INVALID");
        assert!(!context.removal_force_required());
    }
}

// The matrix distinguishes phase-local effects from the rejected destructive suffix.
type MaintenanceImage = BTreeMap<std::path::PathBuf, (u64, u64, Option<Vec<u8>>)>;
fn maintenance_image(root: &Path) -> MaintenanceImage {
    fn visit(root: &Path, path: &Path, out: &mut MaintenanceImage) {
        let m = std::fs::symlink_metadata(path).unwrap();
        assert!(m.is_dir() || m.is_file());
        out.insert(
            path.strip_prefix(root).unwrap().to_path_buf(),
            (
                m.dev(),
                m.ino(),
                if m.is_file() {
                    Some(std::fs::read(path).unwrap())
                } else {
                    None
                },
            ),
        );
        if m.is_dir() {
            for e in std::fs::read_dir(path).unwrap() {
                visit(root, &e.unwrap().path(), out);
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}
#[derive(Default)]
struct MaintenanceEffects {
    clocks: std::sync::atomic::AtomicUsize,
    ids: std::sync::atomic::AtomicUsize,
    forbid: std::sync::atomic::AtomicBool,
}
impl podway_engine::execution::ExecutionClockV1 for MaintenanceEffects {
    fn now(&self) -> podway_core::UnixMillis {
        use std::sync::atomic::Ordering::SeqCst;
        assert!(
            !self.forbid.load(SeqCst),
            "no clock after injection or during owned recovery"
        );
        self.clocks.fetch_add(1, SeqCst);
        podway_core::UnixMillis::new(1_700_000_000_000)
    }
}
impl podway_engine::direct_execution::DirectIdSourceV1 for MaintenanceEffects {
    fn next_workspace_id(&self) -> WorkspaceId {
        use std::sync::atomic::Ordering::SeqCst;
        assert!(
            !self.forbid.load(SeqCst),
            "owned recovery cannot generate another UUID"
        );
        self.ids.fetch_add(1, SeqCst);
        WorkspaceId::new("00000000-0000-4000-8000-000000000004").unwrap()
    }
    fn next_session_id(&self) -> podway_core::SessionId {
        panic!("unexpected session")
    }
    fn next_attempt_id(&self) -> podway_core::AttemptId {
        panic!("unexpected attempt")
    }
    fn next_blocker_id(&self) -> podway_core::BlockerId {
        panic!("unexpected blocker")
    }
    fn next_procedure_snapshot_id(&self) -> podway_core::ProcedureSnapshotId {
        panic!("unexpected snapshot")
    }
    fn next_delegation_receipt_id(&self) -> podway_core::DelegationReceiptIdV1 {
        panic!("unexpected receipt")
    }
}
#[derive(Clone, Copy, Debug)]
enum GenerationInterval {
    PreLease,
    Exclusive,
    Destruction,
}
impl GenerationInterval {
    fn matches(self, b: B) -> bool {
        matches!(
            (self, b),
            (Self::PreLease, B::BeforeLeaseAcquisition)
                | (Self::Exclusive, B::LeaseAcquired { .. })
                | (Self::Destruction, B::BeforeRuntimeDestruction)
        )
    }
}
#[derive(Clone, Copy, Debug)]
enum GenerationPayload {
    DatabaseNewer,
    WalNewer,
    WalIndeterminate,
}
fn indeterminate_generation_wal() -> Vec<u8> {
    fn checksum(mut sum: (u32, u32), bytes: &[u8]) -> (u32, u32) {
        for p in bytes.chunks_exact(8) {
            sum.0 = sum
                .0
                .wrapping_add(u32::from_le_bytes(p[..4].try_into().unwrap()))
                .wrapping_add(sum.1);
            sum.1 = sum
                .1
                .wrapping_add(u32::from_le_bytes(p[4..].try_into().unwrap()))
                .wrapping_add(sum.0);
        }
        sum
    }
    let mut w = vec![0; 32 + 24 + 512];
    w[..4].copy_from_slice(&0x377f0682_u32.to_be_bytes());
    w[4..8].copy_from_slice(&3_007_000_u32.to_be_bytes());
    w[8..12].copy_from_slice(&512_u32.to_be_bytes());
    w[16..24].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    let sum = checksum((0, 0), &w[..24]);
    w[24..28].copy_from_slice(&sum.0.to_be_bytes());
    w[28..32].copy_from_slice(&sum.1.to_be_bytes());
    w[32..36].copy_from_slice(&1_u32.to_be_bytes());
    w[36..40].copy_from_slice(&1_u32.to_be_bytes());
    w[40..48].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    let sum = checksum(checksum(sum, &w[32..40]), &w[56..]);
    w[48..52].copy_from_slice(&sum.0.to_be_bytes());
    w[52..56].copy_from_slice(&sum.1.to_be_bytes());
    w
}
struct GenerationSwap {
    entered: std::sync::mpsc::SyncSender<()>,
    acknowledged: std::sync::Mutex<std::sync::mpsc::Receiver<MaintenanceImage>>,
    snapshot: std::sync::Mutex<Option<MaintenanceImage>>,
    effects: std::sync::Arc<MaintenanceEffects>,
    calls: std::sync::atomic::AtomicUsize,
}
impl GenerationSwap {
    fn perform(&self) {
        use std::sync::atomic::Ordering::SeqCst;
        assert_eq!(self.calls.fetch_add(1, SeqCst), 0);
        self.entered.send(()).unwrap();
        let image = self
            .acknowledged
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        *self.snapshot.lock().unwrap() = Some(image);
        self.effects.forbid.store(true, SeqCst);
    }
}
fn observed_maintenance(
    engine: &Engine,
    request: DirectMaintenanceRequestV1,
    remove: bool,
    effects: &MaintenanceEffects,
    interval: GenerationInterval,
    injection: Option<std::sync::Arc<GenerationSwap>>,
) -> Result<
    podway_protocol::OutputEnvelopeV4,
    podway_engine::direct_maintenance::DirectMaintenanceErrorV1,
> {
    use podway_engine::direct_maintenance::{
        remove_workspace_with_lease_observers_v1, reset_all_with_lease_observers_v1,
    };
    let first = injection.clone();
    let observer = move |b| {
        if matches!(interval, GenerationInterval::PreLease)
            && interval.matches(b)
            && let Some(s) = &first
        {
            s.perform();
        }
    };
    let leased =
        move |b,
              store: &podway_store::direct_store::DirectStoreV1,
              lease: &podway_store::direct_store::ExclusiveMaintenanceLeaseV1| {
            if !matches!(interval, GenerationInterval::PreLease)
                && interval.matches(b)
                && let Some(s) = &injection
            {
                lease.revalidate(store.layout()).unwrap();
                s.perform();
            }
        };
    if remove {
        remove_workspace_with_lease_observers_v1(
            &engine.resolver,
            request,
            effects,
            observer,
            leased,
        )
    } else {
        reset_all_with_lease_observers_v1(
            &engine.resolver,
            request,
            effects,
            effects,
            observer,
            leased,
        )
    }
}
fn seed_owned_prepared(
    engine: &Engine,
    request: DirectMaintenanceRequestV1,
    remove: bool,
    effects: &MaintenanceEffects,
) {
    use podway_engine::direct_maintenance::{
        remove_workspace_with_boundary_observer_v1, reset_all_with_boundary_observer_v1,
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let interrupt = |b| {
            if b == B::MarkerPublished {
                panic!("owned prepared marker published");
            }
        };
        if remove {
            remove_workspace_with_boundary_observer_v1(
                &engine.resolver,
                request,
                effects,
                interrupt,
            )
        } else {
            reset_all_with_boundary_observer_v1(
                &engine.resolver,
                request,
                effects,
                effects,
                interrupt,
            )
        }
    }));
    assert!(result.is_err());
    assert!(engine.store.layout().intent_marker().exists());
    assert!(
        (if remove {
            engine.store.layout().removal_marker()
        } else {
            engine.store.layout().reset_marker()
        })
        .exists()
    );
}
fn generation_replacement_case(
    remove: bool,
    interval: GenerationInterval,
    payload: GenerationPayload,
    owned: bool,
) {
    use std::{
        sync::{Arc, Mutex, atomic::Ordering::SeqCst, mpsc},
        time::Duration,
    };
    let engine = engine();
    let effects = Arc::new(MaintenanceEffects::default());
    let mut request = maintenance(&engine, "generation-replacement");
    request.force = remove;
    if owned {
        seed_owned_prepared(&engine, request.clone(), remove, &effects);
        effects.forbid.store(true, SeqCst);
    }
    let stage = engine.temporary.path().join("generation-stage");
    std::fs::create_dir(&stage).unwrap();
    let source = engine.store.layout().database();
    let main = std::fs::read(&source).unwrap();
    let current = u32::from_be_bytes(main[60..64].try_into().unwrap());
    let prepared = stage.join("replacement");
    if matches!(payload, GenerationPayload::WalIndeterminate) {
        std::fs::write(&prepared, indeterminate_generation_wal()).unwrap();
    } else {
        let producer = stage.join("producer.sqlite3");
        std::fs::write(&producer, &main).unwrap();
        let connection = rusqlite::Connection::open(&producer).unwrap();
        if matches!(payload, GenerationPayload::DatabaseNewer) {
            connection
                .execute_batch(&format!("PRAGMA user_version={}", current + 1))
                .unwrap();
            drop(connection);
            std::fs::copy(producer, &prepared).unwrap();
        } else {
            connection
                .execute_batch(&format!(
                    "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; PRAGMA user_version={}",
                    current + 1
                ))
                .unwrap();
            std::fs::copy(stage.join("producer.sqlite3-wal"), &prepared).unwrap();
            drop(connection);
        }
    }
    let target = if matches!(payload, GenerationPayload::DatabaseNewer) {
        source
    } else {
        engine.store.layout().wal()
    };
    if !target.exists() {
        std::fs::write(&target, []).unwrap();
    }
    let retired = stage.join("original");
    let root = engine.store.layout().podway_directory();
    let worker_target = target.clone();
    let worker_retired = retired.clone();
    let prepared_meta = std::fs::metadata(&prepared).unwrap();
    let prepared_identity = (prepared_meta.dev(), prepared_meta.ino());
    let prepared_bytes = std::fs::read(&prepared).unwrap();
    let (send, receive) = mpsc::sync_channel(0);
    let (ack, acknowledgment) = mpsc::sync_channel(0);
    let worker = std::thread::spawn(move || {
        receive.recv_timeout(Duration::from_secs(5)).unwrap();
        let original = std::fs::metadata(&worker_target)
            .expect("replacement requires an existing actual inode");
        assert_ne!((original.dev(), original.ino()), prepared_identity);
        std::fs::hard_link(&worker_target, &worker_retired).unwrap();
        std::fs::rename(prepared, &worker_target).unwrap();
        let installed = std::fs::metadata(&worker_target).unwrap();
        assert_eq!((installed.dev(), installed.ino()), prepared_identity);
        assert_eq!(std::fs::read(&worker_target).unwrap(), prepared_bytes);
        ack.send(maintenance_image(&root)).unwrap();
    });
    let injection = Arc::new(GenerationSwap {
        entered: send,
        acknowledged: Mutex::new(acknowledgment),
        snapshot: Mutex::new(None),
        effects: effects.clone(),
        calls: Default::default(),
    });
    let error = observed_maintenance(
        &engine,
        request.clone(),
        remove,
        &effects,
        interval,
        Some(injection.clone()),
    )
    .unwrap_err();
    worker.join().unwrap();
    assert_eq!(injection.calls.load(SeqCst), 1);
    assert_eq!(
        maintenance_image(&engine.store.layout().podway_directory()),
        injection.snapshot.lock().unwrap().take().unwrap(),
        "{remove:?}/{interval:?}/{payload:?}/{owned:?}"
    );
    let context = podway_engine::direct_error::DirectErrorContextV1 {
        request_id: request.request_id.clone(),
        command: podway_protocol::CommandNameV1::new(if remove {
            "workspace.remove"
        } else {
            "workspace.reset_all"
        })
        .unwrap(),
        observed_at: podway_protocol::Rfc3339MillisV1::new("2023-11-14T22:13:20.000Z").unwrap(),
        idempotency_key: Some(request.key.clone()),
        timeout_ms: 5000,
        generation: podway_protocol::ContractGenerationV1::Generation1,
        successor_store: false,
        directory_target: false,
        maintenance: None,
    };
    let rendered = podway_engine::direct_error::render_direct_error_v1(
        &podway_engine::direct_execution::DirectExecutionErrorV1::Maintenance(error),
        &context,
    )
    .unwrap();
    assert_eq!(
        rendered.as_value()["code"],
        if matches!(payload, GenerationPayload::WalIndeterminate) {
            "WORKSPACE_STATE_UNREADABLE"
        } else {
            "WORKSPACE_SCHEMA_UNSUPPORTED"
        }
    );
    assert_eq!(rendered.as_value()["exit_code"], 5);
    assert_eq!(rendered.as_value()["retryable"], false);
    let published = owned || matches!(interval, GenerationInterval::Destruction);
    assert_eq!(effects.clocks.load(SeqCst), usize::from(published));
    assert_eq!(effects.ids.load(SeqCst), usize::from(published && !remove));
    if published {
        let intent: Value =
            serde_json::from_slice(&std::fs::read(engine.store.layout().intent_marker()).unwrap())
                .unwrap();
        std::fs::rename(retired, &target).unwrap();
        request.deadline = deadline();
        let output =
            observed_maintenance(&engine, request.clone(), remove, &effects, interval, None)
                .unwrap();
        assert_eq!(
            output.as_value()["request_id"],
            intent["response_request_id"]
        );
        assert_eq!(output.as_value()["generated_at"], intent["created_at"]);
        if remove {
            assert!(!engine.store.layout().podway_directory().exists());
        } else {
            assert_eq!(
                output.as_value()["workspace"]["uuid"],
                intent["workspace_uuid"]
            );
            let value = engine
                .store
                .read(deadline(), |s| s.outcome(&request.key))
                .unwrap()
                .unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(value.response().as_str()).unwrap(),
                *output.as_value()
            );
        }
        assert_eq!(effects.clocks.load(SeqCst), 1);
        assert_eq!(effects.ids.load(SeqCst), usize::from(!remove));
    } else {
        assert!(!engine.store.layout().intent_marker().exists());
    }
}
#[test]
fn destructive_generation_guards_refuse_physical_replacement_at_each_interval() {
    for remove in [false, true] {
        for interval in [
            GenerationInterval::PreLease,
            GenerationInterval::Exclusive,
            GenerationInterval::Destruction,
        ] {
            for payload in [
                GenerationPayload::DatabaseNewer,
                GenerationPayload::WalNewer,
                GenerationPayload::WalIndeterminate,
            ] {
                generation_replacement_case(remove, interval, payload, false);
            }
        }
    }
}
#[test]
fn owned_maintenance_retry_preserves_generation_refusal_and_exact_resume() {
    for remove in [false, true] {
        for payload in [
            GenerationPayload::DatabaseNewer,
            GenerationPayload::WalNewer,
            GenerationPayload::WalIndeterminate,
        ] {
            generation_replacement_case(remove, GenerationInterval::Exclusive, payload, true);
        }
    }
}
