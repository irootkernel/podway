//! Exact-key native maintenance over one worktree namespace.
use crate::{
    direct_execution::DirectIdSourceV1,
    direct_workspace::DirectWorkspaceErrorV1,
    execution::ExecutionClockV1,
    workspace::{
        CapturedEmptyResidualV1, DirectWorkspaceResolverV1, DirectoryConfigInvalidReasonV1,
        DirectoryConfigStateV1, ValidatedPodwayRemovalDirectoryV1, ValidatedWorkspaceCandidateV1,
        WorkspaceRemovalFilesystemErrorV1, WorkspaceResolutionErrorV1,
        workspace_identity_fences_v1, workspace_request_is_fenced_v1,
    },
};
use podway_core::{Sha256Digest, UnixMillis, WorkspaceId, canonicalize_json_v1};
use podway_git::{GitResolverContractV1, WorktreeSelectorV1};
use podway_protocol::{
    CommandNameV1, OutputEnvelopeInputV4, OutputEnvelopeV4, RequestIdV1, Rfc3339MillisV1,
    WorkspaceOutputV1, validate_daemon_free_document_v1,
};
use podway_store::{
    CanonicalExecutionJsonV1, IdempotencyKeyV1,
    direct_store::{
        DirectMaintenanceMarkerKindV1 as Kind, DirectMaintenanceMarkerV1 as Marker,
        DirectMutationRequestV1, DirectOutcomeScopeV1,
        DirectStoreClassificationV1 as Classification, DirectStoreErrorV1,
        DirectTransactionBoundaryV1, ExclusiveMaintenanceLeaseV1,
        ObservedDirectMaintenanceMarkerV1, classify_direct_store_v1,
        observe_direct_maintenance_marker_state_v1, require_destructive_generation_v1,
    },
};
use sha2::{Digest as _, Sha256};
use std::{fmt, sync::Arc, time::Instant};

#[derive(Clone, Debug)]
pub struct DirectMaintenanceRequestV1 {
    pub selector: WorktreeSelectorV1,
    pub expected_workspace_id: Option<WorkspaceId>,
    pub request_id: RequestIdV1,
    pub key: IdempotencyKeyV1,
    pub confirmed: bool,
    pub force: bool,
    pub explicit_target: bool,
    pub deadline: Instant,
}
#[derive(Debug)]
pub enum DirectMaintenanceErrorV1 {
    Workspace(DirectWorkspaceErrorV1),
    Filesystem(WorkspaceRemovalFilesystemErrorV1),
    ConfirmationRequired,
    ForceRequired,
}
impl fmt::Display for DirectMaintenanceErrorV1 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "direct maintenance: {self:?}")
    }
}
impl std::error::Error for DirectMaintenanceErrorV1 {}
impl From<DirectWorkspaceErrorV1> for DirectMaintenanceErrorV1 {
    fn from(e: DirectWorkspaceErrorV1) -> Self {
        Self::Workspace(e)
    }
}
impl From<DirectStoreErrorV1> for DirectMaintenanceErrorV1 {
    fn from(e: DirectStoreErrorV1) -> Self {
        Self::Workspace(e.into())
    }
}
impl From<WorkspaceRemovalFilesystemErrorV1> for DirectMaintenanceErrorV1 {
    fn from(e: WorkspaceRemovalFilesystemErrorV1) -> Self {
        Self::Filesystem(e)
    }
}
impl From<crate::workspace::DirectWorkspaceResolutionErrorV1> for DirectMaintenanceErrorV1 {
    fn from(e: crate::workspace::DirectWorkspaceResolutionErrorV1) -> Self {
        Self::Workspace(e.into())
    }
}
impl From<crate::workspace::WorkspaceResolutionErrorV1> for DirectMaintenanceErrorV1 {
    fn from(e: crate::workspace::WorkspaceResolutionErrorV1) -> Self {
        Self::Workspace(e.into())
    }
}
impl From<podway_protocol::ProtocolError> for DirectMaintenanceErrorV1 {
    fn from(e: podway_protocol::ProtocolError) -> Self {
        Self::Workspace(e.into())
    }
}

/// Explicit isolated-fixture instrumentation of Engine-owned marker phases.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectMaintenanceBoundaryV1 {
    ResidualClassified,
    ResidualInspected,
    ResidualChildOpened {
        depth: usize,
    },
    BeforeResidualDirectoryRemoval {
        depth: usize,
    },
    BeforeLeaseAcquisition,
    LeaseAcquired {
        wait: std::time::Duration,
    },
    BeforeRuntimeDestruction,
    IntentPublished,
    MarkerPublished,
    RuntimeCleared,
    PhaseAdvanced,
    StoreBoundary(DirectTransactionBoundaryV1),
    BeforeFinalRemoval,
    AfterFirstRemovalMarker,
    AfterLastRemovalMarker,
    AfterRuntimeDirectoryRemoval,
    /// Init-only qualification alias; reset retains its StoreBoundary event.
    BeforeStorePublication,
    ResetMarkerRemoved,
    IntentMarkerRemoved,
    DirectoriesRemoved,
}
type Observer = Arc<dyn Fn(DirectMaintenanceBoundaryV1) + Send + Sync>;
type LeaseObserver = Arc<
    dyn Fn(
            DirectMaintenanceBoundaryV1,
            &podway_store::direct_store::DirectStoreV1,
            &ExclusiveMaintenanceLeaseV1,
        ) + Send
        + Sync,
>;

pub fn reset_all_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectMaintenanceRequestV1,
    clock: &impl ExecutionClockV1,
    ids: &impl DirectIdSourceV1,
) -> Result<OutputEnvelopeV4, DirectMaintenanceErrorV1> {
    reset_inner(resolver, request, clock, ids, None, None)
}
#[doc(hidden)]
pub fn reset_all_with_boundary_observer_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectMaintenanceRequestV1,
    clock: &impl ExecutionClockV1,
    ids: &impl DirectIdSourceV1,
    observer: impl Fn(DirectMaintenanceBoundaryV1) + Send + Sync + 'static,
) -> Result<OutputEnvelopeV4, DirectMaintenanceErrorV1> {
    reset_inner(
        resolver,
        request,
        clock,
        ids,
        Some(Arc::new(observer)),
        None,
    )
}

/// Isolated qualification can inspect the retiring generation under its actual lease.
#[doc(hidden)]
pub fn reset_all_with_lease_observers_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectMaintenanceRequestV1,
    clock: &impl ExecutionClockV1,
    ids: &impl DirectIdSourceV1,
    observer: impl Fn(DirectMaintenanceBoundaryV1) + Send + Sync + 'static,
    lease_observer: impl Fn(
        DirectMaintenanceBoundaryV1,
        &podway_store::direct_store::DirectStoreV1,
        &ExclusiveMaintenanceLeaseV1,
    ) + Send
    + Sync
    + 'static,
) -> Result<OutputEnvelopeV4, DirectMaintenanceErrorV1> {
    reset_inner(
        resolver,
        request,
        clock,
        ids,
        Some(Arc::new(observer)),
        Some(Arc::new(lease_observer)),
    )
}

fn reset_inner<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectMaintenanceRequestV1,
    clock: &impl ExecutionClockV1,
    ids: &impl DirectIdSourceV1,
    observer: Option<Observer>,
    lease_observer: Option<LeaseObserver>,
) -> Result<OutputEnvelopeV4, DirectMaintenanceErrorV1> {
    if !request.confirmed {
        return Err(DirectMaintenanceErrorV1::ConfirmationRequired);
    }
    if request.force {
        return Err(DirectStoreErrorV1::InvalidInput {
            reason: "reset-all has no force flag",
        }
        .into());
    }
    let (initial_candidate, store) = resolver.resolve_workspace_candidate_existing(
        request.selector.clone(),
        false,
        request.deadline,
        crate::workspace::GitConflictStoreInspectionV1::MaintenancePreLease,
    )?;
    let store = match observer.as_ref() {
        Some(observer) => {
            let observer = observer.clone();
            store.with_boundary_observer(move |b| {
                observer(DirectMaintenanceBoundaryV1::StoreBoundary(b))
            })
        }
        None => store,
    };
    require_destructive_generation_v1(store.layout())?;
    if let ValidatedWorkspaceCandidateV1::Directory(directory) = &initial_candidate {
        let pre_class = classify_direct_store_v1(store.layout())?;
        if pre_class != Classification::Maintenance {
            match resolver.inspect_directory_config_state(directory)? {
                DirectoryConfigStateV1::WrongKindGitWorktree => {
                    return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                        DirectoryConfigInvalidReasonV1::WrongKindGitWorktree,
                    )
                    .into());
                }
                DirectoryConfigStateV1::Corrupt if pre_class == Classification::Missing => {
                    return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                        DirectoryConfigInvalidReasonV1::Corrupt,
                    )
                    .into());
                }
                DirectoryConfigStateV1::Absent if pre_class == Classification::Missing => {
                    return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                        DirectoryConfigInvalidReasonV1::MissingForReset,
                    )
                    .into());
                }
                DirectoryConfigStateV1::Absent | DirectoryConfigStateV1::Corrupt
                    if pre_class != Classification::Current =>
                {
                    return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                        DirectoryConfigInvalidReasonV1::ConfigRequiredForReset,
                    )
                    .into());
                }
                _ => {}
            }
        }
    }
    notify(
        &observer,
        DirectMaintenanceBoundaryV1::BeforeLeaseAcquisition,
    );
    let acquisition_started = lease_observer.as_ref().map(|_| Instant::now());
    let lease = ExclusiveMaintenanceLeaseV1::acquire(store.layout(), request.deadline, true)?;
    if let Some(started) = acquisition_started {
        notify_lease(
            &lease_observer,
            DirectMaintenanceBoundaryV1::LeaseAcquired {
                wait: started.elapsed(),
            },
            &store,
            &lease,
        );
    }
    let (candidate, _) = resolver.resolve_workspace_candidate_existing(
        request.selector.clone(),
        false,
        request.deadline,
        crate::workspace::GitConflictStoreInspectionV1::IntermediateOnly,
    )?;
    if candidate.workspace_kind() != initial_candidate.workspace_kind()
        || candidate.root() != initial_candidate.root()
    {
        return Err(DirectStoreErrorV1::Maintenance.into());
    }
    resolver.revalidate_workspace_candidate(&candidate)?;
    if matches!(candidate, ValidatedWorkspaceCandidateV1::GitWorktree(_)) {
        match podway_store::direct_store::inspect_direct_store_workspace_kind_under_exclusive_lease_v1(
            &lease,
            store.layout(),
            request.deadline,
        ) {
            Ok(podway_store::direct_store::DirectStoreKindInspectionV1::Kind(
                podway_core::WorkspaceKindV1::Directory,
            )) => {
                return Err(WorkspaceResolutionErrorV1::SameRootGitDirectoryConflict.into());
            }
            Err(
                error @ (DirectStoreErrorV1::Maintenance
                | DirectStoreErrorV1::Busy
                | DirectStoreErrorV1::ConnectionBusy
                | DirectStoreErrorV1::ReadAdmissionBusy),
            ) => return Err(error.into()),
            _ => {}
        }
    }
    require_destructive_generation_v1(store.layout())?;
    if lease.read_marker(store.layout(), Kind::Removal)?.is_some() {
        return Err(DirectStoreErrorV1::Maintenance.into());
    }
    let digest = identity("workspace.reset_all", &request, &candidate)?;
    let existing_intent = lease.read_marker(store.layout(), Kind::Intent)?;
    let existing_reset = lease.read_marker(store.layout(), Kind::Reset)?;
    let (intent, target, now, response) = if let Some(intent) = existing_intent {
        let value = validate_marker(
            &intent,
            "workspace.reset_all",
            &request,
            &candidate,
            resolver.manifest(),
            &digest,
        )?;
        let target = workspace_from_marker(&value)?.ok_or(DirectStoreErrorV1::Unreadable)?;
        let response = RequestIdV1::new(
            value["response_request_id"]
                .as_str()
                .ok_or(DirectStoreErrorV1::Unreadable)?,
        )?;
        let now = time_from_marker(&value)?;
        (intent, target, now, response)
    } else {
        if existing_reset.is_some() {
            return Err(DirectStoreErrorV1::Maintenance.into());
        }
        let classification = classify_direct_store_v1(store.layout())?;
        let directory_config_state = if let ValidatedWorkspaceCandidateV1::Directory(directory) =
            &candidate
        {
            let state = resolver.inspect_directory_config_state(directory)?;
            match &state {
                DirectoryConfigStateV1::WrongKindGitWorktree => {
                    return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                        DirectoryConfigInvalidReasonV1::WrongKindGitWorktree,
                    )
                    .into());
                }
                DirectoryConfigStateV1::Corrupt if classification == Classification::Missing => {
                    return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                        DirectoryConfigInvalidReasonV1::Corrupt,
                    )
                    .into());
                }
                DirectoryConfigStateV1::Absent if classification == Classification::Missing => {
                    return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                        DirectoryConfigInvalidReasonV1::MissingForReset,
                    )
                    .into());
                }
                DirectoryConfigStateV1::Absent | DirectoryConfigStateV1::Corrupt
                    if classification != Classification::Current =>
                {
                    return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                        DirectoryConfigInvalidReasonV1::ConfigRequiredForReset,
                    )
                    .into());
                }
                DirectoryConfigStateV1::Corrupt => {
                    if let Some(removal) =
                        ValidatedPodwayRemovalDirectoryV1::open_candidate(&candidate)?
                        && removal.config_entry_is_directory()?
                    {
                        return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                            DirectoryConfigInvalidReasonV1::Corrupt,
                        )
                        .into());
                    }
                }
                _ => {}
            }
            Some(state)
        } else {
            None
        };
        let allow_invalid_current_recovery = !matches!(
            directory_config_state,
            Some(DirectoryConfigStateV1::Absent | DirectoryConfigStateV1::Corrupt)
        );
        match classification {
            Classification::Current => {
                let observed =
                    store.read_under_exclusive_lease(&lease, request.deadline, |snapshot| {
                        if let Some(outcome) = snapshot.outcome(&request.key)? {
                            if outcome.digest() != &digest
                                || outcome.command() != "workspace.reset_all"
                                || request
                                    .expected_workspace_id
                                    .as_ref()
                                    .zip(request.selector.workspace_durable_identity())
                                    .is_some_and(|(expected, selected)| {
                                        expected != selected.workspace_id()
                                    })
                            {
                                return Err(DirectStoreErrorV1::IdempotencyKeyReused);
                            }
                            return Ok(Some(outcome));
                        }
                        guard_workspace(&request, snapshot.binding().workspace_uuid())?;
                        Ok(None)
                    });
                let observed = match observed {
                    Ok(value) => value,
                    Err(error)
                        if allow_invalid_current_recovery
                            && unfenced_invalid_current_store(&request, &error) =>
                    {
                        require_destructive_generation_v1(store.layout())?;
                        None
                    }
                    Err(error)
                        if !allow_invalid_current_recovery
                            && unfenced_invalid_current_store(&request, &error) =>
                    {
                        return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                            DirectoryConfigInvalidReasonV1::ConfigRequiredForReset,
                        )
                        .into());
                    }
                    Err(error) => return Err(error.into()),
                };
                if let Some(outcome) = observed {
                    return decode(outcome.response());
                }
            }
            Classification::Legacy { .. }
            | Classification::Unrecognized
            | Classification::Missing => {
                if workspace_request_is_fenced_v1(
                    request.expected_workspace_id.as_ref(),
                    &request.selector,
                ) {
                    return Err(DirectStoreErrorV1::BindingMismatch.into());
                }
            }
            Classification::Newer { generation } => {
                return Err(DirectStoreErrorV1::UnsupportedGeneration { generation }.into());
            }
            Classification::Maintenance => return Err(DirectStoreErrorV1::Maintenance.into()),
        }
        let target = ids.next_workspace_id();
        let now = clock.now();
        let intent = make_marker(
            Kind::Intent,
            "workspace.reset_all",
            &request,
            &candidate,
            resolver.manifest(),
            &digest,
            Some(&target),
            now,
            &request.request_id,
            None,
        )?;
        resolver.revalidate_workspace_candidate(&candidate)?;
        lease.write_marker(store.layout(), &intent, None)?;
        notify(&observer, DirectMaintenanceBoundaryV1::IntentPublished);
        (intent, target, now, request.request_id.clone())
    };
    let intent_value: serde_json::Value = serde_json::from_str(intent.document().as_str())
        .map_err(|_| DirectStoreErrorV1::Unreadable)?;
    let generation = intent_value["operation_id"]
        .as_str()
        .ok_or(DirectStoreErrorV1::Unreadable)?;
    let mutation = DirectMutationRequestV1::new(
        request.key.clone(),
        digest.clone(),
        "workspace.reset_all",
        response.as_str(),
        DirectOutcomeScopeV1::Workspace,
    )?;
    let mut marker = match existing_reset {
        Some(marker) => {
            validate_marker(
                &marker,
                "workspace.reset_all",
                &request,
                &candidate,
                resolver.manifest(),
                &digest,
            )?;
            match_intent(&intent, &marker)?;
            marker
        }
        None => {
            // A crash after reset-marker cleanup leaves the durable intent and new success.
            if store
                .layout()
                .database()
                .try_exists()
                .map_err(DirectStoreErrorV1::from)?
            {
                let observed =
                    store.read_under_exclusive_lease(&lease, request.deadline, |snapshot| {
                        if snapshot.binding().workspace_uuid() != &target {
                            return Ok(None);
                        }
                        snapshot.outcome(&request.key)
                    });
                let observed = match observed {
                    Ok(value) => value,
                    Err(DirectStoreErrorV1::Legacy { .. } | DirectStoreErrorV1::Unreadable) => None,
                    Err(error) if unfenced_invalid_current_store(&request, &error) => {
                        require_destructive_generation_v1(store.layout())?;
                        None
                    }
                    Err(error) => return Err(error.into()),
                };
                if let Some(outcome) = observed {
                    if outcome.digest() != &digest || outcome.command() != "workspace.reset_all" {
                        return Err(DirectStoreErrorV1::IdempotencyKeyReused.into());
                    }
                    let output = decode(outcome.response())?;
                    lease.remove_marker(store.layout(), &intent)?;
                    notify(&observer, DirectMaintenanceBoundaryV1::IntentMarkerRemoved);
                    return Ok(output);
                }
            }
            let marker = make_marker(
                Kind::Reset,
                "workspace.reset_all",
                &request,
                &candidate,
                resolver.manifest(),
                &digest,
                Some(&target),
                now,
                &response,
                Some("prepared"),
            )?;
            resolver.revalidate_workspace_candidate(&candidate)?;
            lease.write_marker(store.layout(), &marker, None)?;
            notify(&observer, DirectMaintenanceBoundaryV1::MarkerPublished);
            marker
        }
    };
    if phase(&marker)? == "prepared" {
        match &candidate {
            ValidatedWorkspaceCandidateV1::GitWorktree(worktree) => {
                podway_git::WorkspaceLayoutInitializerV1::new()
                    .initialize_with_config(worktree, resolver.initial_workspace_config())
                    .map_err(DirectWorkspaceErrorV1::Layout)?;
            }
            ValidatedWorkspaceCandidateV1::Directory(directory) => {
                match resolver.inspect_directory_config_state(directory)? {
                    DirectoryConfigStateV1::WrongKindGitWorktree => {
                        return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                            DirectoryConfigInvalidReasonV1::WrongKindGitWorktree,
                        )
                        .into());
                    }
                    DirectoryConfigStateV1::Corrupt => {
                        let removal =
                            ValidatedPodwayRemovalDirectoryV1::open_candidate(&candidate)?
                                .ok_or(WorkspaceRemovalFilesystemErrorV1::UnsafePath)?;
                        removal.remove_corrupt_config_file()?;
                    }
                    DirectoryConfigStateV1::Absent | DirectoryConfigStateV1::ValidDirectory(_) => {}
                }
                let v4_bytes = resolver.initial_directory_workspace_config()?;
                podway_git::WorkspaceLayoutInitializerV1::new()
                    .initialize_directory_with_config(directory, &v4_bytes)
                    .map_err(DirectWorkspaceErrorV1::Layout)?;
            }
        }
    }
    let (candidate, _) = resolver.resolve_workspace_candidate_existing(
        request.selector.clone(),
        false,
        request.deadline,
        crate::workspace::GitConflictStoreInspectionV1::IntermediateOnly,
    )?;
    if candidate.workspace_kind() != initial_candidate.workspace_kind()
        || candidate.root() != initial_candidate.root()
    {
        return Err(DirectStoreErrorV1::Maintenance.into());
    }
    resolver.revalidate_workspace_candidate(&candidate)?;
    let removal = ValidatedPodwayRemovalDirectoryV1::open_candidate(&candidate)?
        .ok_or(WorkspaceRemovalFilesystemErrorV1::UnsafePath)?;
    if phase(&marker)? == "prepared" {
        lease.revalidate(store.layout())?;
        resolver.revalidate_workspace_candidate(&candidate)?;
        notify_lease(
            &lease_observer,
            DirectMaintenanceBoundaryV1::BeforeRuntimeDestruction,
            &store,
            &lease,
        );
        require_destructive_generation_v1(store.layout())?;
        removal.clear_direct_contents(false)?;
        removal.remove_direct_legacy_configuration_marker()?;
        notify(&observer, DirectMaintenanceBoundaryV1::RuntimeCleared);
        let next = with_phase(&marker, "runtime_removed")?;
        resolver.revalidate_workspace_candidate(&candidate)?;
        lease.write_marker(store.layout(), &next, Some(&marker))?;
        marker = next;
        notify(&observer, DirectMaintenanceBoundaryV1::PhaseAdvanced);
    }
    let outcome = if store
        .layout()
        .database()
        .try_exists()
        .map_err(DirectStoreErrorV1::from)?
    {
        store.read_under_exclusive_lease(&lease, request.deadline, |snapshot| {
            if snapshot.binding().workspace_uuid() != &target {
                return Err(DirectStoreErrorV1::BindingMismatch);
            }
            let outcome = snapshot
                .outcome(&request.key)?
                .ok_or(DirectStoreErrorV1::Maintenance)?;
            if outcome.digest() != &digest || outcome.command() != "workspace.reset_all" {
                return Err(DirectStoreErrorV1::IdempotencyKeyReused);
            }
            Ok(outcome)
        })?
    } else if let Some(outcome) = store.recover_bootstrap_publication(
        &lease,
        &target,
        generation,
        &mutation,
        request.deadline,
    )? {
        outcome
    } else {
        let mut precommit_error: Option<WorkspaceResolutionErrorV1> = None;
        let outcome = store.bootstrap(
            &lease,
            target.clone(),
            generation,
            &mutation,
            request.deadline,
            || now,
            |transaction| {
                if let Err(error) = resolver.revalidate_workspace_candidate(&candidate) {
                    precommit_error = Some(error);
                    return Err(DirectStoreErrorV1::BindingMismatch);
                }
                let output = envelope(
                    &response,
                    "workspace.reset_all",
                    transaction.now(),
                    Some((&target, &candidate, transaction.next_workspace_sequence()?)),
                    serde_json::json!({"reset":true,"revision":0,"workspace_uuid":target}),
                )
                .map_err(|_| DirectStoreErrorV1::InvalidInput {
                    reason: "invalid reset-all success",
                })?;
                canonical(output)
            },
        );
        if let Some(error) = precommit_error {
            return Err(error.into());
        }
        outcome?.outcome().clone()
    };
    let output = decode(outcome.response())?;
    if phase(&marker)? != "store_created" {
        let next = with_phase(&marker, "store_created")?;
        lease.write_marker(store.layout(), &next, Some(&marker))?;
        marker = next;
        notify(&observer, DirectMaintenanceBoundaryV1::PhaseAdvanced);
    }
    lease.remove_marker(store.layout(), &marker)?;
    notify(&observer, DirectMaintenanceBoundaryV1::ResetMarkerRemoved);
    lease.remove_marker(store.layout(), &intent)?;
    notify(&observer, DirectMaintenanceBoundaryV1::IntentMarkerRemoved);
    Ok(output)
}

pub fn remove_workspace_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectMaintenanceRequestV1,
    clock: &impl ExecutionClockV1,
) -> Result<OutputEnvelopeV4, DirectMaintenanceErrorV1> {
    remove_inner(resolver, request, clock, None, None, None).map(|(output, _)| output)
}
pub(crate) fn remove_workspace_with_kind_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectMaintenanceRequestV1,
    clock: &impl ExecutionClockV1,
    confirmed_target: Option<&crate::direct_api::DirectRemovalTargetV1>,
) -> Result<(OutputEnvelopeV4, podway_core::WorkspaceKindV1), DirectMaintenanceErrorV1> {
    remove_inner(resolver, request, clock, None, None, confirmed_target)
}
#[doc(hidden)]
pub fn remove_workspace_with_boundary_observer_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectMaintenanceRequestV1,
    clock: &impl ExecutionClockV1,
    observer: impl Fn(DirectMaintenanceBoundaryV1) + Send + Sync + 'static,
) -> Result<OutputEnvelopeV4, DirectMaintenanceErrorV1> {
    remove_inner(
        resolver,
        request,
        clock,
        Some(Arc::new(observer)),
        None,
        None,
    )
    .map(|(output, _)| output)
}
/// The normal API has no lease callback or acquisition instrumentation.
#[doc(hidden)]
pub fn remove_workspace_with_lease_observers_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectMaintenanceRequestV1,
    clock: &impl ExecutionClockV1,
    observer: impl Fn(DirectMaintenanceBoundaryV1) + Send + Sync + 'static,
    lease_observer: impl Fn(
        DirectMaintenanceBoundaryV1,
        &podway_store::direct_store::DirectStoreV1,
        &ExclusiveMaintenanceLeaseV1,
    ) + Send
    + Sync
    + 'static,
) -> Result<OutputEnvelopeV4, DirectMaintenanceErrorV1> {
    remove_workspace_with_lease_observers_and_kind_v1(
        resolver,
        request,
        clock,
        observer,
        lease_observer,
        None,
    )
    .map(|(output, _)| output)
}
pub(crate) fn remove_workspace_with_lease_observers_and_kind_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectMaintenanceRequestV1,
    clock: &impl ExecutionClockV1,
    observer: impl Fn(DirectMaintenanceBoundaryV1) + Send + Sync + 'static,
    lease_observer: impl Fn(
        DirectMaintenanceBoundaryV1,
        &podway_store::direct_store::DirectStoreV1,
        &ExclusiveMaintenanceLeaseV1,
    ) + Send
    + Sync
    + 'static,
    confirmed_target: Option<&crate::direct_api::DirectRemovalTargetV1>,
) -> Result<(OutputEnvelopeV4, podway_core::WorkspaceKindV1), DirectMaintenanceErrorV1> {
    remove_inner(
        resolver,
        request,
        clock,
        Some(Arc::new(observer)),
        Some(Arc::new(lease_observer)),
        confirmed_target,
    )
}
fn remove_inner<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectMaintenanceRequestV1,
    clock: &impl ExecutionClockV1,
    observer: Option<Observer>,
    lease_observer: Option<LeaseObserver>,
    confirmed_target: Option<&crate::direct_api::DirectRemovalTargetV1>,
) -> Result<(OutputEnvelopeV4, podway_core::WorkspaceKindV1), DirectMaintenanceErrorV1> {
    if !request.confirmed {
        return Err(DirectMaintenanceErrorV1::ConfirmationRequired);
    }
    let (initial, store) = resolver.resolve_workspace_candidate_existing(
        request.selector.clone(),
        request.explicit_target,
        request.deadline,
        crate::workspace::GitConflictStoreInspectionV1::MaintenancePreLease,
    )?;
    if let Some(expected) = confirmed_target
        && (initial.root() != &expected.workspace_root
            || initial.workspace_kind() != expected.workspace_kind)
    {
        return Err(WorkspaceResolutionErrorV1::ConfirmedRemovalTargetChanged.into());
    }
    // Capture before preflight, but preserve its error precedence: only the
    // absent/Missing branches consume this read-only residual authority.
    let residual = CapturedEmptyResidualV1::capture(&initial);
    if !store
        .layout()
        .podway_directory()
        .try_exists()
        .map_err(DirectStoreErrorV1::from)?
    {
        resolver.revalidate_workspace_candidate(&initial)?;
        residual?.confirm_absent(&initial)?;
        let output = removal_result(
            &request.request_id,
            clock.now(),
            &initial,
            None,
            true,
            false,
        )?;
        return Ok((output, initial.workspace_kind()));
    }
    require_destructive_generation_v1(store.layout())?;
    let fenced =
        workspace_request_is_fenced_v1(request.expected_workspace_id.as_ref(), &request.selector);
    match classify_direct_store_v1(store.layout())? {
        Classification::Legacy { generation, marker } => {
            return Err(DirectStoreErrorV1::Legacy { generation, marker }.into());
        }
        Classification::Newer { generation } => {
            return Err(DirectStoreErrorV1::UnsupportedGeneration { generation }.into());
        }
        Classification::Unrecognized => return Err(DirectStoreErrorV1::Unreadable.into()),
        Classification::Missing => {
            if let ValidatedWorkspaceCandidateV1::Directory(directory) = &initial
                && fenced
                && resolver.inspect_directory_config_state(directory)?
                    == DirectoryConfigStateV1::WrongKindGitWorktree
            {
                return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                    DirectoryConfigInvalidReasonV1::WrongKindGitWorktree,
                )
                .into());
            }
            // Without a Store or recovery marker, no file is deletion authority.
            // The descriptor traversal accepts directories only and revalidates
            // their ancestry before removing an empty residual.
            notify(&observer, DirectMaintenanceBoundaryV1::ResidualClassified);
            resolver.revalidate_workspace_candidate(&initial)?;
            let revalidation_error: std::cell::RefCell<Option<WorkspaceResolutionErrorV1>> =
                std::cell::RefCell::new(None);
            let removed = match residual?.remove(
                &initial,
                request.deadline,
                || match resolver.revalidate_workspace_candidate(&initial) {
                    Ok(()) => Ok(()),
                    Err(
                        error @ (WorkspaceResolutionErrorV1::SameRootGitDirectoryConflict
                        | WorkspaceResolutionErrorV1::AncestorGitDirectoryConflict),
                    ) => {
                        *revalidation_error.borrow_mut() = Some(error);
                        Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath)
                    }
                    Err(_) => Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath),
                },
                |boundary| notify(&observer, boundary),
            ) {
                Ok(removed) => removed,
                Err(_) if revalidation_error.borrow().is_some() => {
                    return Err(revalidation_error
                        .into_inner()
                        .expect("captured error")
                        .into());
                }
                Err(error) => return Err(error.into()),
            };
            notify(&observer, DirectMaintenanceBoundaryV1::DirectoriesRemoved);
            let output = removal_result(
                &request.request_id,
                clock.now(),
                &initial,
                None,
                true,
                removed,
            )?;
            return Ok((output, initial.workspace_kind()));
        }
        Classification::Maintenance => {
            // Final removal can retain only its operation marker after unlinking both locks.
            // Refuse a mismatched or prior-schema marker before recreating them;
            // the exclusive lease still revalidates every marker before effects.
            match observe_direct_maintenance_marker_state_v1(store.layout())? {
                Some(ObservedDirectMaintenanceMarkerV1::PriorSchema { .. }) => {
                    return Err(DirectStoreErrorV1::Maintenance.into());
                }
                Some(ObservedDirectMaintenanceMarkerV1::Current(marker)) => {
                    let digest = identity("workspace.remove", &request, &initial)?;
                    let value = validate_marker(
                        &marker,
                        "workspace.remove",
                        &request,
                        &initial,
                        resolver.manifest(),
                        &digest,
                    )?;
                    if let Some(uuid) = workspace_from_marker(&value)? {
                        guard_workspace(&request, &uuid)?;
                    }
                }
                None => {}
            }
        }
        Classification::Current => {
            // Standalone directory maintenance matrix (Git-kind config at non-Git root): fenced remove refuses `git_worktree`/v1-v3 config.
            if let ValidatedWorkspaceCandidateV1::Directory(directory) = &initial
                && fenced
                && resolver.inspect_directory_config_state(directory)?
                    == DirectoryConfigStateV1::WrongKindGitWorktree
            {
                return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
                    DirectoryConfigInvalidReasonV1::WrongKindGitWorktree,
                )
                .into());
            }
        }
    }
    notify(
        &observer,
        DirectMaintenanceBoundaryV1::BeforeLeaseAcquisition,
    );
    let acquisition_started = lease_observer.as_ref().map(|_| Instant::now());
    let lease = ExclusiveMaintenanceLeaseV1::acquire(store.layout(), request.deadline, true)?;
    if let Some(started) = acquisition_started {
        notify_lease(
            &lease_observer,
            DirectMaintenanceBoundaryV1::LeaseAcquired {
                wait: started.elapsed(),
            },
            &store,
            &lease,
        );
    }
    let (candidate, _) = resolver.resolve_workspace_candidate_existing(
        request.selector.clone(),
        request.explicit_target,
        request.deadline,
        crate::workspace::GitConflictStoreInspectionV1::IntermediateOnly,
    )?;
    if let Some(expected) = confirmed_target
        && (candidate.root() != &expected.workspace_root
            || candidate.workspace_kind() != expected.workspace_kind)
    {
        return Err(WorkspaceResolutionErrorV1::ConfirmedRemovalTargetChanged.into());
    }
    if candidate.workspace_kind() != initial.workspace_kind() || candidate.root() != initial.root()
    {
        return Err(DirectStoreErrorV1::Maintenance.into());
    }
    resolver.revalidate_workspace_candidate(&candidate)?;
    if matches!(candidate, ValidatedWorkspaceCandidateV1::GitWorktree(_)) {
        match podway_store::direct_store::inspect_direct_store_workspace_kind_under_exclusive_lease_v1(
            &lease,
            store.layout(),
            request.deadline,
        ) {
            Ok(podway_store::direct_store::DirectStoreKindInspectionV1::Kind(
                podway_core::WorkspaceKindV1::Directory,
            )) => {
                return Err(WorkspaceResolutionErrorV1::SameRootGitDirectoryConflict.into());
            }
            Err(
                error @ (DirectStoreErrorV1::Maintenance
                | DirectStoreErrorV1::Busy
                | DirectStoreErrorV1::ConnectionBusy
                | DirectStoreErrorV1::ReadAdmissionBusy),
            ) => return Err(error.into()),
            _ => {}
        }
    }
    require_destructive_generation_v1(store.layout())?;
    if lease.read_marker(store.layout(), Kind::Reset)?.is_some() {
        return Err(DirectStoreErrorV1::Maintenance.into());
    }
    let digest = identity("workspace.remove", &request, &candidate)?;
    let mut existing_intent = lease.read_marker(store.layout(), Kind::Intent)?;
    let existing_removal = lease.read_marker(store.layout(), Kind::Removal)?;
    if existing_intent.is_none()
        && existing_removal.is_none()
        && fenced
        && let ValidatedWorkspaceCandidateV1::Directory(directory) = &candidate
        && classify_direct_store_v1(store.layout())? == Classification::Current
        && resolver.inspect_directory_config_state(directory)?
            == DirectoryConfigStateV1::WrongKindGitWorktree
    {
        return Err(WorkspaceResolutionErrorV1::DirectoryConfigInvalid(
            DirectoryConfigInvalidReasonV1::WrongKindGitWorktree,
        )
        .into());
    }
    if existing_intent.is_none()
        && let Some(marker) = existing_removal.as_ref()
    {
        let mut value = validate_marker(
            marker,
            "workspace.remove",
            &request,
            &candidate,
            resolver.manifest(),
            &digest,
        )?;
        time_from_marker(&value)?;
        workspace_from_marker(&value)?;
        value["schema"] = serde_json::json!("podway.workspace-maintenance-intent-marker/v2");
        value
            .as_object_mut()
            .ok_or(DirectStoreErrorV1::Unreadable)?
            .remove("phase");
        if !validate_daemon_free_document_v1(
            "podway.workspace-maintenance-intent-marker/v2",
            &value,
        ) {
            return Err(DirectStoreErrorV1::Unreadable.into());
        }
        let intent = marker_from_validated_value(Kind::Intent, &value)?;
        resolver.revalidate_workspace_candidate(&candidate)?;
        lease.write_marker(store.layout(), &intent, None)?;
        existing_intent = Some(intent);
    }
    let (intent, uuid, now, response) = if let Some(intent) = existing_intent {
        let value = validate_marker(
            &intent,
            "workspace.remove",
            &request,
            &candidate,
            resolver.manifest(),
            &digest,
        )?;
        let uuid = workspace_from_marker(&value)?;
        if let Some(uuid) = uuid.as_ref() {
            guard_workspace(&request, uuid)?;
        }
        let now = time_from_marker(&value)?;
        let response = RequestIdV1::new(
            value["response_request_id"]
                .as_str()
                .ok_or(DirectStoreErrorV1::Unreadable)?,
        )?;
        (intent, uuid, now, response)
    } else {
        if existing_removal.is_some() {
            return Err(DirectStoreErrorV1::Maintenance.into());
        }
        let uuid = match classify_direct_store_v1(store.layout())? {
            Classification::Current => {
                let observed =
                    store.read_under_exclusive_lease(&lease, request.deadline, |snapshot| {
                        guard_workspace(&request, snapshot.binding().workspace_uuid())?;
                        let current = if resolver.uses_execution_groups() {
                            snapshot
                                .successor_state(
                                    crate::successor_execution::admit_candidate_definition,
                                )
                                .map_err(|_| DirectStoreErrorV1::Unreadable)?
                                .map(|(state, _)| state.lifecycle())
                        } else {
                            snapshot
                                .current_graph()?
                                .map(|graph| graph.trace().lifecycle())
                        };
                        let active = matches!(
                            current,
                            Some(
                                podway_core::SessionLifecycle::Prepared
                                    | podway_core::SessionLifecycle::Running
                            )
                        );
                        Ok((snapshot.binding().workspace_uuid().clone(), active))
                    });
                let (uuid, active) = match observed {
                    Ok(value) => (Some(value.0), value.1),
                    Err(error) if unfenced_invalid_current_store(&request, &error) => {
                        require_destructive_generation_v1(store.layout())?;
                        (None, false)
                    }
                    Err(DirectStoreErrorV1::KindConflict {
                        expected: podway_core::WorkspaceKindV1::Directory,
                        actual: podway_core::WorkspaceKindV1::GitWorktree,
                    }) if !fenced => {
                        // ADR-0047 Settlement D-01 & Standalone directory maintenance matrix (Git-kind config at non-Git root): unfenced interactive removal
                        // of a `git_worktree`-kind `.podway/` at a non-Git root is permitted only
                        // when `.podway/config.yaml` declares Git-kind config (`v1`-`v3` or
                        // `v4(git_worktree)`), and still enforces `--force` on active sessions.
                        let ValidatedWorkspaceCandidateV1::Directory(directory) = &candidate else {
                            return Err(DirectStoreErrorV1::KindConflict {
                                expected: podway_core::WorkspaceKindV1::Directory,
                                actual: podway_core::WorkspaceKindV1::GitWorktree,
                            }
                            .into());
                        };
                        if resolver.inspect_directory_config_state(directory)?
                            != DirectoryConfigStateV1::WrongKindGitWorktree
                        {
                            return Err(DirectStoreErrorV1::KindConflict {
                                expected: podway_core::WorkspaceKindV1::Directory,
                                actual: podway_core::WorkspaceKindV1::GitWorktree,
                            }
                            .into());
                        }
                        require_destructive_generation_v1(store.layout())?;
                        let active = match podway_store::direct_store::inspect_direct_store_has_active_session_under_exclusive_lease_v1(
                            &lease,
                            store.layout(),
                            request.deadline,
                        ) {
                            Ok(active) => active,
                            Err(err) if err.is_invalid_current_state() => false,
                            Err(err) => return Err(err.into()),
                        };
                        (None, active)
                    }
                    Err(error) => return Err(error.into()),
                };
                if active && !request.force {
                    return Err(DirectMaintenanceErrorV1::ForceRequired);
                }
                uuid
            }
            Classification::Missing => None,
            Classification::Legacy { generation, marker } => {
                return Err(DirectStoreErrorV1::Legacy { generation, marker }.into());
            }
            Classification::Newer { generation } => {
                return Err(DirectStoreErrorV1::UnsupportedGeneration { generation }.into());
            }
            Classification::Maintenance => return Err(DirectStoreErrorV1::Maintenance.into()),
            Classification::Unrecognized => return Err(DirectStoreErrorV1::Unreadable.into()),
        };
        let now = clock.now();
        let intent = make_marker(
            Kind::Intent,
            "workspace.remove",
            &request,
            &candidate,
            resolver.manifest(),
            &digest,
            uuid.as_ref(),
            now,
            &request.request_id,
            None,
        )?;
        resolver.revalidate_workspace_candidate(&candidate)?;
        lease.write_marker(store.layout(), &intent, None)?;
        notify(&observer, DirectMaintenanceBoundaryV1::IntentPublished);
        (intent, uuid, now, request.request_id.clone())
    };
    let mut marker = match existing_removal {
        Some(marker) => {
            validate_marker(
                &marker,
                "workspace.remove",
                &request,
                &candidate,
                resolver.manifest(),
                &digest,
            )?;
            match_intent(&intent, &marker)?;
            marker
        }
        None => {
            let marker = make_marker(
                Kind::Removal,
                "workspace.remove",
                &request,
                &candidate,
                resolver.manifest(),
                &digest,
                uuid.as_ref(),
                now,
                &response,
                Some("prepared"),
            )?;
            resolver.revalidate_workspace_candidate(&candidate)?;
            lease.write_marker(store.layout(), &marker, None)?;
            notify(&observer, DirectMaintenanceBoundaryV1::MarkerPublished);
            marker
        }
    };
    let removal = ValidatedPodwayRemovalDirectoryV1::open_candidate(&candidate)?
        .ok_or(WorkspaceRemovalFilesystemErrorV1::UnsafePath)?;
    if phase(&marker)? == "prepared" {
        lease.revalidate(store.layout())?;
        resolver.revalidate_workspace_candidate(&candidate)?;
        notify_lease(
            &lease_observer,
            DirectMaintenanceBoundaryV1::BeforeRuntimeDestruction,
            &store,
            &lease,
        );
        require_destructive_generation_v1(store.layout())?;
        removal.clear_direct_contents(false)?;
        notify(&observer, DirectMaintenanceBoundaryV1::RuntimeCleared);
        let next = with_phase(&marker, "runtime_removed")?;
        resolver.revalidate_workspace_candidate(&candidate)?;
        lease.write_marker(store.layout(), &next, Some(&marker))?;
        marker = next;
        notify(&observer, DirectMaintenanceBoundaryV1::PhaseAdvanced);
    }
    if phase(&marker)? == "runtime_removed" {
        lease.revalidate(store.layout())?;
        resolver.revalidate_workspace_candidate(&candidate)?;
        removal.clear_direct_contents(true)?;
        let next = with_phase(&marker, "configuration_removed")?;
        resolver.revalidate_workspace_candidate(&candidate)?;
        lease.write_marker(store.layout(), &next, Some(&marker))?;
        marker = next;
        notify(&observer, DirectMaintenanceBoundaryV1::PhaseAdvanced);
    }
    // Prepare the complete response before namespace deletion destroys retention.
    let output = removal_result(&response, now, &candidate, uuid.as_ref(), false, true)?;
    let mut precommit_error: Option<WorkspaceResolutionErrorV1> = None;
    let finish = removal.finish_direct_removal(
        || {
            if let Err(error) = resolver.revalidate_workspace_candidate(&candidate) {
                precommit_error = Some(error);
                return Err(WorkspaceRemovalFilesystemErrorV1::UnsafePath);
            }
            lease
                .revalidate(store.layout())
                .map_err(|_| WorkspaceRemovalFilesystemErrorV1::UnsafePath)?;
            if lease
                .read_marker(store.layout(), Kind::Intent)
                .map_err(|_| WorkspaceRemovalFilesystemErrorV1::MarkerChanged)?
                .as_ref()
                != Some(&intent)
                || lease
                    .read_marker(store.layout(), Kind::Removal)
                    .map_err(|_| WorkspaceRemovalFilesystemErrorV1::MarkerChanged)?
                    .as_ref()
                    != Some(&marker)
            {
                return Err(WorkspaceRemovalFilesystemErrorV1::MarkerChanged);
            }
            notify(&observer, DirectMaintenanceBoundaryV1::BeforeFinalRemoval);
            Ok(())
        },
        || {
            notify(
                &observer,
                DirectMaintenanceBoundaryV1::AfterFirstRemovalMarker,
            )
        },
        || {
            notify(
                &observer,
                DirectMaintenanceBoundaryV1::AfterLastRemovalMarker,
            )
        },
        || {
            notify(
                &observer,
                DirectMaintenanceBoundaryV1::AfterRuntimeDirectoryRemoval,
            )
        },
    );
    if let Some(error) = precommit_error {
        return Err(error.into());
    }
    finish?;
    notify(&observer, DirectMaintenanceBoundaryV1::DirectoriesRemoved);
    Ok((output, candidate.workspace_kind()))
}

fn guard_workspace(
    request: &DirectMaintenanceRequestV1,
    actual: &WorkspaceId,
) -> Result<(), DirectStoreErrorV1> {
    for expected in
        workspace_identity_fences_v1(request.expected_workspace_id.as_ref(), &request.selector)
    {
        if expected != actual {
            return Err(DirectStoreErrorV1::ExpectedWorkspaceUuidMismatch {
                expected: expected.clone(),
                actual: actual.clone(),
            });
        }
    }
    Ok(())
}
fn identity(
    command: &str,
    request: &DirectMaintenanceRequestV1,
    candidate: &ValidatedWorkspaceCandidateV1,
) -> Result<Sha256Digest, DirectStoreErrorV1> {
    marker_request_digest_v1(&serde_json::json!({"command":command,
        "root_identity":candidate.marker_root_identity(),"request":request_parameters(request)}))
}

fn request_parameters(request: &DirectMaintenanceRequestV1) -> serde_json::Value {
    let workspace =
        workspace_identity_fences_v1(request.expected_workspace_id.as_ref(), &request.selector)
            .next();
    serde_json::json!({"workspace_uuid":workspace,
        "force":request.force})
}

pub(crate) fn marker_request_digest_v1(
    value: &serde_json::Value,
) -> Result<Sha256Digest, DirectStoreErrorV1> {
    let canonical = canonicalize_json_v1(
        &serde_json::json!({"command":value["command"],"root_identity":value["root_identity"],
        "confirmed":true,"request":value["request"]}),
    )
    .map_err(|_| DirectStoreErrorV1::Unreadable)?;
    Ok(
        Sha256Digest::new(format!("sha256:{:x}", Sha256::digest(canonical.as_bytes())))
            .expect("SHA-256 is canonical"),
    )
}
#[allow(clippy::too_many_arguments)]
fn make_marker(
    kind: Kind,
    command: &str,
    request: &DirectMaintenanceRequestV1,
    candidate: &ValidatedWorkspaceCandidateV1,
    manifest: &Sha256Digest,
    digest: &Sha256Digest,
    uuid: Option<&WorkspaceId>,
    now: UnixMillis,
    response: &RequestIdV1,
    phase: Option<&str>,
) -> Result<Marker, DirectMaintenanceErrorV1> {
    let schema = match kind {
        Kind::Intent => "podway.workspace-maintenance-intent-marker/v2",
        Kind::Reset => "podway.workspace-reset-marker/v2",
        Kind::Removal => "podway.workspace-removal-marker/v3",
    };
    let mut value = serde_json::json!({"schema":schema,"operation_id":response,"idempotency_key":request.key.as_str(),
        "request_digest":digest,"response_request_id":response,"workspace_uuid":uuid,
        "request":request_parameters(request),
        "root_identity":candidate.marker_root_identity(),"contract_manifest_digest":manifest,
        "created_at":Rfc3339MillisV1::from_unix_millis(now.get())?,"command":command});
    if let Some(phase) = phase {
        value["phase"] = serde_json::json!(phase);
    }
    if !validate_daemon_free_document_v1(schema, &value) {
        return Err(DirectStoreErrorV1::InvalidInput {
            reason: "invalid maintenance marker",
        }
        .into());
    }
    Ok(marker_from_validated_value(kind, &value)?)
}

/// Callers retain schema validation, field transformations and error policy.
fn marker_from_validated_value(
    kind: Kind,
    value: &serde_json::Value,
) -> Result<Marker, DirectStoreErrorV1> {
    let canonical = canonicalize_json_v1(value).map_err(|_| DirectStoreErrorV1::Unreadable)?;
    let document =
        CanonicalExecutionJsonV1::new(canonical).map_err(|_| DirectStoreErrorV1::Unreadable)?;
    Marker::new(kind, document)
}
fn validate_marker(
    marker: &Marker,
    command: &str,
    request: &DirectMaintenanceRequestV1,
    candidate: &ValidatedWorkspaceCandidateV1,
    manifest: &Sha256Digest,
    digest: &Sha256Digest,
) -> Result<serde_json::Value, DirectMaintenanceErrorV1> {
    let value: serde_json::Value = serde_json::from_str(marker.document().as_str())
        .map_err(|_| DirectStoreErrorV1::Unreadable)?;
    let schema = value["schema"]
        .as_str()
        .ok_or(DirectStoreErrorV1::Unreadable)?;
    if !validate_daemon_free_document_v1(schema, &value)
        || value["command"] != command
        || value["root_identity"] != candidate.marker_root_identity()
        || value["contract_manifest_digest"] != manifest.as_str()
        || value["idempotency_key"] != request.key.as_str()
    {
        return Err(DirectStoreErrorV1::Maintenance.into());
    }
    let fence = if command == "workspace.remove" {
        &value["workspace_uuid"]
    } else {
        &value["request"]["workspace_uuid"]
    };
    if let Some(uuid) = fence.as_str() {
        let uuid = WorkspaceId::new(uuid).map_err(|_| DirectStoreErrorV1::Unreadable)?;
        guard_workspace(request, &uuid)?;
    }
    if value["request_digest"] != digest.as_str() || value["request"] != request_parameters(request)
    {
        return Err(DirectStoreErrorV1::Maintenance.into());
    }
    Ok(value)
}
fn match_intent(intent: &Marker, operation: &Marker) -> Result<(), DirectStoreErrorV1> {
    let mut intent: serde_json::Value = serde_json::from_str(intent.document().as_str())
        .map_err(|_| DirectStoreErrorV1::Unreadable)?;
    let mut operation: serde_json::Value = serde_json::from_str(operation.document().as_str())
        .map_err(|_| DirectStoreErrorV1::Unreadable)?;
    intent
        .as_object_mut()
        .ok_or(DirectStoreErrorV1::Unreadable)?
        .remove("schema");
    let object = operation
        .as_object_mut()
        .ok_or(DirectStoreErrorV1::Unreadable)?;
    object.remove("schema");
    object.remove("phase");
    if intent != operation {
        return Err(DirectStoreErrorV1::Maintenance);
    }
    Ok(())
}
fn workspace_from_marker(
    value: &serde_json::Value,
) -> Result<Option<WorkspaceId>, DirectStoreErrorV1> {
    if value["workspace_uuid"].is_null() {
        return Ok(None);
    }
    WorkspaceId::new(
        value["workspace_uuid"]
            .as_str()
            .ok_or(DirectStoreErrorV1::Unreadable)?,
    )
    .map(Some)
    .map_err(|_| DirectStoreErrorV1::Unreadable)
}
fn time_from_marker(value: &serde_json::Value) -> Result<UnixMillis, DirectMaintenanceErrorV1> {
    Ok(UnixMillis::new(
        Rfc3339MillisV1::new(
            value["created_at"]
                .as_str()
                .ok_or(DirectStoreErrorV1::Unreadable)?,
        )?
        .to_unix_millis()
        .ok_or(DirectStoreErrorV1::Unreadable)?,
    ))
}
fn phase(marker: &Marker) -> Result<String, DirectStoreErrorV1> {
    let value: serde_json::Value = serde_json::from_str(marker.document().as_str())
        .map_err(|_| DirectStoreErrorV1::Unreadable)?;
    Ok(value["phase"]
        .as_str()
        .ok_or(DirectStoreErrorV1::Unreadable)?
        .to_owned())
}
fn with_phase(marker: &Marker, phase: &str) -> Result<Marker, DirectStoreErrorV1> {
    let mut value: serde_json::Value = serde_json::from_str(marker.document().as_str())
        .map_err(|_| DirectStoreErrorV1::Unreadable)?;
    value["phase"] = serde_json::json!(phase);
    let schema = value["schema"]
        .as_str()
        .ok_or(DirectStoreErrorV1::Unreadable)?;
    if !validate_daemon_free_document_v1(schema, &value) {
        return Err(DirectStoreErrorV1::Unreadable);
    }
    marker_from_validated_value(marker.kind(), &value)
}
fn notify(observer: &Option<Observer>, boundary: DirectMaintenanceBoundaryV1) {
    if let Some(observer) = observer {
        observer(boundary);
    }
}
fn notify_lease(
    observer: &Option<LeaseObserver>,
    boundary: DirectMaintenanceBoundaryV1,
    store: &podway_store::direct_store::DirectStoreV1,
    lease: &ExclusiveMaintenanceLeaseV1,
) {
    if let Some(observer) = observer {
        observer(boundary, store, lease);
    }
}
fn canonical(output: OutputEnvelopeV4) -> Result<CanonicalExecutionJsonV1, DirectStoreErrorV1> {
    CanonicalExecutionJsonV1::new(
        canonicalize_json_v1(&output).map_err(|_| DirectStoreErrorV1::Unreadable)?,
    )
    .map_err(|_| DirectStoreErrorV1::InvalidInput {
        reason: "maintenance output exceeds bound",
    })
}
fn decode(
    document: &CanonicalExecutionJsonV1,
) -> Result<OutputEnvelopeV4, DirectMaintenanceErrorV1> {
    Ok(OutputEnvelopeV4::from_value(
        serde_json::from_str(document.as_str()).map_err(|_| DirectStoreErrorV1::Unreadable)?,
    )?)
}
fn envelope(
    response: &RequestIdV1,
    command: &str,
    now: UnixMillis,
    workspace: Option<(&WorkspaceId, &ValidatedWorkspaceCandidateV1, u64)>,
    result: serde_json::Value,
) -> Result<OutputEnvelopeV4, DirectMaintenanceErrorV1> {
    Ok(OutputEnvelopeV4::new(OutputEnvelopeInputV4 {
        request_id: response.clone(),
        command: CommandNameV1::new(command)?,
        generated_at: Rfc3339MillisV1::from_unix_millis(now.get())?,
        workspace: workspace
            .map(|(uuid, candidate, sequence)| {
                WorkspaceOutputV1::new(uuid.clone(), candidate.root().display().as_str(), sequence)
            })
            .transpose()?,
        session: None,
        result: result
            .as_object()
            .expect("maintenance result is an object")
            .clone(),
        warnings: Vec::new(),
    })?)
}
fn unfenced_invalid_current_store(
    request: &DirectMaintenanceRequestV1,
    error: &DirectStoreErrorV1,
) -> bool {
    !workspace_request_is_fenced_v1(request.expected_workspace_id.as_ref(), &request.selector)
        && error.is_invalid_current_state()
}

fn removal_result(
    response: &RequestIdV1,
    now: UnixMillis,
    candidate: &ValidatedWorkspaceCandidateV1,
    uuid: Option<&WorkspaceId>,
    absent: bool,
    removed: bool,
) -> Result<OutputEnvelopeV4, DirectMaintenanceErrorV1> {
    envelope(
        response,
        "workspace.remove",
        now,
        None,
        serde_json::json!({"schema":"podway.workspace-removal-result/v2",
        "worktree_root":candidate.root().display().as_str(),"workspace_uuid":uuid,
        "podway_directory_removed":removed,"already_absent":absent}),
    )
}
