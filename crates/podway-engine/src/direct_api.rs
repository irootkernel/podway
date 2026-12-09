//! Typed in-process request boundary shared by CLI and programmatic callers.

use sha2::{Digest as _, Sha256};
use std::{cell::Cell, sync::Arc, time::Instant};

use podway_core::{ContextRefListV1, SessionId, WorkspaceId, WorkspaceKindV1};
use podway_git::GitResolverContractV1;
pub use podway_git::{
    DiagnosticPathDisplayV1, LosslessPathV1, NativeGitResolverV1, WORKTREE_SELECTOR_VERSION_V1,
    WorktreeSelectorV1,
};
use podway_protocol::{
    CommandNameV1, ContractGenerationV1, DelegationAcceptV1, ErrorEnvelopeV2, ItemRecordManyV1,
    OutputEnvelopeV4, ProcedureV2MutationCommandV1, ProtocolError, RequestIdV1, Rfc3339MillisV1,
};
pub use podway_store::IdempotencyKeyV1;
use podway_store::direct_store::DirectStoreErrorV1;

use crate::{
    direct_delegation::{DirectDelegationRequestV1, accept_delegation_v1},
    direct_error::{DirectErrorContextV1, DirectMaintenanceRecoveryV1, render_direct_error_v1},
    direct_execution::{
        DirectCursorCommandV1, DirectCursorRequestV1, DirectExecutionErrorV1, DirectIdSourceV1,
        DirectPreflightFactsRequestV1, DirectPreflightFactsResponseV1, DirectReadCommandV1,
        DirectReadRequestV1, OutcomeLookupRequestV1, execute_cursor_with_context_v1,
        execute_read_v1, lookup_outcome_v1, preflight_facts_with_view_v1,
    },
    direct_items::{
        DirectItemCommandV1, DirectItemRequestV1, DirectRecordManyRequestV1,
        execute_item_with_context_v1, record_many_with_observation_v1,
    },
    direct_maintenance::{DirectMaintenanceRequestV1, reset_all_v1},
    direct_procedure::{DirectProcedureRequestV1, execute_procedure_with_context_v1},
    direct_sessions::{
        DirectSessionCommandV1, DirectSessionRequestV1, execute_session_with_context_v1,
    },
    direct_start::{DirectStartCommandV1, DirectStartRequestV1, start_session_with_context_v1},
    direct_workspace::{
        DirectWorkspaceMutationRequestV1, DirectWorkspaceReadRequestV1, doctor_workspace_v1,
        initialize_workspace_for_kind_v1, repair_workspace_v1, show_workspace_v1,
    },
    execution::ExecutionClockV1,
    workspace::DirectWorkspaceResolverV1,
};

#[derive(Clone, Debug)]
pub enum DirectCommandV1 {
    Read {
        command: DirectReadCommandV1,
        expected_session_id: Option<SessionId>,
    },
    Start {
        command: DirectStartCommandV1,
        context_refs: ContextRefListV1,
    },
    Cursor(DirectCursorCommandV1),
    Item(DirectItemCommandV1),
    RecordMany(ItemRecordManyV1),
    SuccessorMutation(crate::successor_execution::DirectSuccessorMutationV1),
    SuccessorWrite(crate::successor_execution::DirectSuccessorWriteV1),
    SuccessorHistory(crate::successor_execution::DirectSuccessorHistoryV1),
    Procedure(ProcedureV2MutationCommandV1),
    Session(DirectSessionCommandV1),
    WorkspaceInit {
        repair: bool,
        workspace_kind: WorkspaceKindV1,
    },
    WorkspaceShow,
    /// Explicit native Git/config-only Dolgorae permission query; no Store identity.
    IntegrationShow,
    WorkspaceDoctor {
        deep: bool,
    },
    WorkspaceRepair,
    DelegationAccept(DelegationAcceptV1),
    SuccessorDelegationAccept(podway_protocol::ScopedDelegationAcceptInputV1),
    OutcomeLookup {
        key: IdempotencyKeyV1,
    },
    WorkspaceResetAll {
        confirmed: bool,
    },
    WorkspaceRemove {
        confirmed: bool,
        force: bool,
        explicit_target: bool,
    },
}

impl DirectCommandV1 {
    pub fn command_name(&self) -> &'static str {
        match self {
            Self::Read { command, .. } => command.command_name(),
            Self::Start { command, .. } => command.slice().command_name(),
            Self::Cursor(command) => command.slice_command().command_name(),
            Self::Item(command) => command.slice_command().command_name(),
            Self::RecordMany(_) => "item.record_many",
            Self::SuccessorMutation(command) => command.command_name(),
            Self::SuccessorWrite(command) => command.command_name(),
            Self::SuccessorHistory(input) => input.command.command_name(),
            Self::Procedure(command) => command.command_name(),
            Self::Session(command) => command.slice().command_name(),
            Self::WorkspaceInit { .. } => "workspace.init",
            Self::WorkspaceShow => "workspace.show",
            Self::IntegrationShow => "integration.show",
            Self::WorkspaceDoctor { .. } => "workspace.doctor",
            Self::WorkspaceRepair => "workspace.repair",
            Self::DelegationAccept(_) | Self::SuccessorDelegationAccept(_) => "delegation.accept",
            Self::OutcomeLookup { .. } => "outcome.lookup",
            Self::WorkspaceResetAll { .. } => "workspace.reset_all",
            Self::WorkspaceRemove { .. } => "workspace.remove",
        }
    }
}

/// One invocation's optional immutable graph hint and transient typed guidance.
/// No Store types, stamps or live guards are exposed to the CLI. A fresh
/// preflight replaces the graph hint; each execution replaces its guidance.
#[derive(Default)]
pub struct DirectInvocationContextV1 {
    prepared: Option<podway_store::direct_store::DirectPreparedGraphV1>,
    removal_force_required: bool,
    removal_workspace_kind: Option<podway_core::WorkspaceKindV1>,
    confirmed_removal_target: Option<DirectRemovalTargetV1>,
}

impl DirectInvocationContextV1 {
    /// Original typed cause from the most recent execution, for human guidance only.
    pub fn removal_force_required(&self) -> bool {
        self.removal_force_required
    }

    /// Resolved workspace kind of the most recent successful `workspace.remove`,
    /// for kind-aware human output rendering without altering public JSON schemas.
    pub fn removal_workspace_kind(&self) -> Option<podway_core::WorkspaceKindV1> {
        self.removal_workspace_kind
    }

    /// Pins the interactively confirmed canonical workspace root and kind for
    /// the single immediately following `workspace.remove` execution so any
    /// mid-prompt root or kind change fails closed before lease acquisition.
    pub fn set_confirmed_removal_target(&mut self, target: DirectRemovalTargetV1) {
        self.confirmed_removal_target = Some(target);
    }
}

pub(crate) fn prepare_graph_v1(
    store: &podway_store::direct_store::DirectStoreV1,
    deadline: Instant,
    context: Option<&mut DirectInvocationContextV1>,
) -> Result<Option<podway_store::direct_store::DirectPreparedGraphV1>, DirectStoreErrorV1> {
    let Some(context) = context else {
        return store.prepare_graph(deadline);
    };
    #[cfg(debug_assertions)]
    let prior = context.prepared.clone();
    let result = store.prepare_graph_with_hint(deadline, &mut context.prepared);
    #[cfg(debug_assertions)]
    if let Some(prior) = prior
        && context.prepared.is_none()
    {
        reads004_preflight_counters::record(&reads004_preflight_counters::CONSUMED);
        if result
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .is_some_and(|current| std::ptr::eq(prior.graph(), current.graph()))
        {
            reads004_preflight_counters::record(&reads004_preflight_counters::REUSED);
        }
    }
    result
}

#[derive(Clone, Debug)]
pub struct DirectRequestV1 {
    pub request_id: RequestIdV1,
    pub selector: WorktreeSelectorV1,
    pub expected_workspace_id: Option<WorkspaceId>,
    pub command: DirectCommandV1,
    pub idempotency_key: Option<IdempotencyKeyV1>,
    pub deadline: Instant,
    /// Actual host observation time, independent of the mutation clock.
    pub observed_at: Rfc3339MillisV1,
    pub timeout_ms: u64,
    /// Presentation-only contract generation (ADR-0039); never part of
    /// request identity, idempotency or stored outcomes.
    pub generation: ContractGenerationV1,
    /// Opt-in commit-bound observation wrapper for the six selected mutation routes (ADR-0043).
    pub return_observation: bool,
}

fn supports_return_observation_v1(command: &DirectCommandV1) -> bool {
    match command {
        DirectCommandV1::SuccessorMutation(command) => matches!(
            command.command_name(),
            "session.begin" | "session.complete" | "session.decide" | "goal.assess_criteria"
        ),
        DirectCommandV1::SuccessorWrite(
            crate::successor_execution::DirectSuccessorWriteV1::Atomic { .. },
        ) => true,
        DirectCommandV1::Start {
            command: DirectStartCommandV1::Start(command),
            ..
        } => !command.start.dry_run,
        DirectCommandV1::Cursor(DirectCursorCommandV1::Complete(_))
        | DirectCommandV1::RecordMany(_)
        | DirectCommandV1::Procedure(
            ProcedureV2MutationCommandV1::SessionBegin(_)
            | ProcedureV2MutationCommandV1::SessionDecide(_)
            | ProcedureV2MutationCommandV1::GoalAssessCriteria(_),
        ) => true,
        _ => false,
    }
}

#[derive(Clone, Debug)]
pub enum DirectResponseV1 {
    Success(OutputEnvelopeV4),
    Failure(ErrorEnvelopeV2),
}

/// Mutations replay before consulting their clock or identifier source. Error formatting
/// uses the request's host timestamp so rejected requests never stamp a transaction.
pub fn execute_direct_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectRequestV1,
    clock: &impl ExecutionClockV1,
    ids: &impl DirectIdSourceV1,
) -> Result<DirectResponseV1, ProtocolError> {
    execute_direct_inner_v1(resolver, request, clock, ids, None, None, None, None)
}

/// Observe original typed failures and any failed recovery observation without changing dispatch.
#[doc(hidden)]
pub fn execute_direct_with_error_observer_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectRequestV1,
    clock: &impl ExecutionClockV1,
    ids: &impl DirectIdSourceV1,
    observer: impl Fn(&DirectExecutionErrorV1),
) -> Result<DirectResponseV1, ProtocolError> {
    execute_direct_inner_v1(
        resolver,
        request,
        clock,
        ids,
        Some(&observer),
        None,
        None,
        None,
    )
}

type MaintenanceObserver =
    Arc<dyn Fn(crate::direct_maintenance::DirectMaintenanceBoundaryV1) + Send + Sync>;

/// READS-004 debug-only, process-local preflight instrumentation: counters for
/// typed facts facade entries, Standard status dispatches, and graph hints
/// retained, consumed and reused.
/// Release builds compile the counters away entirely; the CLI prints them
/// only under its private test token.
#[cfg(debug_assertions)]
mod reads004_preflight_counters {
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub(super) static RETAINED: AtomicUsize = AtomicUsize::new(0);
    pub(super) static CONSUMED: AtomicUsize = AtomicUsize::new(0);
    pub(super) static REUSED: AtomicUsize = AtomicUsize::new(0);
    pub(super) static FACTS_ENTRIES: AtomicUsize = AtomicUsize::new(0);
    pub(super) static STATUS_DISPATCHES: AtomicUsize = AtomicUsize::new(0);

    pub(super) fn record(counter: &AtomicUsize) {
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

/// Reads the debug-only process-local preflight counters (facts entries,
/// Standard status dispatches). Absent from release builds.
#[cfg(debug_assertions)]
#[doc(hidden)]
pub fn reads004_debug_preflight_counters_v1() -> (usize, usize) {
    use std::sync::atomic::Ordering;
    (
        reads004_preflight_counters::FACTS_ENTRIES.load(Ordering::Relaxed),
        reads004_preflight_counters::STATUS_DISPATCHES.load(Ordering::Relaxed),
    )
}

/// Supporting invocation wiring evidence, absent from release builds.
#[cfg(debug_assertions)]
#[doc(hidden)]
pub fn reads004_debug_graph_hint_counters_v1() -> (usize, usize, usize) {
    use std::sync::atomic::Ordering;
    (
        reads004_preflight_counters::RETAINED.load(Ordering::Relaxed),
        reads004_preflight_counters::CONSUMED.load(Ordering::Relaxed),
        reads004_preflight_counters::REUSED.load(Ordering::Relaxed),
    )
}

/// Execute a distinct Engine request with one invocation-local optional hint.
pub fn execute_direct_with_context_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectRequestV1,
    clock: &impl ExecutionClockV1,
    ids: &impl DirectIdSourceV1,
    context: &mut DirectInvocationContextV1,
) -> Result<DirectResponseV1, ProtocolError> {
    execute_direct_in_context_v1(resolver, request, clock, ids, context, None)
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn execute_direct_with_home_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectRequestV1,
    clock: &impl ExecutionClockV1,
    ids: &impl DirectIdSourceV1,
    home: Option<std::ffi::OsString>,
) -> Result<DirectResponseV1, ProtocolError> {
    execute_direct_inner_v1(resolver, request, clock, ids, None, None, None, Some(home))
}

#[cfg(debug_assertions)]
#[doc(hidden)]
pub fn execute_direct_with_context_and_maintenance_observer_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectRequestV1,
    clock: &impl ExecutionClockV1,
    ids: &impl DirectIdSourceV1,
    context: &mut DirectInvocationContextV1,
    observer: impl Fn(crate::direct_maintenance::DirectMaintenanceBoundaryV1) + Send + Sync + 'static,
) -> Result<DirectResponseV1, ProtocolError> {
    execute_direct_in_context_v1(
        resolver,
        request,
        clock,
        ids,
        context,
        Some(Arc::new(observer)),
    )
}

fn execute_direct_in_context_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectRequestV1,
    clock: &impl ExecutionClockV1,
    ids: &impl DirectIdSourceV1,
    context: &mut DirectInvocationContextV1,
    maintenance_observer: Option<MaintenanceObserver>,
) -> Result<DirectResponseV1, ProtocolError> {
    context.removal_force_required = false;
    context.removal_workspace_kind = None;
    let force_required = Cell::new(false);
    let observer = |error: &DirectExecutionErrorV1| {
        if matches!(
            error,
            DirectExecutionErrorV1::Maintenance(
                crate::direct_maintenance::DirectMaintenanceErrorV1::ForceRequired
            )
        ) {
            force_required.set(true);
        }
    };
    // Classify without validating inputs or moving any command work earlier.
    let consumes = (!request.return_observation
        || supports_return_observation_v1(&request.command))
        && match &request.command {
            DirectCommandV1::Cursor(_)
            | DirectCommandV1::Item(_)
            | DirectCommandV1::Procedure(_) => true,
            DirectCommandV1::Start { command, .. } => !command.input().dry_run,
            DirectCommandV1::Session(DirectSessionCommandV1::Reset(input)) => !input.dry_run,
            DirectCommandV1::Session(DirectSessionCommandV1::Archive(_)) => true,
            _ => false,
        };
    let result = execute_direct_inner_v1(
        resolver,
        request,
        clock,
        ids,
        Some(&observer),
        maintenance_observer,
        Some(context),
        None,
    );
    context.removal_force_required = force_required.get();
    context.confirmed_removal_target = None;
    if consumes {
        context.prepared = None;
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn execute_direct_inner_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectRequestV1,
    clock: &impl ExecutionClockV1,
    ids: &impl DirectIdSourceV1,
    observer: Option<&dyn Fn(&DirectExecutionErrorV1)>,
    maintenance_observer: Option<MaintenanceObserver>,
    invocation: Option<&mut DirectInvocationContextV1>,
    home_override: Option<Option<std::ffi::OsString>>,
) -> Result<DirectResponseV1, ProtocolError> {
    let mut context = DirectErrorContextV1 {
        request_id: request.request_id.clone(),
        command: CommandNameV1::new(request.command.command_name())?,
        observed_at: request.observed_at.clone(),
        idempotency_key: request.idempotency_key.clone(),
        timeout_ms: request.timeout_ms,
        generation: request.generation,
        successor_store: resolver.uses_execution_groups(),
        directory_target: false,
        maintenance: None,
    };
    let selector = request.selector.clone();
    let result = dispatch(
        resolver,
        request,
        clock,
        ids,
        maintenance_observer,
        invocation,
        home_override,
    );
    match result {
        Ok(output) => Ok(DirectResponseV1::Success(output)),
        Err(error) => Ok(DirectResponseV1::Failure(finish_direct_error_v1(
            error,
            &mut context,
            resolver,
            &selector,
            observer,
        )?)),
    }
}

/// The one shared error finisher: observer notification, maintenance recovery
/// observation with its replacement semantics, and public error rendering.
/// Every direct entry point must fail through this single path.
fn finish_direct_error_v1<R: GitResolverContractV1>(
    mut error: DirectExecutionErrorV1,
    context: &mut DirectErrorContextV1,
    resolver: &DirectWorkspaceResolverV1<R>,
    selector: &WorktreeSelectorV1,
    observer: Option<&dyn Fn(&DirectExecutionErrorV1)>,
) -> Result<ErrorEnvelopeV2, ProtocolError> {
    if let Some(observer) = observer {
        observer(&error);
    }
    if is_maintenance(&error) {
        match observe_maintenance(resolver, selector.clone()) {
            Ok(recovery) => context.maintenance = recovery,
            Err(observation_error) => {
                if let Some(observer) = observer {
                    observer(&observation_error);
                }
                error = observation_error;
            }
        }
    }
    if needs_directory_target_hint(&error) && resolver.selector_is_non_git_directory(selector) {
        context.directory_target = true;
    }
    render_direct_error_v1(&error, context)
}

/// Read-only advisory compatibility observation before human removal confirmation.
/// This entry does not admit removal, validate configuration, acquire a lease or
/// open SQLite. Normal removal must repeat all authoritative checks afterward.
#[derive(Clone, Debug)]
pub struct DirectRemovalPrecheckRequestV1 {
    pub request_id: RequestIdV1,
    pub selector: WorktreeSelectorV1,
    pub explicit_target: bool,
    pub observed_at: Rfc3339MillisV1,
    pub timeout_ms: u64,
    pub generation: ContractGenerationV1,
}

#[derive(Clone, Debug)]
pub struct DirectRemovalTargetV1 {
    pub workspace_root: LosslessPathV1,
    pub workspace_kind: podway_core::WorkspaceKindV1,
}

#[derive(Clone, Debug)]
pub enum DirectRemovalPrecheckOutcomeV1 {
    Ready(DirectRemovalTargetV1),
    Failure(ErrorEnvelopeV2),
}

pub fn precheck_direct_removal_target_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectRemovalPrecheckRequestV1,
) -> Result<DirectRemovalPrecheckOutcomeV1, ProtocolError> {
    let mut context = DirectErrorContextV1 {
        request_id: request.request_id,
        command: CommandNameV1::new("workspace.remove")?,
        observed_at: request.observed_at,
        idempotency_key: None,
        timeout_ms: request.timeout_ms,
        generation: request.generation,
        successor_store: resolver.uses_execution_groups(),
        directory_target: false,
        maintenance: None,
    };
    let result = resolver
        .resolve_workspace_candidate_existing(
            request.selector.clone(),
            request.explicit_target,
            Instant::now() + std::time::Duration::from_millis(request.timeout_ms.max(1)),
            crate::workspace::GitConflictStoreInspectionV1::None,
        )
        .map_err(DirectExecutionErrorV1::from)
        .and_then(|(candidate, store)| {
            podway_store::direct_store::require_destructive_generation_v1(store.layout())
                .map_err(DirectExecutionErrorV1::from)?;
            Ok(DirectRemovalTargetV1 {
                workspace_root: candidate.root().clone(),
                workspace_kind: candidate.workspace_kind(),
            })
        });
    match result {
        Ok(target) => Ok(DirectRemovalPrecheckOutcomeV1::Ready(target)),
        Err(error) => {
            finish_direct_error_v1(error, &mut context, resolver, &request.selector, None)
                .map(DirectRemovalPrecheckOutcomeV1::Failure)
        }
    }
}

pub fn precheck_direct_removal_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectRemovalPrecheckRequestV1,
) -> Result<Option<ErrorEnvelopeV2>, ProtocolError> {
    match precheck_direct_removal_target_v1(resolver, request)? {
        DirectRemovalPrecheckOutcomeV1::Ready(_) => Ok(None),
        DirectRemovalPrecheckOutcomeV1::Failure(error) => Ok(Some(error)),
    }
}

/// Returns true when the canonical selector cleanly resolves as outside any Git
/// repository (`NonGitRepository`), allowing CLI symlink-leaf checks to refuse
/// standalone directory symlink leaves while preserving Git worktree symlink
/// aliases and damaged/unreadable `.git` diagnostics (`WORKSPACE_STATE_UNREADABLE`
/// / ADR-0047 Settlement D-01 damaged/unreadable `.git` diagnostic rule).
pub fn selector_is_clean_non_git_v1(selector: WorktreeSelectorV1) -> bool {
    matches!(
        NativeGitResolverV1::new().resolve_git_only(selector),
        Err(podway_git::GitResolveErrorV1::NonGitRepository)
    )
}

/// READS-004 typed fence-preflight facts entry: renders failures through the
/// same shared error finisher as every direct response, with the original
/// `session.status` command attribution the CLI status preflight consumed.
/// Returns owned typed facts on success; never constructs a public output
/// envelope, and never consumes an idempotency key.
#[doc(hidden)]
pub fn execute_direct_preflight_facts_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectPreflightFactsRequestV1,
    clock: &impl ExecutionClockV1,
) -> Result<DirectPreflightFactsResponseV1, ProtocolError> {
    execute_direct_preflight_facts_inner_v1(resolver, request, clock, None)
}

pub fn execute_direct_preflight_facts_with_context_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectPreflightFactsRequestV1,
    clock: &impl ExecutionClockV1,
    context: &mut DirectInvocationContextV1,
) -> Result<DirectPreflightFactsResponseV1, ProtocolError> {
    execute_direct_preflight_facts_inner_v1(resolver, request, clock, Some(context))
}

fn execute_direct_preflight_facts_inner_v1<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectPreflightFactsRequestV1,
    clock: &impl ExecutionClockV1,
    mut invocation: Option<&mut DirectInvocationContextV1>,
) -> Result<DirectPreflightFactsResponseV1, ProtocolError> {
    if let Some(invocation) = invocation.as_mut() {
        invocation.prepared = None;
    }

    #[cfg(debug_assertions)]
    reads004_preflight_counters::record(&reads004_preflight_counters::FACTS_ENTRIES);
    let mut context = DirectErrorContextV1 {
        request_id: request.request_id.clone(),
        command: CommandNameV1::new(
            DirectReadCommandV1::Status {
                tier: crate::v2_read_service::GraphStatusTierV2::Standard,
                history_before: None,
            }
            .command_name(),
        )?,
        observed_at: request.observed_at.clone(),
        idempotency_key: None,
        timeout_ms: request.timeout_ms,
        generation: request.generation,
        successor_store: resolver.uses_execution_groups(),
        directory_target: false,
        maintenance: None,
    };
    let selector = request.selector.clone();
    let facts = if resolver.uses_execution_groups() {
        crate::successor_execution::preflight_successor_facts(resolver, request)
            .map(|facts| (facts, None))
    } else {
        preflight_facts_with_view_v1(resolver, request, clock, invocation.is_some())
    };
    match facts {
        Ok((facts, view)) => {
            // The composed read has returned: its final witness and guard drops
            // precede conversion and publication into the invocation context.
            if let Some(invocation) = invocation {
                invocation.prepared = view.and_then(|view| view.into_prepared_graph());
                #[cfg(debug_assertions)]
                if invocation.prepared.is_some() {
                    reads004_preflight_counters::record(&reads004_preflight_counters::RETAINED);
                }
            }
            Ok(DirectPreflightFactsResponseV1::Facts(facts))
        }
        Err(error) => Ok(DirectPreflightFactsResponseV1::Failure(
            finish_direct_error_v1(error, &mut context, resolver, &selector, None)?,
        )),
    }
}

fn is_maintenance(error: &DirectExecutionErrorV1) -> bool {
    use crate::{
        direct_maintenance::DirectMaintenanceErrorV1 as M,
        direct_workspace::DirectWorkspaceErrorV1 as W,
        workspace::{
            DirectWorkspaceResolutionErrorV1 as R, WorkspaceRemovalFilesystemErrorV1 as F,
        },
    };
    matches!(
        error,
        DirectExecutionErrorV1::Store(DirectStoreErrorV1::Maintenance)
            | DirectExecutionErrorV1::Workspace(R::Store(DirectStoreErrorV1::Maintenance))
            | DirectExecutionErrorV1::Maintenance(
                M::Workspace(
                    W::Store(DirectStoreErrorV1::Maintenance)
                        | W::Resolution(R::Store(DirectStoreErrorV1::Maintenance))
                ) | M::Filesystem(F::MarkerChanged | F::MarkerMissing)
            )
    )
}

fn needs_directory_target_hint(error: &DirectExecutionErrorV1) -> bool {
    use crate::{
        direct_maintenance::DirectMaintenanceErrorV1 as M,
        direct_workspace::DirectWorkspaceErrorV1 as W,
        workspace::{
            DirectWorkspaceResolutionErrorV1 as R, WorkspaceRemovalFilesystemErrorV1 as F,
        },
    };
    matches!(
        error,
        DirectExecutionErrorV1::Store(_)
            | DirectExecutionErrorV1::Workspace(R::Store(_))
            | DirectExecutionErrorV1::Maintenance(
                M::Workspace(W::Store(_) | W::Resolution(R::Store(_)))
                    | M::Filesystem(
                        F::MaintenanceBusy
                            | F::NotEmptyResidual
                            | F::MarkerChanged
                            | F::MarkerMissing
                    )
            )
    )
}

fn observe_maintenance<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    selector: WorktreeSelectorV1,
) -> Result<Option<DirectMaintenanceRecoveryV1>, DirectExecutionErrorV1> {
    use crate::workspace::{DirectWorkspaceResolutionErrorV1, WorkspaceResolutionErrorV1};
    use podway_git::{GitInvariantViolationV1, GitResolverErrorV1};

    let mut observed_boundary = "maintenance_lock";
    match observe_maintenance_snapshot(resolver, selector.clone(), &mut observed_boundary) {
        Err(DirectExecutionErrorV1::Workspace(DirectWorkspaceResolutionErrorV1::Resolution(
            WorkspaceResolutionErrorV1::Git {
                source:
                    GitResolverErrorV1::Invariant {
                        problem: GitInvariantViolationV1::MetadataChangedDuringResolution,
                    },
                ..
            },
        ))) => {
            let directory_hint = resolver.selector_is_non_git_directory(&selector);
            Ok(Some(DirectMaintenanceRecoveryV1::WriterIdentity {
                boundary: observed_boundary,
                reason: if directory_hint {
                    "Maintenance changed while inspecting recovery. Inspect writer identity, wait for the maintenance owner to finish, then retry with the original key, fences, and --workspace <PATH>."
                } else {
                    "Maintenance changed while inspecting recovery. Inspect writer identity, wait for the maintenance owner to finish, then retry the original request with its key and fences."
                },
                workspace_kind: if directory_hint {
                    WorkspaceKindV1::Directory
                } else {
                    WorkspaceKindV1::GitWorktree
                },
            }))
        }
        Err(DirectExecutionErrorV1::Workspace(DirectWorkspaceResolutionErrorV1::Resolution(
            WorkspaceResolutionErrorV1::Git {
                source: GitResolverErrorV1::NonGitRepository,
                ..
            },
        ))) => Ok(Some(DirectMaintenanceRecoveryV1::WriterIdentity {
            boundary: observed_boundary,
            reason: "Inspect writer identity without opening a Store. Maintenance finished or removed .podway/ while inspecting recovery; check workspace state before retrying with --workspace <PATH>.",
            workspace_kind: WorkspaceKindV1::Directory,
        })),
        observed => observed,
    }
}

fn observe_maintenance_snapshot<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    selector: WorktreeSelectorV1,
    observed_boundary: &mut &'static str,
) -> Result<Option<DirectMaintenanceRecoveryV1>, DirectExecutionErrorV1> {
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    let (candidate, store) = resolver.resolve_workspace_candidate_existing(
        selector,
        true,
        deadline,
        crate::workspace::GitConflictStoreInspectionV1::None,
    )?;
    let workspace_kind = candidate.workspace_kind();
    let marker = match podway_store::direct_store::observe_direct_maintenance_marker_state_v1(
        store.layout(),
    )? {
        Some(podway_store::direct_store::ObservedDirectMaintenanceMarkerV1::Current(marker)) => {
            marker
        }
        Some(podway_store::direct_store::ObservedDirectMaintenanceMarkerV1::PriorSchema {
            kind,
            ..
        }) => {
            let boundary = match kind {
                podway_store::direct_store::DirectMaintenanceMarkerKindV1::Intent => {
                    "intent_marker"
                }
                podway_store::direct_store::DirectMaintenanceMarkerKindV1::Reset => "reset_marker",
                podway_store::direct_store::DirectMaintenanceMarkerKindV1::Removal => {
                    "removal_marker"
                }
            };
            *observed_boundary = boundary;
            resolver.revalidate_workspace_candidate(&candidate)?;
            return Ok(Some(
                DirectMaintenanceRecoveryV1::PriorSchemaWriterIdentity {
                    boundary,
                    reason: "Prior-schema maintenance marker requires its original Podway writer. Inspect writer identity with version --identity and finish or recover with the original writer and workspace.",
                },
            ));
        }
        None => {
            if podway_store::direct_store::classify_direct_store_v1(store.layout())?
                == podway_store::direct_store::DirectStoreClassificationV1::Missing
            {
                resolver.revalidate_workspace_candidate(&candidate)?;
                return Ok(Some(DirectMaintenanceRecoveryV1::WriterIdentity {
                    boundary: "maintenance_lock",
                    reason: "Inspect writer identity without opening a Store. Wait for the maintenance owner to finish, then retry the original request with its key and fences.",
                    workspace_kind,
                }));
            }
            return Ok(None);
        }
    };
    let value: serde_json::Value = serde_json::from_str(marker.document().as_str())
        .map_err(|_| DirectStoreErrorV1::Unreadable)?;
    let boundary = match marker.kind() {
        podway_store::direct_store::DirectMaintenanceMarkerKindV1::Intent => "intent_marker",
        podway_store::direct_store::DirectMaintenanceMarkerKindV1::Reset => "reset_marker",
        podway_store::direct_store::DirectMaintenanceMarkerKindV1::Removal => "removal_marker",
    };
    *observed_boundary = boundary;
    let schema = value["schema"]
        .as_str()
        .ok_or(DirectStoreErrorV1::Unreadable)?;
    if !podway_protocol::validate_daemon_free_document_v1(schema, &value) {
        return Err(DirectStoreErrorV1::Unreadable.into());
    }
    resolver.revalidate_workspace_candidate(&candidate)?;
    if value["contract_manifest_digest"] != resolver.manifest().as_str()
        || value["root_identity"] != candidate.marker_root_identity()
    {
        return Ok(Some(DirectMaintenanceRecoveryV1::WriterIdentity {
            boundary,
            reason: "Inspect the current writer identity; resume this marker with its original Podway writer and original workspace. The current writer cannot recover it.",
            workspace_kind,
        }));
    }
    let key = IdempotencyKeyV1::new(
        value["idempotency_key"]
            .as_str()
            .ok_or(DirectStoreErrorV1::Unreadable)?,
    )
    .map_err(|_| DirectStoreErrorV1::Unreadable)?;
    resolver.revalidate_workspace_candidate(&candidate)?;
    let parameters = || -> Result<_, DirectExecutionErrorV1> {
        if crate::direct_maintenance::marker_request_digest_v1(&value)?.as_str()
            != value["request_digest"]
                .as_str()
                .ok_or(DirectStoreErrorV1::Unreadable)?
        {
            return Err(DirectStoreErrorV1::Unreadable.into());
        }
        let workspace = match value["request"]["workspace_uuid"].as_str() {
            Some(uuid) => Some(WorkspaceId::new(uuid).map_err(|_| DirectStoreErrorV1::Unreadable)?),
            None if value["request"]["workspace_uuid"].is_null() => None,
            _ => return Err(DirectStoreErrorV1::Unreadable.into()),
        };
        let force = value["request"]["force"]
            .as_bool()
            .ok_or(DirectStoreErrorV1::Unreadable)?;
        Ok((workspace, force))
    };
    Ok(match value["command"].as_str() {
        Some("workspace.reset_all") => {
            let (workspace, _) = parameters()?;
            Some(DirectMaintenanceRecoveryV1::Reset {
                boundary,
                key,
                workspace,
                workspace_kind,
            })
        }
        Some("workspace.remove") => {
            let (workspace, force) = parameters()?;
            Some(DirectMaintenanceRecoveryV1::Removal {
                boundary,
                key,
                workspace,
                force,
                workspace_kind,
            })
        }
        Some("workspace.init") => {
            let workspace = WorkspaceId::new(
                value["workspace_uuid"]
                    .as_str()
                    .ok_or(DirectStoreErrorV1::Unreadable)?,
            )
            .map_err(|_| DirectStoreErrorV1::Unreadable)?;
            let mut matched = None;
            'search: for init_kind in [
                podway_core::WorkspaceKindV1::GitWorktree,
                podway_core::WorkspaceKindV1::Directory,
            ] {
                for repair in [false, true] {
                    let command = podway_protocol::SliceCommandV1::WorkspaceInit(
                        podway_protocol::WorkspaceInitV1 {
                            repair,
                            workspace_kind: init_kind,
                        },
                    );
                    let canonical = podway_protocol::canonical_direct_slice_mutation_identity_v1(
                        &command, &workspace,
                    )
                    .map_err(|_| DirectStoreErrorV1::Unreadable)?;
                    if value["request_digest"]
                        == format!("sha256:{:x}", Sha256::digest(canonical.as_bytes()))
                    {
                        matched = Some((init_kind, repair));
                        break 'search;
                    }
                }
            }
            let (init_kind, repair) = matched.ok_or(DirectStoreErrorV1::Unreadable)?;
            Some(DirectMaintenanceRecoveryV1::Init {
                key,
                repair,
                workspace_kind: init_kind,
            })
        }
        Some("workspace.migrate") => Some(DirectMaintenanceRecoveryV1::WriterIdentity {
            boundary,
            reason: "Inspect writer identity; this writer declares no predecessor. Resume the migration intent with its original Podway writer and original worktree.",
            workspace_kind,
        }),
        _ => return Err(DirectStoreErrorV1::Unreadable.into()),
    })
}

fn dispatch<R: GitResolverContractV1>(
    resolver: &DirectWorkspaceResolverV1<R>,
    request: DirectRequestV1,
    clock: &impl ExecutionClockV1,
    ids: &impl DirectIdSourceV1,
    maintenance_observer: Option<MaintenanceObserver>,
    mut invocation: Option<&mut DirectInvocationContextV1>,
    home_override: Option<Option<std::ffi::OsString>>,
) -> Result<OutputEnvelopeV4, DirectExecutionErrorV1> {
    if resolver.uses_execution_groups()
        && matches!(
            request.command,
            DirectCommandV1::Item(_)
                | DirectCommandV1::RecordMany(_)
                | DirectCommandV1::Cursor(_)
                | DirectCommandV1::DelegationAccept(_)
                | DirectCommandV1::Procedure(
                    ProcedureV2MutationCommandV1::SessionBegin(_)
                        | ProcedureV2MutationCommandV1::SessionDecide(_)
                        | ProcedureV2MutationCommandV1::SessionRework(_)
                        | ProcedureV2MutationCommandV1::GoalDefine(_)
                        | ProcedureV2MutationCommandV1::GoalRevise(_)
                        | ProcedureV2MutationCommandV1::GoalAssessCriterion(_)
                        | ProcedureV2MutationCommandV1::GoalAssessCriteria(_)
                )
        )
    {
        return Err(DirectExecutionErrorV1::InvalidRequest);
    }
    if request.return_observation && !supports_return_observation_v1(&request.command) {
        return Err(DirectExecutionErrorV1::Store(
            DirectStoreErrorV1::InvalidInput {
                reason: "return_observation is not supported for this command",
            },
        ));
    }
    let key = || {
        request.idempotency_key.clone().ok_or_else(|| {
            DirectExecutionErrorV1::Store(DirectStoreErrorV1::InvalidInput {
                reason: "mutation requires an idempotency key",
            })
        })
    };
    let read = || DirectWorkspaceReadRequestV1 {
        request_id: request.request_id.clone(),
        selector: request.selector.clone(),
        expected_workspace_id: request.expected_workspace_id.clone(),
        deadline: request.deadline,
    };
    let mutation = || {
        Ok::<_, DirectExecutionErrorV1>(DirectWorkspaceMutationRequestV1 {
            request_id: request.request_id.clone(),
            selector: request.selector.clone(),
            expected_workspace_id: request.expected_workspace_id.clone(),
            key: key()?,
            deadline: request.deadline,
        })
    };
    match request.command {
        DirectCommandV1::Read {
            command,
            expected_session_id,
        } => {
            #[cfg(debug_assertions)]
            if matches!(command, DirectReadCommandV1::Status { .. }) {
                reads004_preflight_counters::record(&reads004_preflight_counters::STATUS_DISPATCHES);
            }
            let read = DirectReadRequestV1 {
                request_id: request.request_id,
                selector: request.selector,
                expected_workspace_id: request.expected_workspace_id,
                expected_session_id,
                command,
                deadline: request.deadline,
                generation: request.generation,
            };
            execute_read_v1(resolver, read, clock)
        }
        DirectCommandV1::Start {
            command,
            context_refs,
        } => {
            let start = DirectStartRequestV1 {
                request_id: request.request_id,
                selector: request.selector,
                expected_workspace_id: request.expected_workspace_id,
                key: request.idempotency_key,
                command,
                context_refs,
                deadline: request.deadline,
            };
            if resolver.uses_execution_groups() {
                use crate::successor_execution::{SuccessorMutationResponseV1, start_native_successor_with_response};
                let response = start_native_successor_with_response(
                    resolver, start, clock, ids,
                    SuccessorMutationResponseV1::Public { return_observation: request.return_observation },
                )?;
                return serde_json::from_str(response.as_str()).map_err(|_| DirectStoreErrorV1::Unreadable.into());
            }
            start_session_with_context_v1(resolver, start, clock, ids, invocation, request.return_observation)
        }
        DirectCommandV1::Cursor(command) => execute_cursor_with_context_v1(
            resolver,
            DirectCursorRequestV1 {
                key: key()?,
                request_id: request.request_id,
                selector: request.selector,
                expected_workspace_id: request.expected_workspace_id,
                command,
                deadline: request.deadline,
            },
            clock,
            ids,
            invocation,
            request.return_observation,
        ),
        DirectCommandV1::Item(command) => execute_item_with_context_v1(
            resolver,
            DirectItemRequestV1 {
                key: key()?,
                request_id: request.request_id,
                selector: request.selector,
                expected_workspace_id: request.expected_workspace_id,
                command,
                deadline: request.deadline,
            },
            clock,
            invocation,
        ),
        DirectCommandV1::RecordMany(input) => record_many_with_observation_v1(
            resolver,
            DirectRecordManyRequestV1 {
                key: key()?,
                request_id: request.request_id,
                selector: request.selector,
                expected_workspace_id: request.expected_workspace_id,
                input,
                deadline: request.deadline,
            },
            clock,
            request.return_observation,
        ),
        DirectCommandV1::SuccessorMutation(operation) => {
            use crate::successor_execution::{
                DirectSuccessorMutationRequestV1, SuccessorMutationResponseV1,
                dispatch_successor_mutation,
            };
            let response = dispatch_successor_mutation(
                resolver,
                DirectSuccessorMutationRequestV1 {
                    key: key()?,
                    request_id: request.request_id,
                    selector: request.selector,
                    expected_workspace_id: request.expected_workspace_id.ok_or(DirectExecutionErrorV1::InvalidRequest)?,
                    deadline: request.deadline,
                    operation,
                    response: SuccessorMutationResponseV1::Public {
                        return_observation: request.return_observation,
                    },
                },
                clock,
                ids,
            )?;
            serde_json::from_str(response.as_str()).map_err(|_| DirectStoreErrorV1::Unreadable.into())
        }
        DirectCommandV1::SuccessorWrite(command) => {
            use crate::successor_execution::{DirectSuccessorWriteRequestV1, dispatch_successor_write};
            let outcome = dispatch_successor_write(
                resolver,
                DirectSuccessorWriteRequestV1 {
                    key: key()?,
                    request_id: request.request_id,
                    selector: request.selector,
                    expected_workspace_id: request.expected_workspace_id.ok_or(DirectExecutionErrorV1::InvalidRequest)?,
                    deadline: request.deadline,
                    command,
                    return_observation: request.return_observation,
                },
                clock,
            )?;
            serde_json::from_str(outcome.as_str()).map_err(|_| DirectStoreErrorV1::Unreadable.into())
        }
        DirectCommandV1::SuccessorHistory(input) => {
            use crate::successor_execution::{DirectSuccessorHistoryRequestV1, dispatch_successor_history};
            if request.idempotency_key.is_some() {
                return Err(DirectExecutionErrorV1::InvalidRequest);
            }
            dispatch_successor_history(resolver, DirectSuccessorHistoryRequestV1 {
                request_id: request.request_id, selector: request.selector,
                expected_workspace_id: request.expected_workspace_id,
                deadline: request.deadline, input,
            }, clock)
        }
        DirectCommandV1::Procedure(command) => execute_procedure_with_context_v1(
            resolver,
            DirectProcedureRequestV1 {
                key: key()?,
                request_id: request.request_id,
                selector: request.selector,
                expected_workspace_id: request.expected_workspace_id,
                command,
                deadline: request.deadline,
            },
            clock,
            ids,
            invocation,
            request.return_observation,
        ),
        DirectCommandV1::Session(command) => execute_session_with_context_v1(
            resolver,
            DirectSessionRequestV1 {
                key: request.idempotency_key,
                request_id: request.request_id,
                selector: request.selector,
                expected_workspace_id: request.expected_workspace_id,
                command,
                deadline: request.deadline,
            },
            clock,
            invocation,
        ),
        DirectCommandV1::WorkspaceInit {
            repair,
            workspace_kind,
        } => {
            match maintenance_observer {
                Some(observer) => crate::direct_workspace::initialize_workspace_for_kind_with_boundary_observer_v1(
                    resolver, mutation()?, repair, workspace_kind, clock, ids,
                    move |boundary| observer(match boundary {
                        podway_store::direct_store::DirectTransactionBoundaryV1::BeforeMaintenancePublication => crate::direct_maintenance::DirectMaintenanceBoundaryV1::BeforeStorePublication,
                        boundary => crate::direct_maintenance::DirectMaintenanceBoundaryV1::StoreBoundary(boundary),
                    }),
                ).map_err(Into::into),
                None => initialize_workspace_for_kind_v1(resolver, mutation()?, repair, workspace_kind, clock, ids).map_err(Into::into),
            }
        }
        DirectCommandV1::WorkspaceShow => {
            show_workspace_v1(resolver, read(), clock).map_err(Into::into)
        }
        DirectCommandV1::WorkspaceDoctor { deep } => {
            doctor_workspace_v1(resolver, read(), deep, clock).map_err(Into::into)
        }
        DirectCommandV1::WorkspaceRepair => {
            repair_workspace_v1(resolver, mutation()?, clock).map_err(Into::into)
        }
        DirectCommandV1::SuccessorDelegationAccept(input) => {
            use crate::successor_execution::{DirectDelegationAcceptRequestV1, dispatch_successor_delegation_accept};
            dispatch_successor_delegation_accept(resolver, DirectDelegationAcceptRequestV1 {
                request_id: request.request_id.clone(), selector: request.selector.clone(),
                expected_workspace_id: request.expected_workspace_id.clone(), key: key()?,
                deadline: request.deadline, input,
            }, clock, ids)
        }
        DirectCommandV1::DelegationAccept(input) => accept_delegation_v1(
            resolver,
            DirectDelegationRequestV1 {
                key: key()?,
                request_id: request.request_id,
                selector: request.selector,
                expected_workspace_id: request.expected_workspace_id,
                input,
                deadline: request.deadline,
            },
            clock,
            ids,
        ),
        DirectCommandV1::IntegrationShow => {
            if request.idempotency_key.is_some()
                || crate::workspace::workspace_request_is_fenced_v1(request.expected_workspace_id.as_ref(), &request.selector)
            {
                return Err(DirectExecutionErrorV1::InvalidRequest);
            }
            let candidate = resolver.resolve_for_integration_show(request.selector)?;
            let settings = crate::integration_settings::read_candidate_integration_settings_with_home_v1(
                &candidate,
                || match home_override {
                    Some(home) => home,
                    None => std::env::var_os("HOME"),
                },
            ).map_err(DirectExecutionErrorV1::IntegrationSettings)?;
            Ok(OutputEnvelopeV4::new(podway_protocol::OutputEnvelopeInputV4 {
                request_id: request.request_id,
                command: CommandNameV1::new("integration.show")?,
                generated_at: request.observed_at,
                workspace: None,
                session: None,
                result: serde_json::json!({
                    "schema": "podway.integration-settings-result/v1",
                    "integration": "dolgorae", "enabled": settings.enabled, "source": settings.source,
                }).as_object().expect("result is an object").clone(),
                warnings: Vec::new(),
            })?)
        }
        DirectCommandV1::OutcomeLookup { key } => lookup_outcome_v1(
            resolver,
            OutcomeLookupRequestV1 {
                key,
                request_id: request.request_id,
                selector: request.selector,
                expected_workspace_id: request.expected_workspace_id,
                deadline: request.deadline,
            },
            clock,
        ),
        DirectCommandV1::WorkspaceResetAll { confirmed } => {
            let input = DirectMaintenanceRequestV1 {
                key: key()?,
                request_id: request.request_id,
                selector: request.selector,
                expected_workspace_id: request.expected_workspace_id,
                confirmed,
                force: false,
                explicit_target: false,
                deadline: request.deadline,
            };
            match maintenance_observer {
                Some(observer) => {
                    let lease_observer = observer.clone();
                    crate::direct_maintenance::reset_all_with_lease_observers_v1(
                        resolver,
                        input,
                        clock,
                        ids,
                        move |boundary| observer(boundary),
                        move |boundary, _, _| lease_observer(boundary),
                    )
                }
                None => reset_all_v1(resolver, input, clock, ids),
            }
            .map_err(DirectExecutionErrorV1::Maintenance)
        }
        DirectCommandV1::WorkspaceRemove {
            confirmed,
            force,
            explicit_target,
        } => {
            let input = DirectMaintenanceRequestV1 {
                key: key()?,
                request_id: request.request_id,
                selector: request.selector,
                expected_workspace_id: request.expected_workspace_id,
                confirmed,
                force,
                explicit_target,
                deadline: request.deadline,
            };
            let confirmed_target = invocation
                .as_deref_mut()
                .and_then(|context| context.confirmed_removal_target.take());
            let (output, workspace_kind) = match maintenance_observer {
                Some(observer) => {
                    let lease_observer = observer.clone();
                    crate::direct_maintenance::remove_workspace_with_lease_observers_and_kind_v1(
                        resolver,
                        input,
                        clock,
                        move |boundary| observer(boundary),
                        move |boundary, _, _| lease_observer(boundary),
                        confirmed_target.as_ref(),
                    )
                }
                None => crate::direct_maintenance::remove_workspace_with_kind_v1(
                    resolver,
                    input,
                    clock,
                    confirmed_target.as_ref(),
                ),
            }
            .map_err(DirectExecutionErrorV1::Maintenance)?;
            if let Some(invocation) = invocation {
                invocation.removal_workspace_kind = Some(workspace_kind);
            }
            Ok(output)
        }
    }
}
