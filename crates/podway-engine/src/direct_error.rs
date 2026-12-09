//! Public direct failures retain domain categories without exposing infrastructure diagnostics.

use std::sync::OnceLock;

use podway_core::{DomainError, SessionLifecycle, WorkspaceKindV1};
use podway_protocol::{
    CommandNameV1, ContractGenerationV1, ErrorCodeV1, ErrorEnvelopeInputV2, ErrorEnvelopeV2,
    ExitCodeV1, ProtocolError, RecoveryRecipeV2, RequestIdV1, Rfc3339MillisV1,
    released_writer_release_v1,
};
use podway_store::{
    GraphMutationErrorV2, IdempotencyKeyV1, StoreErrorV1,
    direct_store::{DIRECT_SCHEMA_GENERATION_V1, DirectStoreErrorV1},
};
use serde_json::{Value, json};

use crate::{
    direct_execution::{
        DirectDelegationFailureV1, DirectExecutionErrorV1, DirectSuccessorSourceErrorV1,
    },
    execution::{
        ExecutionBoundaryErrorV1, ExecutionErrorV1, ProcedureV2SourceAdmissionErrorV1,
        ProcedureV2StartPreparationErrorV1,
    },
    v2_read_service::{EvidenceReadErrorV2, GraphViewErrorV2},
    workspace::{DirectWorkspaceResolutionErrorV1, WorkspaceResolutionErrorV1},
};

/// Error rendering uses the host's actual request observation time, independently of the
/// mutation clock. Fence rejections and exact replay do not read it; domain evaluation may
/// read it once before a rejected transition rolls back.
#[derive(Clone, Debug)]
pub struct DirectErrorContextV1 {
    pub request_id: RequestIdV1,
    pub command: CommandNameV1,
    pub observed_at: Rfc3339MillisV1,
    pub idempotency_key: Option<IdempotencyKeyV1>,
    pub timeout_ms: u64,
    /// Presentation-only contract generation (ADR-0039); selects detail
    /// families when generation-2 error details are emitted.
    pub generation: ContractGenerationV1,
    pub successor_store: bool,
    pub directory_target: bool,
    pub maintenance: Option<DirectMaintenanceRecoveryV1>,
}

#[derive(Clone, Debug)]
pub enum DirectMaintenanceRecoveryV1 {
    Init {
        key: IdempotencyKeyV1,
        repair: bool,
        workspace_kind: WorkspaceKindV1,
    },
    Reset {
        boundary: &'static str,
        key: IdempotencyKeyV1,
        workspace: Option<podway_core::WorkspaceId>,
        workspace_kind: WorkspaceKindV1,
    },
    Removal {
        boundary: &'static str,
        key: IdempotencyKeyV1,
        workspace: Option<podway_core::WorkspaceId>,
        force: bool,
        workspace_kind: WorkspaceKindV1,
    },
    WriterIdentity {
        boundary: &'static str,
        reason: &'static str,
        workspace_kind: WorkspaceKindV1,
    },
    PriorSchemaWriterIdentity {
        boundary: &'static str,
        reason: &'static str,
    },
}

struct Presentation {
    code: &'static str,
    details: Value,
    message_suffix: Option<String>,
}

impl Presentation {
    fn with_message_suffix(mut self, suffix: impl Into<String>) -> Self {
        self.message_suffix = Some(suffix.into());
        self
    }
}

fn simple(code: &'static str) -> Presentation {
    Presentation {
        message_suffix: None,
        code,
        details: json!({}),
    }
}

fn refresh() -> Value {
    json!({"action":"refresh_state", "command":"session.observe", "argv":["podway","--json","observe"],
        "reason":"Read the current committed state before retrying.", "requires_explicit_authorization":false})
}

fn diagnose() -> Value {
    json!({"action":"diagnose_workspace", "command":"workspace.doctor", "argv":["podway","--json","doctor"],
        "reason":"Inspect the worktree-local Store and its binding.", "requires_explicit_authorization":false})
}

fn diagnose_writer(reason: &str) -> Value {
    json!({"action":"diagnose_writer", "command":"version",
        "argv":["podway","--json","version","--identity"],
        "reason":reason,
        "requires_explicit_authorization":false})
}

fn diagnose_invalid_workspace() -> Value {
    diagnose_writer(
        "Inspect writer identity. Restore access or use the original writer. To discard invalid state, retire other writers and confirm an unfenced reset --all with a new key; unfenced removal needs a terminal and exact path. Newer generations stay refused.",
    )
}

fn diagnose_invalid_directory_workspace() -> Value {
    diagnose_writer(
        "Inspect writer identity. Pass --workspace <PATH> outside the directory. To discard invalid state, retire other writers and confirm unfenced reset --all (writes v4, no .gitignore) or interactive workspace remove.",
    )
}

/// Generation-2 mismatch recovery reason (ADR-0039 decision 5). It names the
/// original writer by release when the compiled table knows the stored digest,
/// and otherwise by the stored digest itself; both fit the 256-character
/// recovery bound. Unlike the shared generation-1 reason it drops "Newer
/// generations stay refused.", which never applies here: the generation check
/// refuses newer Stores before the writer check runs.
fn writer_mismatch_generation2_reason(release: Option<&str>) -> String {
    match release {
        Some(release) => format!("Inspect writer identity. Restore access or use the original {release} writer. To discard invalid state, retire other writers and confirm an unfenced reset --all with a new key; unfenced removal needs a terminal and exact path."),
        None => "Inspect writer identity. Restore access or use the original writer matching the stored digest. To discard invalid state, retire other writers and confirm an unfenced reset --all with a new key; unfenced removal needs a terminal and exact path.".to_owned(),
    }
}

fn writer_mismatch_directory_generation2_reason(release: Option<&str>) -> String {
    match release {
        Some(release) => format!(
            "Use the original {release} writer; pass --workspace <PATH> outside the directory. To discard invalid state, retire other writers and confirm unfenced reset --all (writes v4, no .gitignore) or interactive workspace remove."
        ),
        None => "Use the original writer matching the stored digest; pass --workspace <PATH> outside the directory. To discard invalid state, retire other writers and confirm unfenced reset --all (writes v4, no .gitignore) or interactive workspace remove.".to_owned(),
    }
}

fn recovery(code: &'static str) -> Presentation {
    Presentation {
        message_suffix: None,
        code,
        details: json!({"schema":"podway.workspace-recovery-details/v2", "recovery":diagnose_invalid_workspace()}),
    }
}

fn directory_recovery(code: &'static str) -> Presentation {
    Presentation {
        message_suffix: None,
        code,
        details: json!({"schema":"podway.workspace-recovery-details/v2", "recovery":diagnose_invalid_directory_workspace()}),
    }
    .with_message_suffix(
        "Pass --workspace <PATH> outside the directory; recover with explicitly confirmed unfenced reset --all (preserving/writing v4 without .gitignore) or interactive unfenced workspace remove.",
    )
}

fn runtime(code: &'static str, mut fields: Value) -> Presentation {
    let recoverable = matches!(
        code,
        "EVIDENCE_REFERENCE_STALE" | "GOAL_REVISION_STALE" | "EVIDENCE_PAGE_TOKEN_STALE"
    );
    fields["schema"] = json!(if recoverable {
        "podway.recoverable-v2-runtime-error-details/v2"
    } else {
        "podway.v2-runtime-error-details/v2"
    });
    fields["kind"] = json!(code);
    if recoverable {
        fields["recovery"] = refresh();
    }
    Presentation {
        message_suffix: None,
        code,
        details: fields,
    }
}

fn revision(
    code: &'static str,
    expected: impl serde::Serialize,
    actual: impl serde::Serialize,
) -> Presentation {
    Presentation {
        message_suffix: None,
        code,
        details: json!({"schema":"podway.revision-conflict-details/v3",
        "expected_revision":expected, "current_revision":actual, "recovery":refresh()}),
    }
}

fn session(expected: impl serde::Serialize, actual: impl serde::Serialize) -> Presentation {
    Presentation {
        message_suffix: None,
        code: "SESSION_ID_MISMATCH",
        details: json!({"schema":"podway.session-id-mismatch-details/v3",
        "expected_session_id":expected,"actual_session_id":actual,"recovery":refresh()}),
    }
}

fn workspace(expected: impl serde::Serialize, actual: impl serde::Serialize) -> Presentation {
    Presentation {
        message_suffix: None,
        code: "WORKSPACE_UUID_MISMATCH",
        details: json!({"schema":"podway.workspace-uuid-mismatch-details/v3",
        "expected_workspace_uuid":expected,"actual_workspace_uuid":actual,"recovery":diagnose()}),
    }
}

fn attempt(expected: impl serde::Serialize, actual: impl serde::Serialize) -> Presentation {
    let mut details = json!({"schema":"podway.attempt-conflict-details/v3",
        "expected_attempt_id":expected,"actual_attempt_id":actual,"recovery":refresh()});
    if details["actual_attempt_id"].is_null() {
        details
            .as_object_mut()
            .expect("details are an object")
            .remove("actual_attempt_id");
    }
    Presentation {
        message_suffix: None,
        code: "ATTEMPT_NOT_CURRENT",
        details,
    }
}

fn digest(expected: impl serde::Serialize, actual: impl serde::Serialize) -> Presentation {
    Presentation {
        message_suffix: None,
        code: "PROCEDURE_DIGEST_MISMATCH",
        details: json!({"schema":"podway.procedure-digest-mismatch-details/v3",
        "expected_procedure_digest":expected,"actual_procedure_digest":actual,"recovery":refresh()}),
    }
}

fn delegation(code: &'static str, reason: &'static str) -> Presentation {
    Presentation {
        message_suffix: None,
        code,
        details: json!({"schema":"podway.delegation-error-details/v2","reason":reason}),
    }
}

fn lifecycle(value: SessionLifecycle) -> &'static str {
    match value {
        SessionLifecycle::Prepared => "prepared",
        SessionLifecycle::Running => "running",
        SessionLifecycle::Completed => "completed",
        SessionLifecycle::Cancelled => "cancelled",
    }
}

fn allowed_actions(value: SessionLifecycle, disposed: bool) -> &'static [&'static str] {
    match (value, disposed) {
        (SessionLifecycle::Prepared, _) => &["continue", "delete"],
        (SessionLifecycle::Running, _) => &["continue", "preserve", "delete"],
        (_, false) => &["continue", "record_disposition"],
        (_, true) => &["start"],
    }
}

fn domain(error: &DomainError, context: &DirectErrorContextV1) -> Presentation {
    match error {
        DomainError::SessionIdentityMismatch { expected, actual } => session(expected, actual),
        DomainError::AttemptNotCurrent { expected, actual } => attempt(expected, actual),
        DomainError::PreconditionFailed { expected, actual } => revision(
            if context.command.as_str().starts_with("item.")
                && context.command.as_str() != "item.record_many"
            {
                "ITEM_REVISION_CONFLICT"
            } else {
                "SESSION_REVISION_CONFLICT"
            },
            expected,
            actual,
        ),
        DomainError::BoundExceeded {
            field,
            actual,
            maximum,
            unit,
        } => runtime(
            if *field == podway_core::ATTEMPT_CONTENT_FIELD_V2
                && *unit == podway_core::BoundUnitV2::Scalars
            {
                "ATTEMPT_CONTENT_LIMIT_EXCEEDED"
            } else {
                "ITEM_CONSTRAINT_FAILED"
            },
            json!({"field":field,"actual":actual,"maximum":maximum,"unit":unit.as_str()}),
        ),
        DomainError::RequiredItemsMissing => simple("REQUIRED_ITEMS_MISSING"),
        DomainError::BlockersPresent => simple("BLOCKERS_PRESENT"),
        DomainError::BlockerLimitReached {
            maximum_open_blockers,
        } => Presentation {
            message_suffix: None,
            code: "BLOCKER_LIMIT_REACHED",
            details: json!({"schema":"podway.blocker-limit-details/v2","maximum_open_blockers":maximum_open_blockers}),
        },
        DomainError::ArtifactChanged => simple("ARTIFACT_CHANGED"),
        DomainError::ItemNotFound { .. } => simple("ITEM_NOT_FOUND"),
        DomainError::BlockerNotCurrent => simple("BLOCKER_NOT_CURRENT"),
        DomainError::InvalidState { reason } => {
            simple("REQUEST_INVALID").with_message_suffix(format!("({reason})."))
        }
        DomainError::InvalidTransition { .. } => {
            simple(if context.command.as_str() == "session.skip" {
                "STAGE_NOT_SKIPPABLE"
            } else {
                "SESSION_NOT_RUNNING"
            })
        }
        DomainError::RevisionOverflow { .. } => simple("INTERNAL_ERROR"),
        DomainError::EmptyValue { .. }
        | DomainError::ValueTooLong { .. }
        | DomainError::InvalidUuid { .. }
        | DomainError::InvalidIdentifier { .. }
        | DomainError::InvalidSha256Digest => simple("REQUEST_INVALID"),
    }
}

fn graph(error: &GraphMutationErrorV2, context: &DirectErrorContextV1) -> Presentation {
    use GraphMutationErrorV2 as E;
    match error {
        E::Domain(error) => domain(error, context),
        E::InvalidState(_) => simple("INTERNAL_ERROR"),
        E::GoalTrackingNotEnabled => runtime("GOAL_TRACKING_NOT_ENABLED", json!({})),
        E::SessionGoalAlreadyDefined { goal_revision } => runtime(
            "SESSION_GOAL_ALREADY_DEFINED",
            json!({"goal_revision":goal_revision.get()}),
        ),
        E::GoalRevisionStale { expected, actual } => runtime(
            "GOAL_REVISION_STALE",
            json!({"expected_goal_revision":expected.get(),"actual_goal_revision":actual.get()}),
        ),
        E::GoalRevisionTargetNotAllowed {
            target_graph_node_id,
        } => runtime(
            "GOAL_REVISION_TARGET_NOT_ALLOWED",
            json!({"target_graph_node_id":target_graph_node_id}),
        ),
        E::GoalRevisionTargetNotRevisionSafe {
            target_graph_node_id,
        } => runtime(
            "GOAL_REVISION_TARGET_NOT_REVISION_SAFE",
            json!({"target_graph_node_id":target_graph_node_id}),
        ),
        E::ReactivationFlagRequired => runtime("REACTIVATION_FLAG_REQUIRED", json!({})),
        E::SessionNotPrepared => simple(if context.command.as_str() == "session.begin" {
            "SESSION_NOT_RUNNING"
        } else {
            "REQUEST_INVALID"
        }),
        E::SessionNotRunning => simple("SESSION_NOT_RUNNING"),
        E::SessionRevisionConflict { expected, actual } => {
            revision("SESSION_REVISION_CONFLICT", expected, actual)
        }
        E::AttemptNotCurrent { expected, actual } => attempt(expected, actual),
        E::GraphNodeTypeMismatch { .. } if context.command.as_str() == "session.skip" => {
            simple("STAGE_NOT_SKIPPABLE")
        }
        E::GraphNodeTypeMismatch {
            graph_node_id,
            actual,
        } => runtime(
            "GRAPH_NODE_TYPE_MISMATCH",
            json!({"graph_node_id":graph_node_id,
            "actual_node_type":actual.as_str(),"expected_node_type":if context.command.as_str() == "session.decide" { "decision" } else { "action" }}),
        ),
        E::OptionNotAllowed {
            graph_node_id,
            option_id,
            allowed_option_ids,
        } => runtime(
            "OPTION_NOT_ALLOWED",
            json!({"graph_node_id":graph_node_id,"option_id":option_id,"allowed_option_ids":allowed_option_ids}),
        ),
        E::OptionGuardUnsatisfied {
            graph_node_id,
            option_id,
            state,
            predicates,
        } => runtime(
            "OPTION_GUARD_UNSATISFIED",
            json!({"graph_node_id":graph_node_id,"option_id":option_id,"state":state.as_str(),"predicates":predicates}),
        ),
        E::RouteNotAllowed {
            graph_node_id,
            option_id,
        } => runtime(
            "ROUTE_NOT_ALLOWED",
            json!({"graph_node_id":graph_node_id,"option_id":option_id}),
        ),
        E::DecisionReasonMissing { graph_node_id } => runtime(
            "DECISION_REASON_MISSING",
            json!({"graph_node_id":graph_node_id}),
        ),
        E::EvidenceReferenceUnresolved {
            graph_node_id,
            source_graph_node_ids,
        } => runtime(
            "EVIDENCE_REFERENCE_UNRESOLVED",
            json!({"graph_node_id":graph_node_id,"source_graph_node_ids":source_graph_node_ids}),
        ),
        E::EvidenceReferenceStale {
            graph_node_id,
            source_graph_node_id,
            expected_source_attempt_id,
            current_source_attempt_id,
        } => runtime(
            "EVIDENCE_REFERENCE_STALE",
            json!({"graph_node_id":graph_node_id,"source_graph_node_id":source_graph_node_id,"expected_source_attempt_id":expected_source_attempt_id,"current_source_attempt_id":current_source_attempt_id}),
        ),
        E::GoalAssessmentDecisionRequiresAssessment { .. }
        | E::GoalAssessmentDecisionRequired { .. } => simple("REQUEST_INVALID"),
        E::CriterionNotFound { criterion_id } => {
            runtime("CRITERION_NOT_FOUND", json!({"criterion_id":criterion_id}))
        }
        E::CriterionResultAlreadyRecorded { .. } => simple("REQUEST_INVALID"),
        E::CriterionModeMixed {
            criterion_id,
            expected_mode,
            actual_status,
        } => runtime(
            "CRITERION_MODE_MIXED",
            json!({"criterion_id":criterion_id,"expected_mode":expected_mode.as_str(),"actual_status":actual_status.as_str()}),
        ),
        E::CriterionCitationInvalid {
            criterion_id,
            citation,
            citable_evidence_source_nodes,
            citable_item_ids,
        } => {
            let citation = match citation {
                podway_core::CriterionCitationV2::Evidence(node) => {
                    json!({"reference_graph_node_id":node})
                }
                podway_core::CriterionCitationV2::Item(item) => json!({"local_item_id":item}),
            };
            match context.generation {
                ContractGenerationV1::Generation1 => runtime(
                    "CRITERION_CITATION_INVALID",
                    json!({"criterion_id":criterion_id,"citation":citation}),
                ),
                ContractGenerationV1::Generation2 => Presentation {
                    message_suffix: None,
                    code: "CRITERION_CITATION_INVALID",
                    details: json!({"schema":"podway.criterion-citation-invalid-details/v1",
                    "criterion_id":criterion_id,"citation":citation,
                    "citable_evidence_source_nodes":citable_evidence_source_nodes,
                    "citable_item_ids":citable_item_ids}),
                },
            }
        }
        E::CriterionResultMissing {
            missing_criterion_ids,
        } => runtime(
            "CRITERION_RESULT_MISSING",
            json!({"missing_criterion_ids":missing_criterion_ids}),
        ),
        E::GoalAssessmentOutcomeNotAllowed {
            option_id,
            determined_outcome,
            allowed_option_ids,
        } => runtime(
            "GOAL_ASSESSMENT_OUTCOME_NOT_ALLOWED",
            json!({"option_id":option_id,"determined_outcome":determined_outcome.as_str(),"allowed_option_ids":allowed_option_ids}),
        ),
        E::SessionCancelled => simple("SESSION_CANCELLED"),
        E::ManualReworkTargetNotAllowed {
            target_graph_node_id,
        } => runtime(
            "MANUAL_REWORK_TARGET_NOT_ALLOWED",
            json!({"target_graph_node_id":target_graph_node_id}),
        ),
        E::ManualReworkTargetNotOnTrace {
            target_graph_node_id,
        } => runtime(
            "MANUAL_REWORK_TARGET_NOT_ON_TRACE",
            json!({"target_graph_node_id":target_graph_node_id}),
        ),
        E::SkipNotAllowed { .. } => simple("STAGE_NOT_SKIPPABLE"),
        E::SkipReasonRequired { .. } => simple("STAGE_NOT_SKIPPABLE"),
        E::BlockerIdAlreadyUsed { .. } | E::BlockerAlreadyResolved { .. } => {
            simple("REQUEST_INVALID")
        }
        E::TooManyOpenBlockers { maximum } => Presentation {
            message_suffix: None,
            code: "BLOCKER_LIMIT_REACHED",
            details: json!({"schema":"podway.blocker-limit-details/v2","maximum_open_blockers":maximum}),
        },
        E::BlockerNotFound { .. } => simple("BLOCKER_NOT_FOUND"),
        E::BlockerNotCurrent { .. } => simple("BLOCKER_NOT_CURRENT"),
        E::NoOpenBlockers => simple("REQUEST_INVALID"),
        E::ItemMutationBatchEmpty
        | E::TooManyItemMutations { .. }
        | E::DuplicateItemMutation { .. } => simple("REQUEST_INVALID"),
        E::ItemNotFound { .. } => simple("ITEM_NOT_FOUND"),
        E::ItemRevisionConflict { expected, actual } => {
            revision("ITEM_REVISION_CONFLICT", expected, actual)
        }
        E::ItemTypeMismatch => simple("ITEM_TYPE_MISMATCH"),
        E::ItemConstraintFailed => simple("ITEM_CONSTRAINT_FAILED"),
        E::ListValueNotFound => simple("LIST_VALUE_NOT_FOUND"),
        E::ListValueDuplicate => simple("LIST_VALUE_DUPLICATE"),
        E::RequiredItemsMissing { item_ids } => Presentation {
            message_suffix: None,
            code: "REQUIRED_ITEMS_MISSING",
            details: json!({"item_ids":item_ids}),
        },
        E::BlockersPresent => simple("BLOCKERS_PRESENT"),
        E::SessionGoalMissing => runtime("SESSION_GOAL_MISSING", json!({})),
        E::FreshGoalAssessmentMissing { goal_revision } => runtime(
            "FRESH_GOAL_ASSESSMENT_MISSING",
            json!({"goal_revision":goal_revision.get()}),
        ),
    }
}

fn state(error: &StoreErrorV1, context: &DirectErrorContextV1) -> Presentation {
    match error {
        StoreErrorV1::SessionResetNotEligibleV1 {
            lifecycle: value,
            current_terminal_disposition,
        } => Presentation {
            message_suffix: None,
            code: "SESSION_RESET_NOT_ELIGIBLE",
            details: json!({"schema":"podway.session-reset-not-eligible-details/v2", "lifecycle":lifecycle(*value),
                "required_action":if *value == SessionLifecycle::Running { "force" } else { "record_disposition" },
                "current_terminal_disposition":current_terminal_disposition}),
        },
        StoreErrorV1::SessionArchiveNotEligibleV1 {
            lifecycle: value,
            current_terminal_disposition,
        } => Presentation {
            message_suffix: None,
            code: "SESSION_ARCHIVE_NOT_ELIGIBLE",
            details: json!({"schema":"podway.session-archive-not-eligible-details/v2", "lifecycle":lifecycle(*value),
                "required_action":if matches!(value, SessionLifecycle::Prepared | SessionLifecycle::Running) { "complete_or_cancel" } else { "record_disposition" },
                "current_terminal_disposition":current_terminal_disposition}),
        },
        StoreErrorV1::SessionArchiveLimitReachedV1 { maximum } => Presentation {
            message_suffix: None,
            code: "SESSION_ARCHIVE_LIMIT_REACHED",
            details: json!({"schema":"podway.session-archive-limit-details/v2","maximum":maximum}),
        },
        StoreErrorV1::SessionArchiveNotFoundV1 { session_id } => Presentation {
            message_suffix: None,
            code: "SESSION_ARCHIVE_NOT_FOUND",
            details: json!({"schema":"podway.session-archive-not-found-details/v2","session_id":session_id}),
        },
        StoreErrorV1::SessionStartStateConflictV1 {
            lifecycle: value,
            current_terminal_disposition,
        } => Presentation {
            message_suffix: None,
            code: "SESSION_START_STATE_CONFLICT",
            details: json!({"schema":"podway.session-start-state-conflict-details/v2", "lifecycle":lifecycle(*value),
                "current_terminal_disposition":current_terminal_disposition,"allowed_actions":allowed_actions(*value,*current_terminal_disposition)}),
        },
        StoreErrorV1::SessionIdentityConflictV1 {
            expected: Some(expected),
            actual,
        } => session(expected, actual),
        StoreErrorV1::SessionIdentityConflictV1 {
            expected: None,
            actual: Some(_),
        } => simple("SESSION_ALREADY_EXISTS"),
        StoreErrorV1::PreconditionConflictV1 {
            expected: Some(expected),
            actual: Some(actual),
        } => revision("SESSION_REVISION_CONFLICT", expected, actual),
        StoreErrorV1::TerminalDispositionAlreadyRecordedV1 { .. } => simple("REQUEST_INVALID"),
        StoreErrorV1::StorageUnavailableV1 { .. } | StoreErrorV1::CorruptStateV1 { .. } => {
            recovery("WORKSPACE_STATE_UNREADABLE")
        }
        StoreErrorV1::InternalInvariantViolationV1 { .. }
        | StoreErrorV1::InvalidStateV1(_)
        | StoreErrorV1::PreconditionConflictV1 { .. }
        | StoreErrorV1::SessionIdentityConflictV1 {
            expected: None,
            actual: None,
        } => {
            let _ = context;
            simple("INTERNAL_ERROR")
        }
    }
}

fn maintenance_argv(
    removal: bool,
    key: &IdempotencyKeyV1,
    workspace: Option<&podway_core::WorkspaceId>,
    force: bool,
) -> Vec<String> {
    let mut argv = if removal {
        vec!["podway", "--json", "workspace", "remove"]
    } else {
        vec!["podway", "--json", "reset", "--all"]
    }
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    if force {
        argv.push("--force".into());
    }
    argv.push("--yes".into());
    if let Some(workspace) = workspace {
        argv.extend(["--if-workspace-uuid".into(), workspace.as_str().into()]);
    }
    argv.extend(["--idempotency-key".into(), key.as_str().into()]);
    argv
}

fn store(error: &DirectStoreErrorV1, context: &DirectErrorContextV1) -> Presentation {
    use DirectStoreErrorV1 as E;
    match error {
        E::NotInitialized => simple("WORKSPACE_NOT_INITIALIZED"),
        E::Maintenance => {
            let (schema, boundary, recipe) = match &context.maintenance {
                Some(DirectMaintenanceRecoveryV1::Init {
                    key,
                    repair,
                    workspace_kind,
                }) => match workspace_kind {
                    WorkspaceKindV1::GitWorktree => {
                        let mut argv = vec!["podway", "--json", "init"];
                        if *repair {
                            argv.push("--repair");
                        }
                        argv.extend(["--idempotency-key", key.as_str()]);
                        (
                            "podway.workspace-maintenance-details/v1",
                            "intent_marker",
                            json!({"action":"resume_maintenance","command":"workspace.init",
                            "argv":argv,"reason":"Restore valid worktree configuration if needed, then resume initialization with its original idempotency key.","requires_explicit_authorization":true}),
                        )
                    }
                    WorkspaceKindV1::Directory => {
                        let mut argv =
                            vec!["podway", "--json", "init", "--workspace-kind", "directory"];
                        if *repair {
                            argv.push("--repair");
                        }
                        argv.extend(["--idempotency-key", key.as_str()]);
                        (
                            "podway.workspace-maintenance-details/v2",
                            "intent_marker",
                            json!({"action":"resume_maintenance","command":"workspace.init",
                            "argv":argv,"reason":"Resume the interrupted standalone directory workspace initialization with its original idempotency key and explicit --workspace <PATH>.","requires_explicit_authorization":true}),
                        )
                    }
                },
                Some(DirectMaintenanceRecoveryV1::Reset {
                    boundary,
                    key,
                    workspace,
                    workspace_kind,
                }) => {
                    let (schema, reason) = match workspace_kind {
                        WorkspaceKindV1::GitWorktree => (
                            "podway.workspace-maintenance-details/v1",
                            "Resume the published reset with its original idempotency key.",
                        ),
                        WorkspaceKindV1::Directory => (
                            "podway.workspace-maintenance-details/v2",
                            "Resume the published directory reset with its original idempotency key; pass --workspace <PATH> when running outside the directory.",
                        ),
                    };
                    (
                        schema,
                        *boundary,
                        json!({
                        "action":"resume_maintenance","command":"workspace.reset_all",
                        "argv":maintenance_argv(false,key,workspace.as_ref(),false),
                        "reason":reason,"requires_explicit_authorization":true}),
                    )
                }
                Some(DirectMaintenanceRecoveryV1::Removal {
                    boundary,
                    key,
                    workspace,
                    force,
                    workspace_kind,
                }) => {
                    let schema = match workspace_kind {
                        WorkspaceKindV1::GitWorktree => "podway.workspace-maintenance-details/v1",
                        WorkspaceKindV1::Directory => "podway.workspace-maintenance-details/v2",
                    };
                    let mut argv = maintenance_argv(true, key, workspace.as_ref(), *force);
                    let reason = if workspace.is_none() || !force {
                        argv = vec!["podway".into(), "workspace".into(), "remove".into()];
                        if *force {
                            argv.push("--force".into());
                        }
                        if let Some(workspace) = workspace {
                            argv.extend([
                                "--yes".into(),
                                "--if-workspace-uuid".into(),
                                workspace.as_str().into(),
                            ]);
                        }
                        argv.extend(["--idempotency-key".into(), key.as_str().into()]);
                        match workspace_kind {
                            WorkspaceKindV1::GitWorktree => {
                                "Resume the original removal in a human terminal with the same key and flags; an unfenced request requires typing the exact worktree path."
                            }
                            WorkspaceKindV1::Directory => {
                                "Resume the directory removal in a human terminal with the same key and flags (pass --workspace <PATH> outside the directory); unfenced removal requires typing the exact directory path."
                            }
                        }
                    } else {
                        match workspace_kind {
                            WorkspaceKindV1::GitWorktree => {
                                "Resume the published removal with its original idempotency key."
                            }
                            WorkspaceKindV1::Directory => {
                                "Resume the published directory removal with its original idempotency key; pass --workspace <PATH> when running outside the directory."
                            }
                        }
                    };
                    (
                        schema,
                        *boundary,
                        json!({
                        "action":"resume_maintenance","command":"workspace.remove",
                        "argv":argv,"reason":reason,"requires_explicit_authorization":true}),
                    )
                }
                Some(DirectMaintenanceRecoveryV1::WriterIdentity {
                    boundary,
                    reason,
                    workspace_kind,
                }) => (
                    match workspace_kind {
                        WorkspaceKindV1::GitWorktree => "podway.workspace-maintenance-details/v1",
                        WorkspaceKindV1::Directory => "podway.workspace-maintenance-details/v2",
                    },
                    *boundary,
                    diagnose_writer(reason),
                ),
                Some(DirectMaintenanceRecoveryV1::PriorSchemaWriterIdentity {
                    boundary,
                    reason,
                }) => (
                    "podway.workspace-maintenance-details/v2",
                    *boundary,
                    diagnose_writer(reason),
                ),
                None => (
                    if context.directory_target {
                        "podway.workspace-maintenance-details/v2"
                    } else {
                        "podway.workspace-maintenance-details/v1"
                    },
                    "maintenance_lock",
                    {
                        let mut recipe = refresh();
                        recipe["reason"] = json!(if context.directory_target {
                            "Wait for the maintenance owner to finish, then read the current committed state before retrying; pass --workspace <PATH> when running outside the directory."
                        } else {
                            "Wait for the maintenance owner to finish, then read the current committed state before retrying."
                        });
                        recipe
                    },
                ),
            };
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_MAINTENANCE",
                details: json!({"schema":schema,
                "boundary":boundary,"timeout_ms":context.timeout_ms,"recovery":recipe}),
            }
        }
        E::Busy | E::ConnectionBusy | E::ReadAdmissionBusy => Presentation {
            message_suffix: None,
            code: "WORKSPACE_BUSY",
            details: json!({"schema":"podway.workspace-busy-details/v1",
            "boundary": if matches!(error, E::ConnectionBusy) {"connection_gate"}
                else if matches!(error, E::ReadAdmissionBusy) {"sqlite_read_admission"}
                else {"sqlite_write_lock"},
            "timeout_ms":context.timeout_ms,"recovery":refresh()}),
        },
        E::Legacy { generation, marker } => {
            let reason = if context.directory_target {
                "Ensure a valid podway.workspace/v4 config exists, replace <new-idempotency-key> with a fresh key, and pass --workspace <PATH> outside the directory to reset older state."
            } else {
                "Replace <new-idempotency-key> with a fresh caller-owned key, then explicitly reset unsupported older runtime state."
            };
            let presentation = Presentation {
                message_suffix: None,
                code: "LEGACY_RUNTIME_STATE_UNSUPPORTED",
                details: json!({
                "schema": if context.successor_store {
                    "podway.legacy-runtime-state-unsupported-details/v4"
                } else {
                    "podway.legacy-runtime-state-unsupported-details/v1"
                }, "store_schema_version":generation,
                "markers":marker.iter().collect::<Vec<_>>(), "recovery":{"action":"reset_legacy_state","command":"workspace.reset_all",
                    "argv":["podway","--json","reset","--all","--yes","--idempotency-key","<new-idempotency-key>"], "reason":reason,"requires_explicit_authorization":true}}),
            };
            if context.directory_target {
                presentation.with_message_suffix(
                    "Pass --workspace <PATH> when operating outside the standalone directory workspace.",
                )
            } else {
                presentation
            }
        }
        E::UnsupportedGeneration { generation } => {
            let supported = if context.successor_store {
                DIRECT_SCHEMA_GENERATION_V1
            } else {
                15
            };
            let guidance = if context.directory_target {
                format!(
                    "Use a Podway version that supports Store generation {generation}. This binary supports generation {supported} and cannot open, reset or remove this newer Store. Pass --workspace <PATH> when operating outside the standalone directory workspace."
                )
            } else {
                format!(
                    "Use a Podway version that supports Store generation {generation}. This binary supports generation {supported} and cannot open, reset or remove this newer Store."
                )
            };
            let presentation = Presentation {
                message_suffix: None,
                code: "WORKSPACE_SCHEMA_UNSUPPORTED",
                details: json!({
                    "schema": if context.successor_store {
                        "podway.workspace-schema-unsupported-details/v4"
                    } else {
                        "podway.workspace-schema-unsupported-details/v1"
                    },
                    "store_schema_version":generation,
                    "supported_store_schema_version":supported,
                    "guidance":guidance
                }),
            };
            if context.directory_target {
                presentation.with_message_suffix(
                    "Pass --workspace <PATH> when operating outside the standalone directory workspace.",
                )
            } else {
                presentation
            }
        }
        E::Unreadable | E::SchemaMismatch | E::Storage(_) | E::Sqlite(_) => {
            if context.directory_target {
                directory_recovery("WORKSPACE_STATE_UNREADABLE")
            } else {
                recovery("WORKSPACE_STATE_UNREADABLE")
            }
        }
        E::WriterMismatch { expected, actual } => match context.generation {
            ContractGenerationV1::Generation1 => {
                let presentation = Presentation {
                    message_suffix: None,
                    code: "WORKSPACE_CONTRACT_MISMATCH",
                    details: json!({
                    "schema":"podway.workspace-contract-mismatch-details/v1", "expected_contract_manifest_digest":expected,
                    "actual_contract_manifest_digest":actual,"recovery":if context.directory_target {
                        diagnose_invalid_directory_workspace()
                    } else {
                        diagnose_invalid_workspace()
                    }}),
                };
                if context.directory_target {
                    presentation.with_message_suffix(
                        "Pass --workspace <PATH> outside the directory; recover with explicitly confirmed unfenced reset --all (preserving/writing v4 without .gitignore) or interactive unfenced workspace remove.",
                    )
                } else {
                    presentation
                }
            }
            ContractGenerationV1::Generation2 => {
                let release = released_writer_release_v1(actual);
                let reason = if context.directory_target {
                    writer_mismatch_directory_generation2_reason(release)
                } else {
                    writer_mismatch_generation2_reason(release)
                };
                let presentation = Presentation {
                    message_suffix: None,
                    code: "WORKSPACE_CONTRACT_MISMATCH",
                    details: json!({
                    "schema":"podway.workspace-contract-mismatch-details/v2", "expected_contract_manifest_digest":expected,
                    "actual_contract_manifest_digest":actual,"actual_product_version":release,
                    "recovery":diagnose_writer(&reason)}),
                };
                if context.directory_target {
                    presentation.with_message_suffix(
                        "Pass --workspace <PATH> outside the directory; recover with explicitly confirmed unfenced reset --all (preserving/writing v4 without .gitignore) or interactive unfenced workspace remove.",
                    )
                } else {
                    presentation
                }
            }
        },
        E::BindingMismatch => {
            if context.directory_target {
                let guidance = "Standalone directory workspace identity conflicts with the stored root. Move-rebind is not supported for directory workspaces; move the directory back to its original path, or retire other writers and explicitly confirm an unfenced reset --all with a new idempotency key (or interactive workspace remove in a human terminal typing the exact canonical directory path).";
                Presentation {
                    message_suffix: None,
                    code: "WORKSPACE_ID_CONFLICT",
                    details: json!({"guidance": guidance}),
                }
                .with_message_suffix(guidance)
            } else {
                simple("WORKSPACE_ID_CONFLICT")
            }
        }
        E::KindConflict { expected, actual } => {
            let guidance = match (expected, actual) {
                (WorkspaceKindV1::GitWorktree, WorkspaceKindV1::Directory) => {
                    "This root contains both .git metadata and a standalone directory workspace. Do not run reset --all; remove the unintended .git entry to restore standalone directory workspace access. If a Git worktree was intended instead, keep .git and update .podway/config.yaml or remove the misplaced .podway/ directory."
                }
                (WorkspaceKindV1::Directory, WorkspaceKindV1::GitWorktree) => {
                    "This directory's .podway/runtime/ holds a git_worktree Store that conflicts with standalone directory mode. Restore the missing .git metadata, or restore a git_worktree .podway/config.yaml to allow interactive unfenced workspace remove, or remove .podway/ manually."
                }
                _ => "Workspace kind conflicts with the stored workspace state.",
            };
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_ID_CONFLICT",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        E::ExpectedWorkspaceUuidMismatch { expected, actual } => workspace(expected, actual),
        E::IdempotencyKeyReused => Presentation {
            message_suffix: None,
            code: "IDEMPOTENCY_KEY_REUSED",
            details: json!({"schema":"podway.idempotency-key-reused-details/v2"}),
        },
        E::MutationOutcomeUnknown => {
            let Some(key) = &context.idempotency_key else {
                return simple("INTERNAL_ERROR");
            };
            Presentation {
                message_suffix: None,
                code: "MUTATION_OUTCOME_UNKNOWN",
                details: json!({"schema":"podway.mutation-outcome-unknown-details/v3",
                "outcome":"unknown","idempotency_key":key.as_str(),"reconcile":{"command":"outcome.lookup","idempotency_key":key.as_str()},
                "recovery":{"action":"reconcile_mutation","command":"outcome.lookup",
                    "argv":["podway","--json","outcome","lookup","--idempotency-key",key.as_str()],
                    "reason":"Look up the exact successful outcome before any retry.","requires_explicit_authorization":false}}),
            }
        }
        E::InvalidInput { .. } => simple("REQUEST_INVALID"),
        E::Domain(error) => graph(error, context),
        E::State(error) => state(error, context),
    }
}

fn view(error: &GraphViewErrorV2) -> Presentation {
    match error {
        GraphViewErrorV2::MissingGraphSession => simple("SESSION_NOT_FOUND"),
        GraphViewErrorV2::TerminalSessionHasNoNext | GraphViewErrorV2::NoActiveAttempt => {
            simple("SESSION_NOT_RUNNING")
        }
        GraphViewErrorV2::DelegationNotApplicable => {
            delegation("DELEGATION_NOT_APPLICABLE", "direct_attempt")
        }
        GraphViewErrorV2::DelegationReceiptMissing => {
            delegation("DELEGATION_RECEIPT_REQUIRED", "receipt_missing")
        }
        GraphViewErrorV2::AttemptNotFound => simple("ATTEMPT_NOT_FOUND"),
        GraphViewErrorV2::TimestampOutOfRange => simple("INTERNAL_ERROR"),
        GraphViewErrorV2::InvalidSnapshot | GraphViewErrorV2::InconsistentState(_) => {
            recovery("WORKSPACE_STATE_UNREADABLE")
        }
    }
}

fn evidence(error: &EvidenceReadErrorV2) -> Presentation {
    match error {
        EvidenceReadErrorV2::View(error) => view(error),
        EvidenceReadErrorV2::TokenNotBound => simple("REQUEST_INVALID"),
        EvidenceReadErrorV2::NotAvailable {
            graph_node_id,
            source_graph_node_id,
            item_id,
            reference_state,
        } => runtime(
            "EVIDENCE_NOT_AVAILABLE",
            json!({"graph_node_id":graph_node_id,"source_graph_node_id":source_graph_node_id,"item_id":item_id,"reference_state":reference_state}),
        ),
        EvidenceReadErrorV2::ReferenceStale {
            graph_node_id,
            source_graph_node_id,
            expected_source_attempt_id,
        } => runtime(
            "EVIDENCE_REFERENCE_STALE",
            json!({"graph_node_id":graph_node_id,"source_graph_node_id":source_graph_node_id,"expected_source_attempt_id":expected_source_attempt_id,"current_source_attempt_id":null}),
        ),
        EvidenceReadErrorV2::TokenStale {
            graph_node_id,
            source_graph_node_id,
            item_id,
            expected_value_digest,
            current_value_digest,
        } => runtime(
            "EVIDENCE_PAGE_TOKEN_STALE",
            json!({"graph_node_id":graph_node_id,"source_graph_node_id":source_graph_node_id,"item_id":item_id,"expected_value_digest":expected_value_digest,"current_value_digest":current_value_digest}),
        ),
        EvidenceReadErrorV2::TokenExhausted {
            source_graph_node_id,
            item_id,
            offset,
            total_size,
            unit,
        } => runtime(
            "EVIDENCE_PAGE_TOKEN_EXHAUSTED",
            json!({"source_graph_node_id":source_graph_node_id,"item_id":item_id,"offset":offset,"total_size":total_size,"unit":unit}),
        ),
    }
}

fn boundary(error: &ExecutionBoundaryErrorV1, context: &DirectErrorContextV1) -> Presentation {
    match error {
        ExecutionBoundaryErrorV1::Domain(error) => domain(error, context),
        ExecutionBoundaryErrorV1::LocalArtifact(error) => simple(match error {
            crate::execution::LocalArtifactFailureV1::NotFound => "ARTIFACT_NOT_FOUND",
            crate::execution::LocalArtifactFailureV1::Unreadable => "ARTIFACT_UNREADABLE",
            crate::execution::LocalArtifactFailureV1::PathOutsideWorktree => {
                "PATH_OUTSIDE_WORKTREE"
            }
            crate::execution::LocalArtifactFailureV1::PathUnsafe => "WORKSPACE_PATH_UNSAFE",
        }),
        ExecutionBoundaryErrorV1::ProcedureV2Unsupported => simple("PROCEDURE_SCHEMA_UNSUPPORTED"),
        ExecutionBoundaryErrorV1::Transient { .. } => recovery("WORKSPACE_STATE_UNREADABLE"),
    }
}

fn preparation(error: &ExecutionErrorV1, _context: &DirectErrorContextV1) -> Presentation {
    match error {
        ExecutionErrorV1::InvalidPersistedExecution { .. } => {
            recovery("WORKSPACE_STATE_UNREADABLE")
        }
    }
}

fn successor_source(error: &DirectSuccessorSourceErrorV1) -> Presentation {
    use DirectSuccessorSourceErrorV1 as E;
    let (code, reason, known_schema) = match error {
        E::InvalidDocument => ("PROCEDURE_INVALID", "invalid_document", None),
        E::InvalidDefinition => ("PROCEDURE_INVALID", "invalid_definition", None),
        E::ResourceLimit => ("PROCEDURE_INVALID", "resource_limit", None),
        E::UnsupportedFormat => ("PROCEDURE_SCHEMA_UNSUPPORTED", "unsupported_format", None),
        E::UnsupportedSchema { known_schema } => (
            "PROCEDURE_SCHEMA_UNSUPPORTED",
            "unsupported_schema",
            *known_schema,
        ),
        E::InvalidAdmittedDefinition => return simple("INTERNAL_ERROR"),
    };
    Presentation {
        message_suffix: None,
        code,
        details: json!({
            "schema": "podway.procedure-source-error-details/v1",
            "expected_schema": podway_core::execution_groups::PROCEDURE_SCHEMA_V3,
            "reason": reason,
            "known_source_schema": known_schema,
        }),
    }
}

fn start(
    error: &ProcedureV2StartPreparationErrorV1,
    context: &DirectErrorContextV1,
) -> Presentation {
    use ProcedureV2StartPreparationErrorV1 as E;
    match error {
        E::Source(ProcedureV2SourceAdmissionErrorV1::SchemaInvalid { diagnostic_codes }) => {
            runtime(
                "PROCEDURE_V2_SCHEMA_INVALID",
                json!({"diagnostic_codes":diagnostic_codes}),
            )
        }
        E::Source(ProcedureV2SourceAdmissionErrorV1::Rejected(
            ExecutionBoundaryErrorV1::Domain(_),
        )) => simple("PROCEDURE_INVALID"),
        E::Source(ProcedureV2SourceAdmissionErrorV1::Rejected(error)) => boundary(error, context),
        E::PresetNotFound => simple("PRESET_NOT_FOUND"),
        E::DigestConfirmationRequired { procedure_digest } => runtime(
            "DIGEST_CONFIRMATION_REQUIRED",
            json!({"procedure_digest":procedure_digest}),
        ),
        E::ProcedureDigestMismatch { expected, actual }
        | E::PinnedPresetDigestMismatch { expected, actual } => digest(expected, actual),
        E::Domain(error) => domain(error, context),
        E::InvalidStoreValue(_) => simple("INTERNAL_ERROR"),
        E::Execution(error) => preparation(error, context),
        E::GoalMutation(error) => graph(error, context),
    }
}

#[derive(Copy, Clone, Eq, PartialEq)]
enum PathErrorSubject {
    Podway,
    Git,
    Other,
}

fn last_path_segment_pos(bytes: &[u8], segment: &[u8]) -> Option<usize> {
    let mut best = None;
    let mut pos = 0;
    for part in bytes.split(|&byte| byte == b'/') {
        if part == segment {
            best = Some(pos);
        }
        pos += part.len() + 1;
    }
    best
}

fn classify_path_error_subject(bytes: &[u8]) -> PathErrorSubject {
    match (
        last_path_segment_pos(bytes, b".podway"),
        last_path_segment_pos(bytes, b".git"),
    ) {
        (Some(podway_pos), Some(git_pos)) => {
            if podway_pos > git_pos {
                PathErrorSubject::Podway
            } else {
                PathErrorSubject::Git
            }
        }
        (Some(_), None) => PathErrorSubject::Podway,
        (None, Some(_)) => PathErrorSubject::Git,
        (None, None) => PathErrorSubject::Other,
    }
}

fn git(source: &podway_git::GitResolveErrorV1) -> Presentation {
    use podway_git::{
        GitInvariantViolationV1 as I, GitReadOperationV1 as O, GitRepresentationProblemV1 as P,
    };
    const INVALID_GIT_METADATA_GUIDANCE: &str = "Malformed or unreadable .git metadata prevents workspace resolution; Podway never falls back to directory mode. Repair or remove the invalid .git entry before retrying.";
    match source {
        podway_git::GitResolveErrorV1::NonGitRepository => {
            let guidance = "Path is not inside a Git worktree and is not an initialized standalone directory workspace. Run inside a Git worktree, pass --workspace <PATH> for an initialized standalone directory workspace, or opt in with podway init --workspace-kind directory --workspace <PATH>.";
            Presentation {
                message_suffix: None,
                code: "NOT_A_GIT_WORKTREE",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        podway_git::GitResolveErrorV1::BareRepository => {
            let guidance = "Bare Git repositories are unsupported, including bare markers in enclosing directories. Choose a standalone directory outside any Git repository.";
            Presentation {
                message_suffix: None,
                code: "BARE_GIT_REPOSITORY",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        podway_git::GitResolveErrorV1::WorktreeDeleted => simple("WORKTREE_GONE"),
        podway_git::GitResolveErrorV1::IdentityMismatch { .. }
        | podway_git::GitResolveErrorV1::MoveConflict { .. } => simple("WORKSPACE_ID_CONFLICT"),
        podway_git::GitResolveErrorV1::Selector { .. } => simple("REQUEST_INVALID"),
        podway_git::GitResolveErrorV1::Representation {
            problem: P::DirectoryInsideGitRepository,
        } => {
            let guidance = "Cannot initialize a standalone directory workspace inside a Git repository or worktree. Choose a directory outside Git, or run podway init for a Git worktree workspace.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_INIT_CONFLICT",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        podway_git::GitResolveErrorV1::Representation {
            problem: P::DirectoryTargetNotFound | P::TargetNotDirectory,
        } => {
            let guidance = "Target directory does not exist or is not a directory. Create a real directory outside any Git repository first, then run podway init --workspace-kind directory --workspace <PATH>.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_PATH_UNSAFE",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        podway_git::GitResolveErrorV1::Representation {
            problem: P::FilesystemRootUnsupported,
        } => {
            let guidance = "Standalone directory workspaces cannot use filesystem root / or a symlink target path. Pass the real non-symlink directory path with --workspace <PATH>.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_PATH_UNSAFE",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        podway_git::GitResolveErrorV1::Representation {
            problem: P::UnsupportedAdministrationRelationship,
        } => {
            let guidance = "Submodules and separate-git-dir checkouts are unsupported; use a standard Git worktree or linked worktree.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_PATH_UNSAFE",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        podway_git::GitResolveErrorV1::Representation {
            problem:
                P::MalformedGitDirectory
                | P::MalformedGitFile
                | P::MalformedCommonDirectory
                | P::MalformedLinkedBacklink
                | P::UnsupportedRepositoryLayout,
        } => Presentation {
            message_suffix: None,
            code: "WORKSPACE_PATH_UNSAFE",
            details: json!({"guidance": INVALID_GIT_METADATA_GUIDANCE}),
        }
        .with_message_suffix(INVALID_GIT_METADATA_GUIDANCE),
        podway_git::GitResolveErrorV1::SymlinkEscape { path } => {
            let bytes = path.decode_path_bytes().unwrap_or_default();
            let guidance = match classify_path_error_subject(&bytes) {
                PathErrorSubject::Podway => {
                    "A .podway entry (at the workspace root or an intermediate subdirectory) is a symlink and cannot be traversed. Remove or replace the symlink before retrying."
                }
                PathErrorSubject::Git => INVALID_GIT_METADATA_GUIDANCE,
                PathErrorSubject::Other => {
                    "Standalone directory workspaces cannot use filesystem root / or a symlink target path. Pass the real non-symlink directory path with --workspace <PATH>."
                }
            };
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_PATH_UNSAFE",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        podway_git::GitResolveErrorV1::Representation {
            problem: P::WorkspaceLayoutComponentNotDirectory,
        } => {
            let guidance = "A .podway layout entry (at the workspace root or an intermediate subdirectory) has an unsupported non-directory type. Inspect and fix or remove the invalid .podway entry before retrying.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_PATH_UNSAFE",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        podway_git::GitResolveErrorV1::PathEscape { .. }
        | podway_git::GitResolveErrorV1::Representation { .. } => simple("WORKSPACE_PATH_UNSAFE"),
        podway_git::GitResolveErrorV1::PermissionDenied { path } => {
            let subject = path
                .decode_path_bytes()
                .map(|bytes| classify_path_error_subject(&bytes))
                .unwrap_or(PathErrorSubject::Other);
            match subject {
                PathErrorSubject::Podway => {
                    let guidance = "A .podway entry (at the workspace root or an intermediate subdirectory) could not be read due to permissions. Fix permissions or inspect the unreadable .podway entry before retrying.";
                    Presentation {
                        message_suffix: None,
                        code: "WORKSPACE_STATE_UNREADABLE",
                        details: json!({
                            "schema": "podway.workspace-recovery-details/v2",
                            "recovery": diagnose_writer(guidance),
                        }),
                    }
                    .with_message_suffix(guidance)
                }
                PathErrorSubject::Git => Presentation {
                    message_suffix: None,
                    code: "WORKSPACE_STATE_UNREADABLE",
                    details: json!({
                        "schema": "podway.workspace-recovery-details/v2",
                        "recovery": diagnose_writer(INVALID_GIT_METADATA_GUIDANCE),
                    }),
                }
                .with_message_suffix(INVALID_GIT_METADATA_GUIDANCE),
                PathErrorSubject::Other => recovery("WORKSPACE_STATE_UNREADABLE"),
            }
        }
        podway_git::GitResolveErrorV1::Io {
            operation: O::CanonicalizePath,
        } => {
            let guidance = "Target directory path does not exist or could not be accessed. Verify the target path and permissions before retrying.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_STATE_UNREADABLE",
                details: json!({
                    "schema": "podway.workspace-recovery-details/v2",
                    "recovery": diagnose_writer(guidance),
                }),
            }
            .with_message_suffix(guidance)
        }
        podway_git::GitResolveErrorV1::Io {
            operation:
                O::DiscoverRepository
                | O::ReadGitFile
                | O::ReadGitDirectory
                | O::ReadWorktreeMetadata
                | O::ValidateCommonDirectory
                | O::ValidateWorktreeAdministration,
        } => Presentation {
            message_suffix: None,
            code: "WORKSPACE_STATE_UNREADABLE",
            details: json!({
                "schema": "podway.workspace-recovery-details/v2",
                "recovery": diagnose_writer(INVALID_GIT_METADATA_GUIDANCE),
            }),
        }
        .with_message_suffix(INVALID_GIT_METADATA_GUIDANCE),
        podway_git::GitResolveErrorV1::Invariant {
            problem: I::RuntimeDirectoryIsSymlink,
        } => {
            let guidance = "A .podway/runtime entry (at the workspace root or an intermediate subdirectory) is a symlink and cannot be used. Remove or replace the symlink before retrying.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_STATE_UNREADABLE",
                details: json!({
                    "schema": "podway.workspace-recovery-details/v2",
                    "recovery": diagnose_writer(guidance),
                }),
            }
            .with_message_suffix(guidance)
        }
        podway_git::GitResolveErrorV1::Io { .. }
        | podway_git::GitResolveErrorV1::WorkspaceLayoutCleanup { .. }
        | podway_git::GitResolveErrorV1::Invariant { .. } => recovery("WORKSPACE_STATE_UNREADABLE"),
    }
}

fn maintenance(
    error: &crate::direct_maintenance::DirectMaintenanceErrorV1,
    context: &DirectErrorContextV1,
) -> Presentation {
    use crate::{
        direct_maintenance::DirectMaintenanceErrorV1 as E,
        direct_workspace::DirectWorkspaceErrorV1 as W,
        workspace::WorkspaceRemovalFilesystemErrorV1 as F,
    };
    match error {
        E::ConfirmationRequired => simple("CONFIRMATION_REQUIRED"),
        E::ForceRequired => simple("REQUEST_INVALID"),
        E::Filesystem(F::UnsafePath | F::UnsupportedPlatform) => simple("WORKSPACE_PATH_UNSAFE"),
        E::Filesystem(F::NotEmptyResidual) => {
            let guidance = "Residual files inside .podway/ are not recognized empty workspace artifacts. Inspect and remove unrecognized entries before retrying workspace remove.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_PATH_UNSAFE",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        E::Filesystem(F::MarkerChanged | F::MarkerMissing) => {
            store(&DirectStoreErrorV1::Maintenance, context)
        }
        E::Filesystem(F::MaintenanceBusy) => Presentation {
            message_suffix: None,
            code: "WORKSPACE_MAINTENANCE",
            details: json!({
                "schema": if context.directory_target {
                    "podway.workspace-maintenance-details/v2"
                } else {
                    "podway.workspace-maintenance-details/v1"
                },
                "boundary": "maintenance_lock",
                "timeout_ms": context.timeout_ms,
                "recovery": diagnose_writer(if context.directory_target {
                    "Inspect writer identity without opening a Store. Wait for the residual-removal owner to finish, then retry the original directory removal with the same key, fences, and --workspace <PATH>."
                } else {
                    "Inspect writer identity without opening a Store. Wait for the residual-removal owner to finish, then retry the original workspace removal with the same key and fences."
                })
            }),
        },
        E::Filesystem(F::Path { source, .. })
            if source.kind() == std::io::ErrorKind::DirectoryNotEmpty =>
        {
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_STATE_UNREADABLE",
                details: json!({"schema":"podway.workspace-recovery-details/v2",
                    "recovery":diagnose_writer("The workspace directory was repopulated before removal finished. Preserve its current contents; inspect writer identity and the current workspace before considering any new authorized request.")}),
            }
        }
        E::Filesystem(F::Path { .. }) => recovery("WORKSPACE_STATE_UNREADABLE"),
        E::Workspace(W::Resolution(DirectWorkspaceResolutionErrorV1::Resolution(error))) => {
            resolution(error, context)
        }
        E::Workspace(
            W::Resolution(DirectWorkspaceResolutionErrorV1::Store(error)) | W::Store(error),
        ) => store(error, context),
        E::Workspace(W::Protocol(_)) => simple("REQUEST_INVALID"),
        E::Workspace(W::Layout(error)) => match error {
            podway_git::WorkspaceLayoutErrorV1::Revalidation { source }
            | podway_git::WorkspaceLayoutErrorV1::Initialization { source } => git(source),
        },
        E::Workspace(W::Boundary(error)) => boundary(error, context),
    }
}

fn resolution(error: &WorkspaceResolutionErrorV1, context: &DirectErrorContextV1) -> Presentation {
    use crate::workspace::DirectoryConfigInvalidReasonV1 as D;
    use WorkspaceResolutionErrorV1 as E;
    match error {
        E::ExpectedWorkspaceUuidMismatch { expected, actual } => workspace(expected, actual),
        E::ExistingBindingMissing => simple("WORKSPACE_NOT_INITIALIZED"),
        E::DirectoryNotInitialized => {
            let guidance = "Standalone directory workspace is not initialized. Run podway init --workspace-kind directory --workspace <PATH> to initialize it.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_NOT_INITIALIZED",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        E::BootstrapBindingAlreadyPresent => simple("WORKSPACE_ALREADY_INITIALIZED"),
        E::Git { source, .. } => git(source),
        E::Selector { .. } => simple("REQUEST_INVALID"),
        E::WorkspaceConfigInvalid => {
            if context.command.as_str() == "integration.show" {
                simple("WORKSPACE_CONFIG_INVALID")
            } else {
                Presentation {
                    message_suffix: None,
                    code: "WORKSPACE_CONFIG_INVALID",
                    details: json!({"guidance":"Remove any non-prod mode from .podway/config.yaml, then run podway reset --all with explicit authorization."}),
                }
            }
        }
        E::DirectoryConfigInvalid(reason) => {
            if context.command.as_str() == "integration.show" {
                simple("WORKSPACE_CONFIG_INVALID")
            } else {
                let guidance = match reason {
                    D::WrongKindGitWorktree => {
                        "Workspace configuration declares git_worktree (or v1-v3) at a non-Git directory. Restore a valid podway.workspace/v4 config with workspace_kind: directory, or use a valid Git worktree."
                    }
                    D::MissingWithStore => {
                        "Standalone directory workspace is missing .podway/config.yaml. Run podway init --workspace-kind directory --workspace <PATH> --repair to reconstruct the default podway.workspace/v4 config without discarding runtime state."
                    }
                    D::MissingForReset => {
                        "Standalone directory workspace has no podway.workspace/v4 config to reset. Restore a valid podway.workspace/v4 config with workspace_kind: directory, or run podway init --workspace-kind directory --workspace <PATH> to initialize."
                    }
                    D::ConfigRequiredForReset => {
                        "Standalone directory workspace requires a valid podway.workspace/v4 config (workspace_kind: directory) before resetting legacy, unreadable, or mismatched runtime state. Restore a valid podway.workspace/v4 config, then retry reset --all."
                    }
                    D::Corrupt => {
                        "Standalone directory .podway/config.yaml is corrupt or invalid. Repair .podway/config.yaml manually to preserve custom procedure_paths or integration settings rather than running destructive reset."
                    }
                };
                Presentation {
                    message_suffix: None,
                    code: "WORKSPACE_CONFIG_INVALID",
                    details: json!({"guidance": guidance}),
                }
                .with_message_suffix(guidance)
            }
        }
        E::DirectoryConfigMissingOnInit => {
            let guidance = "Standalone directory workspace is missing .podway/config.yaml. Run podway init --workspace-kind directory --workspace <PATH> --repair to reconstruct the default podway.workspace/v4 config without discarding runtime state.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_INIT_CONFLICT",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        E::AncestorGitDirectoryConflict => {
            let guidance = "A standalone directory workspace conflicts with an enclosing ancestor Git repository. Podway refuses to redirect commands or run reset/remove onto the ancestor repository; remove the unintended ancestor .git metadata so the standalone directory workspace is outside Git.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_ID_CONFLICT",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        E::SameRootGitDirectoryConflict => {
            let guidance = "This root contains both .git metadata and a standalone directory workspace. Do not run reset --all; remove the unintended .git entry to restore standalone directory workspace access. If a Git worktree was intended instead, keep .git and update .podway/config.yaml or remove the misplaced .podway/ directory.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_ID_CONFLICT",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        E::IntermediatePodwayUnreadable => {
            let guidance = "An intermediate subdirectory .podway entry could not be inspected to rule out a standalone directory workspace conflict. Inspect and fix permissions or remove the unreadable intermediate .podway entry instead of resetting the ancestor Git repository.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_STATE_UNREADABLE",
                details: json!({
                    "schema": "podway.workspace-recovery-details/v2",
                    "recovery": diagnose_writer(guidance),
                }),
            }
            .with_message_suffix(guidance)
        }
        E::DirectoryStoreIdentityMismatch => {
            let guidance = "Standalone directory workspace identity conflicts with the stored root. Move-rebind is not supported for directory workspaces; move the directory back to its original path, or retire other writers and explicitly confirm an unfenced reset --all with a new idempotency key (or interactive workspace remove in a human terminal typing the exact canonical directory path).";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_ID_CONFLICT",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        E::ConfirmedRemovalTargetChanged => {
            let guidance = "The resolved workspace root or kind changed after interactive removal confirmation. Removal was aborted without deleting any files; inspect the workspace and start a new removal request if still intended.";
            Presentation {
                message_suffix: None,
                code: "WORKSPACE_ID_CONFLICT",
                details: json!({"guidance": guidance}),
            }
            .with_message_suffix(guidance)
        }
        E::GitStoreFingerprintMismatch { .. }
        | E::PreliminaryIdentityWasNotCandidate { .. }
        | E::RevalidatedIdentityStateMismatch { .. }
        | E::RevalidatedStoreIdentityMismatch { .. } => simple("WORKSPACE_ID_CONFLICT"),
        E::StoredRootPathInvalid { .. }
        | E::WorkspaceRootPathInvalid { .. }
        | E::RuntimeDirectoryPathInvalid { .. }
        | E::RuntimeDirectoryPathUnsupportedPlatform
        | E::RuntimeDatabasePathChangedDuringResolution
        | E::WorkspaceRootConversion { .. } => simple("WORKSPACE_PATH_UNSAFE"),
    }
}

/// Produce only validated error-v2 and recovery-v2 documents from a typed failure.
pub fn render_direct_error_v1(
    error: &DirectExecutionErrorV1,
    context: &DirectErrorContextV1,
) -> Result<ErrorEnvelopeV2, ProtocolError> {
    let mut presentation = match error {
        DirectExecutionErrorV1::InvalidRequest => simple("REQUEST_INVALID"),
        DirectExecutionErrorV1::IntegrationSettings(error) => simple(match error {
            crate::integration_settings::IntegrationSettingsReadErrorV1::ProjectConfigInvalid => {
                "WORKSPACE_CONFIG_INVALID"
            }
            crate::integration_settings::IntegrationSettingsReadErrorV1::UserConfigInvalid => {
                "USER_CONFIG_INVALID"
            }
        }),
        DirectExecutionErrorV1::InputTooLarge => simple("REQUEST_TOO_LARGE"),
        DirectExecutionErrorV1::SessionNotTerminal => simple("SESSION_NOT_TERMINAL"),
        DirectExecutionErrorV1::Workspace(DirectWorkspaceResolutionErrorV1::Resolution(error)) => {
            resolution(error, context)
        }
        DirectExecutionErrorV1::Workspace(DirectWorkspaceResolutionErrorV1::Store(error))
        | DirectExecutionErrorV1::Store(error) => store(error, context),
        DirectExecutionErrorV1::Layout(error) => match error {
            podway_git::WorkspaceLayoutErrorV1::Revalidation { source }
            | podway_git::WorkspaceLayoutErrorV1::Initialization { source } => git(source),
        },
        DirectExecutionErrorV1::Maintenance(error) => maintenance(error, context),
        DirectExecutionErrorV1::Protocol(_) => simple("REQUEST_INVALID"),
        DirectExecutionErrorV1::View(error) => view(error),
        DirectExecutionErrorV1::Evidence(error) => evidence(error),
        DirectExecutionErrorV1::Domain(error) => domain(error, context),
        DirectExecutionErrorV1::Successor(error) => {
            use crate::successor_execution::SuccessorExecutionError as E;
            match error {
                E::GoalRevisionMismatch {
                    expected: Some(expected),
                    actual: Some(actual),
                } => runtime(
                    "GOAL_REVISION_STALE",
                    json!({"expected_goal_revision": expected.get(), "actual_goal_revision": actual.get()}),
                ),
                E::GuardUnsatisfied(error) => Presentation {
                    message_suffix: None,
                    code: "OPTION_GUARD_UNSATISFIED",
                    details: json!({
                        "schema": "podway.scoped-option-guard-unsatisfied-details/v1",
                        "decision": error.decision,
                        "option": error.option,
                        "state": error.state.as_str(),
                        "predicates": error.predicates.iter().map(|predicate| json!({
                            "source": predicate.source,
                            "item": predicate.item,
                            "state": predicate.state.as_str(),
                        })).collect::<Vec<_>>(),
                    }),
                },
                E::ScopedOptionNotAllowed {
                    decision,
                    option,
                    allowed_option_ids,
                } => Presentation {
                    message_suffix: None,
                    code: "OPTION_NOT_ALLOWED",
                    details: json!({
                        "schema": "podway.scoped-option-not-allowed-details/v1",
                        "decision": decision,
                        "option": option,
                        "allowed_option_ids": allowed_option_ids,
                    }),
                },
                E::GroupReplanRequired { decision, option } => Presentation {
                    message_suffix: None,
                    code: "ROUTE_NOT_ALLOWED",
                    details: json!({
                        "schema": "podway.scoped-group-replan-required-details/v1",
                        "decision": decision,
                        "option": option,
                        "command": "group.replan",
                        "argv": ["podway", "--json", "group", "replan", "--stdin"],
                        "input_schema": podway_protocol::GROUP_REPLAN_INPUT_SCHEMA,
                    }),
                },
                E::CriterionCitation(error) => {
                    use crate::successor_execution::{
                        criterion_citation_json, evidence_citation_json,
                    };
                    let mut details = json!({
                        "schema": match context.generation {
                            ContractGenerationV1::Generation1 => "podway.scoped-criterion-citation-invalid-details/v1",
                            ContractGenerationV1::Generation2 => "podway.scoped-criterion-citation-invalid-details/v2",
                        },
                        "decision": error.decision,
                        "criterion_id": error.criterion,
                        "citation": criterion_citation_json(&error.citation),
                        "reason": error.rejection.as_str(),
                    });
                    if context.generation == ContractGenerationV1::Generation2 {
                        details["citable_evidence"] = json!(
                            error
                                .citable_evidence
                                .iter()
                                .map(|(source, target)| json!({
                                    "selector": evidence_citation_json(source),
                                    "attempt": target,
                                }))
                                .collect::<Vec<_>>()
                        );
                        details["citable_item_ids"] = json!(error.citable_items);
                    }
                    Presentation {
                        message_suffix: None,
                        code: "CRITERION_CITATION_INVALID",
                        details,
                    }
                }
                E::ResponseBudget => simple("RESPONSE_BUDGET_EXCEEDED"),
                E::OutcomeLookupBudget => simple("OUTCOME_LOOKUP_BUDGET_EXCEEDED"),
                E::TerminalDispositionAlreadyRecorded => {
                    simple("SESSION_TERMINAL_DISPOSITION_ALREADY_RECORDED")
                }
                E::HistoryItemNotFound => simple("ITEM_NOT_FOUND"),
                E::CurrentEvidenceUnavailable {
                    consumer,
                    selector,
                    item,
                } => Presentation {
                    message_suffix: None,
                    code: "EVIDENCE_NOT_AVAILABLE",
                    details: json!({"schema":"podway.scoped-evidence-unavailable-details/v1","consumer":consumer,"selector":selector,"item":item}),
                },
                E::HistoryAttemptNotFound => simple("ATTEMPT_NOT_FOUND"),
                E::GroupDefinitionMismatch => simple("GROUP_DEFINITION_MISMATCH"),
                E::HistoryGroupExecutionRequired => simple("REQUEST_INVALID").with_message_suffix(
                    "--definition-digest names a retained group definition; add --group-execution <uuid> from group list.",
                ),
                E::GroupActivationDefinitionMismatch { actual } => simple("GROUP_DEFINITION_MISMATCH")
                    .with_message_suffix(format!("Supplied source digest: {}.", actual.as_str())),
                E::GroupActivationNotAllowed => simple("GROUP_ACTIVATION_NOT_ALLOWED").with_message_suffix(
                    "The current attempt is not the unselected base anchor; observe and use the current group.activate template.",
                ),
                E::GroupActivationPriorWorkInvalid(DomainError::InvalidState { reason }) => {
                    simple("GROUP_ACTIVATION_NOT_ALLOWED")
                        .with_message_suffix(format!("Prior work is invalid ({reason})."))
                }
                E::GroupActivationPriorWorkInvalid(_) => simple("GROUP_ACTIVATION_NOT_ALLOWED")
                    .with_message_suffix("Prior work is invalid."),
                E::Domain(error @ DomainError::InvalidState { .. }) => domain(error, context),
                E::GroupReturnNotAllowed => simple("GROUP_RETURN_NOT_ALLOWED"),
                E::GroupPlanStale => simple("GROUP_PLAN_STALE"),
                E::HistoryGroupNotFound => simple("GROUP_EXECUTION_NOT_FOUND"),
                E::SelectedActivationMismatch { .. } => simple("GROUP_SELECTION_STALE"),
                E::StaleHistoryPageToken => simple("HISTORY_PAGE_TOKEN_STALE"),
                _ => simple("REQUEST_INVALID"),
            }
        }
        DirectExecutionErrorV1::Boundary(error) => boundary(error, context),
        DirectExecutionErrorV1::Preparation(error) => preparation(error, context),
        DirectExecutionErrorV1::Start(error) => start(error, context),
        DirectExecutionErrorV1::SuccessorSource(error) => successor_source(error),
        DirectExecutionErrorV1::StartDecisionRequired {
            lifecycle: value,
            current_terminal_disposition,
            ..
        } => Presentation {
            message_suffix: None,
            code: "SESSION_START_DECISION_REQUIRED",
            details: json!({"schema":"podway.session-start-decision-required-details/v2",
                "lifecycle":lifecycle(*value),"current_terminal_disposition":current_terminal_disposition,
                "allowed_actions":allowed_actions(*value,*current_terminal_disposition)}),
        },
        DirectExecutionErrorV1::Delegation(error) => match error {
            DirectDelegationFailureV1::ReceiptRequired => {
                delegation("DELEGATION_RECEIPT_REQUIRED", "receipt_missing")
            }
            DirectDelegationFailureV1::PackageChanged => {
                delegation("DELEGATION_RECEIPT_STALE", "package_changed")
            }
            DirectDelegationFailureV1::ItemsChanged => {
                delegation("DELEGATION_RECEIPT_STALE", "items_changed")
            }
            DirectDelegationFailureV1::NotApplicable => {
                delegation("DELEGATION_NOT_APPLICABLE", "direct_attempt")
            }
            DirectDelegationFailureV1::AlreadyAccepted => {
                delegation("DELEGATION_ALREADY_ACCEPTED", "duplicate_acceptance")
            }
            DirectDelegationFailureV1::BindingMismatch(reason) => {
                delegation("DELEGATION_BINDING_MISMATCH", reason.public_reason())
            }
        },
    };
    if presentation.code == "INTERNAL_ERROR" {
        presentation.details =
            json!({"schema":"podway.internal-error-details/v2","diagnostic_id":context.request_id});
    }
    if let Some(value) = presentation.details.get("recovery") {
        if presentation.details.get("schema").and_then(Value::as_str)
            == Some("podway.workspace-maintenance-details/v2")
        {
            if !podway_protocol::validate_daemon_free_document_v1(
                "podway.workspace-maintenance-details/v2",
                &presentation.details,
            ) {
                return Err(ProtocolError::InvalidErrorDetails {
                    code: presentation.code.to_owned(),
                });
            }
        } else {
            RecoveryRecipeV2::from_value(value.clone())?;
        }
    }
    static CATALOG: OnceLock<Value> = OnceLock::new();
    let catalog = CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../assets/specifications/error-codes.json"
        ))
        .expect("the canonical error catalog is valid JSON")
    });
    let entry = catalog["errors"]
        .as_array()
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry["code"] == presentation.code)
        })
        .ok_or_else(|| ProtocolError::InvalidErrorDetails {
            code: presentation.code.to_owned(),
        })?;
    let (_, exit, retryable) = podway_protocol::error_code_catalog_v1()
        .find(|(code, _, _)| *code == presentation.code)
        .ok_or_else(|| ProtocolError::InvalidErrorDetails {
            code: presentation.code.to_owned(),
        })?;
    let mut message = entry["summary"]
        .as_str()
        .expect("the canonical catalog has summaries")
        .to_owned();
    if let Some(suffix) = presentation.message_suffix {
        let capacity = 512usize.saturating_sub(message.chars().count() + 1);
        if capacity > 0 {
            message.push(' ');
            message.extend(suffix.chars().take(capacity));
        }
    }
    ErrorEnvelopeV2::new(ErrorEnvelopeInputV2 {
        request_id: context.request_id.clone(),
        command: context.command.clone(),
        generated_at: context.observed_at.clone(),
        code: ErrorCodeV1::new(presentation.code)?,
        message,
        retryable,
        exit_code: ExitCodeV1::new(exit)?,
        workspace: None,
        details: presentation
            .details
            .as_object()
            .expect("details are an object")
            .clone(),
    })
}
