# Architecture Decision Records

Architecture Decision Records explain decisions that constrain more than one
implementation area or would be expensive to rediscover. Accepted ADRs outrank
narrative architecture and specifications when sources conflict.

## Status and numbering

- Use the next four-digit identifier and a descriptive lowercase filename.
- Record `Proposed`, `Accepted`, `Superseded`, or `Rejected` near the title.
- Never rewrite the decision of an accepted ADR. Add a new ADR and link the
  supersession in both records.
- Small local implementation choices belong in implementation tips, not an ADR.

## Index

- [ADR-0001](0001-current-task-session-focus.md): focus on the current task session (superseded in part by ADR-0026 and ADR-0047)
- [ADR-0002](0002-single-active-stage.md): one active stage attempt
- [ADR-0003](0003-daemon-single-writer.md): daemon as sole normal writer (superseded by ADR-0038)
- [ADR-0004](0004-worktree-local-state.md): worktree-local task state (superseded in part by ADR-0038 and ADR-0047)
- [ADR-0005](0005-rust-and-macos-first.md): Rust implementation and macOS delivery (superseded in part by ADR-0038)
- [ADR-0006](0006-same-user-local-trust.md): same-user local trust (superseded in part by ADR-0038)
- [ADR-0007](0007-stage-items-not-evidence-ledger.md): typed stage items
- [ADR-0008](0008-relational-state-not-event-sourcing.md): relational current state
- [ADR-0009](0009-artifact-metadata-only.md): artifact metadata only
- [ADR-0010](0010-generic-cli-json-integration.md): generic CLI and JSON integration
- [ADR-0011](0011-local-make-test-release-gate.md): local release gate
- [ADR-0012](0012-explicit-daemon-endpoint-and-canonical-per-user-podway-home.md): canonical user home and endpoint (superseded by ADR-0038)
- [ADR-0013](0013-native-apple-silicon-macos-only.md): native Apple Silicon macOS support
- [ADR-0014](0014-single-canonical-asset-tree.md): one canonical build asset tree
- [ADR-0015](0015-constrained-single-cursor-graph.md): constrained single-cursor graph (superseded by ADR-0017)
- [ADR-0016](0016-recorded-item-workflow-memory.md): recorded-item workflow memory
- [ADR-0017](0017-single-cursor-convergence.md): single-cursor convergence
- [ADR-0018](0018-v2-success-envelope.md): versioned Procedure v2 success envelope
- [ADR-0019](0019-procedure-v2-only-product.md): Procedure v2-only product and unified success envelope
- [ADR-0020](0020-managed-dev-runtime-isolation.md): isolated managed `--dev` runtimes (superseded by ADR-0038)
- [ADR-0021](0021-separate-session-preparation-from-execution.md): separate session preparation from execution
- [ADR-0022](0022-bounded-correlated-daemon-logs.md): bounded correlated daemon and bootstrap logs (superseded by ADR-0038)
- [ADR-0023](0023-daemon-owned-bootstrap-log.md): daemon-owned bounded bootstrap logging (superseded by ADR-0038)
- [ADR-0024](0024-bounded-evidence-scale-and-paged-read-back.md): bounded evidence scale and paged read-back (superseded in part by ADR-0038 and ADR-0048)
- [ADR-0025](0025-structurally-bound-external-check-results.md): structurally bound external check results
- [ADR-0026](0026-retain-inactive-terminal-sessions.md): bounded inactive terminal-session retention
- [ADR-0027](0027-state-aware-session-start.md): lifecycle-aware interactive and automated session start (superseded in part by ADR-0038)
- [ADR-0028](0028-bounded-typed-procedure-guards.md): bounded typed Procedure guards
- [ADR-0029](0029-serve-phase-aware-daemon-readiness.md): phase-aware daemon readiness (superseded by ADR-0038)
- [ADR-0030](0030-retire-workspaces-and-prune-stale-registry-entries.md): explicit workspace retirement and stale registry pruning (superseded in part by ADR-0038)
- [ADR-0031](0031-keyed-runtime-modes-and-managed-development-service.md): keyed runtime modes and managed development service (superseded by ADR-0038)
- [ADR-0032](0032-retire-ordinary-user-runtimes.md): bounded ordinary account-runtime retirement (superseded by ADR-0038)
- [ADR-0033](0033-name-unsatisfied-check-result-reasons.md): named unsatisfied check-result reasons
- [ADR-0034](0034-unbounded-inactive-session-retention.md): remove fail-closed inactive-session retention
- [ADR-0035](0035-host-neutral-supervised-delegation.md): host-neutral delegation foundation with explicit opt-in and Direct-work continuity (superseded in part by ADR-0038)
- [ADR-0036](0036-use-canonical-git-paths-for-workspace-identity.md): canonical-path workspace identity with schema-v13 migration and reset recovery (superseded in part by ADR-0038; extended by ADR-0047)
- [ADR-0037](0037-bound-procedure-graphs-at-1024-nodes.md): bounded 1,024-node Procedure graphs
- [ADR-0038](0038-remove-the-daemon.md): accepted daemon-free core with in-process Store transactions (superseded in part by ADR-0041)
- [ADR-0039](0039-opt-in-contract-generations.md): opt-in contract generations with deprecation (superseded in part by ADR-0040 and the future AGENT selection in ADR-0043)
- [ADR-0040](0040-deprecation-in-changelog-changed-section.md): record generation deprecation in the CHANGELOG Changed section
- [ADR-0041](0041-user-integration-settings.md): explicit read-only user integration settings with worktree overrides (settings path superseded by ADR-0042; extended by ADR-0047); settings/query and repository-only metadata tooling implemented, with readiness closeout tracked by INTEG
- [ADR-0042](0042-separate-user-settings-namespace.md): fixed HOME-derived user settings outside the workspace configuration and removal namespace
- [ADR-0043](0043-atomic-assessment-and-commit-bound-observations.md): accepted future atomic criterion batches and opt-in commit-bound observations; implementation remains planned under AGENT
- [ADR-0044](0044-versioned-execution-groups.md): Accepted versioned execution groups,
  retained execution history and a new-session-only single-model cutover;
  implementation remains planned under FRAME, GROUP, TRACE and ADOPT, with
  product and preset supersession at ADOPT-001.
- [ADR-0045](0045-declare-the-cockpit-read-profile.md): Accepted cockpit read
  profile, native envelope mapping, reserved result families and digest pinning.
- [ADR-0046](0046-record-session-correlation-refs.md): Accepted session
  correlation refs, grammar and bounds, stderr ambient diagnostics, Store
  generation 17 and closed session-context read contract.
- [ADR-0047](0047-standalone-directory-workspaces.md): Accepted opt-in standalone
  non-Git directory workspaces, `--workspace` targeting, `podway.workspace/v4`,
  kind-tagged maintenance markers, `recovery-recipe/v3`,
  `workspace-maintenance-details/v2`, Store generation 18, D-01/D-02
  settlements, and capability detection.
- [ADR-0048](0048-scoped-evidence-read-continuation-tokens.md): Accepted
  settlement of the shipped scoped `evidence.read` continuation token and its
  `HISTORY_PAGE_TOKEN_STALE` and exhausted-offset `REQUEST_INVALID` refusals
  (supersedes ADR-0024 in part).
