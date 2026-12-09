//! Typed CLI construction at the Engine boundary; no transport request is synthesized.

use podway_core::{BlockerId, TraceSequenceV2};
use podway_engine::{
    direct_api::DirectCommandV1 as Direct,
    direct_execution::{DirectCursorCommandV1 as Cursor, DirectReadCommandV1 as ReadCommand},
    direct_items::DirectItemCommandV1 as ItemCommand,
    direct_sessions::DirectSessionCommandV1 as SessionCommand,
    direct_start::DirectStartCommandV1 as StartCommand,
    v2_read_service::GraphStatusTierV2,
};
use podway_protocol as protocol;

use super::*;
use std::ops::ControlFlow;

#[path = "successor_stdin.rs"]
mod successor_stdin;

pub(super) struct Invocation {
    context: protocol_boundary::DirectInvocationContextV1,
    #[cfg(test)]
    request_ids: Vec<RequestIdV1>,
    resolver:
        podway_engine::workspace::DirectWorkspaceResolverV1<protocol_boundary::NativeGitResolverV1>,
    selector: protocol_boundary::WorktreeSelectorV1,
    deadline: Instant,
    timeout_ms: u64,
    observed_at: Rfc3339MillisV1,
    generation: protocol::ContractGenerationV1,
}

use podway_engine::direct_api as protocol_boundary;

pub(super) fn worktree_selector(
    target: &WorkspaceTarget,
) -> Result<protocol_boundary::WorktreeSelectorV1, LocalFailure> {
    protocol_boundary::WorktreeSelectorV1::new(
        protocol_boundary::WORKTREE_SELECTOR_VERSION_V1,
        None,
        protocol_boundary::LosslessPathV1::from_raw_bytes(
            &target.path_bytes,
            protocol_boundary::DiagnosticPathDisplayV1::new(target.display.clone())
                .map_err(|_| LocalFailure::request_invalid("worktree display is invalid"))?,
        )
        .map_err(|_| LocalFailure::request_invalid("worktree path bytes are invalid"))?,
    )
    .map_err(|_| LocalFailure::request_invalid("workspace selector is invalid"))
}

impl Invocation {
    fn new(
        target: &WorkspaceTarget,
        timeout_ms: u64,
        started: Instant,
        generation: protocol::ContractGenerationV1,
    ) -> Result<Self, LocalFailure> {
        let selector = worktree_selector(target)?;
        let manifest = Sha256Digest::new(build_identity_v1().contract_manifest_digest().to_owned())
            .map_err(invalid_v2_value)?;
        Ok(Self {
            context: protocol_boundary::DirectInvocationContextV1::default(),
            #[cfg(test)]
            request_ids: Vec::new(),
            resolver: podway_engine::workspace::DirectWorkspaceResolverV1::new(
                protocol_boundary::NativeGitResolverV1::new(),
                manifest,
            ),
            selector,
            deadline: started
                .checked_add(Duration::from_millis(timeout_ms))
                .ok_or_else(|| {
                    LocalFailure::request_invalid("timeout exceeds the monotonic clock range")
                })?,
            timeout_ms,
            observed_at: local_generated_at(&SystemLocalEnvelopeClock)?,
            generation,
        })
    }

    pub(super) fn execute(
        &mut self,
        command: Direct,
        workspace: Option<WorkspaceId>,
        key: Option<protocol_boundary::IdempotencyKeyV1>,
        return_observation: bool,
    ) -> Result<protocol_boundary::DirectResponseV1, LocalFailure> {
        let request = protocol_boundary::DirectRequestV1 {
            request_id: RequestIdV1::new(Uuid::new_v4().to_string()).map_err(invalid_v2_value)?,
            selector: self.selector.clone(),
            expected_workspace_id: workspace,
            command,
            idempotency_key: key,
            deadline: self.deadline,
            observed_at: self.observed_at.clone(),
            timeout_ms: self.timeout_ms,
            generation: self.generation,
            return_observation,
        };
        #[cfg(test)]
        self.request_ids.push(request.request_id.clone());
        #[cfg(debug_assertions)]
        if let Some(stage) = qualification_pause_stage() {
            return protocol_boundary::execute_direct_with_context_and_maintenance_observer_v1(
                &self.resolver,
                request,
                &podway_engine::native_execution::WallUtcExecutionClockV1,
                &podway_engine::direct_execution::NativeDirectIdSourceV1,
                &mut self.context,
                move |boundary| qualification_pause(stage, boundary),
            )
            .map_err(|_| {
                LocalFailure::internal("the Engine could not construct a valid response")
            });
        }
        protocol_boundary::execute_direct_with_context_v1(
            &self.resolver,
            request,
            &podway_engine::native_execution::WallUtcExecutionClockV1,
            &podway_engine::direct_execution::NativeDirectIdSourceV1,
            &mut self.context,
        )
        .map_err(|_| LocalFailure::internal("the Engine could not construct a valid response"))
    }

    /// READS-004 typed fence-preflight facts: exactly one fresh request
    /// identity, the original selector, fences, observation and deadline, and
    /// no idempotency-key surface. Failures render through the same shared
    /// Engine error finisher with `session.status` attribution; the outer
    /// protocol failure keeps the direct invocation's local mapping.
    pub(super) fn preflight_facts(
        &mut self,
        workspace: Option<WorkspaceId>,
        expected_session_id: Option<SessionId>,
    ) -> Result<podway_engine::direct_execution::DirectPreflightFactsResponseV1, LocalFailure> {
        let request = podway_engine::direct_execution::DirectPreflightFactsRequestV1 {
            request_id: RequestIdV1::new(Uuid::new_v4().to_string()).map_err(invalid_v2_value)?,
            selector: self.selector.clone(),
            expected_workspace_id: workspace,
            expected_session_id,
            deadline: self.deadline,
            observed_at: self.observed_at.clone(),
            timeout_ms: self.timeout_ms,
            generation: self.generation,
        };
        #[cfg(test)]
        self.request_ids.push(request.request_id.clone());
        podway_engine::direct_api::execute_direct_preflight_facts_with_context_v1(
            &self.resolver,
            request,
            &podway_engine::native_execution::WallUtcExecutionClockV1,
            &mut self.context,
        )
        .map_err(|_| LocalFailure::internal("the Engine could not construct a valid response"))
    }
}

#[cfg(debug_assertions)]
fn qualification_pause_stage() -> Option<&'static str> {
    if env::var_os("PODWAY_TEST_DIRECT_MAINTENANCE_TOKEN").as_deref()
        != Some(OsStr::new("podway-direct-maintenance-test-v1"))
    {
        return None;
    }
    let requested = env::var_os("PODWAY_TEST_DIRECT_MAINTENANCE_PAUSE")?;
    [
        "lease-acquired",
        "intent-published",
        "marker-published",
        "runtime-cleared",
        "phase-advanced",
        "before-final-removal",
        "after-first-removal-marker",
        "after-last-removal-marker",
        "directories-removed",
        "before-store-publication",
    ]
    .into_iter()
    .find(|stage| requested == OsStr::new(stage))
}

#[cfg(debug_assertions)]
fn qualification_pause(
    stage: &'static str,
    boundary: podway_engine::direct_maintenance::DirectMaintenanceBoundaryV1,
) {
    use podway_engine::direct_maintenance::DirectMaintenanceBoundaryV1 as Boundary;
    let actual = match boundary {
        Boundary::LeaseAcquired { .. } => "lease-acquired",
        Boundary::IntentPublished => "intent-published",
        Boundary::MarkerPublished => "marker-published",
        Boundary::RuntimeCleared => "runtime-cleared",
        Boundary::PhaseAdvanced => "phase-advanced",
        Boundary::BeforeFinalRemoval => "before-final-removal",
        Boundary::AfterFirstRemovalMarker => "after-first-removal-marker",
        Boundary::AfterLastRemovalMarker => "after-last-removal-marker",
        Boundary::DirectoriesRemoved => "directories-removed",
        Boundary::BeforeStorePublication => "before-store-publication",
        _ => return,
    };
    if stage != actual {
        return;
    }
    if writeln!(
        io::stderr().lock(),
        "podway-test-maintenance-boundary:{stage}"
    )
    .is_err()
    {
        std::process::exit(LOCAL_CLIENT_EXIT);
    }
    loop {
        std::thread::park();
    }
}

pub(super) fn execute(mut cli: Cli) -> Result<RunResult, LocalFailure> {
    let started = Instant::now();
    // Normalize `--workspace` and `--worktree` once immediately after argument
    // parsing, failing closed before any local check or filesystem access.
    cli.normalize_target_selector()?;
    // Generation selection is validated after parsing and before local
    // execution, stdin preparation or workspace access (ADR-0039).
    let generation = match cli.contract_generation.as_deref() {
        None => protocol::ContractGenerationV1::Generation1,
        Some(value) => protocol::ContractGenerationV1::parse_generation_value_v1(value)
            .ok_or_else(|| LocalFailure::request_invalid("--contract-generation accepts 1 or 2"))?,
    };
    if let Command::CompleteDynamic { kind } = &cli.command {
        let target = match workspace_target(cli.worktree.clone()) {
            Ok(target) => target,
            Err(_) => return Ok(empty_dynamic_completion()),
        };
        if enforce_symlink_leaf_policy(&target, &cli.command).is_err() {
            return Ok(empty_dynamic_completion());
        }
        let mut invocation = Invocation::new(&target, 500, started, generation)?;
        return match invocation.execute(
            Direct::Read {
                command: ReadCommand::Status {
                    tier: GraphStatusTierV2::Standard,
                    history_before: None,
                },
                expected_session_id: None,
            },
            None,
            None,
            false,
        ) {
            Ok(protocol_boundary::DirectResponseV1::Success(output)) => {
                let result = output.as_value()["result"]
                    .as_object()
                    .ok_or_else(|| LocalFailure::internal("status result is invalid"))?;
                Ok(local_result(
                    "__complete",
                    json!({}),
                    dynamic_candidates(result, kind).join("\n"),
                ))
            }
            _ => Ok(empty_dynamic_completion()),
        };
    }
    if let Some(local) = execute_local(&cli)? {
        return Ok(local);
    }
    let route = cli.command.canonical_route();
    if cli.if_cursor.is_some()
        && !super::successor_cursor::is_cursor_command(&cli.command)
        && !cli.command.is_item_mutation()
    {
        cli.reject_stdin_conflicting_fences()?;
        return Err(LocalFailure::request_invalid(
            "--if-cursor applies only to scoped mutations",
        ));
    }
    if let Some(result) = successor_stdin::execute_scoped_stdin(&cli, started, generation)? {
        return Ok(result);
    }
    prepare_stdin_payload(&mut cli.command)?;
    apply_record_input(&mut cli)?;
    // Validate explicit --context-ref flags fail-closed before any workspace
    // access, preflight, or reading AQUARIUM_CONTEXT (ADR-0046), including on
    // --dry-run (plain, fenced, or policy).
    let explicit_start_refs = match &cli.command {
        Command::Start(args) => Some(
            podway_core::ContextRefListV1::from_explicit(&args.context_refs).map_err(|error| {
                LocalFailure::request_invalid(format!(
                    "invalid value for --context-ref <REF>: {error}"
                ))
            })?,
        ),
        _ => None,
    };
    let normalized_start = validate_direct_flags(&cli)?;
    let procedure_worktree = normalized_start.map(|(procedure, target)| {
        let Command::Start(args) = &mut cli.command else {
            unreachable!("only start accepts a Procedure source path");
        };
        args.procedure = Some(procedure);
        target
    });
    validate_command_shape(&cli.command)?;
    // The offline preview applies only to unfenced plain dry runs; a fenced
    // dry run verifies the fences and the lifecycle read-only through the
    // Engine, like a workspace-fenced dry run.
    if matches!(
        &cli.command,
        Command::Start(StartArgs {
            dry_run: true,
            on_existing: None,
            ..
        })
    ) && cli.if_workspace_uuid.is_none()
        && cli.if_session_id.is_none()
    {
        return start::preview(&cli, procedure_worktree);
    }
    // Read ambient AQUARIUM_CONTEXT once per non-dry-run start after explicit
    // validation succeeds and before workspace dispatch/preflight (ADR-0046).
    // Dry runs never read AQUARIUM_CONTEXT or emit an ambient diagnostic.
    if let (Command::Start(args), Some(explicit_refs)) = (&mut cli.command, explicit_start_refs)
        && !args.dry_run
    {
        let ambient = env::var_os("AQUARIUM_CONTEXT");
        let ambient_bytes = ambient.as_deref().map(OsStrExt::as_bytes);
        let resolved = protocol::resolve_start_context_refs_v1(explicit_refs, ambient_bytes);
        if let Some(diagnostic) = resolved.diagnostic() {
            let line = format!("{}\n", diagnostic.fixed_stderr_line());
            let _ = io::stderr().lock().write_all(line.as_bytes());
        }
        args.resolved_context_refs = resolved.into_refs();
    }
    let target = match procedure_worktree {
        Some(target) => target,
        None => workspace_target_for_command(cli.worktree.clone(), &cli.command)?,
    };
    enforce_symlink_leaf_policy(&target, &cli.command)?;
    let mut fences = ExplicitPreconditions::parse(&cli)?;
    apply_archive_purge_revision(&mut cli.command, &fences)?;
    let mut invocation =
        Invocation::new(&target, cli.timeout.unwrap_or(5_000), started, generation)?;
    if super::successor_cursor::is_cursor_command(&cli.command) || cli.command.is_item_mutation() {
        return execute_successor_cursor(&cli, invocation, fences);
    }
    let maintenance_fenced = podway_engine::workspace::workspace_request_is_fenced_v1(
        fences.workspace_id.as_ref(),
        &invocation.selector,
    );
    let interactive_removal = matches!(
        cli.command,
        Command::Workspace {
            command: WorkspaceCommand::Remove { .. }
        }
    ) && !(cli.yes && maintenance_fenced)
        && !cli.json
        && io::stdin().is_terminal();
    let mut confirmation_target = target.clone();
    let mut removal_workspace_kind = None;
    let mut confirmed_removal_target = None;
    if interactive_removal {
        let outcome = protocol_boundary::precheck_direct_removal_target_v1(
            &invocation.resolver,
            protocol_boundary::DirectRemovalPrecheckRequestV1 {
                request_id: RequestIdV1::new(Uuid::new_v4().to_string())
                    .map_err(invalid_v2_value)?,
                selector: invocation.selector.clone(),
                explicit_target: cli.explicit_target(),
                observed_at: invocation.observed_at.clone(),
                timeout_ms: invocation.timeout_ms,
                generation: invocation.generation,
            },
        )
        .map_err(|_| LocalFailure::internal("the Engine could not construct a valid response"))?;
        match outcome {
            protocol_boundary::DirectRemovalPrecheckOutcomeV1::Ready(resolved) => {
                let root_bytes = resolved.workspace_root.decode_path_bytes().map_err(|_| {
                    LocalFailure::internal("resolved workspace path bytes are invalid")
                })?;
                confirmation_target = workspace_target_for_path(
                    PathBuf::from(OsString::from_vec(root_bytes)),
                    false,
                )?;
                removal_workspace_kind = Some(resolved.workspace_kind);
                confirmed_removal_target = Some(resolved);
            }
            protocol_boundary::DirectRemovalPrecheckOutcomeV1::Failure(error) => {
                return Ok(direct_response_result(
                    &cli.command,
                    protocol_boundary::DirectResponseV1::Failure(error),
                ));
            }
        }
    }
    confirm_if_required(
        &cli,
        route,
        &confirmation_target,
        maintenance_fenced,
        removal_workspace_kind,
    )?;
    if let Some(resolved) = confirmed_removal_target {
        invocation.context.set_confirmed_removal_target(resolved);
    }
    let preflight = match preflight::prepare(&mut invocation, &cli, &mut fences)? {
        ControlFlow::Continue(facts) => facts,
        ControlFlow::Break(result) => return Ok(result),
    };
    if let (Command::Start(_), Some(preflight)) = (&cli.command, &preflight) {
        let terminal_disposed = if matches!(
            preflight.facts.lifecycle.as_str(),
            "completed" | "cancelled"
        ) {
            let response = invocation.execute(
                Direct::Session(SessionCommand::Reset(protocol::SessionResetV1 {
                    mode: protocol::SessionDeletionModeV1::Eligible,
                    dry_run: true,
                    preconditions: identity(&fences)?,
                })),
                fences.workspace_id.clone(),
                None,
                false,
            )?;
            let output = match response {
                protocol_boundary::DirectResponseV1::Success(output) => output,
                protocol_boundary::DirectResponseV1::Failure(error) => {
                    return preflight_error(&cli.command, error);
                }
            };
            Some(
                output.as_value()["result"]["current_terminal_disposition"]
                    .as_bool()
                    .ok_or_else(|| {
                        LocalFailure::response_invalid(
                            "start preflight omitted the terminal disposition",
                        )
                    })?,
            )
        } else {
            None
        };
        resolve_existing_start(&mut cli, preflight, terminal_disposed)?;
    }
    let command = typed_command(&cli, &fences)?;
    let key = cli
        .command
        .is_mutation()
        .then(|| mutation_key(&cli))
        .transpose()?;
    let response = invocation.execute(
        command,
        fences.workspace_id.clone(),
        key.clone(),
        cli.with_observation,
    )?;
    // A fenced plain start never enters the interactive interview, so a
    // terminal user cannot turn it into a deletion.
    let interactive_start = matches!(
        &cli.command,
        Command::Start(StartArgs {
            dry_run: false,
            on_existing: None,
            ..
        })
    ) && cli.if_session_id.is_none()
        && !cli.with_observation
        && !cli.json
        && !cli.quiet
        && io::stdin().is_terminal()
        && io::stdout().is_terminal();
    if interactive_start
        && let protocol_boundary::DirectResponseV1::Failure(error) = &response
        && error.as_value()["code"].as_str() == Some("SESSION_START_DECISION_REQUIRED")
    {
        let disposed = error.as_value()["details"]["current_terminal_disposition"].as_bool();
        let preflight = match invocation.preflight_facts(fences.workspace_id.clone(), None)? {
            podway_engine::direct_execution::DirectPreflightFactsResponseV1::Facts(facts) => {
                StatusPreflight::from_facts(facts)
            }
            podway_engine::direct_execution::DirectPreflightFactsResponseV1::Failure(error) => {
                return preflight_error(&cli.command, error);
            }
        };
        fill_facts(&cli.command, &mut fences, &preflight);
        match resolve_existing_start(&mut cli, &preflight, disposed)? {
            ExistingStartResolution::Continue => {
                write_text_line(
                    &mut io::stderr().lock(),
                    format_args!(
                        "No new session was created. Continuing existing {} session {} at revision {}.",
                        preflight.facts.lifecycle,
                        preflight.facts.session_id,
                        preflight.facts.session_revision.get(),
                    ),
                )?;
                let response = invocation.execute(
                    Direct::Read {
                        command: if matches!(
                            preflight.facts.lifecycle.as_str(),
                            "completed" | "cancelled"
                        ) {
                            ReadCommand::Observe
                        } else {
                            ReadCommand::Next
                        },
                        expected_session_id: fences.session_id,
                    },
                    fences.workspace_id,
                    None,
                    false,
                )?;
                return Ok(direct_response_result(&cli.command, response));
            }
            ExistingStartResolution::Replace => {
                let command = typed_command(&cli, &fences)?;
                let response = invocation.execute(command, fences.workspace_id, key, false)?;
                return Ok(direct_response_result(&cli.command, response));
            }
        }
    }
    let mut result = direct_response_result(&cli.command, response);
    if let RunResult::Direct {
        removal_force_required,
        removal_workspace_kind,
        ..
    } = &mut result
    {
        *removal_force_required = invocation.context.removal_force_required();
        *removal_workspace_kind = invocation.context.removal_workspace_kind();
    }
    Ok(result)
}

// This code is included in command/direct.rs. It uses one invocation/deadline
// for any convenience read and the actual fenced mutation.
fn execute_successor_cursor(
    cli: &Cli,
    mut invocation: Invocation,
    mut fences: ExplicitPreconditions,
) -> Result<RunResult, LocalFailure> {
    use super::successor_cursor::{build_mutation, decode_cursor_argument};

    if let Some(item) = item_id(&cli.command) {
        ItemId::new(item.to_owned()).map_err(invalid_v2_value)?;
    }
    let key = mutation_key(cli)?;
    let (cursor, observed_items) = if let Some(value) = &cli.if_cursor {
        if fences.workspace_id.is_none() {
            return Err(LocalFailure::request_invalid(
                "--if-cursor requires --if-workspace-uuid",
            ));
        }
        (decode_cursor_argument(value)?, None)
    } else {
        match invocation.preflight_facts(fences.workspace_id.clone(), fences.session_id.clone())? {
            podway_engine::direct_execution::DirectPreflightFactsResponseV1::Facts(facts) => {
                fences.workspace_id.get_or_insert(facts.workspace_id);
                let cursor = facts.successor_cursor.ok_or_else(|| {
                    LocalFailure::response_invalid("preflight omitted the successor cursor")
                })?;
                (*cursor, Some(facts.item_revisions))
            }
            podway_engine::direct_execution::DirectPreflightFactsResponseV1::Failure(error) => {
                return preflight_error(&cli.command, error);
            }
        }
    };
    check_cursor_flags(&fences, &cursor)?;
    let command = if cli.command.is_item_mutation() {
        let attempt = cursor.execution.attempt.ok_or_else(|| {
            LocalFailure::catalog("SESSION_NOT_RUNNING", "no active attempt", "cli")
        })?;
        let item_revision = fences.item_revision.or_else(|| {
            let revisions = observed_items.as_ref()?;
            let wanted = item_id(&cli.command)?;
            Some(
                revisions
                    .iter()
                    .find(|(item, _)| item == wanted)
                    .map_or(Revision::ZERO, |(_, revision)| *revision),
            )
        });
        fences.session_id = Some(cursor.execution.session);
        fences.attempt_id = Some(attempt.attempt().clone());
        fences.item_revision = item_revision;
        let Direct::Item(command) = typed_command(cli, &fences)? else {
            unreachable!("ordinary item grammar always creates a typed item command");
        };
        Direct::SuccessorWrite(
            podway_engine::successor_execution::DirectSuccessorWriteV1::Edit {
                attempt,
                selected_group: cursor.selected_group,
                command,
            },
        )
    } else {
        Direct::SuccessorMutation(build_mutation(&cli.command, cursor)?)
    };
    let response = invocation.execute(
        command,
        fences.workspace_id,
        Some(key),
        cli.with_observation,
    )?;
    Ok(direct_response_result(&cli.command, response))
}

fn check_cursor_flags(
    fences: &ExplicitPreconditions,
    cursor: &podway_engine::successor_execution::SuccessorCursor,
) -> Result<(), LocalFailure> {
    let execution = &cursor.execution;
    if fences
        .session_id
        .as_ref()
        .is_some_and(|id| id != &execution.session)
        || fences.attempt_id.as_ref().is_some_and(|id| {
            execution.attempt.as_ref().map(|attempt| attempt.attempt()) != Some(id)
        })
        || fences
            .goal_revision
            .is_some_and(|revision| execution.goal_revision != Some(revision))
    {
        return Err(LocalFailure::request_invalid(
            "explicit fences disagree with the scoped cursor",
        ));
    }
    if let Some(expected) = fences.session_revision
        && expected != execution.revision
    {
        return Err(LocalFailure::session_revision_conflict(
            "session.observe",
            expected,
            execution.revision,
        ));
    }
    Ok(())
}

fn mutation_key(cli: &Cli) -> Result<protocol_boundary::IdempotencyKeyV1, LocalFailure> {
    let value = match cli.idempotency_key.as_ref() {
        Some(value) => value.clone(),
        None if !cli.json && io::stdin().is_terminal() && io::stdout().is_terminal() => {
            let value = Uuid::new_v4().to_string();
            write_text_line(
                &mut io::stderr().lock(),
                format_args!("idempotency key: {value}"),
            )?;
            value
        }
        None => {
            return Err(LocalFailure::request_invalid(
                "automation mutations require --idempotency-key",
            ));
        }
    };
    protocol_boundary::IdempotencyKeyV1::new(value).map_err(invalid_v2_value)
}
fn required<T>(value: Option<T>, flag: &str) -> Result<T, LocalFailure> {
    value.ok_or_else(|| LocalFailure::request_invalid(format!("{flag} is required")))
}

fn identity(
    fences: &ExplicitPreconditions,
) -> Result<protocol::SessionIdentityPreconditionsWireV1, LocalFailure> {
    Ok(protocol::SessionIdentityPreconditionsWireV1 {
        expected_session_id: required(fences.session_id.clone(), "--if-session-id")?,
        expected_session_revision: required(fences.session_revision, "--if-session-revision")?,
    })
}

fn mutation(
    fences: &ExplicitPreconditions,
) -> Result<protocol::SessionMutationPreconditionsWireV1, LocalFailure> {
    let identity = identity(fences)?;
    Ok(protocol::SessionMutationPreconditionsWireV1 {
        expected_session_id: identity.expected_session_id,
        expected_session_revision: identity.expected_session_revision,
        expected_attempt_id: required(fences.attempt_id.clone(), "--if-attempt")?,
    })
}

fn item(
    fences: &ExplicitPreconditions,
) -> Result<protocol::ItemMutationPreconditionsWireV1, LocalFailure> {
    Ok(protocol::ItemMutationPreconditionsWireV1 {
        expected_session_id: required(fences.session_id.clone(), "--if-session-id")?,
        expected_attempt_id: required(fences.attempt_id.clone(), "--if-attempt")?,
        expected_item_revision: required(fences.item_revision, "--if-item-revision")?,
    })
}

fn criteria(values: &[String]) -> Result<Vec<protocol::GoalCriterionWireV2>, LocalFailure> {
    parse_criteria(values)?;
    values
        .iter()
        .map(|value| {
            let (id, statement) = value.split_once('=').ok_or_else(|| {
                LocalFailure::request_invalid("criterion must use <criterion-id>=<statement>")
            })?;
            Ok(protocol::GoalCriterionWireV2 {
                criterion_id: CriterionId::new(id.to_owned()).map_err(invalid_v2_value)?,
                statement: statement.to_owned(),
            })
        })
        .collect()
}

fn tier(verbose: bool, compact: bool) -> GraphStatusTierV2 {
    if compact {
        GraphStatusTierV2::Compact
    } else if verbose {
        GraphStatusTierV2::Verbose
    } else {
        GraphStatusTierV2::Standard
    }
}

pub(super) fn typed_command(
    cli: &Cli,
    fences: &ExplicitPreconditions,
) -> Result<Direct, LocalFailure> {
    let read = |command| Direct::Read {
        command,
        expected_session_id: fences.session_id.clone(),
    };
    Ok(match &cli.command {
        Command::History { .. }
        | Command::Group {
            command:
                GroupCommand::List(_) | GroupCommand::Show { .. } | GroupCommand::PriorWork { .. },
        } => Direct::SuccessorHistory(super::successor_history::query(&cli.command)?),
        Command::Init {
            repair,
            workspace_kind,
        } => Direct::WorkspaceInit {
            repair: *repair,
            workspace_kind: workspace_kind.into_core(),
        },
        Command::Doctor { deep } => Direct::WorkspaceDoctor { deep: *deep },
        Command::Workspace {
            command: WorkspaceCommand::Show,
        } => Direct::WorkspaceShow,
        Command::Workspace {
            command: WorkspaceCommand::Repair,
        } => Direct::WorkspaceRepair,
        Command::Workspace {
            command: WorkspaceCommand::Remove { force },
        } => Direct::WorkspaceRemove {
            confirmed: true,
            force: *force,
            explicit_target: cli.explicit_target(),
        },
        Command::Reset(args) if args.all => Direct::WorkspaceResetAll { confirmed: true },
        Command::Start(args) => {
            let source = match (&args.preset, &args.procedure) {
                (Some(preset), None) => protocol::SessionStartSourceV1::Preset {
                    preset: preset.clone(),
                },
                (None, Some(procedure)) => protocol::SessionStartSourceV1::Procedure {
                    procedure: procedure.clone(),
                },
                _ => {
                    return Err(LocalFailure::request_invalid(
                        "start requires one procedure source",
                    ));
                }
            };
            let start = protocol::SessionStartV1 {
                source,
                expected_procedure_digest: args
                    .expect_procedure_digest
                    .as_ref()
                    .map(|value| Sha256Digest::new(value.clone()).map_err(invalid_v2_value))
                    .transpose()?,
                task_title: args.task.clone(),
                dry_run: args.dry_run,
            };
            let mode = if args.auto_archive_terminal {
                Some(protocol::SessionDeletionModeV1::Eligible)
            } else if let Some(disposition) = &args.terminal_disposition {
                let (disposition, actor) = match disposition {
                    StartTerminalDisposition::HandedOff {
                        summary,
                        reference,
                        actor,
                    } => (
                        protocol::TerminalDispositionInputV1::HandedOff {
                            summary: summary.clone(),
                            reference: reference.clone(),
                        },
                        actor.clone(),
                    ),
                    StartTerminalDisposition::NotRequired { reason, actor } => (
                        protocol::TerminalDispositionInputV1::NotRequired {
                            reason: reason.clone(),
                        },
                        actor.clone(),
                    ),
                };
                Some(protocol::SessionDeletionModeV1::DisposeAndArchive { disposition, actor })
            } else {
                match args.on_existing {
                    Some(ExistingSessionPolicy::Preserve) => {
                        Some(protocol::SessionDeletionModeV1::Supersede {
                            reason: required(args.supersede_reason.clone(), "--supersede-reason")?,
                            actor: args.actor.clone(),
                        })
                    }
                    Some(ExistingSessionPolicy::Delete) => {
                        Some(protocol::SessionDeletionModeV1::Delete {
                            confirmed: args.delete_confirmed
                                || cli.yes
                                || args.progress_summary.is_none(),
                            progress_summary: args.progress_summary.clone(),
                        })
                    }
                    None => None,
                }
            };
            Direct::Start {
                command: match mode {
                    Some(mode) => StartCommand::Replace(protocol::SessionStartReplaceV1 {
                        start,
                        mode,
                        preconditions: identity(fences)?,
                    }),
                    None => StartCommand::Start(protocol::SessionStartCommandV1 {
                        start,
                        preconditions: match fences.session_id {
                            Some(_) => Some(identity(fences)?),
                            None => None,
                        },
                    }),
                },
                context_refs: args.resolved_context_refs.clone(),
            }
        }
        Command::Status(args) => read(ReadCommand::Status {
            tier: tier(args.read.verbose, args.compact),
            history_before: args.history_before.map(TraceSequenceV2::new),
        }),
        Command::Next(_) => read(ReadCommand::Next),
        Command::Observe(_) => read(ReadCommand::Observe),
        Command::Context {
            command: ContextCommand::Show(args),
        } => read(ReadCommand::SessionContext {
            session_id: args
                .session
                .as_ref()
                .map(|id| SessionId::new(id.clone()).map_err(invalid_v2_value))
                .transpose()?,
            archived: args.archived,
        }),
        Command::Evidence {
            command: EvidenceCommand::Read(args),
        } => {
            use podway_engine::successor_execution::{
                CandidateSessionLocation, DirectSuccessorHistoryCommandV1, DirectSuccessorHistoryV1,
            };
            let source = super::successor_cursor::parse_evidence_selector(&args.source)?;
            Direct::SuccessorHistory(DirectSuccessorHistoryV1 {
                session: fences.session_id.clone(),
                location: CandidateSessionLocation::Current,
                limit: 1,
                continuation: args.page_token.clone(),
                command: DirectSuccessorHistoryCommandV1::CurrentEvidence {
                    source,
                    expected_attempt: fences.attempt_id.clone(),
                    item: ItemId::new(args.item.clone()).map_err(invalid_v2_value)?,
                },
            })
        }
        Command::Delegation {
            command: DelegationCommand::Package,
        } => read(ReadCommand::DelegationPackage),
        Command::Delegation {
            command: DelegationCommand::Receipt { session, attempt },
        } => read(ReadCommand::DelegationReceipt {
            session_id: SessionId::new(session.clone()).map_err(invalid_v2_value)?,
            attempt_id: AttemptId::new(attempt.clone()).map_err(invalid_v2_value)?,
        }),
        Command::Delegation {
            command: DelegationCommand::Accept(args),
        } => Direct::DelegationAccept(protocol::DelegationAcceptV1 {
            input: required(args.input.clone(), "--stdin")?.into_value(),
            preconditions: mutation(fences)?,
        }),
        Command::Complete => Direct::Cursor(Cursor::Complete(protocol::SessionCompleteV1 {
            preconditions: mutation(fences)?,
        })),
        Command::Skip { reason } => Direct::Cursor(Cursor::Skip(protocol::SessionSkipV1 {
            reason: reason.clone(),
            preconditions: mutation(fences)?,
        })),
        Command::Retry { reason } => Direct::Cursor(Cursor::Retry(protocol::SessionRetryV1 {
            reason: reason.clone(),
            preconditions: mutation(fences)?,
        })),
        Command::Block { reason } => Direct::Cursor(Cursor::Block(protocol::SessionBlockV1 {
            reason: reason.clone(),
            preconditions: mutation(fences)?,
        })),
        Command::Unblock { blocker_id, all } => {
            Direct::Cursor(Cursor::Unblock(protocol::SessionUnblockV1 {
                blocker_id: blocker_id
                    .as_ref()
                    .map(|value| BlockerId::new(value.clone()).map_err(invalid_v2_value))
                    .transpose()?,
                all: *all,
                preconditions: mutation(fences)?,
            }))
        }
        Command::Cancel { reason } => Direct::Cursor(Cursor::Cancel(protocol::SessionCancelV1 {
            reason: reason.clone(),
            preconditions: mutation(fences)?,
        })),
        Command::Reset(args) => Direct::Session(SessionCommand::Reset(protocol::SessionResetV1 {
            mode: match &args.progress_summary {
                Some(progress_summary) => protocol::SessionDeletionModeV1::Force {
                    progress_summary: progress_summary.clone(),
                },
                None => protocol::SessionDeletionModeV1::Eligible,
            },
            dry_run: args.dry_run,
            preconditions: identity(fences)?,
        })),
        Command::Archive { command: None } => {
            Direct::Session(SessionCommand::Archive(protocol::SessionArchiveV1 {
                preconditions: identity(fences)?,
            }))
        }
        Command::Archive {
            command: Some(ArchiveCommand::List { limit, page_token }),
        } => Direct::Read {
            command: if limit.is_some() || page_token.is_some() {
                ReadCommand::ArchiveListPaged {
                    limit: limit.unwrap_or(protocol::DEFAULT_ARCHIVE_PAGE_LIMIT_V1),
                    token: page_token
                        .as_deref()
                        .map(protocol::ArchivePageTokenV1::decode)
                        .transpose()
                        .map_err(invalid_v2_value)?,
                }
            } else {
                ReadCommand::ArchiveList
            },
            expected_session_id: None,
        },
        Command::Archive {
            command:
                Some(ArchiveCommand::Show {
                    session_id,
                    verbose,
                    history_before,
                }),
        } => read(ReadCommand::ArchiveShow {
            session_id: SessionId::new(session_id.clone()).map_err(invalid_v2_value)?,
            tier: tier(*verbose, false),
            history_before: history_before.map(TraceSequenceV2::new),
        }),
        Command::Archive {
            command:
                Some(ArchiveCommand::Purge {
                    session_id,
                    expected_session_revision,
                }),
        } => Direct::Session(SessionCommand::Purge(protocol::SessionArchivePurgeV1 {
            session_id: SessionId::new(session_id.clone()).map_err(invalid_v2_value)?,
            expected_session_revision: Revision::new(required(
                *expected_session_revision,
                "--if-session-revision",
            )?),
            confirmed: cli.yes,
        })),
        Command::Check { item_id } => Direct::Item(ItemCommand::Check(protocol::ItemCheckV1 {
            item_id: ItemId::new(item_id.clone()).map_err(invalid_v2_value)?,
            preconditions: item(fences)?,
        })),
        Command::Uncheck { item_id } => {
            Direct::Item(ItemCommand::Uncheck(protocol::ItemUncheckV1 {
                item_id: ItemId::new(item_id.clone()).map_err(invalid_v2_value)?,
                preconditions: item(fences)?,
            }))
        }
        Command::Set(args) => Direct::Item(ItemCommand::Set(protocol::ItemSetV1 {
            item_id: ItemId::new(args.item_id.clone()).map_err(invalid_v2_value)?,
            value: required(args.value.clone(), "VALUE or --stdin")?,
            preconditions: item(fences)?,
        })),
        Command::Add { item_id, value } => Direct::Item(ItemCommand::Add(protocol::ItemAddV1 {
            item_id: ItemId::new(item_id.clone()).map_err(invalid_v2_value)?,
            value: value.clone(),
            preconditions: item(fences)?,
        })),
        Command::Remove {
            item_id,
            value,
            ignore_missing,
        } => Direct::Item(ItemCommand::Remove(protocol::ItemRemoveV1 {
            item_id: ItemId::new(item_id.clone()).map_err(invalid_v2_value)?,
            value: value.clone(),
            ignore_missing: *ignore_missing,
            preconditions: item(fences)?,
        })),
        Command::Attach(args) => Direct::Item(ItemCommand::Attach(protocol::ItemAttachV1 {
            item_id: ItemId::new(args.item_id.clone()).map_err(invalid_v2_value)?,
            source: match (&args.path, &args.reference) {
                (Some(path), None) => protocol::ItemAttachSourceV1::Path {
                    path: path.clone(),
                    media_type: args.media_type.clone(),
                },
                (None, Some(reference)) => protocol::ItemAttachSourceV1::OpaqueReference {
                    reference: reference.clone(),
                    digest: Sha256Digest::new(required(args.digest.clone(), "--digest")?)
                        .map_err(invalid_v2_value)?,
                    size_bytes: required(args.size, "--size")?,
                    media_type: required(args.media_type.clone(), "--media-type")?,
                },
                _ => {
                    return Err(LocalFailure::request_invalid(
                        "attach requires one artifact source",
                    ));
                }
            },
            preconditions: item(fences)?,
        })),
        Command::Clear { item_id } => Direct::Item(ItemCommand::Clear(protocol::ItemClearV1 {
            item_id: ItemId::new(item_id.clone()).map_err(invalid_v2_value)?,
            preconditions: item(fences)?,
        })),
        Command::Record(args) => Direct::RecordMany(protocol::ItemRecordManyV1 {
            operations: required(args.input.as_ref(), "--stdin")?.operations.clone(),
            preconditions: mutation(fences)?,
        }),
        Command::Begin(args) => Direct::Procedure(
            protocol::ProcedureV2MutationCommandV1::SessionBegin(protocol::SessionBeginV1 {
                initial_goal: args
                    .goal
                    .as_ref()
                    .map(|goal| {
                        Ok::<_, LocalFailure>(protocol::InitialGoalWireV2 {
                            goal: goal.clone(),
                            criteria: criteria(&args.criterion)?,
                            actor: args.actor.clone(),
                        })
                    })
                    .transpose()?,
                preconditions: identity(fences)?,
            }),
        ),
        Command::Disposition { command } => {
            let (disposition, actor) = match command {
                DispositionCommand::HandedOff {
                    summary,
                    reference,
                    actor,
                } => (
                    protocol::TerminalDispositionInputV1::HandedOff {
                        summary: summary.clone(),
                        reference: reference.clone(),
                    },
                    actor.clone(),
                ),
                DispositionCommand::NotRequired { reason, actor } => (
                    protocol::TerminalDispositionInputV1::NotRequired {
                        reason: reason.clone(),
                    },
                    actor.clone(),
                ),
            };
            Direct::Procedure(
                protocol::ProcedureV2MutationCommandV1::SessionTerminalDisposition(
                    protocol::SessionTerminalDispositionV1 {
                        disposition,
                        actor,
                        preconditions: identity(fences)?,
                    },
                ),
            )
        }
        Command::Decide(args) => Direct::Procedure(
            protocol::ProcedureV2MutationCommandV1::SessionDecide(protocol::SessionDecideV2 {
                option_id: OptionId::new(args.option.clone()).map_err(invalid_v2_value)?,
                reason: args.reason.clone(),
                actor: args.actor.clone(),
                preconditions: mutation(fences)?,
                expected_goal_revision: fences.goal_revision.map(|revision| revision.get()),
            }),
        ),
        Command::Rework(args) => {
            let identity = identity(fences)?;
            Direct::Procedure(protocol::ProcedureV2MutationCommandV1::SessionRework(
                protocol::SessionReworkV2 {
                    target_graph_node_id: GraphNodeId::new(args.to.clone())
                        .map_err(invalid_v2_value)?,
                    reason: args.reason.clone(),
                    actor: args.actor.clone(),
                    preconditions: protocol::ReworkPreconditionsWireV2 {
                        expected_session_id: identity.expected_session_id,
                        expected_session_revision: identity.expected_session_revision,
                        expected_attempt_id: fences.attempt_id.clone(),
                    },
                },
            ))
        }
        Command::Goal {
            command: GoalCommand::Define(args),
        } => Direct::Procedure(protocol::ProcedureV2MutationCommandV1::GoalDefine(
            protocol::GoalDefineV2 {
                goal: args.goal.clone(),
                criteria: criteria(&args.criterion)?,
                actor: args.actor.clone(),
                preconditions: identity(fences)?,
            },
        )),
        Command::Goal {
            command: GoalCommand::Revise(args),
        } => {
            let identity = identity(fences)?;
            Direct::Procedure(protocol::ProcedureV2MutationCommandV1::GoalRevise(
                protocol::GoalReviseV2 {
                    goal: args.goal.clone(),
                    criteria: criteria(&args.criterion)?,
                    target_graph_node_id: GraphNodeId::new(args.rework_to.clone())
                        .map_err(invalid_v2_value)?,
                    reason: args.reason.clone(),
                    actor: args.actor.clone(),
                    reactivate: args.reactivate,
                    preconditions: protocol::GoalRevisionPreconditionsWireV2 {
                        expected_session_id: identity.expected_session_id,
                        expected_session_revision: identity.expected_session_revision,
                        expected_attempt_id: fences.attempt_id.clone(),
                        expected_goal_revision: required(
                            fences.goal_revision,
                            "--if-goal-revision",
                        )?
                        .get(),
                    },
                },
            ))
        }
        Command::Goal {
            command: GoalCommand::AssessCriterion(args),
        } => Direct::Procedure(protocol::ProcedureV2MutationCommandV1::GoalAssessCriterion(
            protocol::GoalAssessCriterionV2 {
                criterion_id: CriterionId::new(args.criterion_id.clone())
                    .map_err(invalid_v2_value)?,
                status: args.status.clone(),
                reason: args.reason.clone(),
                actor: args.actor.clone(),
                evidence: args
                    .evidence
                    .iter()
                    .map(|value| GraphNodeId::new(value.clone()).map_err(invalid_v2_value))
                    .collect::<Result<_, _>>()?,
                items: args
                    .item
                    .iter()
                    .map(|value| ItemId::new(value.clone()).map_err(invalid_v2_value))
                    .collect::<Result<_, _>>()?,
                preconditions: mutation(fences)?,
                expected_goal_revision: required(fences.goal_revision, "--if-goal-revision")?.get(),
            },
        )),
        Command::Goal {
            command: GoalCommand::AssessCriteria(args),
        } => {
            let input = required(args.input.as_ref(), "--stdin")?;
            Direct::Procedure(protocol::ProcedureV2MutationCommandV1::GoalAssessCriteria(
                protocol::GoalAssessCriteriaV2 {
                    assessments: input.assessments.clone(),
                    actor: input.actor.clone(),
                    preconditions: mutation(fences)?,
                    expected_goal_revision: required(fences.goal_revision, "--if-goal-revision")?
                        .get(),
                },
            ))
        }
        Command::Integration {
            command: IntegrationCommand::Show { .. },
        } => Direct::IntegrationShow,
        Command::Outcome {
            command: OutcomeCommand::Lookup,
        } => Direct::OutcomeLookup {
            key: podway_engine::direct_api::IdempotencyKeyV1::new(required(
                cli.idempotency_key.clone(),
                "--idempotency-key",
            )?)
            .map_err(invalid_v2_value)?,
        },
        _ => {
            return Err(LocalFailure::request_invalid(
                "command is not a direct Engine route",
            ));
        }
    })
}

#[cfg(test)]
mod admit003_tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn invocation_keeps_distinct_request_ids_and_one_deadline_across_preflight_and_mutation() {
        struct OwnedRoot(PathBuf);
        impl Drop for OwnedRoot {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temporary =
            OwnedRoot(env::temp_dir().join(format!("podway-admit003-{}", Uuid::new_v4())));
        fs::create_dir(&temporary.0).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "--quiet"])
                .arg(&temporary.0)
                .status()
                .unwrap()
                .success()
        );
        let target = workspace_target(Some(temporary.0.clone())).unwrap();
        let mut invocation = Invocation::new(
            &target,
            5000,
            Instant::now(),
            protocol::ContractGenerationV1::Generation1,
        )
        .unwrap();
        let key = |value: &str| Some(protocol_boundary::IdempotencyKeyV1::new(value).unwrap());
        assert!(matches!(
            invocation
                .execute(
                    Direct::WorkspaceInit {
                        repair: false,
                        workspace_kind: podway_core::WorkspaceKindV1::GitWorktree,
                    },
                    None,
                    key("init"),
                    false
                )
                .unwrap(),
            protocol_boundary::DirectResponseV1::Success(_)
        ));
        let cli = Cli::try_parse_from([
            "podway",
            "start",
            "--preset",
            "small-change-v3",
            "--task",
            "request identity",
        ])
        .unwrap();
        assert!(matches!(
            invocation
                .execute(
                    typed_command(&cli, &ExplicitPreconditions::default()).unwrap(),
                    None,
                    key("start"),
                    false
                )
                .unwrap(),
            protocol_boundary::DirectResponseV1::Success(_)
        ));
        invocation.request_ids.clear();
        let deadline = invocation.deadline;
        let observed_at = invocation.observed_at.clone();
        let podway_engine::direct_execution::DirectPreflightFactsResponseV1::Facts(facts) =
            invocation.preflight_facts(None, None).unwrap()
        else {
            panic!("preflight failed")
        };
        let response =
            invocation
                .execute(
                    Direct::SuccessorMutation(
                        podway_engine::successor_execution::DirectSuccessorMutationV1::Cursor {
                            actor: None,

                            cursor: podway_engine::successor_execution::SuccessorCursor {
                                execution: podway_core::execution_groups::ExecutionCursorFenceV1 {
                                    session: facts.session_id,
                                    revision: facts.session_revision,
                                    attempt: None,
                                    goal_revision: None,
                                },
                                selected_group: None,
                            },
                            operation:
                                podway_engine::successor_execution::SuccessorCursorMutation::Begin(
                                    None,
                                ),
                        },
                    ),
                    Some(facts.workspace_id),
                    key("begin"),
                    false,
                )
                .unwrap();
        let protocol_boundary::DirectResponseV1::Success(output) = response else {
            panic!("begin failed: {response:?}")
        };
        assert_eq!(invocation.request_ids.len(), 2);
        assert_ne!(invocation.request_ids[0], invocation.request_ids[1]);
        assert_eq!(
            output.as_value()["request_id"],
            invocation.request_ids[1].as_str()
        );
        assert_eq!(invocation.deadline, deadline);
        assert_eq!(invocation.observed_at, observed_at);
        let fresh = Invocation::new(
            &target,
            5000,
            Instant::now(),
            protocol::ContractGenerationV1::Generation1,
        )
        .unwrap();
        assert!(fresh.request_ids.is_empty());
    }
}
